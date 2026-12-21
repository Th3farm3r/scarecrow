//! The seeds the fuzz targets start from, in `fuzz/seeds/`: real blocks,
//! shares, transactions and sync messages, so that the fuzzer begins from
//! inputs that decode and mutates from there.
//!
//! `write_the_fuzz_seeds` makes them again; run it after a change to an
//! encoding. `the_fuzz_seeds_decode` runs with the other tests, and fails
//! when a seed no longer decodes, which is how such a change is noticed.

mod common;

use std::path::{Path, PathBuf};

use common::{Net, address, make_block, make_share, transfer};
use sc_net::Clock;
use sc_net::protocol::{
    AGENT, Handshake, MAX_HEADERS_PER_REQUEST, MAX_SHARES_PER_REQUEST, PROTOCOL_VERSION, Request,
    Response,
};
use sc_primitives::{Block, Hash256, Share, Transaction};

fn seeds() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds")
}

/// A sync message as it travels, with the target's first byte: 0 for a
/// request, 1 for a response.
fn framed(kind: u8, bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_be_bytes());
    out.extend_from_slice(bytes);
    out
}

fn write(target: &str, name: &str, bytes: &[u8]) {
    let dir = seeds().join(target);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), bytes).unwrap();
}

#[test]
#[ignore = "writes fuzz/seeds; run it after an encoding changes"]
fn write_the_fuzz_seeds() {
    let _ = std::fs::remove_dir_all(seeds());
    let net = Net::start(1);
    let miner = address(1);
    for _ in 0..8 {
        net.mine(0, miner);
    }
    let now = net.clock.now() + 60;
    let (share, block, with_key) = net.call(0, move |node| {
        let with_key = transfer(node.chain().best_state(), 1, 0, address(2), 5, 1_000_000);
        (
            make_share(node, miner, now),
            make_block(node, miner, now),
            with_key,
        )
    });
    let mut without_key = with_key.clone();
    without_key.body.nonce = 1;
    without_key.body.public_key = None;
    let mut full = block.clone();
    full.transactions = vec![with_key.clone(), without_key.clone()];
    let id = Hash256([7; 32]);

    write("share", "share", &sc_primitives::encode(&share));
    write("block", "empty", &sc_primitives::encode(&block));
    write("block", "with-transactions", &sc_primitives::encode(&full));
    write("transaction", "with-key", &sc_primitives::encode(&with_key));
    write(
        "transaction",
        "without-key",
        &sc_primitives::encode(&without_key),
    );

    let handshake = Handshake {
        protocol_version: PROTOCOL_VERSION,
        chain_id: 2,
        agent: AGENT.to_string(),
        best_block_height: 5,
        best_share_height: 8,
        best_block_work: 1 << 40,
        listen_port: 28280,
    };
    let requests = [
        ("handshake", Request::Handshake(handshake.clone())),
        (
            "headers",
            Request::Headers {
                locator: vec![id, Hash256::ZERO],
                max: MAX_HEADERS_PER_REQUEST,
            },
        ),
        ("blocks", Request::Blocks(vec![id])),
        ("shares", Request::Shares(vec![id, id])),
        (
            "share-chain",
            Request::ShareChain {
                tip: Some(id),
                max: MAX_SHARES_PER_REQUEST,
            },
        ),
        (
            "share-chain-best",
            Request::ShareChain { tip: None, max: 1 },
        ),
        ("peers", Request::Peers),
    ];
    for (name, request) in requests {
        write(
            "network",
            &format!("request-{name}"),
            &framed(0, &sc_primitives::encode(&request)),
        );
    }
    let as_header = Share {
        header: full.share_header.clone(),
        candidate: full.candidate.clone(),
    };
    let responses = [
        ("handshake", Response::Handshake(handshake)),
        ("headers", Response::Headers(vec![as_header])),
        ("blocks", Response::Blocks(vec![full])),
        ("shares", Response::Shares(vec![share.clone()])),
        ("share-chain", Response::ShareChain(vec![share])),
        (
            "peers",
            Response::Peers(vec![
                "/ip4/127.0.0.1/tcp/28280".to_string(),
                "/ip6/::1/tcp/28280".to_string(),
                "/dns4/localhost/tcp/28280".to_string(),
            ]),
        ),
        ("refused", Response::Refused),
    ];
    for (name, response) in responses {
        write(
            "network",
            &format!("response-{name}"),
            &framed(1, &sc_primitives::encode(&response)),
        );
    }
}

fn each_seed(target: &str) -> Vec<(String, Vec<u8>)> {
    let mut found: Vec<(String, Vec<u8>)> = std::fs::read_dir(seeds().join(target))
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_string_lossy().into_owned(),
                std::fs::read(entry.path()).unwrap(),
            )
        })
        .collect();
    found.sort();
    assert!(!found.is_empty(), "no seeds for {target}");
    found
}

fn round_trips<T: borsh::BorshSerialize + borsh::BorshDeserialize>(name: &str, bytes: &[u8]) {
    let value: T = sc_primitives::decode(bytes)
        .unwrap_or_else(|error| panic!("seed {name} does not decode: {error}"));
    assert_eq!(sc_primitives::encode(&value), bytes, "seed {name}");
}

#[test]
fn the_fuzz_seeds_decode() {
    for (name, bytes) in each_seed("block") {
        round_trips::<Block>(&name, &bytes);
    }
    for (name, bytes) in each_seed("share") {
        round_trips::<Share>(&name, &bytes);
    }
    for (name, bytes) in each_seed("transaction") {
        round_trips::<Transaction>(&name, &bytes);
    }
    for (name, bytes) in each_seed("network") {
        let length = u32::from_be_bytes(bytes[1..5].try_into().unwrap()) as usize;
        let body = &bytes[5..];
        assert_eq!(body.len(), length, "seed {name}");
        match bytes[0] {
            0 => round_trips::<Request>(&name, body),
            _ => round_trips::<Response>(&name, body),
        }
    }
}
