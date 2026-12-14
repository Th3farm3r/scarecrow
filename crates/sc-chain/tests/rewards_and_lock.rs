//! Crediting rewards and releasing the lock ledger, on real state.

mod common;

use common::{alice, bob, carol, minimum_fee, sign, transfer_body};
use sc_chain::{
    NativeRuntime, RewardError, State, TransactionError, apply_transaction, credit_rewards,
    host_settings, release_matured_buckets,
};
use sc_crypto::treasury_address;
use sc_primitives::Network;
use sc_runtime::Rejection;

#[test]
fn the_genesis_block_credits_nothing() {
    let mut state = State::new();
    release_matured_buckets(&mut state, 0).unwrap();
    credit_rewards(&mut state, 0, 0, &[]).unwrap();
    assert_eq!(state, State::new());
}

#[test]
fn rewards_go_to_the_treasury_unlocked_and_to_miners_locked() {
    let mut state = State::new();
    // Height 1: reward 46,296, treasury cut 4,629, miner pool 41,667.
    credit_rewards(
        &mut state,
        1,
        0,
        &[(alice().address, 30_000), (bob().address, 11_667)],
    )
    .unwrap();

    assert_eq!(state.balance(&treasury_address()), 4_629);
    assert_eq!(state.balance(&alice().address), 0);
    assert_eq!(state.balance(&bob().address), 0);
    assert_eq!(state.locked(&alice().address, 0), 30_000);
    assert_eq!(state.locked(&bob().address, 0), 11_667);
    assert_eq!(state.total_balances() + state.total_locked(), 46_296);
}

#[test]
fn fees_are_split_between_the_treasury_and_the_miner_pool() {
    let mut state = State::new();
    // Height 0 has no reward, so only the fee split shows: 130,000 to the
    // treasury and 130,001 to the miners.
    credit_rewards(&mut state, 0, 260_001, &[(alice().address, 130_001)]).unwrap();
    assert_eq!(state.balance(&treasury_address()), 130_000);
    assert_eq!(state.locked(&alice().address, 0), 130_001);
}

#[test]
fn payouts_that_do_not_sum_to_the_miner_pool_are_refused() {
    for payouts in [41_666u64, 41_668, 0] {
        let mut state = State::new();
        assert_eq!(
            credit_rewards(&mut state, 1, 0, &[(alice().address, payouts)]),
            Err(RewardError::PayoutsDoNotSumToMinerPool {
                miner_pool: 41_667,
                payouts: u128::from(payouts),
            })
        );
        assert_eq!(state, State::new());
    }
    // Sums that would wrap a 64-bit integer are still compared exactly.
    let mut state = State::new();
    let wrapping = [(alice().address, u64::MAX), (bob().address, 41_668)];
    assert!(credit_rewards(&mut state, 1, 0, &wrapping).is_err());
    assert_eq!(state, State::new());
}

#[test]
fn payouts_to_one_miner_in_one_day_share_a_bucket() {
    let mut state = State::new();
    credit_rewards(&mut state, 1, 0, &[(alice().address, 41_667)]).unwrap();
    // Height 2: reward 92,592, treasury cut 9,259, miner pool 83,333.
    credit_rewards(
        &mut state,
        2,
        0,
        &[(alice().address, 80_000), (alice().address, 3_333)],
    )
    .unwrap();
    assert_eq!(state.locked(&alice().address, 0), 41_667 + 83_333);
    assert_eq!(state.lock_ledger().count(), 1);
}

#[test]
fn a_reward_credited_at_height_719_is_released_at_height_5760() {
    let mut state = State::new();
    let pool = sc_chain::emission::block_rewards(719, 0).miner_pool;
    credit_rewards(&mut state, 719, 0, &[(alice().address, pool)]).unwrap();

    for height in 720..5_760 {
        release_matured_buckets(&mut state, height).unwrap();
    }
    assert_eq!(state.balance(&alice().address), 0);
    assert_eq!(state.locked(&alice().address, 0), pool);

    release_matured_buckets(&mut state, 5_760).unwrap();
    assert_eq!(state.balance(&alice().address), pool);
    assert_eq!(state.locked(&alice().address, 0), 0);
    assert_eq!(state.lock_ledger().count(), 0);
}

#[test]
fn a_reward_credited_at_height_720_is_released_at_height_6480() {
    let mut state = State::new();
    let pool = sc_chain::emission::block_rewards(720, 0).miner_pool;
    credit_rewards(&mut state, 720, 0, &[(alice().address, pool)]).unwrap();

    for height in 721..6_480 {
        release_matured_buckets(&mut state, height).unwrap();
    }
    assert_eq!(state.balance(&alice().address), 0);
    assert_eq!(state.locked(&alice().address, 1), pool);

    release_matured_buckets(&mut state, 6_480).unwrap();
    assert_eq!(state.balance(&alice().address), pool);
    assert_eq!(state.total_locked(), 0);
}

#[test]
fn a_release_frees_every_bucket_of_its_day_and_no_other() {
    let mut state = State::new();
    let pool_day_0 = sc_chain::emission::block_rewards(700, 0).miner_pool;
    let pool_day_1 = sc_chain::emission::block_rewards(800, 0).miner_pool;
    credit_rewards(
        &mut state,
        700,
        0,
        &[
            (alice().address, pool_day_0 - 7),
            (bob().address, 5),
            (carol().address, 2),
        ],
    )
    .unwrap();
    credit_rewards(&mut state, 800, 0, &[(alice().address, pool_day_1)]).unwrap();
    let supply = state.total_balances() + state.total_locked();

    release_matured_buckets(&mut state, 5_760).unwrap();

    assert_eq!(state.balance(&alice().address), pool_day_0 - 7);
    assert_eq!(state.balance(&bob().address), 5);
    assert_eq!(state.balance(&carol().address), 2);
    assert_eq!(state.locked(&alice().address, 1), pool_day_1);
    assert_eq!(state.lock_ledger().count(), 1);
    assert_eq!(state.total_balances() + state.total_locked(), supply);

    // Releasing the same height again finds nothing left to release.
    let once = state.clone();
    release_matured_buckets(&mut state, 5_760).unwrap();
    assert_eq!(state, once);
}

#[test]
fn a_reward_can_be_spent_in_the_block_that_releases_it_and_not_before() {
    // Order inside a block: release, then transactions, then rewards.
    let mut state = State::new();
    let pool = sc_chain::emission::block_rewards(719, 0).miner_pool;
    credit_rewards(&mut state, 719, 0, &[(alice().address, pool)]).unwrap();
    let body = transfer_body(&state, alice(), bob().address, 1_000);
    let transaction = sign(alice(), body);
    let apply = |state: &mut State| {
        apply_transaction(
            state,
            &NativeRuntime,
            &host_settings(),
            Network::Testnet,
            &transaction,
        )
    };

    // Block 5,759: nothing matures, so the locked reward cannot be spent.
    release_matured_buckets(&mut state, 5_759).unwrap();
    assert_eq!(
        apply(&mut state),
        Err(TransactionError::Rejected(Rejection::InsufficientBalance {
            needed: 1_000 + u128::from(minimum_fee(true)),
            available: 0,
        }))
    );

    // Block 5,760: the bucket is released first, and the transfer is valid.
    release_matured_buckets(&mut state, 5_760).unwrap();
    assert_eq!(apply(&mut state), Ok(minimum_fee(true)));
    assert_eq!(state.balance(&bob().address), 1_000);
}
