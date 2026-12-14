//! The 32-byte value used for every ID and Merkle root.

use std::fmt;

use borsh::{BorshDeserialize, BorshSerialize};

/// A SHA3-256 output. IDs of blocks, shares and transactions are of this type.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, BorshSerialize, BorshDeserialize)]
pub struct Hash256(pub [u8; 32]);

impl Hash256 {
    /// Thirty-two zero bytes.
    pub const ZERO: Hash256 = Hash256([0; 32]);

    /// The bytes of the hash.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Hash256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Hash256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Hash256({self})")
    }
}
