//! Reward amounts, the fee split and the lock schedule, against the vectors
//! in the specification.

use proptest::prelude::*;
use sc_chain::emission::{BlockRewards, block_reward, block_rewards, fee_treasury, treasury_cut};
use sc_chain::lock_schedule::{bucket_day, day_maturing_at, maturity_height};
use sc_primitives::constants::FULL_BLOCK_REWARD;

#[test]
fn reward_vectors_match_the_specification() {
    // Height, reward, treasury cut, miner pool before fees.
    let vectors: [(u64, u64, u64, u64); 5] = [
        (0, 0, 0, 0),
        (1, 46_296, 4_629, 41_667),
        (10_800, 500_000_000, 50_000_000, 450_000_000),
        (21_600, 1_000_000_000, 100_000_000, 900_000_000),
        (21_601, 1_000_000_000, 100_000_000, 900_000_000),
    ];
    for (height, reward, cut, miner_pool) in vectors {
        assert_eq!(block_reward(height), reward, "reward at height {height}");
        assert_eq!(treasury_cut(reward), cut, "treasury cut at height {height}");
        assert_eq!(
            block_rewards(height, 0),
            BlockRewards {
                reward,
                treasury: cut,
                miner_pool,
            },
            "payouts at height {height}"
        );
    }
}

#[test]
fn fee_split_vector_matches_the_specification() {
    assert_eq!(fee_treasury(260_001), 130_000);
    let rewards = block_rewards(0, 260_001);
    assert_eq!(rewards.treasury, 130_000);
    assert_eq!(rewards.miner_pool, 130_001);
}

#[test]
fn reward_and_fees_combine() {
    let rewards = block_rewards(21_600, 260_001);
    assert_eq!(rewards.reward, 1_000_000_000);
    assert_eq!(rewards.treasury, 100_000_000 + 130_000);
    assert_eq!(rewards.miner_pool, 900_000_000 + 130_001);
}

#[test]
fn the_reward_never_passes_the_full_reward() {
    assert_eq!(block_reward(21_599), 999_953_703);
    assert_eq!(block_reward(u64::MAX), FULL_BLOCK_REWARD);
}

#[test]
fn the_largest_possible_fees_do_not_overflow() {
    let rewards = block_rewards(21_600, u64::MAX);
    assert_eq!(rewards.treasury, 100_000_000 + u64::MAX / 2);
    assert_eq!(rewards.miner_pool, 900_000_000 + u64::MAX / 2 + 1);
}

#[test]
fn lock_vectors_match_the_specification() {
    // A reward credited at height 719 matures at height 5,760.
    assert_eq!(bucket_day(719), 0);
    assert_eq!(maturity_height(bucket_day(719)), 5_760);
    // One credited at height 720 matures at height 6,480.
    assert_eq!(bucket_day(720), 1);
    assert_eq!(maturity_height(bucket_day(720)), 6_480);
}

#[test]
fn one_day_matures_at_each_multiple_of_720_from_5760() {
    assert_eq!(day_maturing_at(0), None);
    assert_eq!(day_maturing_at(720), None);
    assert_eq!(day_maturing_at(5_040), None);
    assert_eq!(day_maturing_at(5_759), None);
    assert_eq!(day_maturing_at(5_760), Some(0));
    assert_eq!(day_maturing_at(5_761), None);
    assert_eq!(day_maturing_at(6_480), Some(1));
}

#[test]
fn the_lock_schedule_does_not_wrap() {
    assert_eq!(bucket_day(u64::MAX), u64::MAX / 720);
    assert_eq!(maturity_height(u64::MAX), u64::MAX);
}

proptest! {
    /// Whatever the height and the fees, the treasury's amount and the miner
    /// pool add up to the reward plus the fees: the split loses nothing.
    #[test]
    fn the_split_loses_and_makes_nothing(height in any::<u64>(), fees in any::<u64>()) {
        let rewards = block_rewards(height, fees);
        prop_assert_eq!(
            u128::from(rewards.treasury) + u128::from(rewards.miner_pool),
            u128::from(rewards.reward) + u128::from(fees)
        );
    }

    /// Every reward waits at least 7 days of blocks and at most 8.
    #[test]
    fn every_reward_waits_at_least_seven_days(height in 0u64..10_000_000) {
        let matures = maturity_height(bucket_day(height));
        prop_assert!(matures - height > 7 * 720);
        prop_assert!(matures - height <= 8 * 720);
        prop_assert_eq!(day_maturing_at(matures), Some(bucket_day(height)));
    }
}
