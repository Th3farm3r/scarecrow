//! A block asks only for the shares between it and the block before
//! (DECISIONS.md, Q174).

mod common;

use common::{ALICE, Net, local_config, wait_until};

/// A fresh node catches up, and gets nearly every share once. Before, each
/// block asked for the 128 shares behind it, so most came many times.
#[test]
fn a_node_that_catches_up_gets_nearly_every_share_once() {
    let mut net = Net::start(1);
    net.mine_blocks(0, *ALICE, 24, &[]);
    let count = net.call(0, |node| node.chain().best_share().height());
    assert!(count > 200, "{count} shares");
    let tip = net.best_share(0);
    let fresh = net.add_node_with(local_config(vec![net.address_of(0)]));
    wait_until(60, "the node has caught up", || {
        net.best_share(fresh) == tip
    });
    let stats = net.call(fresh, |node| node.stats());
    println!(
        "{count} shares, {} received, {} requests",
        stats.items_received, stats.requests_sent
    );
    // Once it has the blocks it may ask for the newest 128 shares while they are
    // on their way already. That happens in three of a hundred runs. Before,
    // it was 2,466.
    assert!(
        stats.items_received <= count + count / 4 + 128,
        "{} received for {count} shares",
        stats.items_received
    );
}
