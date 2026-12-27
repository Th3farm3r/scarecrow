//! One outbound slot is kept for an earlier peer, the anchor, and a ban by
//! hand is on disk at once (DECISIONS.md, Q175).

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::{BOB, Net, local_config, wait_until};
use sc_net::peers::{AddressRecord, BanTarget};
use sc_net::{Config, Multiaddr, NodeHandle};

/// An empty folder of the test's own.
fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("scarecrow-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

/// Whether `node` has dialed `address` and is connected to it.
fn has_dialed(node: &NodeHandle, address: &Multiaddr) -> bool {
    let address = address.clone();
    node.call(move |node| {
        node.peer_views()
            .iter()
            .any(|peer| peer.outbound && peer.address == address)
    })
    .expect("the node runs")
}

fn anchor(node: &NodeHandle) -> Option<Multiaddr> {
    node.call(|node| node.anchor()).expect("the node runs")
}

/// Connects `node` to its seed, node 0, and to `earlier`, until that is its
/// anchor.
fn make_anchor(net: &Net, node: &NodeHandle, earlier: usize) {
    let address = net.address_of(earlier);
    let to = address.clone();
    node.call(move |node| node.dial(to)).unwrap();
    wait_until(10, "both are dialed", || {
        has_dialed(node, &net.address_of(0)) && has_dialed(node, &address)
    });
    net.mine(earlier, *BOB);
    let tip = net.best_share(earlier);
    wait_until(10, "the earlier peer brings a share", || {
        node.call(|node| *node.chain().best_share().id()).unwrap() == tip
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(anchor(node), None, "not before an hour");
    net.clock.advance(3_600);
    wait_until(10, "the earlier peer is the anchor", || {
        anchor(node).as_ref() == Some(&address)
    });
}

/// A node that was connected to a peer for an hour goes back to it after a
/// restart. While the peer is away, no other peer takes its slot, and once
/// it is back it is dialed.
#[test]
fn an_earlier_peer_keeps_its_slot_over_a_restart() {
    let folder = folder("anchor");
    // The seed, and the earlier peer, which knows nobody.
    let mut net = Net::start(1);
    let earlier = net.add_node_with(local_config(Vec::new()));
    let seed_address = net.address_of(0);
    let earlier_address = net.address_of(earlier);

    let config = || Config {
        data_dir: Some(folder.clone()),
        max_outbound: 2,
        ..local_config(vec![seed_address.clone()])
    };
    let node = common::start_node(config(), &net.clock);
    make_anchor(&net, &node, earlier);
    // The peers are saved once a second, every 10 ticks.
    std::thread::sleep(Duration::from_millis(1_500));

    // Both stop, and another node joins that the seed tells of.
    drop(node);
    drop(net.nodes.pop());
    let other = net.add_node_with(Config {
        max_outbound: 1,
        ..local_config(vec![seed_address.clone()])
    });
    let other_address = net.address_of(other);
    net.wait_fully_connected(&[0, other]);

    let node = common::start_node(config(), &net.clock);
    assert_eq!(anchor(&node).as_ref(), Some(&earlier_address));
    let other_text = other_address.to_string();
    wait_until(20, "the seed tells of the other node", || {
        let text = other_text.clone();
        node.call(move |node| node.known_addresses().contains(&text))
            .unwrap()
    });
    std::thread::sleep(Duration::from_secs(2));
    assert!(has_dialed(&node, &seed_address));
    assert!(
        !has_dialed(&node, &other_address),
        "the other took the anchor's slot"
    );

    let mut again = local_config(Vec::new());
    again.listen = vec![earlier_address.clone()];
    let _earlier = common::start_node(again, &net.clock);
    wait_until(30, "the anchor is dialed again", || {
        has_dialed(&node, &earlier_address)
    });
    drop(node);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A ban by peer ID frees the anchor's slot as well. On loopback no address
/// is ever banned, so here only the ID is.
#[test]
fn a_banned_peer_is_the_anchor_no_longer() {
    let mut net = Net::start(1);
    let earlier = net.add_node_with(local_config(Vec::new()));
    let node = common::start_node(local_config(vec![net.address_of(0)]), &net.clock);
    make_anchor(&net, &node, earlier);
    let banned = net.node(earlier).peer_id();
    let (targets, after, stored) = node
        .call(move |node| {
            assert!(node.ban_by_hand(&banned));
            let targets: Vec<_> = node.ban_views().into_iter().map(|ban| ban.target).collect();
            let stored = node.chain().storage().peers().unwrap();
            let stored = stored
                .iter()
                .any(|(_, record)| AddressRecord::decode(record).unwrap().anchor);
            (targets, node.anchor(), stored)
        })
        .unwrap();
    assert_eq!(targets, [BanTarget::peer(&banned)], "only its ID");
    assert_eq!(after, None);
    assert!(!stored, "and none is on disk");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(anchor(&node), None);
}

/// An anchor that this node doesn't know to listen is let go (Q181), and that
/// is no failed dial: ten of those would give its slot away. The two are
/// connected again every time, by whichever dials first.
#[test]
fn a_deaf_anchor_is_let_go_and_stays_the_anchor() {
    let mut net = Net::start(1);
    let earlier = net.add_node_with(local_config(Vec::new()));
    let address = net.address_of(earlier);
    let peer = net.node(earlier).peer_id();
    let node = common::start_node(local_config(vec![net.address_of(0)]), &net.clock);
    make_anchor(&net, &node, earlier);
    net.call(earlier, |node| node.stop_listening());
    for time in 1..=2 {
        wait_until(20, "the anchor is let go", || {
            let (let_go, failures) = node
                .call(|node| (node.stats().not_listening, node.anchor_failures()))
                .unwrap();
            assert_eq!(failures, Some(0), "it counts as a failed dial");
            let_go >= time
        });
        wait_until(20, "the anchor is connected again", || {
            let (peers, failures) = node
                .call(|node| (node.connected_peers(), node.anchor_failures()))
                .unwrap();
            assert_eq!(failures, Some(0), "it counts as a failed dial");
            peers.contains(&peer)
        });
        assert_eq!(anchor(&node).as_ref(), Some(&address));
    }
}

/// A seed never becomes the anchor, however long it is connected.
#[test]
fn a_seed_is_never_the_anchor() {
    let net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    let id = net.mine(0, *BOB).id;
    net.wait_for_share(&[1], id);
    net.clock.advance(7_200);
    std::thread::sleep(Duration::from_secs(1));
    assert!(has_dialed(net.node(1), &net.address_of(0)));
    assert_eq!(anchor(net.node(1)), None);
}

/// A ban by hand, and its lifting, are on disk when the call returns. Bans
/// were written every 10 seconds, so a stop soon after lost them.
#[test]
fn a_ban_by_hand_is_on_disk_at_once() {
    let folder = folder("ban");
    let mut net = Net::start(1);
    let node = net.add_node_with(Config {
        data_dir: Some(folder.clone()),
        ..local_config(vec![net.address_of(0)])
    });
    net.wait_fully_connected(&[0, node]);
    let other = net.node(0).peer_id();
    let (bans, unwritten) = net.call(node, move |node| {
        assert!(node.ban_by_hand(&other));
        let storage = node.chain().storage();
        (storage.bans().unwrap().len(), storage.unwritten_commits())
    });
    assert_eq!((bans, unwritten), (1, 0));
    let (bans, unwritten) = net.call(node, move |node| {
        assert!(node.lift_ban(&BanTarget::peer(&other)));
        let storage = node.chain().storage();
        (storage.bans().unwrap().len(), storage.unwritten_commits())
    });
    assert_eq!((bans, unwritten), (0, 0));
    drop(net);
    std::fs::remove_dir_all(&folder).unwrap();
}
