//! The block candidate and the block.

use borsh::{BorshDeserialize, BorshSerialize};

use crate::{Hash256, ShareHeader, Transaction};

/// The main-chain half of a mining attempt. A share header commits to it
/// through `block_commitment`.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct BlockCandidate {
    /// Position in the main chain.
    pub height: u64,
    /// ID of the parent block.
    pub prev_block: Hash256,
    /// Merkle root of the transaction IDs.
    pub tx_root: Hash256,
    /// State commitment after this block is applied.
    pub state_root: Hash256,
    /// Required difficulty for a block.
    pub block_difficulty: u128,
}

/// A block: a share header, its block candidate and the transactions.
///
/// A block's ID is the ID of its share header, and its timestamp is the
/// share's timestamp.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Block {
    /// The share whose hash also met the block difficulty.
    pub share_header: ShareHeader,
    /// The candidate the share commits to.
    pub candidate: BlockCandidate,
    /// The transactions, in the order they are applied.
    pub transactions: Vec<Transaction>,
}
