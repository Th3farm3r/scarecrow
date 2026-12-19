//! What a node tells the person who runs it about its peers and its
//! traffic, bans by hand, and the upload limit.

mod common;

use std::time::Duration;

use common::{ALICE, Net, local_config, wait_until};
use sc_net::peers::BanTarget;

#[test]
fn a_node_describes_its_peers_and_counts_its_traffic() {
    let net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    net.mine_blocks(0, *ALICE, 3, &[0, 1]);
    let other = net.node(1).peer_id();
    // The handshake that measures the answer time, and tells the height,
    // comes every 5 ticks: the first came before the blocks.
    wait_until(20, "an answer time and a rate", || {
        net.call(0, move |node| {
            node.peer_views().iter().any(|peer| {
                peer.id == other
                    && peer.answer_time.is_some()
                    && peer.rate.1 > 0
                    && peer.best_block_height >= Some(3)
            })
        })
    });
    let peers = net.call(0, |node| node.peer_views());
    assert_eq!(peers.len(), 1);
    let peer = &peers[0];
    assert!(peer.agent.as_deref().unwrap().starts_with("scarecrowd/"));
    assert!(peer.best_block_height.unwrap() >= 3);
    assert!(peer.bytes.0 > 0 && peer.bytes.1 > 0);
    assert!(peer.answer_time.unwrap() < Duration::from_secs(5));
    assert_eq!(peer.offences, 0);
    assert!(!peer.seed);
    // Node 1 was given node 0 as its seed.
    let theirs = net.call(1, |node| node.peer_views());
    assert!(theirs[0].seed && theirs[0].outbound);

    let totals = net.call(0, |node| node.traffic().totals());
    let (shares, blocks) = (totals.kinds[0], totals.kinds[1]);
    // Node 0 mined, so it sent shares and blocks.
    assert!(shares.1 > 0 && blocks.1 > 0, "{totals:?}");
    // The wire carries the messages and more.
    assert!(totals.wire.1 > shares.1 + blocks.1, "{totals:?}");
    let received = net.call(1, |node| node.traffic().totals());
    assert!(received.kinds[1].0 > 0, "{received:?}");
    // The quarter hours hold what passed.
    let since = net.call(0, |node| node.traffic().since(0));
    assert!(since.wire.1 > 0);
}

#[test]
fn a_ban_by_hand_is_shown_as_such_and_can_be_lifted() {
    let net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    let other = net.node(1).peer_id();
    assert!(net.call(0, move |node| node.ban_by_hand(&other)));
    wait_until(10, "the disconnection", || {
        net.call(0, |node| node.connected_peers()).is_empty()
    });
    let bans = net.call(0, |node| node.ban_views());
    // On loopback only the peer ID is banned.
    assert_eq!(bans.len(), 1);
    assert!(bans[0].by_hand);
    assert_eq!(bans[0].target, BanTarget::peer(&other));
    // It is not connected now, so it cannot be banned again by hand.
    assert!(!net.call(0, move |node| node.ban_by_hand(&other)));

    let target = bans[0].target.clone();
    assert!(net.call(0, move |node| node.lift_ban(&target)));
    assert!(net.call(0, |node| node.ban_views()).is_empty());
    let target = BanTarget::peer(&other);
    assert!(!net.call(0, move |node| node.lift_ban(&target)));
    let address = net.address_of(1);
    net.call(0, move |node| node.dial(address));
    wait_until(10, "the peer back", || {
        net.call(0, |node| node.connected_peers()).contains(&other)
    });

    // A disconnection is no ban: the peer comes back by itself.
    assert!(net.call(0, move |node| node.disconnect(&other)));
    assert!(net.call(0, |node| node.ban_views()).is_empty());
}

#[test]
fn a_node_with_an_upload_limit_still_lets_a_new_node_catch_up() {
    let mut net = Net::start(1);
    net.mine_blocks(0, *ALICE, 30, &[0]);
    net.call(0, |node| node.set_upload_limit(Some(40_000)));
    let late = net.add_node_with(local_config(vec![net.address_of(0)]));
    net.wait_agree(&[0, late], 120);
    let sent = net.call(0, |node| node.traffic().totals().kinds[3].1);
    assert!(sent > 0);
    assert_eq!(net.call(0, |node| node.traffic().limit()), Some(40_000));
}
