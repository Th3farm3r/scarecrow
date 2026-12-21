//! A share's candidate names the newest block on the share's own chain, and
//! a refused block is remembered (DECISIONS.md, Q149).

mod common;

use std::time::Instant;

use common::sim::{Sim, id_of};
use common::{alice, bob};
use sc_chain::BlockError;
use sc_chain::template::share_header_on;
use sc_crypto::{block_candidate_id, tx_root};
use sc_primitives::{Block, BlockCandidate, Hash256, Share};
use sc_sharechain::ShareError;

/// A block on the best share whose candidate names `prev_block`, with a
/// wrong state root, and a nonce that meets the block difficulty under the
/// stand-in.
fn block_naming(sim: &Sim, prev_block: &Hash256) -> Block {
    let named = sim.chain.blocks().get(prev_block).unwrap();
    let mut share_header =
        share_header_on(&sim.chain, sim.chain.best_share(), bob().address, sim.now()).unwrap();
    let candidate = BlockCandidate {
        height: named.height() + 1,
        prev_block: *prev_block,
        tx_root: tx_root(&[]),
        state_root: Hash256([7; 32]),
        block_difficulty: named.next_block_difficulty().unwrap(),
    };
    share_header.block_commitment = block_candidate_id(&candidate);
    share_header.nonce = u64::try_from(
        candidate
            .block_difficulty
            .max(share_header.share_difficulty),
    )
    .unwrap();
    Block {
        share_header,
        candidate,
        transactions: Vec::new(),
    }
}

fn share_of(block: &Block) -> Share {
    Share {
        header: block.share_header.clone(),
        candidate: block.candidate.clone(),
    }
}

/// The scenario of the audit's replay bomb: a share at the tip names a block
/// far below the 720 blocks the node can undo, and its hash meets that old
/// block's difficulty. Before Q149 every node replayed the chain from
/// genesis to that block, each time the block came, and only then found the
/// state root wrong.
#[test]
fn a_share_naming_an_older_block_is_refused_before_any_hash_or_replay() {
    let mut sim = Sim::new();
    sim.mine_blocks(800, alice().address);
    let old = sim.chain.blocks().ids_at_height(10)[0];
    let bomb = block_naming(&sim, &old);
    let newest = sim.best_block();

    let hashes = sim.pow.hashes;
    for _ in 0..3 {
        let started = Instant::now();
        let result = sim.add_block(&bomb);
        eprintln!("refused in {:?}: {result:?}", started.elapsed());
        assert_eq!(
            result,
            Err(BlockError::Share(ShareError::PrevBlockNotNewest {
                expected: newest,
                actual: old,
            }))
        );
    }
    assert_eq!(sim.pow.hashes, hashes, "refused before its hash");
    assert!(!sim.chain.shares().contains(&id_of(&share_of(&bomb))));

    // The bare share is refused the same way.
    assert_eq!(
        sim.add_share(&share_of(&bomb)),
        Err(ShareError::PrevBlockNotNewest {
            expected: newest,
            actual: old,
        })
    );
    assert_eq!(sim.pow.hashes, hashes);
}

/// A block refused for its body is remembered: sent again, it is refused at
/// once, before its state is worked out again.
#[test]
fn a_refused_block_sent_a_hundred_times_is_checked_once() {
    let mut sim = Sim::new();
    sim.mine_blocks(3, alice().address);
    let bad = block_naming(&sim, &sim.best_block());

    let started = Instant::now();
    assert!(matches!(
        sim.add_block(&bad),
        Err(BlockError::WrongStateRoot { .. })
    ));
    let first = started.elapsed();
    let started = Instant::now();
    for _ in 0..99 {
        assert_eq!(sim.add_block(&bad), Err(BlockError::Refused));
    }
    eprintln!(
        "first check {first:?}, the other 99 together {:?}",
        started.elapsed()
    );
}

/// A block refused for its body leaves its share as a dead end: the share
/// stays and keeps its weight (Q50), nothing can be built on it, and mining
/// goes on from its parent.
#[test]
fn a_block_refused_for_its_body_leaves_its_share_a_dead_end() {
    let mut sim = Sim::new();
    sim.mine_blocks(3, alice().address);
    let parent = sim.best_share();
    let block_before = sim.best_block();
    let bad = block_naming(&sim, &block_before);
    let bad_id = id_of(&share_of(&bad));
    assert!(matches!(
        sim.add_block(&bad),
        Err(BlockError::WrongStateRoot { .. })
    ));
    assert!(
        sim.chain.shares().contains(&bad_id),
        "its share stays (Q50)"
    );
    assert_eq!(
        sim.best_share(),
        parent,
        "fork choice stops at the dead end"
    );

    // A child of the dead end must name the refused block, and is refused.
    let mut on_refused = sim.make_share(&parent, &block_before, alice().address);
    on_refused.header.prev_share = bad_id;
    on_refused.header.share_height += 1;
    on_refused.candidate.prev_block = bad_id;
    on_refused.candidate.height += 1;
    on_refused.header.block_commitment = block_candidate_id(&on_refused.candidate);
    assert_eq!(
        sim.add_share(&on_refused),
        Err(ShareError::PrevBlockRefused(bad_id))
    );
    // One that names the block before it breaks the rule.
    let mut on_older = sim.make_share(&parent, &block_before, alice().address);
    on_older.header.prev_share = bad_id;
    on_older.header.share_height += 1;
    assert_eq!(
        sim.add_share(&on_older),
        Err(ShareError::PrevBlockNotNewest {
            expected: bad_id,
            actual: block_before,
        })
    );

    // Mining goes on from the parent, and the dead end can be an uncle.
    let mined = sim.mine_share(alice().address);
    assert_eq!(mined.share.header.prev_share, parent);
    sim.mine_blocks(2, alice().address);
    assert!(
        !sim.chain
            .shares()
            .is_on_chain_of(&bad_id, &sim.best_share())
    );
}

/// A share that meets the block difficulty arrives before its body, and the
/// body does not come. Mining goes on from the parent. When the body comes
/// late, the block is taken as usual.
#[test]
fn a_block_share_without_its_body_is_not_mined_on() {
    let mut sim = Sim::new();
    sim.mine_blocks(3, alice().address);
    let parent = sim.best_share();
    let block = sim.make_block(&parent, &sim.best_block(), bob().address, Vec::new());
    let bare = share_of(&block);
    let bare_id = sim.add_share(&bare).unwrap();
    assert_eq!(
        sim.best_share(),
        parent,
        "the bare block share is not mined on"
    );

    let mined = sim.mine_share(alice().address);
    assert_eq!(mined.share.header.prev_share, parent);
    assert_eq!(mined.share.candidate.prev_block, sim.best_block());

    // The body comes late: the block becomes the best block, and the best
    // share chain goes through it.
    assert_eq!(sim.add_block(&block), Ok(bare_id));
    assert_eq!(sim.best_block(), bare_id);
    assert_eq!(sim.best_share(), bare_id);
}
