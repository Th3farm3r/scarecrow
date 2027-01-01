//! Which shares can be uncles of a new one, and which of them it includes.

use std::collections::BTreeSet;

use sc_primitives::constants::{MAX_UNCLE_BRANCH, MAX_UNCLE_DEPTH, MAX_UNCLES};
use sc_primitives::{Hash256, Uncles};

use crate::error::ShareError;
use crate::store::{ShareStore, StoredShare};

/// Whether the first rules allow `uncle` beside the chain of a share at
/// `height` whose parent is `parent`: 1 to 3 below it, and a child of its
/// chain. That it isn't an ancestor, or included already, is up to the caller.
///
/// Such an uncle pays 20% to who lists it, for good. The 20% of every other
/// one is burned (DECISIONS.md, Q177).
pub fn is_beside(
    store: &ShareStore,
    uncle: &StoredShare,
    parent: &StoredShare,
    height: u64,
) -> bool {
    let depth = height.checked_sub(uncle.height());
    matches!(depth, Some(depth) if (1..=MAX_UNCLE_DEPTH).contains(&depth))
        && store.is_on_chain_of(&uncle.header().prev_share, parent.id())
}

/// Whether the branch of `uncle` lost to a block of the chain of a share on
/// `parent`: that chain has a block above the point where the branch left it
/// (Q177).
///
/// The branch leaves it at most [`MAX_UNCLE_BRANCH`] shares below the share.
/// Without that limit, a share of a fork from long ago could be an uncle:
/// other nodes don't take such a fork (Q176) or have pruned it, and could
/// never check the share that lists it. It also bounds this walk.
pub fn lost_to_a_block(
    store: &ShareStore,
    uncle: &StoredShare,
    parent: &StoredShare,
) -> Result<(), ShareError> {
    let too_long = ShareError::UncleBranchTooLong(*uncle.id());
    let lowest = parent.height().saturating_add(1);
    let lowest = lowest.saturating_sub(MAX_UNCLE_BRANCH);
    let mut on_chain = store
        .ancestor_at_height(parent.id(), uncle.height())
        .ok_or(ShareError::UncleBranchDidNotLose(*uncle.id()))?;
    let mut on_branch = store
        .get(uncle.id())
        .ok_or(ShareError::UncleUnknown(*uncle.id()))?;
    while on_branch.id() != on_chain.id() {
        if on_branch.height() <= lowest {
            return Err(too_long);
        }
        (on_branch, on_chain) = match (store.parent(&on_branch), store.parent(&on_chain)) {
            (Some(on_branch), Some(on_chain)) => (on_branch, on_chain),
            _ => return Err(too_long),
        };
    }
    let newest_block = store.get(parent.newest_block());
    if newest_block.is_some_and(|block| block.height() > on_chain.height()) {
        Ok(())
    } else {
        Err(ShareError::UncleBranchDidNotLose(*uncle.id()))
    }
}

/// The uncles a child of `parent` should include: up to 3 shares that the
/// uncle rule allows.
///
/// A share one, two or three below the child is allowed when its parent is
/// an ancestor of the child, and it is neither an ancestor of the child nor
/// already an uncle of one. Once uncles across a lost block count, so is one
/// up to 36 below whose branch lost to a block of this chain (Q177). The
/// lowest shares come first, because they are the nearest to falling out of
/// range, and within a height the one this node received first.
///
/// This is the miner's choice, not a consensus rule. Any list that passes
/// the share rules is valid. Listing uncles across a lost block earns the
/// miner nothing, and costs it nothing that can be measured: that every node
/// does it by default is what gives erased work back.
pub fn choose_uncles(store: &ShareStore, parent: &StoredShare) -> Uncles {
    let child_height = parent.height().saturating_add(1);
    let heights = store.rule_heights();
    let across_lost_blocks = heights.has_deep_uncles(child_height);
    let lowest = child_height.saturating_sub(heights.max_uncle_depth(child_height));

    // The chain beside them, and the uncles it includes already: only a
    // share above an uncle can include it.
    let mut taken: BTreeSet<Hash256> = BTreeSet::new();
    for share in store
        .chain_from(parent.id())
        .take_while(|share| share.height() >= lowest)
    {
        taken.insert(*share.id());
        taken.extend(share.header().uncles.ids());
    }

    let mut chosen: Vec<Hash256> = Vec::new();
    for height in lowest..child_height {
        for id in store.ids_at_height(height).as_slice() {
            if chosen.len() == MAX_UNCLES {
                break;
            }
            if taken.contains(id) {
                continue;
            }
            let is_allowed = store.get(id).is_some_and(|share| {
                is_beside(store, &share, parent, child_height)
                    || (across_lost_blocks && lost_to_a_block(store, &share, parent).is_ok())
            });
            if is_allowed {
                chosen.push(*id);
            }
        }
    }
    Uncles::new(chosen).expect("at most three uncles are chosen")
}
