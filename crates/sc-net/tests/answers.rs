//! Answers are checked against the requests they answer (DECISIONS.md,
//! Q151).

mod common;

use std::collections::HashMap;
use std::time::Duration;

use common::{ALICE, BOB, Net, local_config, make_share, wait_until};
use sc_crypto::share_id;
use sc_net::Clock;
use sc_primitives::{Hash256, Share};

/// A share that names `parent`, which nobody holds, at `height`, with the
/// rest taken from a valid share. `salt` makes each one different.
fn orphan(base: &Share, parent: Hash256, height: u64, salt: u64) -> Share {
    let mut share = base.clone();
    share.header.prev_share = parent;
    share.header.share_height = height;
    share.header.nonce += salt;
    share
}

fn some_id(salt: u64) -> Hash256 {
    let mut bytes = [0x5a; 32];
    bytes[..8].copy_from_slice(&salt.to_le_bytes());
    Hash256(bytes)
}

/// Waits until the node's checks have settled, or 20 seconds at most, and
/// returns how many hashes it computed meanwhile.
fn hashes_after(net: &Net, index: usize, before: u64) -> u64 {
    let mut last = u64::MAX;
    for _ in 0..13 {
        std::thread::sleep(Duration::from_millis(1500));
        let (now, busy) = net.call(index, |node| {
            (node.stats().pow_checks, node.checks_in_progress())
        });
        if now == last && busy == 0 {
            break;
        }
        last = now;
    }
    net.call(index, |node| node.stats().pow_checks) - before
}

/// The audit's case (network F1): a peer asked for a share chain answers
/// with 20,000 shares that are not the chain asked for. Each named a known
/// block, so each was hashed ahead, with no budget and no offence.
#[test]
fn an_answer_that_is_not_the_chain_asked_for_costs_no_hash() {
    junk_answer_costs_no_hash(20_000);
}

/// The same with 100 shares, which fit in the size limit of an answer.
#[test]
fn a_small_answer_that_is_not_the_chain_asked_for_costs_no_hash() {
    junk_answer_costs_no_hash(100);
}

fn junk_answer_costs_no_hash(count: u64) {
    let mut net = Net::start(1);
    let rogue = net.add_node();
    net.wait_fully_connected(&[0, rogue]);
    net.mine_blocks(0, *ALICE, 1, &[0, rogue]);

    let now = net.clock.now();
    let (base, best) = net.call(rogue, move |node| {
        (
            make_share(node, *BOB, now),
            node.chain().best_share().height(),
        )
    });
    let junk: Vec<Share> = (0..count)
        .map(|salt| orphan(&base, some_id(salt), best + 1, salt))
        .collect();
    net.call(rogue, move |node| {
        node.answer_share_chains_with(move |_| junk.clone());
    });

    // One share by gossip whose parent nobody holds: the node asks the
    // rogue for that parent's chain.
    let before = net.call(0, |node| node.stats());
    let gossiped = orphan(&base, some_id(1_000_000), best + 1, 1_000_000);
    net.call(rogue, move |node| node.broadcast_share(&gossiped));
    wait_until(10, "the node asks for the chain", || {
        net.call(0, |node| node.stats().requests_sent) > before.requests_sent
    });

    let hashed = hashes_after(&net, 0, before.pow_checks);
    let after = net.call(0, |node| node.stats());
    eprintln!(
        "{count} shares: {hashed} hashes, {} offences, {} unfit answers",
        after.offences - before.offences,
        after.unfit_answers - before.unfit_answers
    );
    assert!(after.unfit_answers > before.unfit_answers);
    assert_eq!(hashed, 0);
    assert!(after.offences > before.offences);
}

/// A peer that sends shares by gossip whose parents nobody holds, and
/// answers the requests for their chains with chains that start at the tip
/// asked for, and link, but are made up. A chain asked for because of
/// gossip is not hashed ahead: its shares wait for their turn, which never
/// comes.
#[test]
fn made_up_chains_asked_for_because_of_gossip_are_not_hashed_ahead() {
    let mut net = Net::start(1);
    let rogue = net.add_node();
    net.wait_fully_connected(&[0, rogue]);
    net.mine_blocks(0, *ALICE, 7, &[0, rogue]);

    let now = net.clock.now();
    let (base, best) = net.call(rogue, move |node| {
        (
            make_share(node, *BOB, now),
            node.chain().best_share().height(),
        )
    });
    assert!(best > 70);
    // A hundred made-up chains of 128 shares, each under a share sent by
    // gossip 60 heights above the best share.
    let top = best + 59;
    let mut chains: HashMap<Hash256, Vec<Share>> = HashMap::new();
    let mut gossiped = Vec::new();
    for chain in 0..100u64 {
        let mut parent = some_id(chain);
        let mut shares = Vec::new();
        for step in 0..128u64 {
            let share = orphan(&base, parent, top - 127 + step, chain * 1_000 + step);
            parent = share_id(&share.header);
            shares.push(share);
        }
        shares.reverse();
        chains.insert(parent, shares);
        gossiped.push(orphan(&base, parent, top + 1, chain * 1_000 + 999));
    }
    net.call(rogue, move |node| {
        node.answer_share_chains_with(move |tip| {
            tip.and_then(|tip| chains.get(&tip).cloned())
                .unwrap_or_default()
        });
    });

    let before = net.call(0, |node| node.stats());
    net.call(rogue, move |node| {
        for share in &gossiped {
            node.broadcast_share(share);
        }
    });
    std::thread::sleep(Duration::from_secs(3));
    let hashed = hashes_after(&net, 0, before.pow_checks);
    eprintln!("{hashed} hashes");
    assert_eq!(hashed, 0);
}

/// A peer that claims to be far ahead, so that this node catches up from
/// it, and answers each request for a share chain with a chain that starts
/// at the tip asked for and links, but is made up, with no work. The shares
/// of such an answer are hashed ahead, and the first hash that misses the
/// difficulty its share claims ends it all: the peer is banned, and what
/// else it sent is not hashed. With RandomX the hashes of the rest of that
/// answer are cancelled; the hashes of tests are so quick that they may all
/// be done before the first comes back, so the test allows one answer.
#[test]
fn a_made_up_chain_to_catch_up_from_is_banned_at_its_first_hash() {
    let mut net = Net::start(1);
    net.mine_blocks(0, *ALICE, 7, &[]);
    let rogue = net.add_node_with(local_config(Vec::new()));
    let now = net.clock.now();
    let (base, best) = net.call(0, move |node| {
        (
            make_share(node, *BOB, now),
            node.chain().best_share().height(),
        )
    });
    // 1,280 made-up shares that link, newest first, with a difficulty
    // their hashes miss.
    let mut parent = some_id(7);
    let mut chain = Vec::new();
    for step in 0..1_280u64 {
        let mut share = orphan(&base, parent, best + 1 + step, step);
        share.header.share_difficulty = 1 << 60;
        parent = share_id(&share.header);
        chain.push(share);
    }
    chain.reverse();
    let ids: Vec<Hash256> = chain.iter().map(|share| share_id(&share.header)).collect();
    let at: HashMap<Hash256, usize> = chain
        .iter()
        .enumerate()
        .map(|(index, share)| (share_id(&share.header), index))
        .collect();
    net.call(rogue, move |node| {
        // No more blocks than node 0, so no more work: more shares only.
        node.claim_heights(0, best + 1_280);
        node.answer_share_chains_with(move |tip| {
            let start = tip.and_then(|tip| at.get(&tip).copied()).unwrap_or(0);
            chain.iter().skip(start).take(128).cloned().collect()
        });
    });

    let before = net.call(0, |node| node.stats().pow_checks);
    let address = net.address_of(rogue);
    net.call(0, move |node| node.dial(address));
    let rogue_id = net.call(rogue, |node| node.peer_id());
    wait_until(30, "the rogue is banned", || {
        net.call(0, move |node| node.is_banned(&rogue_id))
    });
    let hashed = hashes_after(&net, 0, before);
    eprintln!("{hashed} hashes");
    assert!(hashed <= 128, "{hashed} hashes");
    // What it sent no longer waits, so nobody is asked for its parents.
    let waiting = net.call(0, move |node| {
        ids.iter().filter(|id| node.is_waiting(id)).count()
    });
    assert_eq!(waiting, 0);
}
