//! What pruning keeps and removes, against a second statement of the rule
//! that looks at the whole best chain (DECISIONS.md, Q171).

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{START, World, miner};
use proptest::prelude::*;
use sc_primitives::{Hash256, RuleHeights};
use sc_sharechain::uncles::choose_uncles;
use sc_sharechain::{Retention, ShareStore};

/// The shares a pass should keep for good and remove, worked out from every
/// share there is. `kept` are those that earlier passes kept.
fn expected(
    store: &ShareStore,
    undecided: &BTreeSet<Hash256>,
    kept: &BTreeSet<Hash256>,
    best: &Hash256,
    cutoff: u64,
) -> (BTreeSet<Hash256>, BTreeSet<Hash256>) {
    let mut good = kept.clone();
    for share in store.chain_from(best) {
        good.insert(*share.id());
        good.extend(share.header().uncles.ids());
    }
    let mut old: BTreeMap<u64, Vec<Hash256>> = BTreeMap::new();
    for id in undecided {
        let share = store.get(id).unwrap();
        if share.header().timestamp < cutoff {
            old.entry(share.height()).or_default().push(*id);
        }
    }
    let (mut keep, mut remove) = (BTreeSet::new(), BTreeSet::new());
    for id in old.into_values().rev().flatten() {
        let rest_on_it: Vec<Hash256> = store
            .iter()
            .filter(|share| {
                share.header().prev_share == id || share.header().uncles.ids().contains(&id)
            })
            .map(|share| *share.id())
            .collect();
        if good.contains(&id) || rest_on_it.iter().any(|one| good.contains(one)) {
            good.insert(id);
            keep.insert(id);
        } else if rest_on_it.iter().all(|one| remove.contains(one)) {
            remove.insert(id);
        }
    }
    (keep, remove)
}

/// Whoever syncs later needs all of this for a share that is kept: its
/// parent, its uncles, and the same of those.
fn check_what_is_kept(store: &ShareStore, kept: &BTreeSet<Hash256>) {
    for id in kept.iter().filter(|id| *id != store.genesis_id()) {
        let share = store.get(id).expect("what is kept is here");
        let header = share.header();
        assert!(store.contains(&header.prev_share));
        assert!(
            header
                .uncles
                .ids()
                .iter()
                .all(|uncle| store.contains(uncle))
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Each step adds a share on one of the newest ones, with or without
    /// uncles, and now and then the old ones are decided on. The rules change
    /// at one of the first 60 shares, or never. Some shares are blocks, so
    /// that uncles across a lost block come up.
    #[test]
    fn a_pass_decides_as_a_look_at_the_whole_chain_does(
        deep_uncles in prop::option::of(0u64..60),
        steps in prop::collection::vec(
            (0usize..6, any::<bool>(), 0u8..8, 1u64..60, 0u8..4),
            1..150,
        )
    ) {
        let heights = RuleHeights { deep_uncles: deep_uncles.map(|from| from + 1) };
        let mut world = World::with_rule_heights(heights);
        let mut retention = Retention::default();
        let mut undecided = BTreeSet::new();
        let mut kept = BTreeSet::from([world.genesis_id()]);
        let mut added = vec![world.genesis_id()];
        let mut best_block = world.genesis_id();
        for (number, (back, with_uncles, pass, keep_for, luck)) in steps.into_iter().enumerate() {
            let parent = added[added.len() - 1 - back.min(added.len() - 1)];
            // Pruning removed it: a share needs its parent.
            if !world.store.contains(&parent) {
                continue;
            }
            let on = world.store.get(&parent).unwrap();
            let uncles = if with_uncles {
                choose_uncles(&world.store, &on).ids().to_vec()
            } else {
                Vec::new()
            };
            let timestamp = on.header().timestamp + 10;
            let mut share =
                world.child_with_uncles(&parent, miner(1 + number as u8 % 4), timestamp, uncles);
            let id = if luck == 0 {
                World::make_block(&mut share);
                let id = world.add_block(&share);
                let height = |world: &World, block: &Hash256| world.blocks.0[block].height;
                if height(&world, &id) > height(&world, &best_block) {
                    best_block = id;
                }
                id
            } else {
                world.add(&share)
            };
            retention.note(&world.store.get(&id).unwrap());
            undecided.insert(id);
            added.push(id);
            if pass != 0 {
                continue;
            }
            let best = *world.store.heaviest_chain_through(&best_block).unwrap().id();
            let newest = world.store.get(&best).unwrap().header().timestamp;
            let cutoff = newest.saturating_sub(10 * keep_for).max(START);
            let plan = retention.plan(&world.store, &best, cutoff);
            let (keep, remove) = expected(&world.store, &undecided, &kept, &best, cutoff);
            prop_assert_eq!(plan.keep.iter().copied().collect::<BTreeSet<_>>(), keep);
            prop_assert_eq!(plan.remove.iter().copied().collect::<BTreeSet<_>>(), remove);
            for id in plan.keep.iter().chain(&plan.remove) {
                undecided.remove(id);
            }
            kept.extend(&plan.keep);
            retention.apply(&mut world.store, &plan);
            prop_assert_eq!(retention.undecided(), undecided.len());
            check_what_is_kept(&world.store, &kept);
        }
    }
}
