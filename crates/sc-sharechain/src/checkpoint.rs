//! Shares whose work a release vouches for, so that a new node need not hash
//! them (DECISIONS.md, Q184).
//!
//! A release names one block that the network checked days before, by its ID.
//! That ID is the hash of its share's header, which names the share before it
//! and the block before it, and so on down. So whoever knows the one ID can
//! tell every ancestor of that share, and nobody can put in others. A share is
//! a block by work exactly if the share above it names it as the newest block
//! (Q149), so the blocks of that chain are told the same way.
//!
//! What is vouched for is the work alone. Every other rule is checked.

use std::collections::BTreeSet;

use sc_crypto::share_id;
use sc_primitives::{Checkpoint, Hash256, ShareHeader};

/// That a share's work need not be checked. Only [`VouchedChain`] makes one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vouch {
    share_id: Hash256,
    is_block: bool,
}

impl Vouch {
    /// The ID of the share.
    pub fn share_id(&self) -> &Hash256 {
        &self.share_id
    }

    /// Whether that share is a block by work.
    pub fn is_block(&self) -> bool {
        self.is_block
    }
}

/// The chain below a checkpoint, as far as a node that catches up knows it.
#[derive(Clone, Debug)]
pub struct VouchedChain {
    checkpoint: Checkpoint,
    /// The blocks below the checkpoint that the node lacked at first.
    blocks: BTreeSet<Hash256>,
    /// The parents of vouched shares that came, until they are added.
    shares: BTreeSet<Hash256>,
}

impl VouchedChain {
    /// The chain that `blocks` make: the IDs of every block from some height
    /// up to that of the checkpoint, each of which the next one names as its
    /// parent block. `None` if they don't end with the checkpoint.
    pub fn new(checkpoint: Checkpoint, blocks: &[Hash256]) -> Option<VouchedChain> {
        let (last, below) = blocks.split_last()?;
        (*last == checkpoint.block).then(|| VouchedChain {
            checkpoint,
            blocks: below.iter().copied().collect(),
            shares: BTreeSet::new(),
        })
    }

    /// The checkpoint.
    pub fn checkpoint(&self) -> Checkpoint {
        self.checkpoint
    }

    /// Takes note of a share that came and whose parent the node lacks. If it
    /// is the checkpoint's or vouched for, so is its parent.
    pub fn note(&mut self, header: &ShareHeader) {
        let id = share_id(header);
        if id == self.checkpoint.block || self.vouch_for(&id).is_some() {
            self.shares.insert(header.prev_share);
        }
    }

    /// Forgets a share that the node has added.
    pub fn added(&mut self, id: &Hash256) {
        self.shares.remove(id);
    }

    /// Whether the work of the share with this ID is vouched for. That of the
    /// checkpoint's own share is not: it is checked like any newer one.
    pub fn vouch_for(&self, id: &Hash256) -> Option<Vouch> {
        let is_block = self.blocks.contains(id);
        (is_block || self.shares.contains(id)).then_some(Vouch {
            share_id: *id,
            is_block,
        })
    }

    /// How many shares it remembers by their children.
    pub fn remembered(&self) -> usize {
        self.shares.len()
    }
}
