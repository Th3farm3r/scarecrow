//! Inbound connections are limited by address, and a full node makes room
//! (DECISIONS.md, Q152).

mod common;

use std::time::Duration;

use common::{ALICE, Net, config_at, fresh_ip, local_config, wait_until};
use sc_net::PeerId;

/// How many of node `index`'s peers dialed it from an address that starts
/// with `prefix`.
fn inbound_from(net: &Net, index: usize, prefix: &'static str) -> usize {
    net.call(index, move |node| {
        node.peer_views()
            .iter()
            .filter(|peer| !peer.outbound)
            .filter(|peer| peer.address.to_string().starts_with(prefix))
            .count()
    })
}

fn inbound(net: &Net, index: usize) -> usize {
    net.call(index, |node| {
        node.peer_views()
            .iter()
            .filter(|peer| !peer.outbound)
            .count()
    })
}

fn is_connected(net: &Net, index: usize, peer: PeerId) -> bool {
    net.call(index, move |node| node.connected_peers().contains(&peer))
}

/// The audit's case (network F2): one machine opens connections to a seed
/// with 64 peer IDs, and takes all of its 64 inbound slots. A fresh node,
/// which knows only the seed, was then refused, and never joined.
#[test]
fn a_fresh_node_joins_after_one_host_dials_with_64_identities() {
    let mut net = Net::start(1);
    let seed = net.address_of(0);
    for _ in 0..64 {
        net.add_node_with(config_at("127.0.200.1", vec![seed.clone()]));
    }
    std::thread::sleep(Duration::from_secs(5));
    let fresh = net.add_node_with(config_at(&fresh_ip(), vec![seed]));
    let fresh_id = net.node(fresh).peer_id();
    let from_host = inbound_from(&net, 0, "/ip4/127.0.200.1/");
    eprintln!("{from_host} connections from the one host");
    wait_until(30, "the fresh node joins", || {
        is_connected(&net, 0, fresh_id)
    });
    assert!(from_host <= 4, "{from_host} connections from one host");
}

/// Sixteen machines in one /24 take at most 8 inbound slots.
#[test]
fn one_subnet_takes_at_most_eight_inbound_slots() {
    let mut net = Net::start(1);
    let seed = net.address_of(0);
    for host in 1..=16 {
        net.add_node_with(config_at(&format!("127.0.202.{host}"), vec![seed.clone()]));
    }
    std::thread::sleep(Duration::from_secs(5));
    let from_subnet = inbound_from(&net, 0, "/ip4/127.0.202.");
    eprintln!("{from_subnet} connections from the /24");
    assert!(from_subnet <= 8, "{from_subnet} connections from one /24");
}

/// A node whose inbound slots are full makes room for a newcomer.
#[test]
fn a_full_node_makes_room_for_a_newcomer() {
    let mut net = Net::start(0);
    let mut config = local_config(Vec::new());
    config.max_inbound = 4;
    net.add_node_with(config);
    let seed = net.address_of(0);
    for _ in 0..4 {
        net.add_node_with(local_config(vec![seed.clone()]));
    }
    wait_until(30, "four inbound peers", || inbound(&net, 0) == 4);
    let newcomer = net.add_node_with(local_config(vec![seed]));
    let newcomer_id = net.node(newcomer).peer_id();
    wait_until(30, "the newcomer joins", || {
        is_connected(&net, 0, newcomer_id)
    });
    assert!(inbound(&net, 0) <= 4);
}

/// A peer that brought shares and blocks keeps its slot while newcomers come
/// and go.
#[test]
fn a_peer_that_helped_keeps_its_slot() {
    let mut net = Net::start(0);
    let mut config = local_config(Vec::new());
    config.max_inbound = 4;
    net.add_node_with(config);
    let seed = net.address_of(0);
    let helper = net.add_node_with(local_config(vec![seed.clone()]));
    net.wait_fully_connected(&[0, helper]);
    net.mine_blocks(helper, *ALICE, 2, &[0]);
    let helper_id = net.node(helper).peer_id();
    for _ in 0..3 {
        net.add_node_with(local_config(vec![seed.clone()]));
    }
    wait_until(30, "four inbound peers", || inbound(&net, 0) == 4);
    for _ in 0..6 {
        let newcomer = net.add_node_with(local_config(vec![seed.clone()]));
        let newcomer_id = net.node(newcomer).peer_id();
        wait_until(30, "the newcomer joins", || {
            is_connected(&net, 0, newcomer_id)
        });
        assert!(is_connected(&net, 0, helper_id), "the helper was evicted");
    }
}
