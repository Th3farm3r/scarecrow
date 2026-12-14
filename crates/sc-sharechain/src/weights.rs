//! Each miner's weight over a window of shares.
//!
//! A share gives its miner a weight equal to its `share_difficulty`. An
//! uncle gives 80% of its difficulty to its own miner and the other 20% to
//! the miner of the share that included it.

use std::collections::BTreeMap;
use std::fmt;

use sc_primitives::constants::{PAYOUT_WINDOW_SHARES, UNCLE_WEIGHT_PERCENT};
use sc_primitives::{Address, Hash256, ShareHeader};

use crate::store::ShareStore;

/// Why the weights of a window could not be added up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeightError {
    /// The window names a share the store does not hold.
    ShareUnknown(Hash256),
    /// A weight would pass the 128-bit limit.
    WeightOverflows,
}

impl fmt::Display for WeightError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WeightError::ShareUnknown(id) => write!(f, "share {id} is not known"),
            WeightError::WeightOverflows => write!(f, "a weight passes the 128-bit limit"),
        }
    }
}

impl std::error::Error for WeightError {}

/// Splits an uncle's difficulty into the weight of its own miner, which is
/// 80% rounded down, and the weight of the miner that included it, which is
/// the rest. The two always add up to the difficulty.
pub fn uncle_weight_split(difficulty: u128) -> (u128, u128) {
    // 80% of (100 q + r) is 80 q plus 80% of r. Written this way, nothing
    // can pass the 128-bit limit.
    let own =
        (difficulty / 100) * UNCLE_WEIGHT_PERCENT + (difficulty % 100) * UNCLE_WEIGHT_PERCENT / 100;
    (own, difficulty - own)
}

/// Each miner's total weight over a window of shares.
///
/// The window is the share `last` and its direct ancestors, `max_shares` of
/// them at most, and fewer where the chain is shorter. The uncles of those
/// shares are counted on top. The genesis share has a difficulty of zero and
/// so carries no weight.
///
/// The result is in address order. A miner with no weight is not in it.
pub fn miner_weights(
    store: &ShareStore,
    last: &Hash256,
    max_shares: u64,
) -> Result<BTreeMap<Address, u128>, WeightError> {
    if !store.contains(last) {
        return Err(WeightError::ShareUnknown(*last));
    }
    let mut weights: BTreeMap<Address, u128> = BTreeMap::new();
    let mut add = |miner: Address, weight: u128| -> Result<(), WeightError> {
        if weight == 0 {
            return Ok(());
        }
        let total = weights.entry(miner).or_insert(0);
        *total = total
            .checked_add(weight)
            .ok_or(WeightError::WeightOverflows)?;
        Ok(())
    };

    let window = store
        .chain_from(last)
        .take(usize::try_from(max_shares).unwrap_or(usize::MAX));
    for share in window {
        let header = share.header();
        add(header.miner, header.share_difficulty)?;
        for uncle_id in header.uncles.ids() {
            let uncle = store
                .get(uncle_id)
                .ok_or(WeightError::ShareUnknown(*uncle_id))?;
            let (own, includer) = uncle_weight_split(uncle.header().share_difficulty);
            add(uncle.header().miner, own)?;
            add(header.miner, includer)?;
        }
    }
    Ok(weights)
}

/// The weights that divide a block's miner pool: the payout window is the
/// 2,160 direct ancestors that end at the parent of the block's own share,
/// with their uncles on top.
pub fn payout_window_weights(
    store: &ShareStore,
    block_share: &ShareHeader,
) -> Result<BTreeMap<Address, u128>, WeightError> {
    miner_weights(store, &block_share.prev_share, PAYOUT_WINDOW_SHARES)
}
