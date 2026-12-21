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

#[test]
fn a_peer_that_claims_more_shares_does_not_flood_a_synced_node() {
    let mut net = Net::start(2);
    net.mine_blocks(0, *ALICE, 6, &[1]);
    net.wait_agree(&[0, 1], 30);
    let liar = net.add_node_with(local_config(Vec::new()));
    // No more blocks than the others, so no more work: more shares only.
    net.call(liar, |node| node.claim_heights(0, 1_000_000_000));
    let address = net.address_of(liar);
    net.call(1, move |node| node.dial(address));
    std::thread::sleep(Duration::from_secs(1));
    let before = net.call(1, |node| node.stats().catch_up_requests);
    std::thread::sleep(Duration::from_secs(5));
    let sent = net.call(1, |node| node.stats().catch_up_requests) - before;
    assert!(sent < 20, "{sent} requests to catch up in 5 s");
}

#[test]
fn two_nodes_on_one_chain_at_the_same_height_do_not_rest_each_other() {
    let net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    net.mine_blocks(0, *ALICE, 4, &[1]);
    net.wait_agree(&[0, 1], 30);
    // 30 ticks: the check for a peer's newest shares runs every 5.
    std::thread::sleep(Duration::from_secs(3));
    let no_help = [0, 1].map(|index| net.call(index, |node| node.stats().no_help));
    assert_eq!(no_help, [0, 0]);
}
