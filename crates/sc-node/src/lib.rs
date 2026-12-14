//! The library of the Scarecrow node.
//!
//! - [`miner`]: the built-in miner. It searches for a nonce with RandomX in
//!   fast mode and hands what it finds to the chain.

#![forbid(unsafe_code)]

pub mod miner;
