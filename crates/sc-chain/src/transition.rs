//! The state transition of a block, as the three steps the host runs in order:
//!
//! 1. [`release_matured_buckets`] releases the lock ledger buckets that mature
//!    at this height.
//! 2. [`apply_transaction`] applies each transaction in the order listed.
//! 3. [`credit_rewards`] credits the block's rewards.
//!
//! Milestone 4 joins the steps into block validation and works out the
//! payouts from the share window.

use std::fmt;

use sc_crypto::treasury_address;
use sc_primitives::constants::FEE_RATE_WISPS_PER_BYTE;
use sc_primitives::{Address, Network, Transaction, Wisps};
use sc_runtime::{Rejection, Settings, TransferInput};

use crate::checked_output::{OutputError, check_output};
use crate::emission::block_rewards;
use crate::lock_schedule::{bucket_day, day_maturing_at};
use crate::runtime::Runtime;
use crate::state::{State, StateError};
use crate::transaction_rules::{self, AuthError};

/// Why a transaction is invalid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransactionError {
    /// The host refused to let the transaction act.
    Auth(AuthError),
    /// The runtime rejected what the transaction does.
    Rejected(Rejection),
    /// The runtime's output failed the host's checks.
    Output(OutputError),
    /// Applying the transaction would break the state.
    State(StateError),
}

impl fmt::Display for TransactionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransactionError::Auth(error) => write!(f, "{error}"),
            TransactionError::Rejected(rejection) => write!(f, "{rejection}"),
            TransactionError::Output(error) => write!(f, "{error}"),
            TransactionError::State(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for TransactionError {}

/// The settings the host gives the runtime in phase 1.
pub fn host_settings() -> Settings {
    Settings {
        fee_rate_wisps_per_byte: FEE_RATE_WISPS_PER_BYTE,
        treasury_address: treasury_address(),
    }
}

/// Step 1 of a block: releases the buckets that mature at `height`.
///
/// The host removes every bucket of the maturing day from the lock ledger and
/// adds each amount to its account's balance. No runtime is involved.
pub fn release_matured_buckets(state: &mut State, height: u64) -> Result<(), StateError> {
    let Some(day) = day_maturing_at(height) else {
        return Ok(());
    };
    for (address, wisps) in state.take_buckets_for_day(day) {
        state.add_to_balance(address, wisps)?;
    }
    Ok(())
}

/// Step 2 of a block, for one transaction: checks it and applies it.
///
/// The host first checks who may act. The runtime then decides what the
/// action does, and the host checks its output. Only when everything has
/// passed does the host write: the new balances, the raised nonce and, if the
/// transaction supplied one, the key.
///
/// Returns the fee, which the caller adds to the block's fee pool. On any
/// error the state is unchanged.
pub fn apply_transaction(
    state: &mut State,
    runtime: &dyn Runtime,
    settings: &Settings,
    network: Network,
    transaction: &Transaction,
) -> Result<Wisps, TransactionError> {
    let body = &transaction.body;

    // Who may act: the host's rules.
    transaction_rules::version_is_known(body).map_err(TransactionError::Auth)?;
    transaction_rules::chain_id_matches(body, network).map_err(TransactionError::Auth)?;
    let key = transaction_rules::key_is_supplied_exactly_when_none_is_stored(
        body,
        state.stored_key(&body.sender),
    )
    .map_err(TransactionError::Auth)?;
    transaction_rules::key_hashes_to_sender(body, key).map_err(TransactionError::Auth)?;
    transaction_rules::nonce_matches(body, state.nonce(&body.sender))
        .map_err(TransactionError::Auth)?;
    transaction_rules::signature_verifies(transaction, key).map_err(TransactionError::Auth)?;

    // What the action does: the runtime's rules.
    let input = TransferInput {
        body,
        encoded_len: u64::try_from(transaction.encoded_len()).expect("a length fits in 64 bits"),
        sender_balance: state.balance(&body.sender),
        recipient_balance: state.balance(&body.recipient),
        settings,
    };
    let changes = runtime
        .apply_transfer(&input)
        .map_err(TransactionError::Rejected)?;

    // The host trusts nothing the runtime returned.
    let new_balances = check_output(body, |address| state.balance(address), &changes)
        .map_err(TransactionError::Output)?;

    // Every check has passed. Write.
    state
        .record_spend(body.sender, body.public_key.as_deref())
        .map_err(TransactionError::State)?;
    for (address, wisps) in new_balances {
        state.set_balance(address, wisps);
    }
    Ok(body.fee)
}

/// Why the rewards of a block could not be credited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RewardError {
    /// The payouts and what is burned do not add up to the miner pool, so
    /// crediting them would make or destroy coins.
    PayoutsDoNotSumToMinerPool {
        /// The miner pool of the block.
        miner_pool: Wisps,
        /// The sum of the payouts offered and what is to be burned.
        payouts: u128,
    },
    /// Crediting would break the state.
    State(StateError),
}

impl fmt::Display for RewardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RewardError::PayoutsDoNotSumToMinerPool {
                miner_pool,
                payouts,
            } => write!(
                f,
                "payouts sum to {payouts} wisps, miner pool is {miner_pool}"
            ),
            RewardError::State(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for RewardError {}

/// Step 3 of a block with nothing to burn: see [`credit_rewards_and_burn`].
pub fn credit_rewards(
    state: &mut State,
    height: u64,
    total_fees: Wisps,
    payouts: &[(Address, Wisps)],
) -> Result<(), RewardError> {
    credit_rewards_and_burn(state, height, total_fees, payouts, 0)
}

/// Step 3 of a block: credits the block's rewards.
///
/// `total_fees` is the sum of the fees [`apply_transaction`] returned for the
/// block. The host works out the reward and the fee split itself. The
/// treasury's amount goes to its balance with no lock. Each payout goes to
/// that miner's bucket in the lock ledger for the day of `height`. No runtime
/// is involved.
///
/// The caller divides the miner pool among the miners of the payout window,
/// which is milestone 4. The payouts and what is burned must add up to the
/// miner pool exactly, so this step can neither make nor destroy coins but
/// those.
///
/// A state error may leave the state partly written, so block validation
/// applies a block to a copy of the state.
pub fn credit_rewards_and_burn(
    state: &mut State,
    height: u64,
    total_fees: Wisps,
    payouts: &[(Address, Wisps)],
    burned: Wisps,
) -> Result<(), RewardError> {
    let rewards = block_rewards(height, total_fees);
    let paid: u128 = payouts.iter().map(|&(_, wisps)| u128::from(wisps)).sum();
    let payout_sum = paid + u128::from(burned);
    if payout_sum != u128::from(rewards.miner_pool) {
        return Err(RewardError::PayoutsDoNotSumToMinerPool {
            miner_pool: rewards.miner_pool,
            payouts: payout_sum,
        });
    }

    state
        .add_to_balance(treasury_address(), rewards.treasury)
        .map_err(RewardError::State)?;
    let day = bucket_day(height);
    for &(miner, wisps) in payouts {
        state
            .add_to_bucket(day, miner, wisps)
            .map_err(RewardError::State)?;
    }
    Ok(())
}
