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
