//! Share validation, the payout window and share storage.
//!
//! - [`store`]: the shares a node knows, held in memory.
//! - [`rules`]: the share rules, one function each.
//! - [`window`]: the recent shares that the difficulty and timestamp rules
//!   read.
//! - [`check`]: runs every rule on a share and admits it to the store.
//! - [`weights`]: each miner's weight over a window of shares.
//! - [`uncles`]: which uncles a new share can include.
//! - [`prune`]: which shares a node forgets after 7 days.
//! - [`persist`]: the table of shares in the node's database.
//!
//! This crate knows the main chain only through [`check::KnownBlocks`], which
//! `sc-chain` implements. `sc-chain` also opens the database, so that a block
//! and its share are written together.

#![forbid(unsafe_code)]

pub mod check;
pub mod checkpoint;
pub mod error;
pub mod persist;
pub mod prune;
pub mod rules;
pub mod store;
pub mod uncles;
pub mod weights;
pub mod window;

pub use check::{
    CheckedShare, ComputedPow, KnownBlocks, PowJob, PrecheckedShare, PrevBlock, check_share,
    check_share_with_pow, check_vouched_share, precheck_share,
};
pub use checkpoint::{Vouch, VouchedChain};
pub use error::ShareError;
pub use persist::StorageError;
pub use prune::{PrunePlan, Retention};
pub use store::{ShareRecord, ShareStore, SharesOnDisk, StoredShare, Work};
pub use weights::{WeightError, Weights, miner_weights, payout_window_weights};
