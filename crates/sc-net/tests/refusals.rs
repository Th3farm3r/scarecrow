//! Peers that refuse to help with catching up (DECISIONS.md, Q148).

mod common;

use std::time::Duration;

use common::{ALICE, Net, local_config, wait_until};

/// Sets node 0's upload limit so low that it refuses every answer to catch
/// up, after one that a node started for it takes.
fn first_seed_refuses(net: &mut Net) {
    net.call(0, |node| node.set_upload_limit(Some(1)));
    let seed = net.address_of(0);
    net.add_node_with(local_config(vec![seed]));
    wait_until(30, "the seed gives its one answer", || {
        net.call(0, |node| node.traffic().totals().kinds[3].1 > 0)
    });
}

#[test]
fn a_fresh_node_catches_up_beside_a_seed_that_refuses_and_asks_it_seldom() {
    let mut net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    net.mine_blocks(0, *ALICE, 6, &[1]);
    net.wait_agree(&[0, 1], 30);
    // Seed A gets one block more than B, so that sync always picks it
    // first: with the same height the pick depends on how the peers hash.
    net.call(1, |node| node.pause());
    net.mine_block_now(0, *ALICE, 30);
    first_seed_refuses(&mut net);
    net.call(1, |node| node.resume());
    let seeds = vec![net.address_of(0), net.address_of(1)];
    let late = net.add_node_with(local_config(seeds));
    let tip = net.best_share(1);
    wait_until(30, "the fresh node reaches seed B's tip", || {
        net.best_share(late) == tip
    });
    let refusals = net.call(late, |node| node.stats().refusals);
    assert!(refusals < 10, "{refusals} requests refused");
}

#[test]
fn a_node_whose_only_peer_refuses_for_a_while_catches_up_once_it_helps() {
    let mut net = Net::start(1);
    net.mine_blocks(0, *ALICE, 6, &[]);
    first_seed_refuses(&mut net);
    let seed = net.address_of(0);
    let late = net.add_node_with(local_config(vec![seed]));
    std::thread::sleep(Duration::from_secs(5));
    let (refusals, height) = net.call(late, |node| {
        (node.stats().refusals, node.chain().best_block().height())
    });
    assert_eq!(height, 0, "nothing came while the seed refused");
    assert!(refusals < 10, "{refusals} requests refused in 5 s");
    net.call(0, |node| node.set_upload_limit(None));
    let tip = net.best_share(0);
    wait_until(90, "the node catches up by itself", || {
        net.best_share(late) == tip
    });
}
