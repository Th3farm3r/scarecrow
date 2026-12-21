//! What a node learns from peer lists is limited by address, group and
//! source, and only usable addresses are learned (DECISIONS.md, Q155).

mod common;

use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use common::{Net, local_config, wait_until};

/// A node seeded with a peer that answers each request for peers with what
/// `rounds` gives, a round at a time. Returns what the node then knows.
fn learn_from_a_rogue(rounds: Vec<Vec<String>>) -> Vec<String> {
    let mut net = Net::start(0);
    let rogue = net.add_node_with(local_config(Vec::new()));
    let node = net.add_node_with(local_config(vec![net.address_of(rogue)]));
    net.wait_fully_connected(&[rogue, node]);
    for round in rounds {
        let before = net.call(node, |node| node.stats().requests_sent);
        net.call(rogue, move |rogue| rogue.answer_peers_with(round));
        // Peers are asked for every 10 ticks, a second here: wait for one
        // request, and for its answer.
        wait_until(10, "a request for peers", || {
            net.call(node, |node| node.stats().requests_sent) > before + 1
        });
        std::thread::sleep(Duration::from_millis(1_200));
    }
    net.call(node, |node| node.known_addresses())
}

fn count_starting(known: &[String], prefix: &str) -> usize {
    known
        .iter()
        .filter(|address| address.starts_with(prefix))
        .count()
}

/// The audit's case (network F5): a peer serves, in its peer lists, many
/// ports of one IP address. Every one was learned, until the book of 1,000
/// was full, and then nothing else was.
#[test]
fn one_host_takes_at_most_two_places() {
    let rounds = (0..2)
        .map(|round| {
            (1..=32)
                .map(|port| format!("/ip4/127.0.250.1/tcp/{}", round * 100 + port))
                .collect()
        })
        .collect();
    let known = learn_from_a_rogue(rounds);
    let from_host = count_starting(&known, "/ip4/127.0.250.1/");
    eprintln!("{from_host} addresses of the one host");
    assert!(from_host <= 2, "{from_host} addresses of one host");
}

/// One peer's lists fill at most 64 places, however many hosts they name.
#[test]
fn one_source_fills_at_most_64_places() {
    let rounds = (0..7)
        .map(|round| {
            (0..32)
                .map(|host| format!("/ip4/127.0.251.{}/tcp/28280", round * 32 + host))
                .collect()
        })
        .collect();
    let known = learn_from_a_rogue(rounds);
    let from_source = count_starting(&known, "/ip4/127.0.251.");
    eprintln!("{from_source} addresses from the one source");
    assert!(from_source <= 64, "{from_source} addresses from one source");
}

/// A node on loopback, as a test node is, learns no private, link-local,
/// shared, unspecified, multicast or broadcast address. It still learns a
/// loopback address.
#[test]
fn addresses_no_one_can_dial_are_not_learned() {
    let v4 = [
        Ipv4Addr::new(10, 1, 2, 3),
        Ipv4Addr::new(172, 16, 0, 1),
        Ipv4Addr::new(192, 168, 1, 1),
        Ipv4Addr::new(169, 254, 1, 1),
        Ipv4Addr::new(100, 64, 0, 1),
        Ipv4Addr::UNSPECIFIED,
        Ipv4Addr::new(224, 0, 0, 1),
        Ipv4Addr::BROADCAST,
    ];
    let v6 = [
        Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 1),
        Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
        Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1),
        Ipv6Addr::UNSPECIFIED,
    ];
    let mut round: Vec<String> = v4
        .iter()
        .map(|ip| format!("/ip4/{ip}/tcp/28280"))
        .chain(v6.iter().map(|ip| format!("/ip6/{ip}/tcp/28280")))
        .collect();
    round.push("/ip4/127.0.253.1/tcp/28280".to_string());
    let known = learn_from_a_rogue(vec![round]);
    let learned: Vec<&String> = known
        .iter()
        .filter(|address| {
            !address.starts_with("/ip4/127.") || address.starts_with("/ip4/127.0.253.1/")
        })
        .collect();
    eprintln!("learned {learned:?}");
    assert_eq!(learned, ["/ip4/127.0.253.1/tcp/28280"]);
}
