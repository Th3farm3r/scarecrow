//! The Merkle root of a block's transactions.
//!
//! This is the Merkle Tree Hash of RFC 6962, section 2.1, with SHA3-256 as
//! the hash. Only the shape of the tree is defined here. Every hash comes
//! from the library.

use sc_primitives::{Hash256, Transaction};

use crate::hash::{sha3_256, sha3_256_of_parts};
use crate::id::transaction_id;

/// Prefix of the input when hashing a leaf.
const LEAF_PREFIX: &[u8] = &[0x00];
/// Prefix of the input when hashing two subtrees together.
const NODE_PREFIX: &[u8] = &[0x01];

/// The RFC 6962 Merkle Tree Hash of a list of entries.
///
/// - An empty list gives the hash of the empty input.
/// - One entry gives the hash of 0x00 followed by the entry.
/// - A longer list is split at the largest power of two smaller than its
///   length, and gives the hash of 0x01 followed by the roots of both parts.
pub fn merkle_root(entries: &[Hash256]) -> Hash256 {
    match entries {
        [] => sha3_256(b""),
        [entry] => sha3_256_of_parts(&[LEAF_PREFIX, entry.as_bytes()]),
        _ => {
            let (left, right) = entries.split_at(largest_power_of_two_below(entries.len()));
            sha3_256_of_parts(&[
                NODE_PREFIX,
                merkle_root(left).as_bytes(),
                merkle_root(right).as_bytes(),
            ])
        }
    }
}

/// The largest power of two that is smaller than `count`. `count` is at
/// least 2.
fn largest_power_of_two_below(count: usize) -> usize {
    let mut power = 1;
    while power * 2 < count {
        power *= 2;
    }
    power
}

/// The `tx_root` of a block: the Merkle root of its transaction IDs, in the
/// order the block lists them.
pub fn tx_root(transactions: &[Transaction]) -> Hash256 {
    let ids: Vec<Hash256> = transactions.iter().map(transaction_id).collect();
    merkle_root(&ids)
}
