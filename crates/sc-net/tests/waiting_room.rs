//! What waits for something the node lacks is limited in bytes and per
//! peer, and is not encoded again every tick (DECISIONS.md, Q153).

mod common;

use std::time::{Duration, Instant};

use common::{ALICE, BOB, Net, make_block, make_share, wait_until};
use sc_crypto::share_id;
use sc_net::Clock;
use sc_primitives::{Block, Hash256, Share, Transaction};

fn some_id(salt: u64) -> Hash256 {
    let mut bytes = [0x6b; 32];
    bytes[..8].copy_from_slice(&salt.to_le_bytes());
    Hash256(bytes)
}

/// A block of about 980 kB whose parent share nobody holds.
fn junk_block(base: &Block, salt: u64) -> Block {
    let mut block = base.clone();
    block.share_header.prev_share = some_id(salt);
    block.share_header.nonce += salt;
    let mut transaction: Transaction = Transaction {
        body: sc_primitives::TransactionBody {
            version: 1,
            chain_id: 2,
            scheme_id: 3,
            sender: *ALICE,
            nonce: salt,
            recipient: *BOB,
            amount: 1,
            fee: 1,
            public_key: None,
        },
        signature: vec![7; 8_000],
    };
    block.transactions = (0..120)
        .map(|index| {
            transaction.body.nonce = salt * 1_000 + index;
            transaction.clone()
        })
        .collect();
    assert!(sc_primitives::encode(&block).len() < 1_000_000);
    block
}

fn junk_share(base: &Share, salt: u64) -> Share {
    let mut share = base.clone();
    share.header.prev_share = some_id(salt);
    share.header.nonce += salt;
    share
}

fn waiting(net: &Net, index: usize, ids: Vec<Hash256>) -> usize {
    net.call(index, move |node| {
        ids.iter().filter(|id| node.is_waiting(id)).count()
    })
}

/// The audit's case (network F3): a peer sends by gossip blocks of about
/// 1 MB whose parents nobody holds. Each waited, with no limit but the 4,096
/// items of the whole list, about 4 GB.
#[test]
fn junk_blocks_by_gossip_take_little_room() {
    let mut net = Net::start(1);
    let rogue = net.add_node();
    net.wait_fully_connected(&[0, rogue]);
    net.mine_blocks(0, *ALICE, 2, &[0, rogue]);
    let now = net.clock.now();
    let base = net.call(rogue, move |node| make_block(node, *BOB, now));
    let blocks: Vec<Block> = (0..20).map(|salt| junk_block(&base, salt)).collect();
    let ids: Vec<Hash256> = blocks
        .iter()
        .map(|block| share_id(&block.share_header))
        .collect();
    net.call(rogue, move |node| {
        for block in &blocks {
            node.broadcast_block(block);
        }
    });
    std::thread::sleep(Duration::from_secs(5));
    let kept = waiting(&net, 0, ids);
    eprintln!("{kept} junk blocks wait");
    assert!(kept <= 2, "{kept} junk blocks wait");
}

/// Small shares the same way, a minute's budget at a time: at most 32 of
/// one peer's wait.
#[test]
fn junk_shares_by_gossip_take_at_most_32_places() {
    let mut net = Net::start(1);
    let rogue = net.add_node();
    net.wait_fully_connected(&[0, rogue]);
    net.mine_blocks(0, *ALICE, 2, &[0, rogue]);
    let now = net.clock.now();
    let base = net.call(rogue, move |node| make_share(node, *BOB, now));
    let mut ids = Vec::new();
    for round in 0..5u64 {
        let shares: Vec<Share> = (0..30)
            .map(|salt| junk_share(&base, round * 100 + salt))
            .collect();
        ids.extend(shares.iter().map(|share| share_id(&share.header)));
        net.call(rogue, move |node| {
            for share in &shares {
                node.broadcast_share(share);
            }
        });
        std::thread::sleep(Duration::from_secs(1));
        net.clock.advance(61);
    }
    std::thread::sleep(Duration::from_secs(2));
    let kept = waiting(&net, 0, ids);
    eprintln!("{kept} junk shares wait");
    assert!(kept <= 32, "{kept} junk shares wait");
}

/// Blocks that were asked for and wait for their parents are not encoded
/// again at every tick: a tick with 60 of them waiting stays quick. Each
/// was encoded twice a tick, about 2 ms a tick for every 10 MB waiting; the
/// quickest of five ticks is measured, so that a busy machine does not
/// make the test fail.
#[test]
fn waiting_blocks_are_not_encoded_again_every_tick() {
    let mut net = Net::start(1);
    let other = net.add_node();
    net.wait_fully_connected(&[0, other]);
    net.mine_blocks(0, *ALICE, 2, &[0, other]);
    let now = net.clock.now();
    let base = net.call(other, move |node| make_block(node, *BOB, now));
    let blocks: Vec<Block> = (0..60).map(|salt| junk_block(&base, salt)).collect();
    let ids: Vec<Hash256> = blocks
        .iter()
        .map(|block| share_id(&block.share_header))
        .collect();
    let from = net.node(other).peer_id();
    net.call(0, move |node| {
        for block in blocks {
            node.take_block_from(block, from).unwrap();
        }
    });
    let all = ids.clone();
    wait_until(10, "the blocks wait", || {
        waiting(&net, 0, all.clone()) == 60
    });
    let quickest = net.call(0, |node| {
        (0..5)
            .map(|_| {
                let start = Instant::now();
                node.tick_now().unwrap();
                start.elapsed()
            })
            .min()
            .unwrap()
    });
    eprintln!("quickest tick {quickest:?}");
    assert!(
        quickest < Duration::from_millis(2),
        "quickest tick {quickest:?}"
    );
}
