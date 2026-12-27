//! The host: host rules and host state, rewards and the lock schedule, block
//! validation and fork choice.
//!
//! - [`state`]: the three namespaces of state, which are balances,
//!   authentication records and the lock ledger.
//! - [`state_root`]: the commitment to that state in each block.
//! - [`state_diff`]: the change one block makes to the state.
//! - [`storage`]: the node's database: blocks, shares and the stored state
//!   tree, with one version per block of the best chain.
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

#![forbid(unsafe_code)]

pub mod block_index;
pub mod block_rules;
pub mod chain;
pub mod checked_output;
pub mod emission;
pub mod genesis;
pub mod lock_schedule;
pub mod payout;
pub mod refused;
pub mod runtime;
pub mod state;
pub mod state_diff;
pub mod state_root;
pub mod storage;
pub mod template;
pub mod transaction_rules;
pub mod transition;

pub use block_index::{BlockIndex, StoredBlock};
pub use block_rules::{BlockError, apply_block};
pub use chain::{Chain, ChainError};
pub use payout::{PayoutError, Payouts, divide_miner_pool};
pub use runtime::{NativeRuntime, Runtime};
/// Why the runtime rejects a transfer, for the transaction pool's checks.
pub use sc_runtime::Rejection;
pub use state::{State, StateError};
pub use state_diff::StateDiff;
pub use storage::{Storage, StorageError};
pub use template::{Template, TemplateError, build_template};
pub use transition::{
    RewardError, TransactionError, apply_transaction, credit_rewards, credit_rewards_and_burn,
    host_settings, release_matured_buckets,
};
