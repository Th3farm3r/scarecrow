//! The 33-byte account address.

use borsh::{BorshDeserialize, BorshSerialize};

use crate::constants::ADDRESS_LEN;

/// An address: the scheme ID, then SHA3-256 of the scheme ID followed by the
/// public key. Deriving an address and its text form live in `sc-crypto`.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, BorshSerialize, BorshDeserialize,
)]
pub struct Address {
    /// The signature scheme that controls this address.
    pub scheme_id: u8,
    /// SHA3-256 of the scheme ID followed by the public key.
    pub key_hash: [u8; 32],
}

impl Address {
    /// The 33 bytes of the address.
    pub fn to_bytes(&self) -> [u8; ADDRESS_LEN] {
        let mut bytes = [0; ADDRESS_LEN];
        bytes[0] = self.scheme_id;
        bytes[1..].copy_from_slice(&self.key_hash);
        bytes
    }

    /// Builds an address from its 33 bytes.
    pub fn from_bytes(bytes: [u8; ADDRESS_LEN]) -> Address {
        let mut key_hash = [0; 32];
        key_hash.copy_from_slice(&bytes[1..]);
        Address {
            scheme_id: bytes[0],
            key_hash,
        }
    }
}
