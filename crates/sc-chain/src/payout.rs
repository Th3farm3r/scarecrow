//! Dividing a block's miner pool among the miners of the payout window.

use std::collections::BTreeMap;
use std::fmt;

use sc_primitives::{Address, Wisps};
use sc_sharechain::Weights;

/// Why a miner pool could not be divided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayoutError {
    /// The weights add up past the 128-bit limit, or the pool times a weight
    /// does. Both need a share difficulty that no real chain reaches.
    Overflow,
}

impl fmt::Display for PayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "payout arithmetic passes the 128-bit limit")
    }
}

impl std::error::Error for PayoutError {}

/// What becomes of a block's miner pool.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Payouts {
    /// What each miner receives, in address order. One who receives nothing
    /// is left out.
    pub miners: Vec<(Address, Wisps)>,
    /// What nobody receives. These coins never come into being, so the
    /// supply stays below what the rewards add up to (DECISIONS.md, Q177).
    pub burned: Wisps,
}

/// Divides `miner_pool` among the miners of a payout window.
///
/// - Each miner receives the pool times their weight divided by the total
///   weight, rounded down, computed in 128-bit integers.
/// - The burned weight counts in the total, and its part of the pool, rounded
///   down as well, goes to nobody.
/// - Rounding dust goes to `block_miner`, the miner of the block's own share.
/// - If the window is empty, `block_miner` receives the whole pool.
///
/// The payouts and what is burned add up to the pool exactly.
pub fn divide_miner_pool(
    miner_pool: Wisps,
    weights: &Weights,
    block_miner: Address,
) -> Result<Payouts, PayoutError> {
    let total_weight = weights.total().ok_or(PayoutError::Overflow)?;
    // A total weight of zero is an empty window. Nobody's part is anything
    // then, and the block's miner receives the whole pool below.
    let part_of = |weight: u128| -> Result<Wisps, PayoutError> {
        let product = u128::from(miner_pool)
            .checked_mul(weight)
            .ok_or(PayoutError::Overflow)?;
        let part = product.checked_div(total_weight).unwrap_or(0);
        Ok(Wisps::try_from(part).expect("a part of the pool is no more than the pool"))
    };

    let mut payouts: BTreeMap<Address, Wisps> = BTreeMap::new();
    let mut paid: Wisps = 0;
    for (miner, weight) in &weights.miners {
        let part = part_of(*weight)?;
        if part > 0 {
            payouts.insert(*miner, part);
        }
        // The parts are rounded down, so together they stay within the pool.
        paid += part;
    }

    let burned = part_of(weights.burned)?;
    let dust = miner_pool - paid - burned;
    if dust > 0 {
        *payouts.entry(block_miner).or_insert(0) += dust;
    }
    Ok(Payouts {
        miners: payouts.into_iter().collect(),
        burned,
    })
}
