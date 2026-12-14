//! Dividing a block's miner pool among the miners of the payout window.

use std::collections::BTreeMap;
use std::fmt;

use sc_primitives::{Address, Wisps};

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

/// Divides `miner_pool` among the miners of a payout window.
///
/// - Each miner receives the pool times their weight divided by the total
///   weight, rounded down, computed in 128-bit integers.
/// - Rounding dust goes to `block_miner`, the miner of the block's own share.
/// - If the window is empty, `block_miner` receives the whole pool.
///
/// The payouts add up to the pool exactly. They are in address order, and a
/// miner who receives nothing is left out.
pub fn divide_miner_pool(
    miner_pool: Wisps,
    weights: &BTreeMap<Address, u128>,
    block_miner: Address,
) -> Result<Vec<(Address, Wisps)>, PayoutError> {
    let mut total_weight: u128 = 0;
    for weight in weights.values() {
        total_weight = total_weight
            .checked_add(*weight)
            .ok_or(PayoutError::Overflow)?;
    }

    let mut payouts: BTreeMap<Address, Wisps> = BTreeMap::new();
    let mut paid: Wisps = 0;
    for (miner, weight) in weights {
        let product = u128::from(miner_pool)
            .checked_mul(*weight)
            .ok_or(PayoutError::Overflow)?;
        // A total weight of zero is an empty window. Nobody is paid here,
        // and the block's miner receives the whole pool below.
        let Some(part) = product.checked_div(total_weight) else {
            continue;
        };
        let part = Wisps::try_from(part).expect("a part of the pool is no more than the pool");
        if part > 0 {
            payouts.insert(*miner, part);
        }
        // The parts are rounded down, so together they stay within the pool.
        paid += part;
    }

    let dust = miner_pool - paid;
    if dust > 0 {
        *payouts.entry(block_miner).or_insert(0) += dust;
    }
    Ok(payouts.into_iter().collect())
}
