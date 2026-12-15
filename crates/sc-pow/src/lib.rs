//! Proof of work: the RandomX binding, key handling and difficulty.
//!
//! - [`randomx`]: the binding to the RandomX library. It is the only module
//!   in the workspace that contains `unsafe`.
//! - [`key`]: which block's ID is the RandomX key at a given height.
//! - [`target`]: whether a hash meets a difficulty.
//! - [`difficulty`]: the LWMA-1 difficulty algorithm, for both chains.
//! - [`verifier`]: the proof-of-work hash of a share header, in light mode.
//! - [`self_test`]: the check a node runs at startup against a known hash.
//!
//! RandomX itself is never reimplemented. The library is the official one,
//! v1.2.3, built by `build.rs` with one change: the Argon salt.

#![deny(unsafe_code)]

pub mod difficulty;
pub mod key;
#[allow(unsafe_code)]
pub mod randomx;
pub mod self_test;
pub mod target;
pub mod verifier;

pub use key::randomx_key_height;
pub use self_test::{SelfTestError, self_test};
pub use target::meets_difficulty;
pub use verifier::{ProofOfWork, SharedCaches, Verifier};
