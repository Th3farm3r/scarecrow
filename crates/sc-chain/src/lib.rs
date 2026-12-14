//! The host: block validation, fork choice, difficulty and storage.
//!
//! Milestone 2 builds the host's side of the state transition:
//!
//! - [`state`]: the three namespaces of state, which are balances,
//!   authentication records and the lock ledger.
//! - [`transaction_rules`]: the rules that decide who may act.
//! - [`checked_output`]: the checks on what the runtime returns, which are
//!   four general rules and the exact effect of a transfer.
//! - [`emission`] and [`lock_schedule`]: reward amounts, the fee split and
//!   the reward lock.
//! - [`transition`]: the three steps of a block, in order.
//!
//! Block rules, fork choice and difficulty arrive at milestones 3 and 4, and
//! storage at milestone 5.

#![forbid(unsafe_code)]

pub mod checked_output;
pub mod emission;
pub mod lock_schedule;
pub mod runtime;
pub mod state;
pub mod transaction_rules;
pub mod transition;

pub use runtime::{NativeRuntime, Runtime};
pub use state::{State, StateError};
pub use transition::{
    RewardError, TransactionError, apply_transaction, credit_rewards, host_settings,
    release_matured_buckets,
};
