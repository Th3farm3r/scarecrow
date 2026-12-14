//! The host: host rules and host state, rewards and the lock schedule, block
//! validation and fork choice.
//!
//! - [`state`]: the three namespaces of state, which are balances,
//!   authentication records and the lock ledger.
//! - [`state_root`]: the commitment to that state in each block.
//! - [`transaction_rules`]: the rules that decide who may act.
//! - [`checked_output`]: the checks on what the runtime returns, which are
//!   four general rules and the exact effect of a transfer.
//! - [`emission`], [`payout`] and [`lock_schedule`]: reward amounts, the fee
//!   split, the division of the miner pool and the reward lock.
//! - [`transition`]: the three steps of a block, in order.
//! - [`genesis`]: the genesis block.
//! - [`block_rules`]: the block rules, one function each.
//! - [`block_index`]: the valid blocks a node knows.
//! - [`chain`]: both chains on one node, with fork choice.
//! - [`template`]: what a miner hashes next.
//!
//! Storage arrives at milestone 5.

#![forbid(unsafe_code)]

pub mod block_index;
pub mod block_rules;
pub mod chain;
pub mod checked_output;
pub mod emission;
pub mod genesis;
pub mod lock_schedule;
pub mod payout;
pub mod runtime;
pub mod state;
pub mod state_root;
pub mod template;
pub mod transaction_rules;
pub mod transition;

pub use block_index::{BlockIndex, StoredBlock};
pub use block_rules::{BlockError, apply_block};
pub use chain::Chain;
pub use payout::{PayoutError, divide_miner_pool};
pub use runtime::{NativeRuntime, Runtime};
pub use state::{State, StateError};
pub use template::{Template, TemplateError, build_template};
pub use transition::{
    RewardError, TransactionError, apply_transaction, credit_rewards, host_settings,
    release_matured_buckets,
};
