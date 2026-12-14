//! Which uncles a new share can include.

use sc_primitives::constants::{MAX_UNCLE_DEPTH, MAX_UNCLES};
use sc_primitives::{Hash256, Uncles};

use crate::store::{ShareStore, StoredShare};

/// The uncles a child of `parent` should include: up to 3 shares that the
/// uncle rule allows.
///
/// A share one, two or three below the child is allowed when its parent is
/// an ancestor of the child, and it is neither an ancestor of the child nor
/// already an uncle of one. The lowest shares
/// come first, because they are the nearest to falling out of range, and
/// within a height the one this node received first.
///
/// This is the miner's choice, not a consensus rule. Any list that passes
/// the share rules is valid.
pub fn choose_uncles(store: &ShareStore, parent: &StoredShare) -> Uncles {
    let child_height = parent.height().saturating_add(1);
    let lowest = child_height.saturating_sub(MAX_UNCLE_DEPTH);
    let mut chosen: Vec<Hash256> = Vec::new();
    for height in lowest..child_height {
        for id in store.ids_at_height(height) {
            if chosen.len() == MAX_UNCLES {
                break;
            }
            let is_ancestor = store.is_on_chain_of(id, parent.id());
            let parent_is_ancestor = store
                .get(id)
                .is_some_and(|share| store.is_on_chain_of(&share.header().prev_share, parent.id()));
            let already_included = store
                .chain_from(parent.id())
                .take_while(|ancestor| ancestor.height() > height)
                .any(|ancestor| ancestor.header().uncles.ids().contains(id));
            if parent_is_ancestor && !is_ancestor && !already_included {
                chosen.push(*id);
            }
        }
    }
    Uncles::new(chosen).expect("at most three uncles are chosen")
}
