//! Types, consensus constants and canonical Borsh encoding.
//!
//! Every consensus number lives in [`constants`]. Every structure that is
//! hashed or signed is defined here and encoded with Borsh, with fields in the
//! order the specification lists them.

#![forbid(unsafe_code)]

pub mod address;
pub mod auth_record;
pub mod block;
pub mod checkpoint;
pub mod constants;
pub mod encoding;
pub mod hash;
pub mod hashes;
pub mod heights;
pub mod network;
pub mod share;
pub mod transaction;

pub use address::Address;
pub use auth_record::AuthRecord;
pub use block::{Block, BlockCandidate};
pub use checkpoint::Checkpoint;
pub use encoding::{DecodeError, decode, encode};
pub use hash::Hash256;
pub use hashes::Hashes;
pub use heights::RuleHeights;
pub use network::Network;
pub use share::{Share, ShareHeader, Uncles};
pub use transaction::{Transaction, TransactionBody};

/// A count of wisps. One straw is [`constants::WISPS_PER_STRAW`] wisps.
///
/// An account is a balance of this type and nothing else. Balances are the
/// only state the runtime owns.
pub type Wisps = u64;
