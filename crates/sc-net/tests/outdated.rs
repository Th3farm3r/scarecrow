//! A node learns that the network has moved on to rules it does not know
//! (DECISIONS.md, Q170). A change of the rules at a height raises the share
//! version, so an old node sees it in the headers alone. What tells it from a
//! few blocks made to look newer is that the newer chain keeps its lead.

mod common;

use std::time::Duration;

use common::{ALICE, BLOCK_GAP, BOB, CAROL, Net, transfer, wait_until};
use sc_crypto::block_candidate_id;
use sc_primitives::{Block, Share};

/// An old node, 0, a peer to play a newer one, 1, and another old node, 2,
/// that mines. They have the same first `blocks` blocks.
fn network(blocks: u64) -> Net {
    let net = Net::start(3);
    net.wait_fully_connected(&[0, 1, 2]);
    for _ in 0..blocks {
        net.mine_block_now(0, *ALICE, BLOCK_GAP);
    }
    net.wait_agree(&[0, 1, 2], 30);
    net
}

fn lead(net: &Net) -> u64 {
    net.call(0, |node| node.newer_lead())
}

fn is_outdated(net: &Net) -> bool {
    net.call(0, |node| node.is_outdated())
}

fn is_left_behind(net: &Net) -> bool {
    net.call(0, |node| node.is_left_behind())
}

fn wait_for_lead(net: &Net, blocks: u64) {
    wait_until(90, "the old node has the newer headers", || {
        lead(net) == blocks
    });
}

/// Node 2 mines a block, and node 0 takes it.
fn the_old_chain_goes_on(net: &Net) {
    let block = net.mine_block_now(2, *CAROL, 0);
    net.wait_for_share(&[0], block);
    assert_eq!(net.best_block(0), block);
}

/// Nothing anybody did was held against them, on either old node.
fn nobody_is_blamed(net: &Net) {
    for old in [0, 2] {
        let (offences, bans, peers) = net.call(old, |node| {
            let stats = node.stats();
            (stats.offences, stats.bans, node.connected_peers().len())
        });
        assert_eq!((offences, bans, peers), (0, 0, 2), "node {old}");
    }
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

/// The designer's case (to-agent/0100): six newer headers on the node's own
/// tip, at the least difficulty that counts, cost the work of three blocks.
/// If they paused the miners, the honest chain could never pass them, and
/// the network would stand still for good.
#[test]
fn a_few_cheap_blocks_on_the_tip_neither_warn_nor_pause_anybody() {
    let net = network(5);
    let headers = net.newer_headers(0, 5, 6);
    let cheap = changed(&headers, |share| {
        let difficulty = share.candidate.block_difficulty.div_ceil(2);
        share.candidate.block_difficulty = difficulty;
        share.header.nonce = u64::try_from(difficulty).unwrap();
    });
    net.serve_newer(1, cheap);
    // They are taken for what they are: three blocks' worth of work.
    wait_for_lead(&net, 3);
    for block in 0..20 {
        net.pass_minutes(0, 2);
        the_old_chain_goes_on(&net);
        assert!(!is_outdated(&net), "after {block} blocks");
        assert!(!is_left_behind(&net));
    }
    assert_eq!(lead(&net), 0);
    nobody_is_blamed(&net);
}

/// The same with all the work of six blocks, or of forty: the lead is gone
/// once the honest chain has made up for it.
#[test]
fn a_burst_with_real_work_does_not_pause_the_miners_either() {
    let net = network(5);
    let headers = net.newer_headers(0, 5, 40);
    net.serve_newer(1, headers);
    wait_until(60, "the old node has them", || lead(&net) >= 35);
    for _ in 0..40 {
        net.pass_minutes(0, 2);
        the_old_chain_goes_on(&net);
        assert!(!is_left_behind(&net));
    }
    assert!(!is_outdated(&net), "the lead is below six by now");
    nobody_is_blamed(&net);
}

#[test]
fn a_lead_of_six_blocks_that_holds_for_thirty_minutes_warns() {
    let net = network(5);
    let headers = net.newer_headers(0, 5, 14);
    net.serve_newer(1, headers[..7].to_vec());
    wait_for_lead(&net, 7);
    net.pass_minutes(0, 29);
    assert!(!is_outdated(&net));
    net.pass_minutes(0, 2);
    assert!(is_outdated(&net));
    // It warns, and no more, for as long as the lead is no greater.
    net.pass_minutes(0, 180);
    assert!(is_outdated(&net) && !is_left_behind(&net));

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

    // Its own chain catches up, and the warning ends.
    for _ in 0..3 {
        the_old_chain_goes_on(&net);
    }
    assert!(!is_outdated(&net));
    nobody_is_blamed(&net);
}

#[test]
fn a_lead_that_breaks_starts_the_thirty_minutes_again() {
    let net = network(5);
    let headers = net.newer_headers(0, 5, 20);
    net.serve_newer(1, headers[..8].to_vec());
    wait_for_lead(&net, 8);
    net.pass_minutes(0, 29);
    assert!(!is_outdated(&net));
    // Down to five for a moment, and up again.
    for _ in 0..3 {
        the_old_chain_goes_on(&net);
    }
    assert_eq!(lead(&net), 5);
    net.serve_newer(1, headers);
    wait_until(90, "the lead is back", || lead(&net) >= 10);
    net.pass_minutes(0, 29);
    assert!(!is_outdated(&net));
    net.pass_minutes(0, 2);
    assert!(is_outdated(&net));
    nobody_is_blamed(&net);
}

#[test]
fn a_lead_of_thirty_blocks_that_holds_for_two_hours_leaves_the_node_behind() {
    let net = network(5);
    let headers = net.newer_headers(0, 5, 40);
    net.serve_newer(1, headers);
    wait_until(60, "the old node has them", || lead(&net) >= 35);
    net.pass_minutes(0, 119);
    assert!(is_outdated(&net) && !is_left_behind(&net));
    net.pass_minutes(0, 2);
    assert!(is_left_behind(&net));

    // It still takes blocks of its own version: the next one as it comes,
    // and those it missed by asking for them.
    the_old_chain_goes_on(&net);
    net.call(0, |node| node.pause());
    wait_until(30, "it is alone", || {
        net.call(0, |node| node.connected_peers().is_empty())
    });
    let mut last = net.best_block(2);
    for _ in 0..3 {
        last = net.mine_block_now(2, *CAROL, 0);
    }
    assert_ne!(net.best_block(0), last);
    net.call(0, |node| node.resume());
    wait_until(90, "it has fetched what it missed", || {
        net.best_block(0) == last
    });
    assert!(is_left_behind(&net));
}

/// A chain of newer rules has branches too. An old node follows it onto the
/// heavier one, and its lead goes on.
#[test]
fn an_old_node_follows_a_newer_chain_onto_another_branch() {
    let net = network(5);
    let headers = net.newer_headers(0, 5, 24);
    net.serve_newer(1, headers[..12].to_vec());
    wait_until(60, "the old node has the first branch", || lead(&net) >= 11);
    let first = lead(&net);
    // The same up to the eighth, then others.
    let mut other = headers[..8].to_vec();
    let mut parent = sc_crypto::share_id(&other[7].header);
    for share in &headers[8..] {
        let mut share = share.clone();
        share.candidate.prev_block = parent;
        share.header.miner = *BOB;
        share.header.block_commitment = block_candidate_id(&share.candidate);
        parent = sc_crypto::share_id(&share.header);
        other.push(share);
    }
    net.serve_newer(1, other);
    wait_until(90, "the old node has the heavier branch", || {
        lead(&net) > first + 8
    });
    nobody_is_blamed(&net);
}

/// Node 0 has asked for headers and had time to check what came.
fn let_it_look(net: &Net) {
    let before = net.call(0, |node| node.stats().no_help);
    wait_until(60, "the old node asks and rests", || {
        net.call(0, |node| node.stats().no_help) >= before + 2
    });
    std::thread::sleep(Duration::from_millis(500));
}

#[test]
fn newer_blocks_without_the_work_they_state_do_not_count() {
    let net = network(5);
    let headers = net.newer_headers(0, 5, 8);
    net.serve_newer(1, changed(&headers, |share| share.header.nonce /= 2));
    let_it_look(&net);
    assert_eq!(lead(&net), 0);
    nobody_is_blamed(&net);
}

#[test]
fn newer_blocks_that_state_next_to_no_difficulty_do_not_count() {
    let net = network(5);
    // So many that they would lead by six if each counted for a tenth.
    let headers = net.newer_headers(0, 5, 60);
    let cheap = changed(&headers, |share| {
        let difficulty = share.candidate.block_difficulty / 10;
        share.candidate.block_difficulty = difficulty;
        share.header.nonce = u64::try_from(difficulty).unwrap();
    });
    net.serve_newer(1, cheap);
    let_it_look(&net);
    assert_eq!(lead(&net), 0);
    nobody_is_blamed(&net);
}

#[test]
fn newer_blocks_count_only_beyond_the_nodes_own_work() {
    let net = network(15);
    // They part from its chain at block 5. Eight are less than its own ten.
    let headers = net.newer_headers(0, 5, 20);
    net.serve_newer(1, headers[..8].to_vec());
    let_it_look(&net);
    assert_eq!(lead(&net), 0);
    net.serve_newer(1, headers);
    wait_until(90, "ten more than its own", || lead(&net) >= 9);
    assert!(lead(&net) <= 10);
    assert_eq!(net.best_height(0), 15);
    nobody_is_blamed(&net);
}

/// An old node that dialed `dialed` others, the first of which are asked to
/// play newer ones, and the headers they'd give, whose work it can't confirm:
/// so a change of the proof of work itself looks to it.
fn beside(dialed: usize) -> (Net, usize, Vec<Share>) {
    let mut net = Net::start(dialed);
    for _ in 0..5 {
        net.mine_block_now(0, *ALICE, BLOCK_GAP);
    }
    net.wait_agree(&(0..dialed).collect::<Vec<_>>(), 30);
    let seeds = (0..dialed).map(|index| net.address_of(index)).collect();
    let old = net.add_node_with(common::local_config(seeds));
    net.wait_agree(&[0, old], 30);
    wait_until(30, "it dialed them all", || {
        net.call(old, |node| {
            (node.connection_counts().0, node.network_peers())
        }) == (dialed, dialed)
    });
    let headers = net.newer_headers(0, 5, 8);
    let unworked = changed(&headers, |share| share.header.nonce /= 2);
    (net, old, unworked)
}

fn hints(net: &Net, node: usize) -> bool {
    net.call(node, |node| node.may_be_outdated())
}

/// Waits until `node` has looked at what `peers` peers give it.
fn wait_for_looks(net: &Net, node: usize, peers: u64) {
    wait_until(60, "it looked", || {
        net.call(node, |node| node.stats().no_help) >= 2 * peers
    });
    std::thread::sleep(Duration::from_millis(500));
}

#[test]
fn most_dialed_peers_with_newer_work_it_cannot_confirm_are_a_hint_and_no_more() {
    let (net, old, headers) = beside(4);
    for peer in 0..2 {
        net.serve_newer_honestly(peer, headers.clone());
    }
    wait_for_looks(&net, old, 2);
    assert!(!hints(&net, old), "two of four");
    net.serve_newer_honestly(2, headers);
    wait_until(60, "three of four", || hints(&net, old));

    // However long it lasts, it stays a hint: nothing pauses, and nobody is
    // blamed.
    net.pass_minutes(old, 180);
    assert!(hints(&net, old));
    let (outdated, behind, offences, bans, peers) = net.call(old, |node| {
        let stats = node.stats();
        (
            node.is_outdated(),
            node.is_left_behind(),
            stats.offences,
            stats.bans,
            node.network_peers(),
        )
    });
    assert_eq!(
        (outdated, behind, offences, bans, peers),
        (false, false, 0, 0, 4)
    );

    // It goes away once the node's own chain has more work than they claim.
    let mut blocks = 0;
    while hints(&net, old) {
        net.mine_block_now(old, *CAROL, BLOCK_GAP);
        blocks += 1;
        assert!(blocks < 40, "the hint stays");
    }
    assert!((6..=10).contains(&blocks), "{blocks}");
}

#[test]
fn the_hint_goes_away_when_the_peers_no_longer_give_such_blocks() {
    let (net, old, headers) = beside(2);
    for peer in 0..2 {
        net.serve_newer(peer, headers.clone());
    }
    wait_until(60, "both", || hints(&net, old));
    // One still claims as much, and has only blocks this node knows.
    net.call(0, |node| {
        node.answer_headers_with(Box::new(|_| Vec::new()));
    });
    wait_until(90, "the hint is gone", || !hints(&net, old));
}

/// Only peers that a node chose itself count: anybody can dial it.
#[test]
fn peers_that_dialed_in_give_no_hint_and_neither_does_a_single_one() {
    let (mut net, old, headers) = beside(1);
    let dialers: Vec<usize> = (0..3)
        .map(|_| net.add_node_with(common::local_config(vec![net.address_of(old)])))
        .collect();
    net.wait_agree(&[old, dialers[0], dialers[1], dialers[2]], 30);
    for peer in [0].into_iter().chain(dialers) {
        net.serve_newer(peer, headers.clone());
    }
    wait_for_looks(&net, old, 4);
    assert!(!hints(&net, old));
}
