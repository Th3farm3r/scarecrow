//! Side blocks are pruned 7 days after them (DECISIONS.md, Q159).

mod common;

use common::scratch::ScratchDir;
use common::sim::Sim;
use common::{alice, bob};
use sc_chain::{Chain, NativeRuntime};
use sc_primitives::constants::SHARE_PRUNE_AFTER_SECS;

/// The audit's case (network F11): side blocks were never pruned, so a
/// fork a peer sent stayed on disk and in memory for good. Now a block off
/// the best chain goes once the best block is 7 days newer, as side shares
/// do, and a block on the best chain of the same age stays.
#[test]
fn a_side_block_is_pruned_seven_days_after_it_and_stays_pruned() {
    let dir = ScratchDir::new("side-blocks");
    let chain = Chain::open(Box::new(NativeRuntime), dir.path()).unwrap();
    let mut sim = Sim::with_chain(chain);
    sim.mine_blocks(3, alice().address);
    // Two blocks on the same share and block: the first stays the best,
    // the second is a side block.
    let (share, block) = (sim.best_share(), sim.best_block());
    let kept = sim.make_block(&share, &block, alice().address, Vec::new());
    let kept = sim.add_block(&kept).unwrap();
    let side = sim.make_block(&share, &block, bob().address, Vec::new());
    let side = sim.add_block(&side).unwrap();
    assert_eq!(sim.best_block(), kept);
    assert!(sim.chain.blocks().get(&side).is_some());

    sim.mine_blocks(2, alice().address);
    assert!(sim.chain.blocks().get(&side).is_some(), "not before 7 days");
    sim.wait(SHARE_PRUNE_AFTER_SECS + 3_600);
    sim.mine_blocks(1, alice().address);
    assert!(
        sim.chain.blocks().get(&side).is_none(),
        "the side block is pruned"
    );
    assert!(
        sim.chain.blocks().get(&kept).is_some(),
        "the best chain stays"
    );

    drop(sim);
    let chain = Chain::open(Box::new(NativeRuntime), dir.path()).unwrap();
    assert!(chain.blocks().get(&side).is_none(), "and stays pruned");
    assert!(chain.blocks().get(&kept).is_some());
}
