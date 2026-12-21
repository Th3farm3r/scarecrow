//! How many transactions one peer can make a node check (DECISIONS.md,
//! Q158).

mod common;

use std::time::Duration;

use common::{ALICE, BOB, Net, local_config, wait_until};
use sc_net::Multiaddr;

/// A node on a copy of the chain built in `base`.
fn node_from(net: &mut Net, base: &std::path::Path, name: &str, seeds: Vec<Multiaddr>) -> usize {
    let dir = base.join(name);
    common::copy_dir(&base.join("built"), &dir);
    let mut config = local_config(seeds);
    config.data_dir = Some(dir);
    net.add_node_with(config)
}

/// The designer's point after the audit (to-agent/0084): a sender with coins
/// can make every node check a signature for each transaction it sends, as
/// fast as it likes. Now each peer may pass on a burst of transactions,
/// then a few a second; the rest are dropped unchecked.
#[test]
fn one_peer_cannot_make_a_node_check_transactions_without_end() {
    // Rewards unlock after 5,760 blocks: both nodes start from one chain of
    // 5,762 blocks mined by Alice, built once and copied.
    let base =
        std::env::temp_dir().join(format!("scarecrow-test-gossip-tx-{}", std::process::id()));
    let built = base.join("built");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&built).unwrap();
    let last = common::build_chain_in(&built, *ALICE, 5_762);
    let mut net = Net::start_at(0, common::TestClock::at(last));
    let node = node_from(&mut net, &base, "node", Vec::new());
    let seeds = vec![net.address_of(node)];
    let sender = node_from(&mut net, &base, "sender", seeds);
    net.wait_fully_connected(&[node, sender]);

    let transfers = net.call(sender, |node| {
        let state = node.chain().best_state();
        let first = common::transfer(state, 1, 0, *BOB, 1_000, 1_000_000);
        let mut all = vec![first];
        for nonce in 1..1_000 {
            // Only the first carries Alice's key.
            let mut next = common::transfer(state, 1, nonce, *BOB, 1_000, 1_000_000);
            if next.body.public_key.is_some() {
                next.body.public_key = None;
                let key = common::signing_key(1);
                next.signature = key
                    .sign(
                        &next.signing_bytes(),
                        sc_primitives::constants::TRANSACTION_SIGNATURE_CONTEXT,
                    )
                    .unwrap();
            }
            all.push(next);
        }
        all
    });
    let started = std::time::Instant::now();
    net.call(sender, move |node| {
        for transfer in &transfers {
            node.broadcast_transaction(transfer);
        }
    });
    // Until the node has taken what it will.
    let mut last_count = 0;
    wait_until(30, "the node's pool settles", || {
        std::thread::sleep(Duration::from_secs(1));
        let count = net.call(node, |node| node.pool().len());
        let settled = count == last_count && count > 0;
        last_count = count;
        settled
    });
    let seconds = started.elapsed().as_secs();
    eprintln!("{last_count} of 1,000 transactions taken in {seconds} s");
    let most = sc_net::GOSSIP_TRANSACTION_BURST
        + sc_net::GOSSIP_TRANSACTIONS_A_SECOND * (seconds as usize + 1);
    assert!(last_count <= most, "{last_count} taken, at most {most}");
    let _ = std::fs::remove_dir_all(&base);
}
