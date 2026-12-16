//! Fork choice for both chains, and reorganization.

mod common;

use common::sim::Sim;
use common::{alice, bob, carol};
use sc_chain::genesis::genesis_id;
use sc_chain::state_root::state_root;
use sc_primitives::{Hash256, Uncles};
use sc_sharechain::ShareError;

#[test]
fn before_any_block_the_best_share_is_the_heaviest_share() {
    let mut sim = Sim::new();
    let genesis = genesis_id();
    // Two share chains on the genesis share: one of two shares, one of three.
    let a1 = sim.make_share(&genesis, &genesis, alice().address);
    let a1 = sim.add_share(&a1).unwrap();
    let a2 = sim.make_share(&a1, &genesis, alice().address);
    let a2 = sim.add_share(&a2).unwrap();
    assert_eq!(sim.best_share(), a2);

    let b1 = sim.make_share(&genesis, &genesis, bob().address);
    let b1 = sim.add_share(&b1).unwrap();
    // The share after b1 would include a1 or a2 as an uncle. Leave them out,
    // so that the chains differ by their length alone.
    let mut b2 = sim.make_share(&b1, &genesis, bob().address);
    b2.header.uncles = Default::default();
    let b2 = sim.add_share(&b2).unwrap();
    // Equal chains: the one received first stays.
    assert_eq!(sim.best_share(), a2);
    let mut b3 = sim.make_share(&b2, &genesis, bob().address);
    b3.header.uncles = Default::default();
    let b3 = sim.add_share(&b3).unwrap();
    assert_eq!(sim.best_share(), b3);
    assert_eq!(sim.best_block(), genesis);
}

#[test]
fn the_best_block_is_the_one_with_the_most_cumulative_difficulty() {
    let mut sim = Sim::new();
    let genesis = genesis_id();
    sim.mine_share(alice().address);
    let fork_share = sim.best_share();

    // Two blocks at height 1, on the same share.
    let first = sim.make_block(&fork_share, &genesis, alice().address, Vec::new());
    let first = sim.add_block(&first).unwrap();
    let second = sim.make_block(&fork_share, &genesis, bob().address, Vec::new());
    let second = sim.add_block(&second).unwrap();
    // Equal difficulty: the block received first stays the best.
    assert_eq!(sim.best_block(), first);
    assert_eq!(sim.best_share(), first);
    assert_eq!(
        sim.chain
            .blocks()
            .get(&first)
            .unwrap()
            .cumulative_difficulty(),
        sim.chain
            .blocks()
            .get(&second)
            .unwrap()
            .cumulative_difficulty()
    );

    // A block on the second makes its chain the heavier one.
    let third = sim.make_block(&second, &second, bob().address, Vec::new());
    let third = sim.add_block(&third).unwrap();
    assert_eq!(sim.best_block(), third);
    assert_eq!(sim.best_height(), 2);
    assert_eq!(sim.chain.best_block().cumulative_difficulty(), 120_000);
}

#[test]
fn a_reorganization_switches_to_the_state_of_the_new_chain() {
    let mut sim = Sim::new();
    let genesis = genesis_id();
    sim.mine_share(carol().address);
    let fork_share = sim.best_share();

    // Alice's chain: one block. Bob's chain: two blocks.
    let alice_block = sim.make_block(&fork_share, &genesis, alice().address, Vec::new());
    let alice_block = sim.add_block(&alice_block).unwrap();
    assert_eq!(sim.best_block(), alice_block);
    let alice_state = sim.chain.best_state().clone();

    let bob_1 = sim.make_block(&fork_share, &genesis, bob().address, Vec::new());
    let bob_1 = sim.add_block(&bob_1).unwrap();
    assert_eq!(sim.best_block(), alice_block);
    let bob_2 = sim.make_block(&bob_1, &bob_1, bob().address, Vec::new());
    let bob_2 = sim.add_block(&bob_2).unwrap();

    // The best chain is now Bob's, and so is the state. Nothing was replayed:
    // each block keeps the state after it.
    assert_eq!(sim.best_block(), bob_2);
    let state = sim.chain.best_state();
    assert_ne!(state, &alice_state);
    assert_eq!(
        state_root(state),
        sim.chain.best_block().block().candidate.state_root
    );
    // Block 1 paid Carol, whose share was the whole window, and gave the
    // dust to the block's miner. Block 2 on Bob's chain paid Carol and Bob.
    assert_eq!(state.locked(&alice().address, 0), 0);
    assert!(state.locked(&bob().address, 0) > 0);
    assert!(state.locked(&carol().address, 0) > 0);
    // The losing block is still known, with its own state.
    assert_eq!(&sim.chain.state_after(&alice_block).unwrap(), &alice_state);

    // The node goes on mining on the new best chain.
    let next = sim.mine_block(alice().address, Vec::new());
    assert_eq!(next.share.candidate.prev_block, bob_2);
    assert_eq!(sim.best_height(), 3);
}

#[test]
fn the_best_share_chain_contains_the_share_of_the_best_block() {
    let mut sim = Sim::new();
    let genesis = genesis_id();

    // A share chain of five shares that holds no block.
    let mut heavy = genesis;
    for _ in 0..5 {
        let share = sim.make_share(&heavy, &genesis, bob().address);
        heavy = sim.add_share(&share).unwrap();
    }
    assert_eq!(sim.best_share(), heavy);

    // A block is found on a shorter share chain: one share, then the block.
    let mut light = sim.make_share(&genesis, &genesis, alice().address);
    light.header.uncles = Default::default();
    let light = sim.add_share(&light).unwrap();
    assert_eq!(sim.best_share(), heavy);
    let mut block = sim.make_block(&light, &genesis, alice().address, Vec::new());
    block.share_header.uncles = Default::default();
    let block = sim.add_block(&block).unwrap();

    // The heavier share chain does not contain the best block's share, so it
    // is no longer the best share chain.
    assert_eq!(sim.best_block(), block);
    assert_eq!(sim.best_share(), block);
    assert!(
        sim.chain
            .shares()
            .get(&heavy)
            .unwrap()
            .cumulative_difficulty()
            > sim
                .chain
                .shares()
                .get(&block)
                .unwrap()
                .cumulative_difficulty()
    );

    // More shares on the heavy chain change nothing.
    let more = sim.make_share(&heavy, &genesis, bob().address);
    sim.add_share(&more).unwrap();
    assert_eq!(sim.best_share(), block);

    // A share on the block's share moves the best share forward.
    let next = sim.mine_share(carol().address);
    assert_eq!(next.share.header.prev_share, block);
    assert_eq!(sim.best_share(), next.id);
}

#[test]
fn among_chains_through_the_best_block_the_heaviest_wins() {
    let mut sim = Sim::new();
    sim.mine_share(alice().address);
    let block = sim.mine_block(alice().address, Vec::new()).id;

    // Two share chains on the block's share.
    let short = sim.make_share(&block, &block, alice().address);
    let short = sim.add_share(&short).unwrap();
    assert_eq!(sim.best_share(), short);
    let mut long = block;
    for _ in 0..2 {
        let mut share = sim.make_share(&long, &block, bob().address);
        share.header.uncles = Default::default();
        long = sim.add_share(&share).unwrap();
    }
    assert_eq!(sim.best_share(), long);

    // An uncle counts in full. A share on the short chain can include the
    // long chain's first share as an uncle. The second is at its own height,
    // and an uncle is one to three heights below.
    let with_uncle = sim.make_share(&short, &block, alice().address);
    assert_eq!(with_uncle.header.uncles.ids().len(), 1);
    let with_uncle = sim.add_share(&with_uncle).unwrap();
    assert_eq!(sim.best_share(), with_uncle);
    assert_eq!(
        sim.chain.best_share().cumulative_difficulty(),
        // Two shares up to the block, then two shares and one uncle.
        5 * 5_000
    );
    assert_eq!(
        sim.chain
            .shares()
            .get(&long)
            .unwrap()
            .cumulative_difficulty(),
        4 * 5_000
    );
}

#[test]
fn when_the_best_block_changes_the_best_share_follows_it() {
    let mut sim = Sim::new();
    let genesis = genesis_id();
    sim.mine_share(carol().address);
    let fork_share = sim.best_share();

    // Two blocks at height 1, each with shares after it.
    let left = sim.make_block(&fork_share, &genesis, alice().address, Vec::new());
    let left = sim.add_block(&left).unwrap();
    let right = sim.make_block(&fork_share, &genesis, bob().address, Vec::new());
    let right = sim.add_block(&right).unwrap();
    let mut right_tip = right;
    for _ in 0..4 {
        let mut share = sim.make_share(&right_tip, &right, bob().address);
        share.header.uncles = Default::default();
        right_tip = sim.add_share(&share).unwrap();
    }
    // The right side has more shares, and the best block is still the left
    // one, so the best share stays on the left.
    assert_eq!(sim.best_block(), left);
    assert_eq!(sim.best_share(), left);

    // A block on the right side makes it the best chain. The best share is
    // then the heaviest share chain through that block.
    let block = sim.make_block(&right_tip, &right, bob().address, Vec::new());
    let block = sim.add_block(&block).unwrap();
    assert_eq!(sim.best_block(), block);
    assert_eq!(sim.best_share(), block);
    let chain: Vec<Hash256> = sim
        .chain
        .shares()
        .chain_from(&block)
        .map(|share| *share.id())
        .collect();
    assert!(chain.contains(&right));
    assert!(!chain.contains(&left));
}

#[test]
fn the_blocks_of_the_best_chain_all_lie_on_the_best_share_chain() {
    let mut sim = Sim::new();
    sim.mine_blocks(30, alice().address);
    let best_share = sim.best_share();
    for block in sim.chain.blocks().chain_from(&sim.best_block()) {
        assert!(sim.chain.shares().is_on_chain_of(block.id(), &best_share));
    }
}

#[test]
fn after_a_block_race_the_losing_share_returns_as_an_uncle_and_its_children_do_not() {
    let mut sim = Sim::new();
    let genesis = genesis_id();
    sim.mine_share(carol().address);
    let fork_share = sim.best_share();

    // Two blocks at height 1 on the same share. The left one arrives first.
    let left = sim.make_block(&fork_share, &genesis, alice().address, Vec::new());
    let left = sim.add_block(&left).unwrap();
    let right = sim.make_block(&fork_share, &genesis, bob().address, Vec::new());
    let right = sim.add_block(&right).unwrap();
    // A share is built on the losing block.
    let mut on_right = sim.make_share(&right, &right, bob().address);
    on_right.header.uncles = Default::default();
    let on_right = sim.add_share(&on_right).unwrap();
    assert_eq!(sim.best_block(), left);

    // The next share on the left includes the losing block's share: its
    // parent is the share both blocks were built on, an ancestor.
    let next = sim.make_share(&left, &left, carol().address);
    assert_eq!(next.header.uncles.ids(), &[right]);
    let next = sim.add_share(&next).unwrap();

    // The share built on the losing block is at a height the share after
    // that could include, but its parent is the losing block, which is not
    // an ancestor. The miner does not choose it, and a share that lists it
    // anyway is rejected.
    let mut after = sim.make_share(&next, &left, carol().address);
    assert!(after.header.uncles.ids().is_empty());
    after.header.uncles = Uncles::new(vec![on_right]).unwrap();
    assert_eq!(
        sim.add_share(&after),
        Err(ShareError::UncleParentNotAnAncestor(on_right))
    );
}

#[test]
fn the_ancestor_at_a_height_is_the_block_a_walk_back_finds() {
    let mut sim = Sim::new();
    // A chain with side branches: one that leaves and goes on for three
    // blocks, one from that branch, one of a single block, and two tips.
    sim.mine_blocks(12, alice().address);
    let main: Vec<Hash256> = {
        let best = sim.best_block();
        let blocks = sim.chain.blocks().chain_from(&best);
        let mut ids: Vec<Hash256> = blocks.map(|block| *block.id()).collect();
        ids.reverse();
        ids
    };
    let mut branch = |from: Hash256, length: usize| -> Vec<Hash256> {
        let mut tip = from;
        let mut added = Vec::new();
        for _ in 0..length {
            let mut block = sim.make_block(&tip, &tip, bob().address, Vec::new());
            block.share_header.uncles = Default::default();
            tip = sim.add_block(&block).unwrap();
            added.push(tip);
        }
        added
    };
    let side = branch(main[4], 3);
    branch(side[0], 2);
    branch(main[9], 1);
    branch(main[11], 1);

    let blocks = sim.chain.blocks();
    assert_eq!(blocks.len(), 13 + 7);
    for block in blocks.iter() {
        for height in 0..=block.height() + 2 {
            let walked = blocks
                .chain_from(block.id())
                .find(|ancestor| ancestor.height() == height);
            let found = blocks.ancestor_at_height(block.id(), height);
            assert_eq!(
                found.map(|ancestor| ancestor.id()),
                walked.map(|ancestor| ancestor.id()),
                "height {height} below {}",
                block.id()
            );
        }
    }
    assert!(blocks.ancestor_at_height(&Hash256::ZERO, 0).is_none());
}
