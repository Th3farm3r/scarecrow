//! Items that wait for something the node lacks (DECISIONS.md, Q147).

mod common;

use std::time::Duration;

use common::{ALICE, Net, local_config, make_share, wait_until};
use sc_crypto::share_id;
use sc_net::{Clock, PeerId};
use sc_primitives::{Block, Hash256, Share};

/// The full blocks of `ids`, as node `index` holds them.
fn blocks_of(net: &Net, index: usize, ids: Vec<Hash256>) -> Vec<Block> {
    net.call(index, move |node| {
        ids.iter()
            .map(|id| node.chain().blocks().get(id).expect("held").block().clone())
            .collect()
    })
}

fn bare_share(block: &Block) -> Share {
    Share {
        header: block.share_header.clone(),
        candidate: block.candidate.clone(),
    }
}

/// Mines `count` blocks on node 0 and starts a node that has no peers.
fn a_chain_and_a_node_alone(count: usize) -> (Net, Vec<Block>, usize) {
    let mut net = Net::start(1);
    let ids: Vec<Hash256> = (0..count)
        .map(|_| net.mine_block_now(0, *ALICE, 30))
        .collect();
    let blocks = blocks_of(&net, 0, ids);
    let alone = net.add_node_with(local_config(Vec::new()));
    (net, blocks, alone)
}

fn best_block(net: &Net, index: usize) -> Hash256 {
    net.call(index, |node| *node.chain().best_block().id())
}

#[test]
fn a_waiting_block_keeps_its_place_when_its_own_share_arrives() {
    let (net, blocks, alone) = a_chain_and_a_node_alone(2);
    let [parent, block] = [blocks[0].clone(), blocks[1].clone()];
    let id = share_id(&block.share_header);
    let share = bare_share(&block);
    let peer = PeerId::random();
    net.call(alone, move |node| {
        node.take_block_from(block, peer).expect("taken");
        assert!(node.is_waiting(&id), "the block waits for its parent");
        node.take_share_from(share, peer).expect("taken");
        assert!(node.is_waiting(&id));
        node.take_block_from(parent, peer).expect("taken");
    });
    // The node has no peers: the block can only come from the waiting list.
    wait_until(20, "the waiting block is added", || {
        best_block(&net, alone) == id
    });
    let stats = net.call(alone, |node| node.stats());
    assert_eq!(stats.requests_sent, 0);
}

#[test]
fn a_share_with_a_wrong_candidate_that_others_wait_for_is_replaced_from_another_peer() {
    let (net, blocks, alone) = a_chain_and_a_node_alone(4);
    let tip = share_id(&blocks[3].share_header);
    // The right header of the second block, with a candidate it does not
    // commit to: it waits for its parent like the right share would.
    let mut wrong = bare_share(&blocks[1]);
    wrong.candidate.state_root = Hash256([7; 32]);
    let wrong_id = share_id(&wrong.header);
    let next = blocks[2].clone();
    let next_id = share_id(&next.share_header);
    let liar = PeerId::random();
    net.call(alone, move |node| {
        node.take_share_from(wrong, liar).expect("taken");
        node.take_block_from(next, liar).expect("taken");
        assert!(node.is_waiting(&wrong_id) && node.is_waiting(&next_id));
        // The next block lacks the second share, which waits: it is not
        // asked for again.
        assert_eq!(node.stats().fetch_skipped, 1);
    });
    let seed = net.address_of(0);
    net.call(alone, move |node| node.dial(seed));
    wait_until(30, "the node reaches the tip from its honest peer", || {
        best_block(&net, alone) == tip
    });
    net.call(alone, move |node| {
        assert!(!node.is_waiting(&wrong_id) && !node.is_waiting(&next_id));
    });
}

#[test]
fn a_pass_over_the_waiting_list_does_not_ask_for_a_parent_that_waits_further_on() {
    let mut net = Net::start(1);
    let ids: Vec<Hash256> = (0..3).map(|_| net.mine_block_now(0, *ALICE, 30)).collect();
    let blocks = blocks_of(&net, 0, ids);
    // This node ticks only when the test says so.
    let mut config = local_config(Vec::new());
    config.tick = Duration::from_secs(3600);
    let alone = net.add_node_with(config);
    let [child, parent] = [blocks[2].clone(), blocks[1].clone()];
    let peer = PeerId::random();
    let (asked, waits) = net.call(alone, move |node| {
        // The child first, then its parent, both behind the first block,
        // which the node lacks.
        let child_id = share_id(&child.share_header);
        node.take_block_from(child, peer).expect("taken");
        node.take_block_from(parent, peer).expect("taken");
        let before = node.stats().requests_sent;
        node.tick_now().expect("a tick");
        (
            node.stats().requests_sent - before,
            node.is_waiting(&child_id),
        )
    });
    // The sender isn't connected, so the tick's own asking passes the child
    // by (Q148). The child lacks what it lacked, its parent, which still
    // waits, so it is not tried again either (Q153): nothing is asked for,
    // and it still waits.
    assert_eq!(asked, 0);
    assert!(waits);
}

/// Two seeds with the same chain: a block, `bare` shares that are not
/// blocks, and a block. Returns the bare shares, the last block and a node
/// that has no peers yet.
fn two_seeds_with_bare_shares(bare: usize) -> (Net, Vec<Share>, Block, usize) {
    let mut net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    net.mine_block_now(0, *ALICE, 30);
    let mut shares = Vec::new();
    for _ in 0..bare {
        net.clock.advance(5);
        let now = net.clock.now();
        let share = net.call(0, move |node| make_share(node, *ALICE, now));
        let id = share_id(&share.header);
        let sent = share.clone();
        net.call(0, move |node| node.submit_share(sent).expect("taken"));
        net.wait_for_share(&[0, 1], id);
        shares.push(share);
    }
    let last = net.mine_block_now(0, *ALICE, 30);
    net.wait_for_share(&[1], last);
    let last = blocks_of(&net, 0, vec![last]).remove(0);
    let late = net.add_node_with(local_config(Vec::new()));
    (net, shares, last, late)
}

/// Gives node `late` the bare shares from the eleventh on and the last
/// block, as if seed A had sent them: they wait for the tenth.
fn waiting_from_a(net: &Net, late: usize, shares: &[Share], last: &Block) {
    let a = net.node(0).peer_id();
    let shares = shares[10..].to_vec();
    let last = last.clone();
    let tenth = share_id(&shares[0].header);
    net.call(late, move |node| {
        for share in shares {
            node.take_share_from(share, a).expect("taken");
        }
        node.take_block_from(last, a).expect("taken");
        assert!(node.is_waiting(&tenth));
    });
}

fn reaches_the_tip_of(net: &Net, late: usize, seed: usize) {
    let tip = net.best_share(seed);
    wait_until(30, "the late node reaches the tip from seed B", || {
        net.best_share(late) == tip
    });
}

/// Sets seed A's upload limit so low that it refuses every answer to catch
/// up, after one that a node started for it takes.
fn a_refuses_to_help(net: &mut Net) {
    net.call(0, |node| node.set_upload_limit(Some(1)));
    let seed = net.address_of(0);
    net.add_node_with(local_config(vec![seed]));
    wait_until(30, "seed A gives its one answer", || {
        net.call(0, |node| node.traffic().totals().kinds[3].1 > 0)
    });
}

#[test]
fn shares_that_wait_on_a_seed_that_left_are_fetched_from_the_other_seed() {
    let (net, shares, last, late) = two_seeds_with_bare_shares(24);
    net.call(0, |node| node.pause());
    waiting_from_a(&net, late, &shares, &last);
    let b = net.address_of(1);
    net.call(late, move |node| node.dial(b));
    reaches_the_tip_of(&net, late, 1);
}

#[test]
fn shares_that_wait_on_a_seed_that_refuses_are_fetched_from_the_other_seed() {
    let (mut net, shares, last, late) = two_seeds_with_bare_shares(24);
    a_refuses_to_help(&mut net);
    // Seed B is away until the shares wait, so the late node can't find it
    // through A first.
    net.call(1, |node| node.pause());
    let a = net.address_of(0);
    net.call(late, move |node| node.dial(a));
    std::thread::sleep(Duration::from_secs(2));
    waiting_from_a(&net, late, &shares, &last);
    net.call(1, |node| node.resume());
    let b = net.address_of(1);
    net.call(late, move |node| node.dial(b));
    reaches_the_tip_of(&net, late, 1);
}

#[test]
fn shares_that_wait_on_the_only_peer_are_fetched_from_the_next_one() {
    let (mut net, shares, last, late) = two_seeds_with_bare_shares(24);
    a_refuses_to_help(&mut net);
    // Seed B is away while A is the late node's only peer.
    net.call(1, |node| node.pause());
    let a = net.address_of(0);
    net.call(late, move |node| node.dial(a));
    std::thread::sleep(Duration::from_secs(2));
    waiting_from_a(&net, late, &shares, &last);
    std::thread::sleep(Duration::from_secs(1));
    net.call(0, |node| node.pause());
    net.call(1, |node| node.resume());
    let b = net.address_of(1);
    net.call(late, move |node| node.dial(b));
    reaches_the_tip_of(&net, late, 1);
}
