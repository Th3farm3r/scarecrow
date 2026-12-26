//! A reorganization while a node catches up (DECISIONS.md, Q169). The
//! network has split, and a new node catches up from one side when it meets
//! the other side, whose chain is the heavier.

mod common;

use std::time::Duration;

use common::{ALICE, BOB, Mined, Net, SlowPow, local_config, wait_until};

/// The blocks both sides share.
const SHARED: u64 = 12;

/// Nodes 0 and 1 with the same first [`SHARED`] blocks and then `ours` and
/// `theirs` blocks of their own. Neither knows the other's address, so only
/// the new node can bring them together.
fn split(ours: u64, theirs: u64) -> Net {
    let mut net = Net::start(1);
    let other = net.add_node_with(local_config(Vec::new()));
    while net.best_height(0) < SHARED {
        let Mined { id, is_block } = net.mine(0, *ALICE);
        if is_block {
            let block = net.call(0, move |node| {
                node.chain().blocks().get(&id).unwrap().block().clone()
            });
            net.call(other, move |node| node.submit_block(block).unwrap());
        } else {
            let share = net.call(0, move |node| {
                node.chain().shares().get(&id).unwrap().share().clone()
            });
            net.call(other, move |node| node.submit_share(share).unwrap());
        }
        net.wait_for_share(&[other], id);
    }
    net.wait_agree(&[0, other], 30);
    net.mine_blocks(0, *ALICE, ours, &[]);
    net.mine_blocks(other, *BOB, theirs, &[]);
    assert_ne!(net.best_block(0), net.best_block(other));
    net
}

fn work(net: &Net, index: usize) -> u128 {
    net.call(index, |node| {
        node.chain().best_block().cumulative_difficulty()
    })
}

/// Adds a node that checks slowly and knows node 0 only, and waits until it
/// has caught up to `height`, which is short of node 0's tip.
fn catching_up_to(net: &mut Net, height: u64) -> usize {
    let config = local_config(vec![net.address_of(0)]);
    let pow = SlowPow::factory(Duration::from_millis(20));
    let new = net.add_node_with_pow(config, pow);
    wait_until(60, "the new node is part of the way", || {
        net.best_height(new) >= height
    });
    still_on_the_way(net, new);
    new
}

/// The new node hasn't reached node 0's tip: what comes next comes while it
/// catches up.
fn still_on_the_way(net: &Net, new: usize) {
    let (height, syncing) = net.call(new, |node| {
        (node.chain().best_block().height(), node.is_syncing())
    });
    assert!(
        height < net.best_height(0),
        "caught up already, at {height}"
    );
    assert!(syncing);
}

/// The new node dials node 1, ends on its chain and brings node 0 there too.
/// Then the network goes on: a block of the side that lost reaches all.
fn all_end_on_the_heavier_side(net: &Net, new: usize) {
    let heavier = net.best_block(1);
    // Unless the new node, which knows both, has brought node 0 there already.
    assert!(net.best_block(0) == heavier || work(net, 1) > work(net, 0));
    wait_until(90, "the new node is on the heavier side", || {
        net.best_block(new) == heavier
    });
    net.wait_agree(&[1, new, 0], 60);
    assert_eq!(net.best_block(0), heavier);
    wait_until(30, "nobody catches up any more", || {
        [0, 1, new]
            .iter()
            .all(|index| !net.call(*index, |node| node.is_syncing()))
    });
    for index in [0, 1, new] {
        assert_eq!(net.call(index, |node| node.stats().offences), 0);
    }
    net.mine_blocks(0, *ALICE, 1, &[0, 1, new]);
    net.wait_agree(&[0, 1, new], 30);
}

fn meet(net: &Net, new: usize) {
    let address = net.address_of(1);
    net.call(new, move |node| node.dial(address));
}

#[test]
fn a_node_that_took_blocks_of_the_lighter_side_while_catching_up_leaves_them() {
    let mut net = split(20, 26);
    let new = catching_up_to(&mut net, SHARED + 4);
    let left = net.best_block(new);
    meet(&net, new);
    all_end_on_the_heavier_side(&net, new);
    // It really was a reorganization: the block it stood on is known, and
    // isn't on the best chain.
    assert!(net.call(new, move |node| {
        let blocks = node.chain().blocks();
        let height = blocks.get(&left).unwrap().height();
        blocks
            .ancestor_at_height(node.chain().best_block().id(), height)
            .is_some_and(|block| *block.id() != left)
    }));
}

#[test]
fn a_node_that_meets_the_heavier_side_before_the_split_while_catching_up_takes_it() {
    let mut net = split(20, 26);
    let new = catching_up_to(&mut net, 4);
    assert!(net.best_height(new) < SHARED);
    meet(&net, new);
    all_end_on_the_heavier_side(&net, new);
}

#[test]
fn a_side_that_turns_heavier_while_a_node_catches_up_from_both_wins() {
    let mut net = split(20, 14);
    assert!(work(&net, 1) < work(&net, 0));
    let new = catching_up_to(&mut net, 4);
    meet(&net, new);
    wait_until(60, "the new node is past the split", || {
        net.best_height(new) > SHARED + 2
    });
    // Now the other side, which was behind, passes node 0.
    net.mine_blocks(1, *BOB, 12, &[]);
    still_on_the_way(&net, new);
    all_end_on_the_heavier_side(&net, new);
}
