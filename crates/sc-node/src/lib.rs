//! The library of the Scarecrow node.
//!
//! - [`miner`]: the built-in miner. It searches for a nonce with RandomX in
//!   fast mode and hands what it finds to the chain.
//! - [`mining`]: the miner on a running node: templates from the node,
//!   rebuilt when the best share, best block or pool changes.
//! - [`mining_control`]: the switch that turns it on and off.
//! - [`memory`]: whether this machine has the memory to mine.
//! - [`rpc`]: the JSON-RPC methods and what they return.
//! - [`rpc_server`]: the addresses that serve them, over HTTP and WebSocket,
//!   and who may call them.

#![forbid(unsafe_code)]

pub mod memory;
pub mod miner;
pub mod mining;
pub mod mining_control;
pub mod mining_gate;
pub mod rpc;
pub mod rpc_local;
pub mod rpc_server;
