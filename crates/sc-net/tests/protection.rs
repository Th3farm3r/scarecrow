//! How a node protects itself from peers: bans on failed proof of work, the
//! proof-of-work budget, the height window, offences, the handshake and the
//! connection limits.

mod common;

use std::time::Duration;

use common::{ALICE, BOB, Net, local_config, make_share, wait_until};
use sc_net::Clock;
use sc_net::peers::POW_BUDGET_PER_MINUTE;
use sc_primitives::constants::GENESIS_TIMESTAMP;
use sc_primitives::{Network, Share};

/// A share on the node's best share whose proof of work fails under the
/// stand-in: its nonce gives a hash of quality 1. `salt` makes each one
/// different.
fn bad_share(node: &sc_net::Node, now: u64, salt: u64) -> Share {
    let mut share = make_share(node, *BOB, now);
    share.header.nonce = 1;
    share.header.timestamp += salt % 30;
    share
}

#[test]
fn a_peer_that_sends_a_share_with_a_failed_proof_of_work_is_disconnected_and_banned() {
    let mut net = Net::start(1);
    let rogue = net.add_node();
    net.wait_fully_connected(&[0, rogue]);
    net.mine_blocks(0, *ALICE, 1, &[0, rogue]);
    let rogue_id = net.node(rogue).peer_id();

    let now = net.clock.now();
    net.call(rogue, move |node| {
        let share = bad_share(node, now, 0);
        node.broadcast_share(&share);
    });
    wait_until(30, "the ban", || {
        net.call(0, move |node| node.is_banned(&rogue_id))
    });
    wait_until(30, "the disconnection", || {
        !net.call(0, |node| node.connected_peers())
            .contains(&rogue_id)
    });
    assert_eq!(net.call(0, |node| node.stats().bans), 1);

    // It cannot come back.
    let address = net.address_of(0);
    net.call(rogue, move |node| node.dial(address));
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !net.call(0, |node| node.connected_peers())
            .contains(&rogue_id)
    );
}

#[test]
fn a_flood_of_shares_with_failed_proof_of_work_does_not_stop_valid_shares_from_others() {
    let mut net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    net.mine_blocks(0, *ALICE, 1, &[0, 1]);

    // Five flooders, one after another, each a new identity with a
    // hundred bad shares.
    for round in 0..5u64 {
        let rogue = net.add_node();
        wait_until(30, "the flooder connects", || {
            net.call(0, |node| node.connected_peers().len()) >= 2
                && net.call(rogue, |node| !node.connected_peers().is_empty())
        });
        std::thread::sleep(Duration::from_millis(300));
        let now = net.clock.now();
        net.call(rogue, move |node| {
            for salt in 0..100 {
                let share = bad_share(node, now, round * 100 + salt);
                node.broadcast_share(&share);
            }
        });
        // Meanwhile the honest node mines, and every share gets through.
        for _ in 0..5 {
            let mined = net.mine(1, *BOB);
            net.wait_for_share(&[0], mined.id);
        }
        let rogue_id = net.node(rogue).peer_id();
        wait_until(30, "the flooder is banned", || {
            net.call(0, move |node| node.is_banned(&rogue_id))
        });
    }
    let stats = net.call(0, |node| node.stats());
    assert_eq!(stats.bans, 5);
    // Each flooder cost at most its budget of proof-of-work checks, not a
    // hundred. The first failure ends its connection, so it is usually a
    // handful, but on a slow machine more are checked before that. The
    // honest nodes' 26 shares are checked as well.
    let most = 5 * u64::from(POW_BUDGET_PER_MINUTE) + 26;
    assert!(stats.pow_checks <= most, "{stats:?}");
}

#[test]
fn a_peer_past_its_budget_has_its_shares_dropped_unchecked_and_is_not_penalized() {
    let mut net = Net::start(1);
    let rogue = net.add_node();
    net.wait_fully_connected(&[0, rogue]);
    net.mine_blocks(0, *ALICE, 1, &[0, rogue]);
    let before = net.call(0, |node| node.stats());

    // Forty valid shares in one minute, all siblings on the best share.
    let now = net.clock.now();
    net.call(rogue, move |node| {
        for extra in 0..40u64 {
            let mut share = make_share(node, *BOB, now);
            share.header.nonce += extra;
            node.broadcast_share(&share);
        }
    });
    wait_until(30, "forty shares judged", || {
        let stats = net.call(0, |node| node.stats());
        stats.pow_checks - before.pow_checks + stats.dropped_over_budget
            - before.dropped_over_budget
            >= 40
    });
    let stats = net.call(0, |node| node.stats());
    assert_eq!(stats.pow_checks - before.pow_checks, 30);
    assert_eq!(stats.dropped_over_budget - before.dropped_over_budget, 10);
    assert_eq!(stats.offences, before.offences);
    assert_eq!(stats.bans, 0);
    let rogue_id = net.node(rogue).peer_id();
    assert!(
        net.call(0, |node| node.connected_peers())
            .contains(&rogue_id)
    );

    // A minute later the budget is back.
    net.clock.advance(60);
    let now = net.clock.now();
    net.call(rogue, move |node| {
        let mut share = make_share(node, *BOB, now);
        share.header.nonce += 1000;
        node.broadcast_share(&share);
    });
    wait_until(30, "the next share is checked", || {
        net.call(0, |node| node.stats().pow_checks) == stats.pow_checks + 1
    });
}

#[test]
fn unsolicited_shares_far_from_the_best_share_are_dropped_unchecked() {
    let mut net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    // A third node, connected to nobody, builds 70 shares on genesis.
    let builder = net.add_node_with(local_config(Vec::new()));
    let mut shares = Vec::new();
    for _ in 0..70 {
        net.clock.advance(10);
        let now = net.clock.now();
        let share = net.call(builder, move |node| {
            let share = make_share(node, *BOB, now);
            node.submit_share(share.clone()).unwrap();
            share
        });
        net.wait_for_share(&[builder], sc_crypto::share_id(&share.header));
        shares.push(share);
    }
    let before = net.call(0, |node| node.stats());

    // Node 1, which holds none of them, sends node 0 the last, 70 heights
    // above node 0's best share, then the 60th, which is within the window.
    let far = shares[69].clone();
    let near = shares[59].clone();
    net.call(1, move |node| node.broadcast_share(&far));
    wait_until(30, "the far share is dropped", || {
        net.call(0, |node| node.stats().dropped_out_of_window) == before.dropped_out_of_window + 1
    });
    net.call(1, move |node| node.broadcast_share(&near));
    std::thread::sleep(Duration::from_millis(500));

    let stats = net.call(0, |node| node.stats());
    assert_eq!(
        stats.dropped_out_of_window,
        before.dropped_out_of_window + 1
    );
    // Neither cost a proof-of-work check: the far one was dropped first,
    // and the near one waits for its parent, which is checked before the
    // hash.
    assert_eq!(stats.pow_checks, before.pow_checks);
    assert_eq!(stats.offences, 0);
    assert_eq!(stats.bans, 0);
    let far_id = sc_crypto::share_id(&shares[69].header);
    assert!(!net.call(0, move |node| node.chain().shares().contains(&far_id)));
}

#[test]
fn a_node_on_another_chain_is_dropped_after_the_handshake() {
    let mut net = Net::start(1);
    let mut config = local_config(vec![net.address_of(0)]);
    config.network = Network::Mainnet;
    let other = net.add_node_with(config);
    let other_id = net.node(other).peer_id();
    // Neither counts the other as a peer on its network at any moment, even
    // while they are connected: a miner waits for such a peer.
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(1) {
        assert_eq!(net.call(0, |node| node.network_peers()), 0);
        assert_eq!(net.call(other, |node| node.network_peers()), 0);
        std::thread::sleep(Duration::from_millis(10));
    }
    // It dials again and again, and is connected for a moment each time. The
    // wait ends before the handshake's deadline of 30 ticks, which would drop
    // it too.
    wait_until(1, "the other node is dropped", || {
        !net.call(0, |node| node.connected_peers())
            .contains(&other_id)
    });
}

#[test]
fn peers_on_the_same_network_count_once_they_have_shaken_hands() {
    let mut net = Net::start(1);
    let other = net.add_node();
    net.wait_fully_connected(&[0, other]);
    wait_until(10, "the handshakes", || {
        net.call(0, |node| node.network_peers()) == 1
            && net.call(other, |node| node.network_peers()) == 1
    });
}

#[test]
fn a_node_keeps_to_its_connection_limits() {
    let mut net = Net::start(0);
    let mut config = local_config(Vec::new());
    config.max_inbound = 2;
    net.add_node_with(config);
    for _ in 0..4 {
        net.add_node();
    }
    std::thread::sleep(Duration::from_secs(2));
    let (_, inbound) = net.call(0, |node| node.connection_counts());
    assert_eq!(inbound, 2);

    let mut net = Net::start(0);
    let mut config = local_config(Vec::new());
    config.max_outbound = 2;
    let hub = net.add_node_with(config);
    let mut addresses = Vec::new();
    for _ in 0..4 {
        let index = net.add_node_with(local_config(Vec::new()));
        addresses.push(net.address_of(index));
    }
    for address in addresses {
        net.call(hub, move |node| node.dial(address));
    }
    std::thread::sleep(Duration::from_secs(2));
    let (outbound, _) = net.call(hub, |node| node.connection_counts());
    assert_eq!(outbound, 2);
}

#[test]
fn the_peer_list_survives_a_restart() {
    let mut net = Net::start(1);
    let dir = std::env::temp_dir().join(format!("scarecrow-test-peers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut config = local_config(vec![net.address_of(0)]);
    config.data_dir = Some(dir.clone());
    let first = net.add_node_with(config.clone());
    net.wait_fully_connected(&[0, first]);
    std::thread::sleep(Duration::from_secs(2));
    net.nodes.pop().unwrap().shutdown().unwrap();

    // Started again with no seed, it dials the address it stored.
    config.seeds = Vec::new();
    let again = net.add_node_with(config);
    let seed = net.node(0).peer_id();
    wait_until(30, "the stored peer is dialed", || {
        net.call(again, |node| node.connected_peers())
            .contains(&seed)
    });
    drop(net);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_node_warns_when_most_shares_from_peers_are_far_ahead_of_its_clock() {
    // A node mines shares 45 seconds ahead of the clock that the other
    // node reads: within the 60 seconds the share rule allows, but more
    // than 30.
    let net = Net::start(1);
    let slow = common::TestClock::new();
    let receiver = common::start_node(local_config(vec![net.address_of(0)]), &slow);
    wait_until(30, "connection", || {
        !net.call(0, |node| node.connected_peers().is_empty())
    });
    std::thread::sleep(Duration::from_millis(600));
    for _ in 0..25 {
        net.clock.advance(10);
        slow.advance(10);
        let now = net.clock.now();
        let id = net.call(0, move |node| {
            let mut share = make_share(node, *ALICE, now + 45);
            share.header.timestamp = now + 45;
            node.submit_share(share).unwrap()
        });
        net.wait_for_share(&[0], id);
        std::thread::sleep(Duration::from_millis(20));
    }
    wait_until(30, "the warning", || {
        receiver.call(|node| node.stats().clock_warnings).unwrap() >= 1
    });
    assert!(receiver.call(|node| node.clock_seems_slow()).unwrap());
    assert!(!net.call(0, |node| node.clock_seems_slow()));
}

#[test]
fn the_first_minute_of_a_network_says_nothing_about_a_nodes_clock() {
    // Miners begin 59 seconds before the genesis time with shares stamped
    // just after it (DECISIONS.md, Q145), so every right clock reads the
    // first shares as far ahead. Both nodes' clocks are right here.
    let net = Net::start_at(2, common::TestClock::at(GENESIS_TIMESTAMP - 59));
    let (miner, receiver) = (0, 1);
    net.wait_fully_connected(&[miner, receiver]);
    std::thread::sleep(Duration::from_millis(600));
    for second in 1..=25 {
        net.clock.advance(1);
        let id = net.call(miner, move |node| {
            let share = make_share(node, *ALICE, GENESIS_TIMESTAMP + second);
            node.submit_share(share).unwrap()
        });
        net.wait_for_share(&[miner, receiver], id);
    }
    assert!(!net.call(receiver, |node| node.clock_seems_slow()));
    assert_eq!(net.call(receiver, |node| node.stats().clock_warnings), 0);
}

#[test]
fn a_transaction_wrong_in_every_state_is_not_passed_on_and_counts_as_an_offence() {
    use sc_crypto::ml_dsa_87::SigningKey;
    use sc_primitives::constants::{CHAIN_ID_TESTNET, SCHEME_ID_ML_DSA_87, TRANSACTION_VERSION};
    use sc_primitives::{Transaction, TransactionBody};

    let mut net = Net::start(2);
    let sender = net.add_node();
    net.wait_fully_connected(&[0, 1, sender]);

    // ALICE's address with BOB's key: wrong whatever the state. And a bad
    // signature from an address that cannot pay: refused before the
    // signature is checked, so no offence (DECISIONS.md, Q156).
    let transaction = |key_fill: u8, nonce: u64| {
        let key = SigningKey::from_seed(&[key_fill; 32]).unwrap();
        let body = TransactionBody {
            version: TRANSACTION_VERSION,
            chain_id: CHAIN_ID_TESTNET,
            scheme_id: SCHEME_ID_ML_DSA_87,
            sender: *ALICE,
            nonce,
            recipient: *BOB,
            amount: 1,
            fee: 1_000_000,
            public_key: Some(key.public_key()),
        };
        let transaction = Transaction {
            body,
            signature: vec![0; 4627],
        };
        let bytes = sc_primitives::encode(&transaction);
        sc_primitives::decode::<Transaction>(&bytes).unwrap()
    };
    let (wrong_key, bad_signature) = (transaction(2, 0), transaction(1, 0));
    net.call(sender, move |node| {
        node.broadcast_transaction(&bad_signature)
    });
    net.call(sender, move |node| node.broadcast_transaction(&wrong_key));
    wait_until(30, "the offence", || {
        net.call(0, |node| node.stats().offences) >= 1
    });
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(net.call(0, |node| node.stats().offences), 1);
    assert!(net.call(0, |node| node.pool().is_empty()));
    // Neither was passed on.
    assert!(net.call(1, |node| node.pool().is_empty()));
}

#[test]
fn nodes_that_dial_each_other_at_once_settle_on_one_connection_each() {
    // Four nodes learn of each other by peer exchange and dial each other,
    // often at the same moment. Each pair must keep one connection, and keep
    // it.
    let net = Net::start(4);
    let all = [0, 1, 2, 3];
    net.wait_fully_connected(&all);
    for _ in 0..100 {
        for index in all {
            assert_eq!(net.call(index, |node| node.connected_peers().len()), 3);
            let (outbound, inbound) = net.call(index, |node| node.connection_counts());
            assert_eq!(outbound + inbound, 3);
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Gossip says what it listens to once, on the first connection to a peer. Of
/// two crossed ones that was often the one closed, before the word got through,
/// and one node never sent the other anything again (DECISIONS.md, Q181).
#[test]
fn nodes_that_dial_each_other_at_once_hear_each_other() {
    let nets: Vec<Net> = (0..12).map(|_| Net::start(4)).collect();
    // Well before the deadline for a peer that doesn't listen: 30 ticks.
    std::thread::sleep(Duration::from_millis(1_500));
    for net in &nets {
        for index in 0..4 {
            let (peers, listen, dropped) = net.call(index, |node| {
                let dropped = node.stats().not_listening;
                (
                    node.connected_peers().len(),
                    node.listening_peers(),
                    dropped,
                )
            });
            assert_eq!((peers, listen, dropped), (3, 3, 0), "node {index}");
        }
    }
}

/// Whatever makes a node believe that a peer doesn't listen, it doesn't last:
/// they part, and a new connection says it again.
#[test]
fn a_peer_that_seems_deaf_is_connected_anew() {
    let net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    net.call(1, |node| node.stop_listening());
    wait_until(20, "node 0 lets it go", || {
        net.call(0, |node| node.stats().not_listening) >= 1
    });
    net.call(1, |node| node.listen_again());
    net.wait_fully_connected(&[0, 1]);
    net.mine_blocks(0, *ALICE, 2, &[0, 1]);
    let offences = |index| net.call(index, |node| node.stats().offences + node.stats().bans);
    assert_eq!((offences(0), offences(1)), (0, 0));
}

/// An IPv4 address of this machine that is not loopback: the one it would
/// send from to a documentation address. Connecting a UDP socket sends no
/// packet.
fn local_non_loopback_ip() -> std::net::Ipv4Addr {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    socket
        .connect("192.0.2.1:9")
        .expect("this test needs a network interface with an IPv4 address that is not loopback");
    match socket.local_addr().unwrap().ip() {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => ip,
        other => panic!("this test needs an IPv4 address that is not loopback, found {other}"),
    }
}

#[test]
fn a_banned_peer_cannot_return_from_the_same_address_under_a_new_peer_id() {
    // Loopback addresses are never banned, so the nodes use an address of
    // the machine's network interface.
    let ip = local_non_loopback_ip();
    let on_ip = |seeds| {
        let mut config = local_config(seeds);
        config.listen = vec![format!("/ip4/{ip}/tcp/0").parse().unwrap()];
        config
    };
    let mut net = Net::start(0);
    net.add_node_with(on_ip(Vec::new()));
    let rogue = net.add_node_with(on_ip(vec![net.address_of(0)]));
    net.wait_fully_connected(&[0, rogue]);
    net.mine_blocks(0, *ALICE, 1, &[0, rogue]);

    let rogue_id = net.node(rogue).peer_id();
    let now = net.clock.now();
    net.call(rogue, move |node| {
        let share = bad_share(node, now, 0);
        node.broadcast_share(&share);
    });
    wait_until(30, "the ban", || {
        net.call(0, move |node| node.is_banned(&rogue_id))
    });
    assert!(net.call(0, move |node| node.is_address_banned(ip.into())));

    // The same machine comes back with a new peer ID, as a restarted node
    // has. It is refused, in both directions.
    let again = net.add_node_with(on_ip(vec![net.address_of(0)]));
    let again_id = net.node(again).peer_id();
    assert_ne!(again_id, rogue_id);
    let again_address = net.address_of(again);
    net.call(0, move |node| node.dial(again_address));
    std::thread::sleep(Duration::from_secs(2));
    assert!(
        !net.call(0, |node| node.connected_peers())
            .contains(&again_id)
    );
    // The connection is made, then closed when the node sees whose it is
    // (`on_connected`). The returning node learns of the close a moment
    // later, longer on a busy machine, so this waits for it.
    wait_until(30, "the returning node to be left alone", || {
        net.call(again, |node| node.connected_peers()).is_empty()
    });

    // A node on loopback is not refused: the ban is on the address.
    let mut honest_config = local_config(Vec::new());
    honest_config.seeds = Vec::new();
    let honest = net.add_node_with(honest_config);
    let honest_id = net.node(honest).peer_id();
    let honest_address = net.address_of(honest);
    net.call(0, move |node| node.dial(honest_address));
    wait_until(30, "the loopback node connects", || {
        net.call(0, |node| node.connected_peers())
            .contains(&honest_id)
    });
}
