//! Share pruning.
//!
//! Shares on the best share chain are kept for good, and so is what they
//! rest on: their uncles, the branches that lead to those, and the uncles of
//! these in turn. Every other share is pruned once it is older than 7 days.
//!
//! "Older" is measured against the timestamp of the best block, not the
//! node's clock, so pruning reads no clock. A share leaves the store only
//! with all its descendants, so every share that stays still has its
//! ancestors. Pruning is not part of consensus: it decides only what this
//! node remembers.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use sc_primitives::Hash256;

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
    /// The time, height and ID of all of these. A share that is removed
    /// can't be asked for them afterwards.
    pub settled: Vec<(u64, u64, Hash256)>,
}

impl Retention {
    /// The shares that are undecided, as (timestamp, ID): what a node wrote
    /// down before it stopped.
    pub fn of(undecided: impl IntoIterator<Item = (u64, Hash256)>) -> Retention {
        Retention {
            unsettled: undecided.into_iter().collect(),
        }
    }

    /// Every share in the store but the genesis share is undecided. The
    /// shares kept for good are found by the first pass.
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
    /// at `best_share`, is an uncle of a share on it, or if a share kept for
    /// good is its child or lists it as an uncle. An uncle across a lost
    /// block has a branch of its own below it, and a node that syncs later
    /// needs all of that to check the share that lists it (DECISIONS.md,
    /// Q177).
    ///
    /// Otherwise it is removed, unless it has a child that stays, or a share
    /// that stays lists it as an uncle: then it waits for a later pass. A
    /// share that stays keeps its uncles, because a payout window that holds
    /// it counts them (Q150).
    pub fn plan(&self, store: &ShareStore, best_share: &Hash256, cutoff: u64) -> PrunePlan {
        // Their IDs alone: after an update there may be every share there is.
        let mut candidates: BTreeMap<u64, Vec<Hash256>> = BTreeMap::new();
        for (_, id) in self.unsettled.range(..(cutoff, Hash256::ZERO)) {
            if let Some(share) = store.get(id) {
                candidates.entry(share.height()).or_default().push(*id);
            }
        }
        let (Some((&lowest, _)), Some((&highest, _))) =
            (candidates.first_key_value(), candidates.last_key_value())
        else {
            return PrunePlan::default();
        };

        // The best chain beside the candidates, and the uncles its shares
        // list. A share that lists a candidate is a few shares above it, and
        // one that lists that share a few more. Nothing further up says
        // anything about a candidate, and the 7 days of shares there need no
        // visit (Q171).
        let reach = |height: u64| store.rule_heights().max_lister_distance(height);
        let above = highest.saturating_add(reach(highest));
        let above = above.saturating_add(reach(above));
        let from = on_best_chain_at_or_above(store, best_share, above);
        let mut kept_for_good: BTreeSet<Hash256> = BTreeSet::new();
        for share in store
            .chain_from(&from)
            .take_while(|share| share.height() >= lowest)
        {
            kept_for_good.insert(*share.id());
            kept_for_good.extend(share.header().uncles.ids().iter().copied());
        }

        let mut plan = PrunePlan::default();
        // Highest first, so that a share's children, and the shares that
        // list it, are decided before it.
        let mut removed: BTreeSet<Hash256> = BTreeSet::new();
        for (&height, ids) in candidates.iter().rev() {
            // The shares above that may list one at this height.
            let above: Vec<Arc<StoredShare>> = (1..=reach(height))
                .filter_map(|depth| height.checked_add(depth))
                .flat_map(|height| store.ids_at_height(height).as_slice().to_vec())
                .filter_map(|id| store.get(&id))
                .collect();
            for id in ids {
                let Some(share) = store.get(id) else {
                    continue;
                };
                // Its children, and the shares that list it.
                let rest_on_it: Vec<&Hash256> = above
                    .iter()
                    .filter(|other| {
                        other.header().prev_share == *id || other.header().uncles.ids().contains(id)
                    })
                    .map(|other| other.id())
                    .collect();
                let settled = (share.header().timestamp, height, *id);
                // A share decided in an earlier pass and still here is kept
                // for good.
                let is_settled = |id: &Hash256| {
                    store.get(id).is_some_and(|other| {
                        !self.unsettled.contains(&(other.header().timestamp, *id))
                    })
                };
                if kept_for_good.contains(id)
                    || rest_on_it
                        .iter()
                        .any(|id| kept_for_good.contains(*id) || is_settled(id))
                {
                    kept_for_good.insert(*id);
                    plan.keep.push(*id);
                    plan.settled.push(settled);
                } else if rest_on_it.iter().all(|id| removed.contains(*id)) {
                    removed.insert(*id);
                    plan.remove.push(*id);
                    plan.settled.push(settled);
                }
            }
        }
        plan
    }

    /// Whether a share is kept for good by the passes so far, or by `plan`.
    pub fn is_kept(&self, share: &StoredShare, plan: &PrunePlan) -> bool {
        plan.keep.contains(share.id())
            || !self
                .unsettled
                .contains(&(share.header().timestamp, *share.id()))
    }

    /// Carries out a plan on the store and on this record of undecided
    /// shares. Where the store has a disk, the caller has removed the shares
    /// there first.
    pub fn apply(&mut self, store: &mut ShareStore, plan: &PrunePlan) {
        let removed: BTreeSet<&Hash256> = plan.remove.iter().collect();
        for (timestamp, height, id) in &plan.settled {
            self.unsettled.remove(&(*timestamp, *id));
            if removed.contains(id) {
                store.remove(id, *height);
            }
        }
    }
}

/// A share on the chain that ends at `tip`, at `height` or as little above it
/// as can be told without a walk, or `tip` itself.
///
/// The store holds every ancestor of its shares. So where it holds one share
/// at a height, that share is on every chain that reaches higher.
fn on_best_chain_at_or_above(store: &ShareStore, tip: &Hash256, height: u64) -> Hash256 {
    let top = store.get(tip).map_or(0, |share| share.height());
    (height..top)
        .find_map(|height| match store.ids_at_height(height).as_slice() {
            [only] => Some(*only),
            _ => None,
        })
        .unwrap_or(*tip)
}
