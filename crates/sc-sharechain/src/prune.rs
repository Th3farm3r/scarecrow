//! Share pruning.
//!
//! Shares on the best share chain, and their uncles, are kept for good.
//! Every other share is pruned once it is older than 7 days.
//!
//! "Older" is measured against the timestamp of the best block, not the
//! node's clock, so pruning reads no clock. A share leaves the store only
//! with all its descendants, so every share that stays still has its
//! ancestors. Pruning is not part of consensus: it decides only what this
//! node remembers.

use std::collections::{BTreeMap, BTreeSet};

use sc_primitives::Hash256;
use sc_primitives::constants::MAX_UNCLE_DEPTH;

use crate::store::{ShareStore, StoredShare};

/// The shares that pruning has not yet decided on, oldest first.
#[derive(Clone, Debug, Default)]
pub struct Retention {
    /// (timestamp, ID) of each share that is neither kept for good nor
    /// pruned yet.
    unsettled: BTreeSet<(u64, Hash256)>,
}

/// What one pruning pass decided.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrunePlan {
    /// Shares to remove, children before parents.
    pub remove: Vec<Hash256>,
    /// Shares that are kept for good from now on.
    pub keep: Vec<Hash256>,
}

impl Retention {
    /// Every share in the store but the genesis share is undecided. This is
    /// how a node starts after loading its shares: the shares kept for good
    /// are found again by the first pass.
    pub fn new(store: &ShareStore) -> Retention {
        Retention {
            unsettled: store
                .iter()
                .map(|share| (share.header().timestamp, *share.id()))
                .collect(),
        }
    }

    /// Notes a share the node has just added.
    pub fn note(&mut self, share: &StoredShare) {
        self.unsettled
            .insert((share.header().timestamp, *share.id()));
    }

    /// How many shares are undecided.
    pub fn undecided(&self) -> usize {
        self.unsettled.len()
    }

    /// Decides on every undecided share with a timestamp before `cutoff`.
    ///
    /// Such a share is kept for good if it is on the share chain that ends
    /// at `best_share`, or is an uncle of a share on it. Otherwise it is
    /// removed, unless it has a child that stays, or a share that stays lists
    /// it as an uncle: then it waits for a later pass. A share that stays
    /// keeps its uncles, because a payout window that holds it counts them
    /// (DECISIONS.md, Q150).
    pub fn plan(&self, store: &ShareStore, best_share: &Hash256, cutoff: u64) -> PrunePlan {
        let candidates: Vec<&StoredShare> = self
            .unsettled
            .range(..(cutoff, Hash256::ZERO))
            .filter_map(|(_, id)| store.get(id))
            .collect();
        let Some(lowest) = candidates.iter().map(|share| share.height()).min() else {
            return PrunePlan::default();
        };

        // The best chain down to the lowest candidate, and the uncles its
        // shares list. An uncle is below the share that lists it, so the
        // shares at or above `lowest` list every uncle at or above it.
        let mut kept_for_good: BTreeSet<Hash256> = BTreeSet::new();
        for share in store
            .chain_from(best_share)
            .take_while(|share| share.height() >= lowest)
        {
            kept_for_good.insert(*share.id());
            kept_for_good.extend(share.header().uncles.ids().iter().copied());
        }

        let mut plan = PrunePlan::default();
        // Highest first, so that a share's children are decided before it.
        let mut by_height: BTreeMap<u64, Vec<&StoredShare>> = BTreeMap::new();
        for share in candidates {
            by_height.entry(share.height()).or_default().push(share);
        }
        let mut removed: BTreeSet<Hash256> = BTreeSet::new();
        for shares in by_height.values().rev() {
            for share in shares {
                if kept_for_good.contains(share.id()) {
                    plan.keep.push(*share.id());
                    continue;
                }
                let every_child_goes = store
                    .children_of(share.id())
                    .iter()
                    .all(|child| removed.contains(child));
                // A share that lists it as an uncle is 1 to 3 higher, so it
                // was decided first.
                let every_lister_goes = (1..=MAX_UNCLE_DEPTH)
                    .filter_map(|depth| share.height().checked_add(depth))
                    .flat_map(|height| store.ids_at_height(height))
                    .filter(|id| {
                        store
                            .get(id)
                            .is_some_and(|other| other.header().uncles.ids().contains(share.id()))
                    })
                    .all(|lister| removed.contains(lister));
                if every_child_goes && every_lister_goes {
                    removed.insert(*share.id());
                    plan.remove.push(*share.id());
                }
            }
        }
        plan
    }

    /// Carries out a plan on the store and on this record of undecided
    /// shares.
    pub fn apply(&mut self, store: &mut ShareStore, plan: &PrunePlan) {
        for id in plan.keep.iter().chain(&plan.remove) {
            if let Some(share) = store.get(id) {
                self.unsettled.remove(&(share.header().timestamp, *id));
            }
        }
        for id in &plan.remove {
            store.remove(id);
        }
    }
}
