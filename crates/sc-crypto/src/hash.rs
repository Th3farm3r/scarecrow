//! SHA3-256, the one hash used for IDs, addresses and Merkle roots.

use sc_primitives::Hash256;
use sha3::{Digest, Sha3_256};

/// SHA3-256 of `data`.
pub fn sha3_256(data: &[u8]) -> Hash256 {
    sha3_256_of_parts(&[data])
}

/// SHA3-256 of the given parts, hashed one after another as one input.
pub fn sha3_256_of_parts(parts: &[&[u8]]) -> Hash256 {
    let mut hasher = Sha3_256::new();
    for part in parts {
        hasher.update(part);
    }
    Hash256(hasher.finalize().into())
}

/// SHA3-256 fed in pieces, for callers that cannot hold the whole input.
#[derive(Clone, Default)]
pub struct Sha3Stream(Sha3_256);

impl Sha3Stream {
    /// A hasher that has read nothing.
    pub fn new() -> Sha3Stream {
        Sha3Stream(Sha3_256::new())
    }

    /// Reads more of the input.
    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    /// The hash of everything read.
    pub fn finalize(self) -> Hash256 {
        Hash256(self.0.finalize().into())
    }
}
