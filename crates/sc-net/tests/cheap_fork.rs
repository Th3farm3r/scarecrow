//! A cheap fork from genesis: not fetched, not kept, and no way to keep a
//! node off the honest chain (DECISIONS.md, Q159).

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{ALICE, BOB, Net, local_config, wait_until};
use sc_net::Multiaddr;
use sc_net::protocol::{Request, Response};
use sc_primitives::{Hash256, Share};

/// A cheap fork of `cheap` blocks two minutes apart, so that its difficulty
/// stays where it starts, and an honest chain of 2,000 blocks a little
/// quicker, so that its difficulty rises and it holds more work. Returns
/// the directory and a clock time after both.
fn two_chains(name: &str, cheap: u64) -> (PathBuf, u64) {
    let base = std::env::temp_dir().join(format!("scarecrow-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for chain in ["cheap", "honest"] {
        std::fs::create_dir_all(base.join(chain)).unwrap();
    }
    let cheap_end = common::build_chain_spaced(&base.join("cheap"), *BOB, cheap, Some(120));
    let honest_end = common::build_chain_spaced(&base.join("honest"), *ALICE, 2_000, None);
    (base, cheap_end.max(honest_end))
}

/// A node on a copy of the chain built in `base/built`.
fn node_on(net: &mut Net, base: &Path, built: &str, name: &str, seeds: Vec<Multiaddr>) -> usize {
    let dir = base.join(name);
    common::copy_dir(&base.join(built), &dir);
    let mut config = local_config(seeds);
    config.data_dir = Some(dir);
    net.add_node_with(config)
}

fn work(net: &Net, index: usize) -> u128 {
    net.call(index, |node| {
        node.chain().best_block().cumulative_difficulty()
    })
}

/// The designer's test for item 10 (to-agent/0083): a fresh node connects
/// first to a peer with a cheap fork of 2,000 blocks from genesis at the
/// starting difficulty, then to the honest seeds. It ends on the honest
/// chain. (rc.4 passes it: it switches by replaying from genesis. It is
/// here so that the limits on side chains keep it so.)
#[test]
fn a_fresh_node_that_meets_a_cheap_fork_first_ends_on_the_honest_chain() {
    let (base, end) = two_chains("cheap-fork-first", 2_000);
    let mut net = Net::start_at(0, common::TestClock::at(end));
    let cheat = node_on(&mut net, &base, "cheap", "cheat", Vec::new());
    let honest = node_on(&mut net, &base, "honest", "seed", Vec::new());
    let (cheap_tip, honest_tip) = (net.best_block(cheat), net.best_block(honest));
    assert!(work(&net, honest) > work(&net, cheat));

    let fresh = net.add_node_with(local_config(vec![net.address_of(cheat)]));
    wait_until(120, "the fresh node follows the cheap fork", || {
        net.best_block(fresh) == cheap_tip
    });
    let seed = net.address_of(honest);
    net.call(fresh, move |node| node.dial(seed));
    wait_until(180, "the fresh node ends on the honest chain", || {
        net.best_block(fresh) == honest_tip
    });
    let _ = std::fs::remove_dir_all(&base);
}

/// The audit's case (network F11): header sync took any batch that built
/// on a known block with valid proof of work, and never compared the
/// fork's work with the best chain's. A peer that claims more blocks, and
/// answers each request for headers with the next 64 of a cheap fork from
/// genesis, had every block of it fetched and kept. Now a fork that leaves
/// the best chain more than 720 blocks back is followed by its headers
/// alone, and its blocks are fetched only once it holds more work.
#[test]
fn a_lighter_fork_from_genesis_is_not_fetched() {
    let (base, end) = two_chains("cheap-fork-sent", 2_100);
    let mut net = Net::start_at(0, common::TestClock::at(end));
    let node = node_on(&mut net, &base, "honest", "node", Vec::new());
    let seeds = vec![net.address_of(node)];
    let rogue = node_on(&mut net, &base, "cheap", "rogue", seeds);
    assert!(work(&net, node) > work(&net, rogue));
    let held = net.call(node, |node| node.chain().blocks().len());

    // The rogue's fork, oldest first, sent 64 at a time whatever is asked.
    let tip = net.best_block(rogue);
    let fork: Vec<Share> = net.call(rogue, move |node| {
        let mut fork: Vec<Share> = node
            .chain()
            .blocks()
            .chain_from(&tip)
            .take_while(|block| block.height() > 0)
            .map(|block| Share {
                header: block.block().share_header.clone(),
                candidate: block.block().candidate.clone(),
            })
            .collect();
        fork.reverse();
        fork
    });
    let next = Arc::new(AtomicUsize::new(0));
    net.call(rogue, move |node| {
        node.answer_headers_with(Box::new(move |_locator: &[Hash256]| {
            let batch = next.fetch_add(1, Ordering::Relaxed);
            fork.iter().skip(batch * 64).take(64).cloned().collect()
        }));
    });
    // It claims a far higher block, and with it more work than the node
    // has.
    net.call(rogue, |node| {
        let share = node.chain().best_share().height();
        node.claim_heights(5_000, share);
    });
    net.wait_fully_connected(&[node, rogue]);
    std::thread::sleep(Duration::from_secs(30));
    // The fork's headers came, all 2,100 of them: the node did ask.
    let received: u64 = net.call(node, |node| {
        node.traffic()
            .totals()
            .kinds
            .iter()
            .map(|(received, _)| received)
            .sum()
    });
    assert!(received > 2_100 * 200, "{received} bytes received");
    let now_held = net.call(node, |node| node.chain().blocks().len());
    assert_eq!(now_held, held, "blocks of the fork fetched and kept");
    let _ = std::fs::remove_dir_all(&base);
}

/// The audit's case (network F11): a locator was taken at any length, and
/// each ID in it costs a walk along the chain. Now one of more than 64 IDs
/// is refused, and is an offence.
#[test]
fn a_locator_of_more_than_64_ids_is_refused() {
    let mut net = Net::start(1);
    net.mine_blocks(0, *ALICE, 2, &[]);
    let asker = net.add_node_with(local_config(vec![net.address_of(0)]));
    net.wait_fully_connected(&[0, asker]);
    let seed = net.call(0, |node| node.peer_id());
    let genesis = net.call(0, |node| *node.chain().blocks().genesis_id());
    let mut locator: Vec<Hash256> = (0..64u8).map(|n| Hash256([n; 32])).collect();
    locator.push(genesis);
    net.call(asker, move |node| {
        node.ask_raw(seed, Request::Headers { locator, max: 64 }, 1)
    });
    wait_until(10, "the answer", || {
        !net.call(asker, |node| node.raw_answers()).is_empty()
    });
    let answer = net.call(asker, |node| node.raw_answers()).remove(0);
    assert_eq!(answer, Response::Refused);
    assert_eq!(net.call(0, |node| node.stats().offences), 1);
}
