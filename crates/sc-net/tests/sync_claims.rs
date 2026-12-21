//! A peer that claims more than it has cannot keep a node "catching up"
//! (DECISIONS.md, Q157).

mod common;

use std::time::Duration;

use common::{ALICE, Net, local_config, wait_until};

/// The audit's case (network F7): `is_syncing` was true while any peer
/// claimed a higher block, so one liar kept miners and wallets waiting for
/// as long as it stayed connected. Now a peer counts only until asking it
/// for headers brings nothing new.
#[test]
fn a_peer_that_claims_more_than_it_has_does_not_keep_a_node_catching_up() {
    let mut net = Net::start(1);
    net.mine_blocks(0, *ALICE, 4, &[]);
    let liar = net.add_node_with(local_config(vec![net.address_of(0)]));
    let tip = net.best_block(0);
    wait_until(20, "the liar has the honest chain", || {
        net.best_block(liar) == tip
    });
    net.call(liar, |node| node.claim_heights(1_000_000, 100_000_000));
    let fresh = net.add_node_with(local_config(vec![net.address_of(liar), net.address_of(0)]));
    wait_until(20, "the fresh node reaches the honest tip", || {
        net.best_block(fresh) == tip
    });
    let liar_id = net.call(liar, |node| node.peer_id());
    wait_until(30, "the fresh node no longer catches up", || {
        !net.call(fresh, |node| node.is_syncing())
    });
    // And stays so with the liar connected.
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(500));
        assert!(net.call(fresh, move |node| node.connected_peers().contains(&liar_id)));
        assert!(!net.call(fresh, |node| node.is_syncing()));
    }
}
