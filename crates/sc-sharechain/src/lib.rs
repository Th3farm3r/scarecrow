//! Share validation, the payout window and share storage.
//!
//! - [`store`]: the shares a node knows, held in memory.
//! - [`rules`]: the share rules, one function each.
//! - [`window`]: the recent shares that the difficulty and timestamp rules
//!   read.
//! - [`check`]: runs every rule on a share and admits it to the store.
//! - [`weights`]: each miner's weight over a window of shares.
//! - [`uncles`]: which uncles a new share can include.
//!
//! This crate knows the main chain only through [`check::KnownBlocks`], which
//! `sc-chain` implements. Share storage on disk arrives at milestone 5.

#![forbid(unsafe_code)]

pub mod check;
pub mod error;
pub mod rules;
pub mod store;
pub mod uncles;
pub mod weights;
pub mod window;

pub use check::{CheckedShare, KnownBlocks, PrevBlock, check_share};
pub use error::ShareError;
pub use store::{ShareStore, StoredShare};
pub use weights::{WeightError, miner_weights, payout_window_weights};
