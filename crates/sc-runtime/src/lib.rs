//! The runtime: the state transition for a transfer, as one pure function.
//!
//! Given a transaction body, the balances it touches and the current settings,
//! [`apply_transfer`] returns either a rejection or a list of balance changes.
//! It writes nothing. The host checks the changes before it applies them.
//!
//! The runtime decides what an action does. It never decides who may act: it
//! sees no signature, no nonce, no stored key and no locked reward, and it
//! computes no emission. Those belong to the host.
//!
//! This crate is `no_std`, so its own code cannot read a clock, open a file,
//! use the network or draw randomness. It links no cryptography and must keep
//! compiling to WASM, which `ci/check.sh` verifies.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod interface;
pub mod rules;
pub mod transfer;

pub use interface::{BalanceChange, Rejection, RuntimeOutput, Settings, TransferInput};
pub use transfer::apply_transfer;
