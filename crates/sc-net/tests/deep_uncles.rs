//! The change of the rules of Q177 on a network: uncles across a lost block
//! for a node that syncs later, and nodes that hear of the change late.

mod common;

use std::path::PathBuf;

use common::{
    ALICE, BOB, Builder, CAROL, Net, TestClock, deep_uncles_from, local_config, wait_until,
};
use sc_primitives::constants::PAYOUT_WINDOW_SHARES;
use sc_primitives::{Hash256, RuleHeights};
use sc_sharechain::miner_weights;

/// An empty folder of the test's own.
fn folder(name: &str) -> PathBuf {
    let name = format!("scarecrow-test-deep-uncles-{name}-{}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

/// Starts a node on a data directory, with rules that change at `heights`.
fn node_on(net: &mut Net, dir: Option<PathBuf>, heights: RuleHeights, seeds: &[usize]) -> usize {
    let mut config = local_config(seeds.iter().map(|seed| net.address_of(*seed)).collect());
    config.data_dir = dir;
    config.rule_heights = heights;
    net.add_node_with(config)
}

/// The weight that the payout window at a node's best share burns.
fn burned(net: &Net, node: usize) -> u128 {
    net.call(node, |node| {
        let chain = node.chain();
        miner_weights(
            chain.shares(),
            chain.best_share().id(),
            PAYOUT_WINDOW_SHARES,
        )
        .unwrap()
        .burned
    })
}

/// Side blocks are deleted after 7 days. One that an uncle on the best chain
/// builds on stays: nobody could check that uncle without it, so nobody
/// could sync past the share that lists it.
#[test]
fn a_node_that_syncs_weeks_later_gets_the_lost_blocks_its_uncles_need() {
    let dir = folder("weeks");
    let heights = deep_uncles_from(40);
    let mut builder = Builder::open(&dir, heights);
    builder.extend(*ALICE, 6, 7);
    let mut lost = Vec::new();
    for _ in 0..3 {
        lost.push(builder.lose_a_block(*ALICE, *BOB));
        builder.extend(*ALICE, 2, 5);
    }
    // Nothing builds on this one, so its share is all that anyone needs.
    let fork = builder.best_share();
    let lone = builder.add(&fork, *BOB, true);
    let won = builder.add(&fork, *ALICE, true);
    builder.add(&won, *ALICE, true);
    let store = builder.chain.shares();
    let listed = |id: &Hash256| {
        store
            .chain_from(builder.chain.best_share().id())
            .any(|share| share.header().uncles.ids().contains(id))
    };
    assert!(lost.iter().all(|(_, last)| listed(last)) && listed(&lone));
    assert!(builder.chain.blocks().get(&lone).is_some());
    builder.now += 14 * 86_400;
    builder.extend(*ALICE, 3, 0);
    // Two weeks on, the old ones are decided on.
    let blocks = builder.chain.blocks();
    let shares = builder.chain.shares();
    for (block, last) in &lost {
        assert!(blocks.get(block).is_some(), "the lost block's body stays");
        assert!(shares.contains(last));
    }
    assert!(blocks.get(&lone).is_none() && shares.contains(&lone));
    let clock = TestClock::at(builder.now);
    drop(builder);

    let mut net = Net::start_at(0, clock);
    let old = node_on(&mut net, Some(dir.clone()), heights, &[]);
    let fresh = node_on(&mut net, None, heights, &[old]);
    net.wait_agree(&[old, fresh], 60);
    assert!(burned(&net, fresh) > 0);
    assert_eq!(burned(&net, fresh), burned(&net, old));
    let (offences, bans) = net.call(fresh, |node| (node.stats().offences, node.stats().bans));
    assert_eq!((offences, bans), (0, 0));
    drop(net);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Two updated nodes and one that is not, before the height and after it.
/// The two go on together and nobody is blamed. The old one stays on its own
/// chain, though that has more work, and hears that it is behind.
#[test]
fn an_old_node_beside_updated_ones_is_neither_followed_nor_blamed() {
    let heights = deep_uncles_from(30);
    let mut net = Net::start_at(0, TestClock::new());
    let first = node_on(&mut net, None, heights, &[]);
    let second = node_on(&mut net, None, heights, &[first]);
    let old = node_on(&mut net, None, RuleHeights::default(), &[first, second]);
    net.wait_fully_connected(&[first, second, old]);
    let share_height =
        |net: &Net, node: usize| net.call(node, |node| node.chain().best_share().height());
    while share_height(&net, first) < 29 {
        let mined = net.mine(first, *ALICE);
        net.wait_for_share(&[second, old], mined.id);
    }
    let parted = net.best_height(old);

    // The old node is the quicker one, so its chain has more work.
    for _ in 0..12 {
        net.mine_block_now(old, *BOB, 60);
    }
    net.mine_blocks(first, *ALICE, 8, &[second]);
    net.wait_agree(&[first, second], 30);
    assert_eq!(net.best_height(first), parted + 8);
    assert_eq!(net.best_height(old), parted + 12);
    let work = |net: &Net, node: usize| {
        net.call(node, |node| {
            node.chain().best_block().cumulative_difficulty()
        })
    };
    assert!(work(&net, old) > work(&net, first));

    // It is asked, brings nothing, and then holds nobody up.
    for updated in [first, second] {
        wait_until(30, "an updated node does not wait for the old one", || {
            !net.call(updated, |node| node.is_syncing())
        });
    }
    let version =
        |net: &Net, node: usize| net.call(node, |node| node.chain().best_share().header().version);
    assert_eq!((version(&net, first), version(&net, old)), (2, 1));
    for node in [first, second, old] {
        let stats = net.call(node, |node| node.stats());
        assert_eq!((stats.offences, stats.bans), (0, 0), "node {node}");
        assert_eq!(net.call(node, |node| node.connected_peers().len()), 2);
    }

    // Once the updated ones are ahead, the old one sees the lead.
    net.mine_blocks(first, *ALICE, 12, &[second]);
    wait_until(60, "the old node sees that the others are ahead", || {
        net.call(old, |node| node.newer_lead()) > 0
    });
}

/// Someone updates only days after the change. Their node has mined on by
/// itself, with more work than the others, and doesn't check again what it
/// has. It takes the old blocks off and joins the others.
#[test]
fn a_node_that_is_updated_late_leaves_the_old_chain() {
    let (late, others) = (folder("late"), folder("others"));
    let heights = deep_uncles_from(100);
    let mut builder = Builder::open(&late, RuleHeights::default());
    builder.extend(*ALICE, 10, 8);
    drop(builder);
    common::copy_dir(&late, &others);
    let mut builder = Builder::open(&late, RuleHeights::default());
    builder.extend(*BOB, 800, 0);
    let mut now = builder.now;
    drop(builder);
    let mut builder = Builder::open(&others, heights);
    builder.extend(*ALICE, 3, 11);
    builder.lose_a_block(*ALICE, *CAROL);
    builder.extend(*ALICE, 20, 11);
    now = now.max(builder.now);
    drop(builder);

    let mut net = Net::start_at(0, TestClock::at(now));
    let seed = node_on(&mut net, Some(others.clone()), heights, &[]);
    let node = node_on(&mut net, Some(late.clone()), heights, &[seed]);
    // Its 90 shares before they parted and the next 9, blocks all, are from
    // before the height. The other 791 blocks go.
    assert_eq!(net.call(node, |node| node.chain().taken_off()), 791);
    net.wait_agree(&[seed, node], 60);
    drop(net);
    // It is not taken off twice.
    let builder = Builder::open(&late, heights);
    assert_eq!(builder.chain.taken_off(), 0);
    drop(builder);
    for dir in [late, others] {
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// A network that was split for over a day: the heavier side has uncles
/// across lost blocks. Those are on none of its own blocks, and the other
/// side takes them all the same.
#[test]
fn a_heavier_deep_fork_brings_its_uncles_across_lost_blocks() {
    let (light, heavy) = (folder("light"), folder("heavy"));
    let heights = deep_uncles_from(1);
    let mut builder = Builder::open(&light, heights);
    builder.extend(*BOB, 800, 12);
    let mut now = builder.now;
    drop(builder);
    let mut builder = Builder::open(&heavy, heights);
    for _ in 0..40 {
        builder.extend(*ALICE, 18, 11);
        builder.lose_a_block(*ALICE, *CAROL);
    }
    builder.extend(*ALICE, 20, 11);
    now = now.max(builder.now);
    drop(builder);

    let mut net = Net::start_at(0, TestClock::at(now));
    let seed = node_on(&mut net, Some(heavy.clone()), heights, &[]);
    let node = node_on(&mut net, Some(light.clone()), heights, &[seed]);
    let work = |net: &Net, node: usize| {
        net.call(node, |node| {
            node.chain().best_block().cumulative_difficulty()
        })
    };
    assert!(work(&net, seed) > work(&net, node));
    net.wait_agree(&[seed, node], 240);
    assert!(burned(&net, node) > 0);
    drop(net);
    for dir in [light, heavy] {
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
