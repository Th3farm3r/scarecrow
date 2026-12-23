//! A node learns that the network has moved on to rules it does not know
//! (DECISIONS.md, Q170). A change of the rules at a height raises the share
//! version, so an old node sees it in the headers alone.

mod common;

use std::time::Duration;

use common::{ALICE, BLOCK_GAP, BOB, Net, transfer, wait_until};
use sc_crypto::block_candidate_id;
use sc_primitives::{Block, Share};

/// An old node, 0, and a peer, 1, with the same first `blocks` blocks.
fn old_node_and_peer(blocks: u64) -> Net {
    let net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    for _ in 0..blocks {
        net.mine_block_now(0, *ALICE, BLOCK_GAP);
    }
    net.wait_agree(&[0, 1], 30);
    net
}

fn is_outdated(net: &Net) -> bool {
    net.call(0, |node| node.is_outdated())
}

/// Node 0 has asked for headers and had time to check what came.
fn let_it_look(net: &Net) {
    wait_until(30, "the old node asks and rests", || {
        net.call(0, |node| node.stats().no_help) >= 2
    });
    std::thread::sleep(Duration::from_millis(500));
}

/// Nothing the peer did was held against it.
fn nobody_is_blamed(net: &Net) {
    let (offences, bans, peers) = net.call(0, |node| {
        let stats = node.stats();
        (stats.offences, stats.bans, node.connected_peers().len())
    });
    assert_eq!((offences, bans, peers), (0, 0, 1));
}

#[test]
fn six_blocks_of_newer_rules_tell_a_node_that_it_is_outdated_until_its_chain_is_heavier() {
    let net = old_node_and_peer(5);
    let headers = net.newer_headers(0, 5, 6);
    net.serve_newer(1, headers.clone());
    wait_until(30, "it calls itself outdated", || is_outdated(&net));
    // It doesn't look as if it were still catching up.
    wait_until(10, "it is not catching up", || {
        !net.call(0, |node| node.is_syncing())
    });
    // Its own chain stays as it was.
    assert_eq!(net.best_height(0), 5);

    // The peer goes on: shares, blocks and transfers of the new rules.
    let state = net.call(0, |node| node.chain().best_state().clone());
    let mut payment = transfer(&state, 1, 0, *BOB, 1, 1_000_000);
    payment.body.version += 1;
    for share in headers {
        let block = Block {
            share_header: share.header.clone(),
            candidate: share.candidate.clone(),
            transactions: vec![payment.clone()],
        };
        let payment = payment.clone();
        net.call(1, move |node| {
            node.broadcast_share(&share);
            node.broadcast_block(&block);
            node.broadcast_transaction(&payment);
        });
    }
    std::thread::sleep(Duration::from_secs(3));
    nobody_is_blamed(&net);
    assert!(is_outdated(&net));

    // Its own chain becomes the heavier again.
    for _ in 0..8 {
        net.mine_block_now(0, *ALICE, BLOCK_GAP);
    }
    assert!(!is_outdated(&net));
    nobody_is_blamed(&net);
}

#[test]
fn five_blocks_of_newer_rules_say_nothing_yet() {
    let net = old_node_and_peer(5);
    let headers = net.newer_headers(0, 5, 6);
    net.serve_newer(1, headers[..5].to_vec());
    let_it_look(&net);
    assert!(!is_outdated(&net));
    nobody_is_blamed(&net);
    // The sixth is enough, and it asks for it after the five it holds.
    net.serve_newer(1, headers);
    wait_until(60, "it calls itself outdated", || is_outdated(&net));
    nobody_is_blamed(&net);
}

/// The headers again, each changed by `change` and linked anew.
fn changed(headers: &[Share], change: impl Fn(&mut Share)) -> Vec<Share> {
    let mut parent = headers[0].candidate.prev_block;
    headers
        .iter()
        .cloned()
        .map(|mut share| {
            share.candidate.prev_block = parent;
            change(&mut share);
            share.header.block_commitment = block_candidate_id(&share.candidate);
            parent = sc_crypto::share_id(&share.header);
            share
        })
        .collect()
}

#[test]
fn newer_blocks_without_the_work_they_state_do_not_count() {
    let net = old_node_and_peer(5);
    let headers = net.newer_headers(0, 5, 8);
    net.serve_newer(1, changed(&headers, |share| share.header.nonce /= 2));
    let_it_look(&net);
    assert!(!is_outdated(&net));
    nobody_is_blamed(&net);
}

#[test]
fn newer_blocks_that_state_next_to_no_difficulty_do_not_count() {
    let net = old_node_and_peer(5);
    let headers = net.newer_headers(0, 5, 8);
    let cheap = changed(&headers, |share| {
        share.candidate.block_difficulty = 1;
        share.header.nonce = 1;
    });
    net.serve_newer(1, cheap);
    let_it_look(&net);
    assert!(!is_outdated(&net));
    nobody_is_blamed(&net);
}

#[test]
fn newer_blocks_count_only_on_a_chain_with_more_work_than_the_nodes_own() {
    let net = old_node_and_peer(15);
    // They part from its chain at block 5: eight are more than six, and
    // still less than its own ten.
    let headers = net.newer_headers(0, 5, 20);
    net.serve_newer(1, headers[..8].to_vec());
    let_it_look(&net);
    assert!(!is_outdated(&net));
    net.serve_newer(1, headers);
    wait_until(60, "it calls itself outdated", || is_outdated(&net));
    nobody_is_blamed(&net);
    assert_eq!(net.best_height(0), 15);
}
