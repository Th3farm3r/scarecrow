//! A peer that never answers cannot stop header sync (DECISIONS.md, Q154).

mod common;

use std::time::Duration;

use common::{ALICE, BOB, Net, local_config, make_share, wait_until};
use sc_net::Clock;
use sc_primitives::{Hash256, Share, Uncles};

fn some_id(salt: u64) -> Hash256 {
    let mut bytes = [0x3c; 32];
    bytes[..8].copy_from_slice(&salt.to_le_bytes());
    Hash256(bytes)
}

/// A share on the genesis share that lists an uncle nobody holds.
fn lacking_an_uncle(base: &Share, salt: u64) -> Share {
    let mut share = base.clone();
    share.header.uncles = Uncles::new(vec![some_id(salt)]).unwrap();
    share.header.nonce += salt;
    share
}

/// An honest seed with blocks, and a peer that never answers. A fresh node
/// meets the silent peer first, which sends it `junk` shares by gossip that
/// each lack an uncle, so the fresh node asks it for them. If
/// `claims_more`, the silent peer then claims the highest block and share.
/// Then the fresh node meets the seed. Returns the network and the fresh
/// node.
fn silent_peer_sends_junk_first(claims_more: bool, junk: u64) -> (Net, usize) {
    let mut net = Net::start(1);
    net.mine_blocks(0, *ALICE, 6, &[]);
    let silent = net.add_node_with(local_config(Vec::new()));
    net.call(silent, |node| node.answer_nothing());
    let fresh = net.add_node_with(local_config(vec![net.address_of(silent)]));
    net.wait_fully_connected(&[silent, fresh]);
    let now = net.clock.now();
    let base = net.call(silent, move |node| make_share(node, *BOB, now));
    let shares: Vec<Share> = (0..junk)
        .map(|salt| lacking_an_uncle(&base, salt))
        .collect();
    let before = net.call(fresh, |node| node.stats().requests_sent);
    net.call(silent, move |node| {
        for share in &shares {
            node.broadcast_share(share);
        }
    });
    // One request of the fresh node's own, for the silent peer's newest
    // shares, may take a slot: 15 then fill the 16.
    wait_until(10, "the fresh node asks the silent peer", || {
        net.call(fresh, |node| node.stats().requests_sent) + 1 >= before + junk
    });
    if claims_more {
        net.call(silent, |node| {
            node.claim_heights(1_000_000_000, 10_000_000_000)
        });
        // Its next handshake tells the fresh node.
        std::thread::sleep(Duration::from_secs(1));
    }
    let honest = net.address_of(0);
    net.call(fresh, move |node| node.dial(honest));
    (net, fresh)
}

fn reaches_the_honest_tip(net: &Net, fresh: usize, seconds: u64) {
    let tip = net.best_block(0);
    wait_until(seconds, "the fresh node reaches the honest tip", || {
        net.best_block(fresh) == tip
    });
}

/// The audit's way (a) (network F4): header sync started only while no
/// request at all was in flight. A peer that leaves requests for uncles
/// unanswered kept one in flight for ever: each ran out after 30 s, and the
/// next tick asked again.
#[test]
fn requests_a_silent_peer_keeps_open_do_not_hold_header_sync() {
    let (net, fresh) = silent_peer_sends_junk_first(false, 3);
    // Past the 30 s after which the requests run out and are sent again.
    reaches_the_honest_tip(&net, fresh, 45);
}

/// The audit's way (b): a peer that claims the highest block, and has
/// never failed to help, is chosen for headers. With all 16 of its request
/// slots taken by requests for uncles, the request for headers could not be
/// sent, and no other peer was tried.
#[test]
fn a_chosen_peer_with_no_free_request_slot_does_not_hold_header_sync() {
    let (net, fresh) = silent_peer_sends_junk_first(true, 16);
    // Before the requests to the silent peer run out, after 30 s: since
    // Q154 that rests it, and would end the hold even without trying the
    // next peer.
    reaches_the_honest_tip(&net, fresh, 20);
}
