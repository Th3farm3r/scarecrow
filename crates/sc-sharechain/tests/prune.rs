//! What pruning keeps and removes, against a second statement of the rule
//! that looks at the whole best chain (DECISIONS.md, Q171).

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{START, World, miner};
use proptest::prelude::*;
use sc_primitives::Hash256;
use sc_sharechain::uncles::choose_uncles;
use sc_sharechain::{Retention, ShareStore};

/// The shares a pass should keep for good and remove, worked out from every
/// share there is.
fn expected(
    store: &ShareStore,
    undecided: &BTreeSet<Hash256>,
    best: &Hash256,
    cutoff: u64,
) -> (BTreeSet<Hash256>, BTreeSet<Hash256>) {
    let mut good: BTreeSet<Hash256> = BTreeSet::new();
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
        if good.contains(&id) {
            keep.insert(id);
        } else if store
            .iter()
            .filter(|share| {
                share.header().prev_share == id || share.header().uncles.ids().contains(&id)
            })
            .all(|needs_it| remove.contains(needs_it.id()))
        {
            remove.insert(id);
        }
    }
    (keep, remove)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Each step adds a share on one of the newest ones, with or without
    /// uncles, and now and then the old ones are decided on.
    #[test]
    fn a_pass_decides_as_a_look_at_the_whole_chain_does(
        steps in prop::collection::vec((0usize..6, any::<bool>(), 0u8..8, 1u64..40), 1..90)
    ) {
        let mut world = World::new();
        let mut retention = Retention::default();
        let mut undecided = BTreeSet::new();
        let mut added = vec![world.genesis_id()];
        for (number, (back, with_uncles, pass, kept)) in steps.into_iter().enumerate() {
            let parent = added[added.len() - 1 - back.min(added.len() - 1)];
            // Pruning removed it: a share needs its parent.
            if !world.store.contains(&parent) {
                continue;
            }
            let uncles = if with_uncles {
                choose_uncles(&world.store, world.store.get(&parent).unwrap()).ids().to_vec()
            } else {
                Vec::new()
            };
            let id = world.extend_with_uncles(&parent, miner(1 + number as u8 % 4), uncles);
            retention.note(world.store.get(&id).unwrap());
            undecided.insert(id);
            added.push(id);
            if pass != 0 {
                continue;
            }
            let genesis = world.genesis_id();
            let best = *world.store.heaviest_chain_through(&genesis).unwrap().id();
            let newest = world.store.get(&best).unwrap().header().timestamp;
            let cutoff = newest.saturating_sub(10 * kept).max(START);
            let plan = retention.plan(&world.store, &best, cutoff);
            let (keep, remove) = expected(&world.store, &undecided, &best, cutoff);
            prop_assert_eq!(plan.keep.iter().copied().collect::<BTreeSet<_>>(), keep);
            prop_assert_eq!(plan.remove.iter().copied().collect::<BTreeSet<_>>(), remove);
            for id in plan.keep.iter().chain(&plan.remove) {
                undecided.remove(id);
            }
            retention.apply(&mut world.store, &plan);
            prop_assert_eq!(retention.undecided(), undecided.len());
        }
    }
}
