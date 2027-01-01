//! Miner weights over a window of shares, and the miner's choice of uncles.

mod common;

use common::{START, World, miner};
use proptest::prelude::*;
use sc_primitives::constants::PAYOUT_WINDOW_SHARES;
use sc_primitives::{Address, Hash256};
use sc_sharechain::uncles::choose_uncles;
use sc_sharechain::weights::uncle_weight_split;
use sc_sharechain::{WeightError, Weights, miner_weights, payout_window_weights};

fn weights_of(pairs: &[(Address, u128)]) -> Weights {
    Weights {
        miners: pairs.iter().copied().collect(),
        burned: 0,
    }
}

// --- The uncle split ---------------------------------------------------------------

#[test]
fn an_uncle_gives_80_percent_to_its_miner_and_the_rest_to_the_includer() {
    assert_eq!(uncle_weight_split(5_000), (4_000, 1_000));
    assert_eq!(uncle_weight_split(100), (80, 20));
    assert_eq!(uncle_weight_split(0), (0, 0));
    // 80% is rounded down, and the includer receives the other part whole.
    assert_eq!(uncle_weight_split(1), (0, 1));
    assert_eq!(uncle_weight_split(4), (3, 1));
    assert_eq!(uncle_weight_split(5), (4, 1));
    assert_eq!(uncle_weight_split(6), (4, 2));
    assert_eq!(uncle_weight_split(99), (79, 20));
    assert_eq!(uncle_weight_split(101), (80, 21));
    assert_eq!(uncle_weight_split(4_950), (3_960, 990));
}

#[test]
fn the_uncle_split_does_not_overflow_at_the_128_bit_limit() {
    let (own, includer) = uncle_weight_split(u128::MAX);
    assert_eq!(own + includer, u128::MAX);
    // 2^128 - 1 is 340282366920938463463374607431768211455, and 80% of it,
    // rounded down, is this.
    assert_eq!(own, 272_225_893_536_750_770_770_699_685_945_414_569_164);
}

proptest! {
    /// The two parts add up to the difficulty, and the uncle's own part is
    /// 80% rounded down.
    #[test]
    fn the_uncle_split_is_exact(difficulty in 0u128..u128::MAX / 100) {
        let (own, includer) = uncle_weight_split(difficulty);
        prop_assert_eq!(own + includer, difficulty);
        prop_assert!(own * 100 <= difficulty * 80);
        prop_assert!((own + 1) * 100 > difficulty * 80);
    }
}

// --- Weights ------------------------------------------------------------------------

#[test]
fn a_window_with_one_miner_gives_that_miner_all_the_weight() {
    let mut world = World::new();
    let ids = world.extend_chain(&world.genesis_id(), 4, miner(1));
    assert_eq!(
        miner_weights(&world.store, &ids[3], 100),
        Ok(weights_of(&[(miner(1), 20_000)]))
    );
}

#[test]
fn each_share_gives_its_miner_its_difficulty() {
    let mut world = World::new();
    let mut tip = world.genesis_id();
    for number in [1u8, 2, 2, 3, 1, 2] {
        tip = world.extend(&tip, miner(number));
    }
    assert_eq!(
        miner_weights(&world.store, &tip, 100),
        Ok(weights_of(&[
            (miner(1), 10_000),
            (miner(2), 15_000),
            (miner(3), 5_000),
        ]))
    );
}

#[test]
fn the_genesis_share_carries_no_weight() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    // The window of the genesis share alone is empty, though its miner is
    // an address like any other.
    assert_eq!(
        miner_weights(&world.store, &genesis, 100),
        Ok(Weights::default())
    );
    let first = world.extend(&genesis, miner(1));
    let weights = miner_weights(&world.store, &first, 100).unwrap();
    assert_eq!(weights, weights_of(&[(miner(1), 5_000)]));
    assert!(!weights.miners.contains_key(&miner(0)));
}

#[test]
fn the_window_holds_at_most_the_given_number_of_shares() {
    let mut world = World::new();
    let mut tip = world.genesis_id();
    for number in [1u8, 1, 1, 2, 2, 3] {
        tip = world.extend(&tip, miner(number));
    }
    // The last three shares are by miners 2, 2 and 3.
    assert_eq!(
        miner_weights(&world.store, &tip, 3),
        Ok(weights_of(&[(miner(2), 10_000), (miner(3), 5_000)]))
    );
    assert_eq!(
        miner_weights(&world.store, &tip, 1),
        Ok(weights_of(&[(miner(3), 5_000)]))
    );
    assert_eq!(miner_weights(&world.store, &tip, 0), Ok(Weights::default()));
    // A window longer than the chain uses the shares there are.
    assert_eq!(
        miner_weights(&world.store, &tip, u64::MAX),
        miner_weights(&world.store, &tip, 6)
    );
}

#[test]
fn an_uncle_is_paid_on_top_of_the_window() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let a1 = world.extend(&genesis, miner(1));
    let uncle = world.extend(&genesis, miner(5));
    let a2 = world.extend_with_uncles(&a1, miner(2), vec![uncle]);

    // Miner 1: one share. Miner 2: one share and 20% of the uncle. Miner 5:
    // 80% of the uncle.
    assert_eq!(
        miner_weights(&world.store, &a2, 100),
        Ok(weights_of(&[
            (miner(1), 5_000),
            (miner(2), 6_000),
            (miner(5), 4_000),
        ]))
    );
    // The uncle is counted with the share that included it, whatever its own
    // height: a window of one share still pays it.
    assert_eq!(
        miner_weights(&world.store, &a2, 1),
        Ok(weights_of(&[(miner(2), 6_000), (miner(5), 4_000)]))
    );
    // A window that ends before the including share does not.
    assert_eq!(
        miner_weights(&world.store, &a1, 100),
        Ok(weights_of(&[(miner(1), 5_000)]))
    );
}

#[test]
fn a_miner_who_includes_their_own_uncle_receives_all_of_it() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let a1 = world.extend(&genesis, miner(1));
    // A second share by the same miner on the same parent, a second later.
    let late = world.child_of(&genesis, miner(1), START + 11);
    let uncle = world.add(&late);
    let a2 = world.extend_with_uncles(&a1, miner(1), vec![uncle]);
    assert_eq!(
        miner_weights(&world.store, &a2, 100),
        Ok(weights_of(&[(miner(1), 15_000)]))
    );
}

#[test]
fn the_weights_of_an_unknown_share_are_an_error() {
    let world = World::new();
    assert_eq!(
        miner_weights(&world.store, &Hash256([9; 32]), 100),
        Err(WeightError::ShareUnknown(Hash256([9; 32])))
    );
}

#[test]
fn the_payout_window_ends_at_the_parent_of_the_blocks_own_share() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let a1 = world.extend(&genesis, miner(1));
    let a2 = world.extend(&a1, miner(2));
    let block_share = world.child_of(&a2, miner(3), START + 30);

    // The block's own share is not in its window.
    assert_eq!(
        payout_window_weights(&world.store, &block_share.header),
        Ok(weights_of(&[(miner(1), 5_000), (miner(2), 5_000)]))
    );
    // A block whose share is the first on the genesis share has an empty
    // window.
    let first = world.child_of(&genesis, miner(3), START + 10);
    assert_eq!(
        payout_window_weights(&world.store, &first.header),
        Ok(Weights::default())
    );
}

#[test]
fn the_payout_window_is_2160_direct_ancestors() {
    assert_eq!(PAYOUT_WINDOW_SHARES, 2_160);
    let mut world = World::new();
    // Share 1 by miner 1, then 2,160 shares by miner 2, then one by miner 3.
    let first = world.extend(&world.genesis_id(), miner(1));
    let middle = world.extend_chain(&first, 2_160, miner(2));
    let last = world.extend(&middle[2_159], miner(3));

    // A block on the last of miner 2's shares still pays miner 1's share out
    // of reach by one: the window is shares 2 to 2,161.
    let on_middle = world.child_of(&middle[2_159], miner(4), START + 100_000);
    let weights = payout_window_weights(&world.store, &on_middle.header).unwrap();
    assert!(!weights.miners.contains_key(&miner(1)));
    let expected: u128 = middle
        .iter()
        .map(|id| world.store.get(id).unwrap().header().share_difficulty)
        .sum();
    assert_eq!(weights, weights_of(&[(miner(2), expected)]));

    // One share earlier, miner 1's share is the oldest in the window.
    let on_earlier = world.child_of(&middle[2_158], miner(4), START + 100_000);
    let weights = payout_window_weights(&world.store, &on_earlier.header).unwrap();
    assert_eq!(weights.miners[&miner(1)], 5_000);

    // One share later, miner 3's share has pushed out one of miner 2's.
    let on_last = world.child_of(&last, miner(4), START + 100_000);
    let weights = payout_window_weights(&world.store, &on_last.header).unwrap();
    let oldest = world
        .store
        .get(&middle[0])
        .unwrap()
        .header()
        .share_difficulty;
    assert_eq!(weights.miners[&miner(2)], expected - oldest);
    assert!(weights.miners.contains_key(&miner(3)));
}

// --- The miner's choice of uncles -----------------------------------------------------

#[test]
fn a_chain_with_no_forks_has_no_uncles_to_include() {
    let mut world = World::new();
    let ids = world.extend_chain(&world.genesis_id(), 5, miner(1));
    let tip = world.store.get(&ids[4]).unwrap();
    assert!(choose_uncles(&world.store, &tip).ids().is_empty());
}

#[test]
fn the_shares_that_lost_a_race_are_chosen_lowest_first() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let main = world.extend_chain(&genesis, 5, miner(1));
    // Side shares at heights 5, 3, 4 and 2, added in that order.
    let side_5 = world.extend(&main[3], miner(7));
    let side_3 = world.extend(&main[1], miner(7));
    let side_4 = world.extend(&main[2], miner(7));
    let side_2 = world.extend(&main[0], miner(7));

    // A child of main[4] has height 6, so heights 3 to 5 are in range.
    let tip = world.store.get(&main[4]).unwrap();
    assert_eq!(
        choose_uncles(&world.store, &tip).ids(),
        &[side_3, side_4, side_5]
    );
    // From one share earlier, heights 2 to 4 are in range.
    let earlier = world.store.get(&main[3]).unwrap();
    assert_eq!(
        choose_uncles(&world.store, &earlier).ids(),
        &[side_2, side_3, side_4]
    );
}

#[test]
fn at_most_three_uncles_are_chosen_and_none_twice() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let main = world.extend_chain(&genesis, 3, miner(1));
    let mut sides = Vec::new();
    for number in 10..15u8 {
        sides.push(world.extend(&main[1], miner(number)));
    }
    let tip = world.store.get(&main[2]).unwrap();
    let first = choose_uncles(&world.store, &tip).ids().to_vec();
    assert_eq!(first, sides[..3]);

    // The next share includes them. The share after it chooses the two that
    // are left, and not the three already included.
    let next = world.extend_with_uncles(&main[2], miner(1), first);
    let second = choose_uncles(&world.store, &world.store.get(&next).unwrap())
        .ids()
        .to_vec();
    assert_eq!(second, sides[3..]);
}

#[test]
fn a_share_whose_parent_is_not_an_ancestor_is_not_chosen() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let main = world.extend_chain(&genesis, 5, miner(1));
    // side_3 is a child of main[1], at height 3. off_4 is its child: the
    // right height for a child of main[4], but its parent is off the chain.
    let side_3 = world.extend(&main[1], miner(7));
    let off_4 = world.extend(&side_3, miner(8));
    let tip = world.store.get(&main[4]).unwrap();
    let chosen = choose_uncles(&world.store, &tip).ids().to_vec();
    assert_eq!(chosen, vec![side_3]);
    assert!(!chosen.contains(&off_4));
}

proptest! {
    /// Whatever the shape of the forks, a share that includes the chosen
    /// uncles passes every share rule.
    #[test]
    fn a_share_with_the_chosen_uncles_is_valid(
        parents in prop::collection::vec(0usize..8, 5..40),
    ) {
        let mut world = World::new();
        let mut ids = vec![world.genesis_id()];
        for (step, back) in parents.iter().enumerate() {
            // Each new share builds on one of the last eight shares, and
            // includes the uncles the miner would choose there.
            let parent = ids[ids.len() - 1 - back.min(&(ids.len() - 1))];
            let stored = world.store.get(&parent).unwrap();
            let uncles = choose_uncles(&world.store, &stored).ids().to_vec();
            let timestamp = stored.header().timestamp + 10;
            let share = world.child_with_uncles(&parent, miner(step as u8), timestamp, uncles);
            let checked = world.check(&share);
            prop_assert!(checked.is_ok(), "{:?}", checked);
            ids.push(*world.store.insert(checked.unwrap()).id());
        }
    }
}
