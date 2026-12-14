//! Reward amounts and the fee split. The runtime never computes any of this.

use sc_primitives::Wisps;
use sc_primitives::constants::{
    FULL_BLOCK_REWARD, REWARD_RAMP_BLOCKS, TREASURY_FEE_DIVISOR, TREASURY_REWARD_DIVISOR,
};

/// The reward of the block at `height`: the full reward times the smaller of
/// the height and 21,600, divided by 21,600, rounded down.
pub fn block_reward(height: u64) -> Wisps {
    let ramp_position = height.min(REWARD_RAMP_BLOCKS);
    let reward =
        u128::from(FULL_BLOCK_REWARD) * u128::from(ramp_position) / u128::from(REWARD_RAMP_BLOCKS);
    Wisps::try_from(reward).expect("the reward is never more than the full block reward")
}

/// The treasury's cut of a block reward: the reward divided by 10, rounded
/// down.
pub fn treasury_cut(reward: Wisps) -> Wisps {
    reward / TREASURY_REWARD_DIVISOR
}

/// The treasury's part of a block's total fees: half, rounded down.
pub fn fee_treasury(total_fees: Wisps) -> Wisps {
    total_fees / TREASURY_FEE_DIVISOR
}

/// What a block pays out, split between the treasury and the miners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockRewards {
    /// The newly issued reward of the block.
    pub reward: Wisps,
    /// Credited to the treasury with no lock: its cut of the reward plus its
    /// half of the fees.
    pub treasury: Wisps,
    /// Divided among the miners of the payout window and credited to the lock
    /// ledger: the rest of the reward plus the rest of the fees.
    pub miner_pool: Wisps,
}

/// The payouts of the block at `height` whose transactions pay `total_fees`.
///
/// Neither amount can pass the 64-bit limit: each holds at most the full
/// reward plus half of the fees, rounded up.
pub fn block_rewards(height: u64, total_fees: Wisps) -> BlockRewards {
    let reward = block_reward(height);
    let treasury_cut = treasury_cut(reward);
    let fee_treasury = fee_treasury(total_fees);
    let treasury = u128::from(treasury_cut) + u128::from(fee_treasury);
    let miner_pool = u128::from(reward - treasury_cut) + u128::from(total_fees - fee_treasury);
    BlockRewards {
        reward,
        treasury: Wisps::try_from(treasury).expect("a cut plus half the fees fits in 64 bits"),
        miner_pool: Wisps::try_from(miner_pool)
            .expect("a reward plus half the fees fits in 64 bits"),
    }
}
