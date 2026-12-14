//! The authentication record the host keeps for each address that has spent.

use borsh::{BorshDeserialize, BorshSerialize};

/// What the host needs to decide who may act for an address.
///
/// The record is created at the first spend. It belongs to the host: the
/// runtime cannot read or write it. An address that has never spent has the
/// default record, with nonce 0 and no key.
#[derive(Clone, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AuthRecord {
    /// Count of transactions sent. Starts at 0.
    pub nonce: u64,
    /// The address's public key. Stored at the first spend, absent before it.
    pub public_key: Option<Vec<u8>>,
}
