//! IDs: the SHA3-256 hash of a structure's Borsh encoding.

use sc_primitives::{Block, BlockCandidate, Hash256, ShareHeader, Transaction, encode};

use crate::hash::sha3_256;

/// The ID of a transaction. It covers the signature.
pub fn transaction_id(transaction: &Transaction) -> Hash256 {
    sha3_256(&encode(transaction))
}

/// The ID of a share.
pub fn share_id(share_header: &ShareHeader) -> Hash256 {
    sha3_256(&encode(share_header))
}

/// The ID of a block candidate. A share header's `block_commitment` holds it.
pub fn block_candidate_id(candidate: &BlockCandidate) -> Hash256 {
    sha3_256(&encode(candidate))
}

/// The ID of a block, which is the ID of its share header.
pub fn block_id(block: &Block) -> Hash256 {
    share_id(&block.share_header)
}
