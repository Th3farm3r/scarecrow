//! Peers that claim more than they give (DECISIONS.md, Q148).

mod common;

use std::time::Duration;

use common::{ALICE, Net, local_config, wait_until};

/// An honest seed with a chain, and a peer that claims a much greater
/// height. Starts a fresh node connected to both, the liar first.
fn honest_seed_and_a_liar(silent: bool) -> (Net, usize) {
    let mut net = Net::start(1);
    net.mine_blocks(0, *ALICE, 6, &[]);
    let liar = net.add_node_with(local_config(Vec::new()));
    net.call(liar, move |node| {
        node.claim_heights(1_000_000_000, 10_000_000_000);
        if silent {
            node.answer_nothing();
        }
    });
    // The liar's handshake comes first, so that sync starts with it.
    let late = net.add_node_with(local_config(vec![net.address_of(liar)]));
    std::thread::sleep(Duration::from_secs(1));
    let honest = net.address_of(0);
    net.call(late, move |node| node.dial(honest));
    (net, late)
}

fn reaches_the_honest_tip(net: &Net, late: usize) {
    let tip = net.best_share(0);
    wait_until(40, "the fresh node reaches the honest tip", || {
        net.best_share(late) == tip
    });
}

#[test]
fn a_peer_that_claims_more_and_answers_with_nothing_does_not_hold_a_fresh_node() {
    let (net, late) = honest_seed_and_a_liar(false);
    reaches_the_honest_tip(&net, late);
    // Each empty answer was followed by the next request at once: about
    // 12,000 in a second before Q148.
    let sent = net.call(late, |node| node.stats().requests_sent);
    assert!(sent < 500, "{sent} requests sent");
}

#[test]
fn a_peer_that_claims_more_and_never_answers_does_not_hold_a_fresh_node() {
    let (net, late) = honest_seed_and_a_liar(true);
    reaches_the_honest_tip(&net, late);
}
