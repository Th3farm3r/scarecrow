//! The state transition: accounts, transfers, fees and reward crediting.
//!
//! This crate does no I/O, reads no clock and uses no randomness, and must keep compiling to WASM. Filled in at milestone 2.

#![forbid(unsafe_code)]
