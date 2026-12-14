//! The account record held in the state tree.

use borsh::{BorshDeserialize, BorshSerialize};

use crate::Wisps;

/// An account. It is created the first time it receives coins.
///
/// Locked mining rewards are not part of an account. They live in the host's
/// lock ledger, which the runtime cannot read or write.
#[derive(Clone, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Account {
    /// Spendable wisps.
    pub balance: Wisps,
    /// Count of transactions sent. Starts at 0.
    pub nonce: u64,
    /// The account's public key. Stored at the first spend, absent before it.
    pub public_key: Option<Vec<u8>>,
}
