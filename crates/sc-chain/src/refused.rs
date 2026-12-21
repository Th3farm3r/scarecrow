//! The blocks this node refused, remembered so that a refused block sent
//! again costs nothing (DECISIONS.md, Q149).
//!
//! A block's ID commits to its candidate, and so to its transactions'
//! root and its state root. A block refused for a rule that depends only on
//! what the ID commits to is refused again by every node, every time. Such
//! a refusal is kept here. A refusal that depends on the body that came
//! with the ID, such as transactions that do not match the root, or on what
//! this node holds, is not kept: the right body may still come.
//!
//! The list is bounded and held in memory only. A node that forgets a
//! refused block checks it once more.

use std::collections::{BTreeSet, VecDeque};

use sc_primitives::Hash256;

use crate::block_rules::BlockError;

/// How many refused blocks a node remembers. Each takes 32 bytes twice.
pub const REMEMBERED: usize = 4_096;

/// The blocks this node refused, oldest first.
#[derive(Clone, Debug, Default)]
pub struct RefusedBlocks {
    order: VecDeque<Hash256>,
    ids: BTreeSet<Hash256>,
}

impl RefusedBlocks {
    /// Whether this node refused the block with this ID, and remembers it.
    pub fn contains(&self, id: &Hash256) -> bool {
        self.ids.contains(id)
    }

    /// Remembers a block refused for `error`, if every node refuses it for
    /// that reason whatever body came with it. The oldest is forgotten past
    /// [`REMEMBERED`].
    pub fn note(&mut self, id: Hash256, error: &BlockError) {
        if !is_for_good(error) || !self.ids.insert(id) {
            return;
        }
        self.order.push_back(id);
        if self.order.len() > REMEMBERED
            && let Some(oldest) = self.order.pop_front()
        {
            self.ids.remove(&oldest);
        }
    }

    /// How many refused blocks are remembered.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// Whether none is.
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}

/// Whether a block refused for `error` is refused for good: the reason
/// depends only on what the block's ID commits to.
fn is_for_good(error: &BlockError) -> bool {
    match error {
        // The body that came may not be the one the ID commits to.
        BlockError::TooLarge { .. } | BlockError::WrongTxRoot => false,
        // The share may be refused for what this node lacks.
        BlockError::Share(_) => false,
        // The payout window may need a share this node no longer holds.
        BlockError::Weights(_) => false,
        BlockError::Refused => false,
        BlockError::ProofOfWorkTooWeak
        | BlockError::WrongBlockDifficulty { .. }
        | BlockError::ShareNotOnParentBlockShareChain
        | BlockError::Transaction { .. }
        | BlockError::FeesOverflow
        | BlockError::CumulativeDifficultyOverflows
        | BlockError::Release(_)
        | BlockError::Payout(_)
        | BlockError::Rewards(_)
        | BlockError::WrongStateRoot { .. } => true,
    }
}
