//! A cheap fork from genesis: not fetched, not kept, and no way to keep a
//! node off the honest chain (DECISIONS.md, Q159).

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{ALICE, BOB, Net, local_config, wait_until};
use sc_net::protocol::{Request, Response};
use sc_net::{Multiaddr, PeerId};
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

/// Makes `rogue` answer every request for headers with the next 64 of its
/// own chain from genesis, whatever is asked, so that it never serves the
/// chain it learns from the node.
fn answer_with_own_fork(net: &Net, rogue: usize) {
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

/// The designer's case (to-agent/0086): a cheap chain from genesis is
/// about as long as the honest one, for its timestamps cannot run ahead,
/// but holds less work; an honest chain whose difficulty rose slowly passes
/// its work only after many headers. A fresh node that met the cheap chain
/// first followed the honest one by headers up to 8,192, then dropped it
/// and started again, and never switched. Now a fork may grow to the
/// length of the node's own chain from the fork point and 1,024 more, in
/// at most 64 MiB (DECISIONS.md, Q159).
#[test]
fn a_fresh_node_switches_to_an_honest_chain_that_passes_only_after_8192_headers() {
    let base =
        std::env::temp_dir().join(format!("scarecrow-test-long-fork-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for chain in ["cheap", "honest"] {
        std::fs::create_dir_all(base.join(chain)).unwrap();
    }
    let blocks = 20_000;
    // The cheap chain holds the starting difficulty; the honest one holds
    // it for 5,000 blocks, then twice it. Blocks come a little early while
    // the difficulty is below what is held, and a little late above it:
    // with every block exactly 120 s apart, LWMA-1's factor of 99/100 would
    // lower it slowly.
    let held = |target: u128, difficulty: u128| if difficulty < target { 100 } else { 125 };
    let mut start = None;
    let cheap_end =
        common::build_chain_timed(&base.join("cheap"), *BOB, blocks, |_, difficulty, _| {
            held(*start.get_or_insert(difficulty), difficulty)
        });
    let mut start = None;
    let honest_end = common::build_chain_timed(
        &base.join("honest"),
        *ALICE,
        blocks,
        |index, difficulty, _| {
            let start = *start.get_or_insert(difficulty);
            held(if index < 5_000 { start } else { 2 * start }, difficulty)
        },
    );
    let mut net = Net::start_at(0, common::TestClock::at(cheap_end.max(honest_end)));
    let cheat = node_on(&mut net, &base, "cheap", "cheat", Vec::new());
    let honest = node_on(&mut net, &base, "honest", "seed", Vec::new());
    let (cheap_tip, honest_tip) = (net.best_block(cheat), net.best_block(honest));
    let cheap_work = work(&net, cheat);
    // How many of the honest chain's headers hold more work than the cheap
    // chain: more than 8,192.
    let passes_after = net.call(honest, move |node| {
        let blocks = node.chain().blocks();
        let mut chain: Vec<u128> = blocks
            .chain_from(node.chain().best_block().id())
            .map(|block| block.cumulative_difficulty())
            .collect();
        chain.reverse();
        chain.iter().position(|work| *work > cheap_work)
    });
    let passes_after = passes_after.expect("the honest chain holds more work");
    assert!(
        passes_after > 8_192,
        "it passes after {passes_after} headers"
    );

    let fresh = net.add_node_with(local_config(vec![net.address_of(cheat)]));
    wait_until(600, "the fresh node follows the cheap fork", || {
        net.best_block(fresh) == cheap_tip
    });
    let seed = net.address_of(honest);
    net.call(fresh, move |node| node.dial(seed));
    // Where the fresh node is, once a minute, for a run that fails.
    let mut said = std::time::Instant::now();
    wait_until(900, "the fresh node ends on the honest chain", || {
        if said.elapsed().as_secs() >= 60 {
            said = std::time::Instant::now();
            let (height, dropped) = net.call(fresh, |node| {
                (
                    node.chain().best_block().height(),
                    node.stats().side_forks_dropped,
                )
            });
            eprintln!("the fresh node: height {height}, side forks dropped {dropped}");
        }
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

    answer_with_own_fork(&net, rogue);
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

/// The same fork, from a peer that claims nothing false: it states its
/// lighter chain as it is. A node asks its peers for their newest shares,
/// and each of those asked for its parent and its block, down to where the
/// fork leaves. So all of it was fetched and kept, past the rule for the
/// headers (DECISIONS.md, Q176).
#[test]
fn a_lighter_fork_from_genesis_is_not_fetched_by_way_of_its_shares() {
    let (base, end) = two_chains("cheap-fork-shares", 2_100);
    let mut net = Net::start_at(0, common::TestClock::at(end));
    let node = node_on(&mut net, &base, "honest", "node", Vec::new());
    let held = net.call(node, |node| {
        (node.chain().blocks().len(), node.chain().shares().len())
    });
    // A rogue that never switches to the node's chain: it asks for nothing.
    let seeds = vec![net.address_of(node)];
    let rogue = node_on(&mut net, &base, "cheap", "rogue", seeds);
    answer_with_own_fork(&net, rogue);
    let fork_tip = net.best_share(rogue);
    let fork: Vec<Share> = net.call(rogue, move |node| {
        let genesis = *node.chain().shares().genesis_id();
        let mut fork: Vec<Share> = node
            .chain()
            .shares()
            .chain_from(&fork_tip)
            .take_while(|share| *share.id() != genesis)
            .map(|share| share.share().clone())
            .collect();
        fork.reverse();
        fork
    });
    net.wait_fully_connected(&[node, rogue]);
    // A tick is 100 ms here, so this is 100 of them, and the newest shares
    // are asked for every 5.
    std::thread::sleep(Duration::from_secs(10));
    let (blocks, shares, left_out, asked) = net.call(node, |node| {
        let stats = node.stats();
        (
            node.chain().blocks().len(),
            node.chain().shares().len(),
            stats.left_out,
            stats.catch_up_requests,
        )
    });
    eprintln!("left out {left_out}, asked {asked}");
    assert!(left_out > 0, "the node met the fork's shares");
    assert_eq!(
        (blocks, shares),
        held,
        "taken of the fork, asked for newest"
    );
    // Once down to the fork's limit, and then hardly any more.
    assert!(asked < 100, "{asked} requests to catch up");

    // From its start upwards, where each share has its parent.
    let from = PeerId::random();
    let (hashed, shares) = net.call(node, move |node| {
        let before = node.stats().pow_checks;
        node.take_share_chain_from(fork[..128].to_vec(), from)
            .expect("taken");
        (
            node.stats().pow_checks - before,
            node.chain().shares().len(),
        )
    });
    assert_eq!((hashed, shares), (0, held.1), "taken from its start");
    let _ = std::fs::remove_dir_all(&base);
}

/// A deep fork that does hold more work is taken with the shares between
/// its blocks.
#[test]
fn a_heavier_deep_fork_is_taken_with_its_shares() {
    let base =
        std::env::temp_dir().join(format!("scarecrow-test-deep-heavy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for chain in ["light", "heavy"] {
        std::fs::create_dir_all(base.join(chain)).unwrap();
    }
    let light_end = common::build_chain_with_shares(&base.join("light"), *BOB, 900, 12);
    let heavy_end = common::build_chain_with_shares(&base.join("heavy"), *ALICE, 900, 11);
    let mut net = Net::start_at(0, common::TestClock::at(light_end.max(heavy_end)));
    let heavy = node_on(&mut net, &base, "heavy", "seed", Vec::new());
    let seeds = vec![net.address_of(heavy)];
    let light = node_on(&mut net, &base, "light", "node", seeds);
    assert!(work(&net, heavy) > work(&net, light));
    assert_eq!(net.best_height(light), 900);
    let tip = net.best_share(heavy);
    wait_until(180, "the node takes the heavier fork", || {
        net.best_share(light) == tip
    });
    let _ = std::fs::remove_dir_all(&base);
}

/// A fork with less work may run past the node's own chain, from where
/// they part, by 1,024 headers and no more: one that does is dropped, and
/// its peer rests (DECISIONS.md, Q159).
#[test]
fn a_lighter_fork_far_longer_than_the_node_s_own_chain_is_dropped() {
    let (base, end) = two_chains("cheap-fork-long", 3_200);
    let mut net = Net::start_at(0, common::TestClock::at(end));
    let node = node_on(&mut net, &base, "honest", "node", Vec::new());
    let seeds = vec![net.address_of(node)];
    let rogue = node_on(&mut net, &base, "cheap", "rogue", seeds);
    assert!(work(&net, node) > work(&net, rogue));
    let held = net.call(node, |node| node.chain().blocks().len());
    answer_with_own_fork(&net, rogue);
    net.call(rogue, |node| {
        let share = node.chain().best_share().height();
        node.claim_heights(5_000, share);
    });
    net.wait_fully_connected(&[node, rogue]);
    wait_until(120, "the fork is dropped", || {
        net.call(node, |node| node.stats().side_forks_dropped) >= 1
    });
    assert_eq!(net.call(node, |node| node.chain().blocks().len()), held);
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
