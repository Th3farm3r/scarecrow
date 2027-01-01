//! The share store, the difficulty window and the timestamp window.

mod common;

use common::{START, World, miner};
use proptest::prelude::*;
use sc_pow::difficulty::{WindowEntry, next_share_difficulty};
use sc_primitives::Hash256;
use sc_sharechain::uncles::choose_uncles;
use sc_sharechain::window::{
    difficulty_window, median, median_timestamp_after, recent_timestamps, share_difficulty_after,
};

// --- The store ------------------------------------------------------------------

#[test]
fn a_new_store_holds_only_the_genesis_share() {
    let world = World::new();
    assert_eq!(world.store.len(), 1);
    assert!(!world.store.is_empty());
    let genesis = world.store.get(world.store.genesis_id()).unwrap();
    assert_eq!(genesis.height(), 0);
    assert!(world.store.parent(&genesis).is_none());
}

#[test]
fn the_chain_of_a_share_runs_back_to_the_genesis_share() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let ids = world.extend_chain(&genesis, 5, miner(1));
    let side = world.extend(&ids[1], miner(2));

    let chain: Vec<Hash256> = world.store.chain_from(&ids[4]).map(|s| *s.id()).collect();
    assert_eq!(chain, vec![ids[4], ids[3], ids[2], ids[1], ids[0], genesis]);
    // A side share's chain joins the main one at its parent.
    let chain: Vec<Hash256> = world.store.chain_from(&side).map(|s| *s.id()).collect();
    assert_eq!(chain, vec![side, ids[1], ids[0], genesis]);
    // An unknown share has no chain.
    assert_eq!(world.store.chain_from(&Hash256([9; 32])).count(), 0);
}

#[test]
fn an_ancestor_is_found_by_height() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let ids = world.extend_chain(&genesis, 5, miner(1));
    let side = world.extend(&ids[1], miner(2));

    assert_eq!(
        world.store.ancestor_at_height(&ids[4], 5).unwrap().id(),
        &ids[4]
    );
    assert_eq!(
        world.store.ancestor_at_height(&ids[4], 3).unwrap().id(),
        &ids[2]
    );
    assert_eq!(
        world.store.ancestor_at_height(&ids[4], 0).unwrap().id(),
        &genesis
    );
    assert!(world.store.ancestor_at_height(&ids[4], 6).is_none());
    // Height 3 on the side chain is the side share, not the main one.
    assert_eq!(
        world.store.ancestor_at_height(&side, 3).unwrap().id(),
        &side
    );

    assert!(world.store.is_on_chain_of(&ids[2], &ids[4]));
    assert!(world.store.is_on_chain_of(&ids[4], &ids[4]));
    assert!(world.store.is_on_chain_of(&genesis, &side));
    assert!(!world.store.is_on_chain_of(&ids[4], &ids[2]));
    assert!(!world.store.is_on_chain_of(&ids[2], &side));
    assert!(!world.store.is_on_chain_of(&side, &ids[4]));
    assert!(!world.store.is_on_chain_of(&Hash256([9; 32]), &ids[4]));
}

#[test]
fn adding_a_share_twice_changes_nothing() {
    let mut world = World::new();
    let share = world.child_of(&world.genesis_id(), miner(1), START + 10);
    let first = world.check(&share).unwrap();
    let second = world.check(&share).unwrap();
    world.store.insert(first);
    let arrival = world.store.get(second.id()).unwrap().arrival();
    world.store.insert(second.clone());
    assert_eq!(world.store.len(), 2);
    assert_eq!(world.store.get(second.id()).unwrap().arrival(), arrival);
    assert_eq!(world.store.ids_at_height(1).as_slice(), &[*second.id()]);
}

#[test]
fn the_heaviest_chain_through_a_share_ends_at_its_heaviest_descendant() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    //            g - a1 - a2 - a3 - a4
    //                 \
    //                  b2 - b3 - b4 - b5
    let a = world.extend_chain(&genesis, 4, miner(1));
    let b = world.extend_chain(&a[0], 4, miner(2));

    let end = |world: &World, id: &Hash256| *world.store.heaviest_chain_through(id).unwrap().id();
    assert_eq!(end(&world, &genesis), b[3]);
    assert_eq!(end(&world, &a[0]), b[3]);
    // Through a2, only the shorter chain qualifies.
    assert_eq!(end(&world, &a[1]), a[3]);
    assert_eq!(end(&world, &a[3]), a[3]);
    assert_eq!(end(&world, &b[3]), b[3]);
    assert!(
        world
            .store
            .heaviest_chain_through(&Hash256([9; 32]))
            .is_none()
    );
}

#[test]
fn between_equal_chains_the_one_received_first_wins() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let first = world.extend(&genesis, miner(1));
    let second = world.extend(&genesis, miner(2));
    assert_eq!(
        world.store.get(&first).unwrap().cumulative_difficulty(),
        world.store.get(&second).unwrap().cumulative_difficulty()
    );
    assert_eq!(
        world.store.heaviest_chain_through(&genesis).unwrap().id(),
        &first
    );
}

#[test]
fn an_uncle_can_make_the_shorter_chain_the_heavier_one() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    //   g - a1 - a2 - a3          three shares
    //    \- b1 - b2 (uncle a1')   two shares and two uncles
    let a = world.extend_chain(&genesis, 3, miner(1));
    let side_1 = world.extend(&genesis, miner(3));
    let side_2 = world.extend(&genesis, miner(4));
    let b1 = world.extend(&genesis, miner(2));
    let b2 = world.extend_with_uncles(&b1, miner(2), vec![side_1, side_2]);

    assert_eq!(
        world.store.get(&a[2]).unwrap().cumulative_difficulty(),
        15_000
    );
    assert_eq!(
        world.store.get(&b2).unwrap().cumulative_difficulty(),
        20_000
    );
    assert_eq!(
        world.store.heaviest_chain_through(&genesis).unwrap().id(),
        &b2
    );
}

// --- The difficulty window ---------------------------------------------------------

#[test]
fn the_starting_difficulty_applies_to_shares_1_to_120() {
    let mut world = World::new();
    let ids = world.extend_chain(&world.genesis_id(), 122, miner(1));
    for id in &ids[..120] {
        assert_eq!(
            world.store.get(id).unwrap().header().share_difficulty,
            5_000
        );
    }
    // Share 121 is the first with a computed difficulty. Shares ten seconds
    // apart at 5,000 give 4,950, as the reference vector `steady_5000` shows.
    let share_121 = world.store.get(&ids[120]).unwrap();
    assert_eq!(share_121.height(), 121);
    assert_eq!(share_121.header().share_difficulty, 4_950);
}

#[test]
fn the_window_is_the_last_121_shares_oldest_first() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let ids = world.extend_chain(&genesis, 130, miner(1));

    // A young chain: every share from the genesis share on.
    let young = difficulty_window(&world.store, &world.store.get(&ids[4]).unwrap());
    assert_eq!(young.len(), 6);
    assert_eq!(
        young[0],
        WindowEntry {
            timestamp: START,
            difficulty: 0
        }
    );
    assert_eq!(young[5].timestamp, START + 50);

    // A full window that still starts at the genesis share.
    let first_full = difficulty_window(&world.store, &world.store.get(&ids[119]).unwrap());
    assert_eq!(first_full.len(), 121);
    assert_eq!(first_full[0].timestamp, START);

    // Later windows slide.
    let tip = world.store.get(&ids[129]).unwrap();
    let window = difficulty_window(&world.store, &tip);
    assert_eq!(window.len(), 121);
    assert_eq!(window[0].timestamp, START + 100);
    assert_eq!(window[120].timestamp, START + 1_300);
    assert_eq!(window[120].difficulty, tip.header().share_difficulty);
    assert_eq!(
        share_difficulty_after(&world.store, &tip),
        next_share_difficulty(&window)
    );
}

#[test]
fn uncles_are_not_part_of_the_difficulty_window() {
    // Two worlds with the same main chain. In the second, shares include
    // uncles with other timestamps. The required difficulty is the same.
    let mut plain = World::new();
    let mut with_uncles = World::new();
    let mut plain_tip = plain.genesis_id();
    let mut uncle_tip = with_uncles.genesis_id();
    for step in 0..130 {
        plain_tip = plain.extend(&plain_tip, miner(1));
        let parent = with_uncles.store.get(&uncle_tip).unwrap();
        let uncles = choose_uncles(&with_uncles.store, &parent).ids().to_vec();
        let next = with_uncles.extend_with_uncles(&uncle_tip, miner(1), uncles);
        if step % 3 == 0 {
            // A late sibling of the new share, for the next share to include.
            let sibling = with_uncles.child_of(&uncle_tip, miner(9), START + 10 * step + 17);
            with_uncles.add(&sibling);
        }
        uncle_tip = next;
    }
    let included: usize = with_uncles
        .store
        .chain_from(&uncle_tip)
        .map(|share| share.header().uncles.ids().len())
        .sum();
    assert!(included > 30, "only {included} uncles were included");
    assert_eq!(
        share_difficulty_after(&plain.store, &plain.store.get(&plain_tip).unwrap()),
        share_difficulty_after(
            &with_uncles.store,
            &with_uncles.store.get(&uncle_tip).unwrap()
        )
    );
    assert_eq!(
        median_timestamp_after(&plain.store, &plain.store.get(&plain_tip).unwrap()),
        median_timestamp_after(
            &with_uncles.store,
            &with_uncles.store.get(&uncle_tip).unwrap()
        )
    );
}

#[test]
fn faster_shares_raise_the_difficulty_and_slower_ones_lower_it() {
    let difficulty_at_spacing = |spacing: u64| {
        let mut world = World::new();
        let mut tip = world.genesis_id();
        for step in 1..=121u64 {
            let share = world.child_of(&tip, miner(1), START + step * spacing);
            tip = world.add(&share);
        }
        world.store.get(&tip).unwrap().header().share_difficulty
    };
    let on_target = difficulty_at_spacing(10);
    assert_eq!(on_target, 4_950);
    assert!(difficulty_at_spacing(5) > on_target * 3 / 2);
    assert!(difficulty_at_spacing(20) < on_target * 2 / 3);
}

// --- The timestamp window -------------------------------------------------------------

#[test]
fn the_median_is_the_middle_timestamp_in_sorted_order() {
    assert_eq!(median(&[7]), 7);
    assert_eq!(median(&[9, 1, 5]), 5);
    assert_eq!(median(&[3, 3, 3, 3, 3]), 3);
    assert_eq!(median(&[11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1]), 6);
    // An even count takes the later of the two middle ones.
    assert_eq!(median(&[1, 2]), 2);
    assert_eq!(median(&[4, 1, 3, 2]), 3);
}

#[test]
fn the_timestamp_window_is_the_last_11_shares() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let ids = world.extend_chain(&genesis, 20, miner(1));

    let young = recent_timestamps(&world.store, &world.store.get(&ids[2]).unwrap());
    assert_eq!(young, vec![START + 30, START + 20, START + 10, START]);

    let tip = world.store.get(&ids[19]).unwrap();
    let recent = recent_timestamps(&world.store, &tip);
    assert_eq!(recent.len(), 11);
    assert_eq!(recent[0], START + 200);
    assert_eq!(recent[10], START + 100);
    assert_eq!(median_timestamp_after(&world.store, &tip), START + 150);
}

#[test]
fn timestamps_out_of_order_move_the_median_only_when_they_are_many() {
    let mut world = World::new();
    let mut tip = world.genesis_id();
    for step in 1..=11u64 {
        let share = world.child_of(&tip, miner(1), START + step * 10);
        tip = world.add(&share);
    }
    // The median of shares 1 to 11 is START + 60. A share may go back to
    // START + 61.
    let back = world.child_of(&tip, miner(1), START + 61);
    tip = world.add(&back);
    // The window is now shares 2 to 12, with timestamps 20 to 110 and 61. The
    // median is the sixth of eleven in order: 20, 30, 40, 50, 60, 61.
    assert_eq!(
        median_timestamp_after(&world.store, &world.store.get(&tip).unwrap()),
        START + 61
    );
}

proptest! {
    /// The median is in the list, and half of the list lies on each side.
    #[test]
    fn the_median_splits_the_list(timestamps in prop::collection::vec(0u64..1_000, 1..12)) {
        let median = median(&timestamps);
        prop_assert!(timestamps.contains(&median));
        let below = timestamps.iter().filter(|&&t| t < median).count();
        let above = timestamps.iter().filter(|&&t| t > median).count();
        prop_assert!(below <= timestamps.len() / 2);
        prop_assert!(above <= (timestamps.len() - 1) / 2);
    }
}
