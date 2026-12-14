//! The recent shares that the difficulty rule and the timestamp rule read.
//!
//! Both rules look at a share's direct ancestors only. Uncles are not part
//! of either window.

use sc_pow::difficulty::{DifficultyError, SHARE_PARAMS, WindowEntry, next_share_difficulty};
use sc_primitives::constants::TIMESTAMP_MEDIAN_WINDOW;

use crate::store::{ShareStore, StoredShare};

/// The difficulty window that ends at `tip`: the last 121 shares of its
/// chain, or every share from the genesis share on while the chain is
/// shorter. Oldest first.
pub fn difficulty_window(store: &ShareStore, tip: &StoredShare) -> Vec<WindowEntry> {
    let full = SHARE_PARAMS.window as usize + 1;
    let mut window: Vec<WindowEntry> = store
        .chain_from(tip.id())
        .take(full)
        .map(|share| WindowEntry {
            timestamp: share.header().timestamp,
            difficulty: share.header().share_difficulty,
        })
        .collect();
    window.reverse();
    window
}

/// The share difficulty required of a child of `parent`: the LWMA-1 result
/// for the parent.
pub fn share_difficulty_after(
    store: &ShareStore,
    parent: &StoredShare,
) -> Result<u128, DifficultyError> {
    next_share_difficulty(&difficulty_window(store, parent))
}

/// The timestamps of the last 11 shares of the chain that ends at `tip`, or
/// of every share while the chain is shorter.
pub fn recent_timestamps(store: &ShareStore, tip: &StoredShare) -> Vec<u64> {
    store
        .chain_from(tip.id())
        .take(TIMESTAMP_MEDIAN_WINDOW)
        .map(|share| share.header().timestamp)
        .collect()
}

/// The median of a list of timestamps: the middle one in sorted order, and
/// the later of the two middle ones when the count is even. The list is not
/// empty.
pub fn median(timestamps: &[u64]) -> u64 {
    let mut sorted = timestamps.to_vec();
    sorted.sort_unstable();
    sorted[sorted.len() / 2]
}

/// The median the timestamp rule compares a child of `parent` with.
pub fn median_timestamp_after(store: &ShareStore, parent: &StoredShare) -> u64 {
    median(&recent_timestamps(store, parent))
}
