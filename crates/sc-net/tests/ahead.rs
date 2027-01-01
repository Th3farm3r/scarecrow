//! Shares that wait for a block are hashed ahead once it is added
//! (DECISIONS.md, Q172).

mod common;

use common::{ALICE, Net, local_config, wait_until};
use sc_crypto::share_id;
use sc_net::PeerId;
use sc_primitives::{Block, Share};

/// Mines `count` blocks on node 0, and starts a node that has no peers.
/// Returns every share of the chain, oldest first, and its blocks.
fn a_chain_and_a_node_alone(count: u64) -> (Net, Vec<Share>, Vec<Block>, usize) {
    let mut net = Net::start(1);
    net.mine_blocks(0, *ALICE, count, &[]);
    let (shares, blocks) = net.call(0, |node| {
        let chain = node.chain();
        let mut shares = Vec::new();
        let mut blocks = Vec::new();
        let mut at = chain.shares().get(chain.best_share().id()).unwrap();
        while at.height() > 0 {
            shares.push(at.share().clone());
            if let Some(block) = chain.blocks().get(at.id()) {
                blocks.push(block.block().clone());
            }
            at = chain.shares().get(&at.share().header.prev_share).unwrap();
        }
        shares.reverse();
        blocks.reverse();
        (shares, blocks)
    });
    let alone = net.add_node_with(local_config(Vec::new()));
    (net, shares, blocks, alone)
}

/// The shares of a whole chain come before its blocks, as they do while a
/// node catches up. They are hashed ahead: those on the genesis block at once,
/// and the others when the block below them is added. Before,
/// only those on the genesis block were, and each of the others was hashed
/// after the share before it was added.
#[test]
fn shares_that_came_before_their_block_are_hashed_ahead_once_it_is_added() {
    let (net, shares, blocks, alone) = a_chain_and_a_node_alone(6);
    let peer = PeerId::random();
    let (count, block_count) = (shares.len() as u64, blocks.len() as u64);
    let on_genesis = shares
        .iter()
        .filter(|share| share.candidate.height == 1)
        .count() as u64;
    assert!(
        count > 40 && on_genesis < count / 2,
        "{on_genesis} of {count}"
    );
    let tip = share_id(&shares.last().unwrap().header);
    net.call(alone, move |node| {
        node.take_share_chain_from(shares, peer).expect("taken");
        assert_eq!(node.stats().hashed_ahead, on_genesis - 1);
        for block in blocks {
            node.take_block_from(block, peer).expect("taken");
        }
    });
    wait_until(20, "the whole chain is added", || {
        net.best_share(alone) == tip
    });
    let stats = net.call(alone, |node| node.stats());
    // Not ahead: the very first share, and for each block but the last, the
    // block itself, whose hash comes from its header in a real catch-up, and
    // the first share on it, whose turn it is.
    assert_eq!(stats.hashed_ahead, count - 1 - 2 * (block_count - 1));
    assert_eq!(stats.pow_checks, count, "no hash is computed twice");
}

/// Made-up shares that name a block this node lacks cost their sender the
/// same as those that name a known one (Q151): once the block is added, the
/// first hash that misses ends it.
#[test]
fn made_up_shares_that_wait_for_a_block_are_banned_at_their_first_hash() {
    let (net, shares, blocks, alone) = a_chain_and_a_node_alone(2);
    let (honest, rogue) = (PeerId::random(), PeerId::random());
    let on_first = shares
        .iter()
        .find(|share| share.candidate.height == 2)
        .unwrap()
        .clone();
    let mut parent = on_first.header.prev_share;
    parent.0[0] ^= 1;
    let mut chain = Vec::new();
    for step in 0..1_000 {
        let mut share = on_first.clone();
        share.header.prev_share = parent;
        share.header.share_height += step;
        share.header.share_difficulty = 1 << 60;
        parent = share_id(&share.header);
        chain.push(share);
    }
    let ids: Vec<_> = chain.iter().map(|share| share_id(&share.header)).collect();
    let first = blocks[0].clone();
    let below = shares
        .into_iter()
        .take_while(|share| share.candidate.height == 1)
        .collect();
    net.call(alone, move |node| {
        for part in chain.chunks(128) {
            node.take_share_chain_from(part.to_vec(), rogue)
                .expect("taken");
        }
        assert_eq!(node.stats().hashed_ahead, 0);
        node.take_share_chain_from(below, honest).expect("taken");
        node.take_block_from(first, honest).expect("taken");
    });
    wait_until(20, "the sender is banned", || {
        net.call(alone, move |node| node.is_banned(&rogue))
    });
    wait_until(20, "what it sent has gone", || {
        let ids = ids.clone();
        net.call(alone, move |node| {
            node.checks_in_progress() == 0 && !ids.iter().any(|id| node.is_waiting(id))
        })
    });
    assert!(!net.call(alone, move |node| node.is_banned(&honest)));
}
