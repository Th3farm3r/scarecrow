//! Types, consensus constants and canonical Borsh encoding.
//!
//! Every consensus number lives in [`constants`]. Every structure that is
//! hashed or signed is defined here and encoded with Borsh, with fields in the
//! order the specification lists them.

#![forbid(unsafe_code)]

pub mod account;
pub mod address;
pub mod block;
pub mod constants;
pub mod encoding;
pub mod hash;
pub mod network;
pub mod share;
pub mod transaction;

pub use account::Account;
pub use address::Address;
pub use block::{Block, BlockCandidate};
pub use encoding::{DecodeError, decode, encode};
pub use hash::Hash256;
pub use network::Network;
pub use share::{ShareHeader, Uncles};
pub use transaction::{Transaction, TransactionBody};

/// A count of wisps. One straw is [`constants::WISPS_PER_STRAW`] wisps.
pub type Wisps = u64;
