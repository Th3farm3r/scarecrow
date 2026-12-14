//! One node's view of both chains: the shares and blocks it knows, and which
//! of them are best.

use sc_crypto::share_id;
use sc_pow::ProofOfWork;
use sc_primitives::{Block, Hash256, Network, Share};
use sc_sharechain::{ShareError, ShareStore, StoredShare, check_share, rules as share_rules};

use crate::block_index::{BlockIndex, StoredBlock};
use crate::block_rules::{self, BlockError, apply_block};
use crate::genesis::{NETWORK, genesis_block, genesis_share};
use crate::runtime::Runtime;

/// The shares and blocks a node knows, with its choice of best block and
/// best share.
pub struct Chain {
    network: Network,
    runtime: Box<dyn Runtime>,
    shares: ShareStore,
    blocks: BlockIndex,
    best_block: Hash256,
    best_share: Hash256,
}

impl Chain {
    /// A chain that holds only the genesis block of the test network. The
    /// host takes its runtime as an argument.
    pub fn new(runtime: Box<dyn Runtime>) -> Chain {
        let shares = ShareStore::new(genesis_share());
        let genesis_id = *shares.genesis_id();
        Chain {
            network: NETWORK,
            runtime,
            shares,
            blocks: BlockIndex::new(genesis_id, genesis_block()),
            best_block: genesis_id,
            best_share: genesis_id,
        }
    }

    /// The network this chain belongs to.
    pub fn network(&self) -> Network {
        self.network
    }

    /// The runtime this host was given.
    pub fn runtime(&self) -> &dyn Runtime {
        self.runtime.as_ref()
    }

    /// Every share this node knows.
    pub fn shares(&self) -> &ShareStore {
        &self.shares
    }

    /// Every valid block this node knows.
    pub fn blocks(&self) -> &BlockIndex {
        &self.blocks
    }

    /// The end of the best main chain.
    pub fn best_block(&self) -> &StoredBlock {
        self.blocks
            .get(&self.best_block)
            .expect("the best block is in the index")
    }

    /// The end of the best share chain.
    pub fn best_share(&self) -> &StoredShare {
        self.shares
            .get(&self.best_share)
            .expect("the best share is in the store")
    }

    /// Checks a share and, if it passes every share rule, adds it to the
    /// share chain. Returns its ID. A share this node already holds is
    /// accepted again without being checked again.
    ///
    /// `now` is the node's clock in seconds since the Unix epoch.
    pub fn add_share(
        &mut self,
        share: &Share,
        now: u64,
        pow: &mut dyn ProofOfWork,
    ) -> Result<Hash256, ShareError> {
        let id = share_id(&share.header);
        if self.shares.contains(&id) {
            return Ok(id);
        }
        let checked = check_share(&self.shares, &self.blocks, self.network, share, now, pow)?;
        self.shares.insert(checked);
        self.choose_best_share();
        Ok(id)
    }

    /// Checks a block and, if it passes every block rule, adds it to the
    /// main chain. Returns its ID. A block this node already holds is
    /// accepted again without being checked again.
    ///
    /// The block's share joins the share chain when it passes the share
    /// rules, even if the block is then refused. A share whose candidate
    /// would not form a valid block is still a share.
    pub fn add_block(
        &mut self,
        block: &Block,
        now: u64,
        pow: &mut dyn ProofOfWork,
    ) -> Result<Hash256, BlockError> {
        let id = share_id(&block.share_header);
        if self.blocks.get(&id).is_some() {
            return Ok(id);
        }
        let header = &block.share_header;
        let candidate = &block.candidate;

        // Rule 3, first half. It needs no lookup, so it runs first.
        block_rules::block_is_within_the_size_limit(block)?;

        // Rule 1, first half: the share header is a valid share.
        share_rules::commitment_matches_candidate(header, candidate).map_err(BlockError::Share)?;
        let share = Share {
            header: header.clone(),
            candidate: candidate.clone(),
        };
        self.add_share(&share, now, pow)
            .map_err(BlockError::Share)?;
        let stored_share = self.shares.get(&id).expect("the share was just added");
        let pow_hash = stored_share
            .pow_hash()
            .expect("only the genesis share has no proof-of-work hash, and it is a known block");

        // Rule 1, second half.
        block_rules::proof_of_work_meets_block_difficulty(pow_hash, candidate)?;

        // Rule 2. The share rules have already found the parent block.
        let parent = self
            .blocks
            .get(&candidate.prev_block)
            .expect("the share rules refuse a candidate on an unknown block");
        let expected_difficulty = parent
            .next_block_difficulty()
            .expect("the share rules refuse a candidate on a block nothing can follow");
        block_rules::block_difficulty_is_correct(candidate, expected_difficulty)?;

        let cumulative_difficulty =
            block_rules::cumulative_difficulty_after(parent.cumulative_difficulty(), candidate)?;

        // Rule 6.
        block_rules::share_descends_from_parent_block_share(&self.shares, header, parent.id())?;

        // Rule 4.
        block_rules::tx_root_matches(candidate, &block.transactions)?;

        // Rules 3 and 5.
        let state = apply_block(
            parent.state(),
            self.runtime.as_ref(),
            self.network,
            &self.shares,
            header,
            candidate.height,
            &block.transactions,
        )?;
        block_rules::state_root_matches(candidate, &state)?;

        self.blocks
            .insert(id, block.clone(), state, cumulative_difficulty);
        self.choose_best_block(&id);
        self.choose_best_share();
        Ok(id)
    }

    /// Fork choice for the main chain: the best chain is the one with the
    /// most cumulative block difficulty. Between equals, the block this node
    /// received first stays.
    fn choose_best_block(&mut self, new_block: &Hash256) {
        let new_block = self
            .blocks
            .get(new_block)
            .expect("the new block is in the index");
        if new_block.cumulative_difficulty() > self.best_block().cumulative_difficulty() {
            self.best_block = *new_block.id();
        }
    }

    /// Fork choice for the share chain: the best share chain is the heaviest
    /// one that contains the share of the best main-chain block. Each uncle
    /// adds its full difficulty. Between equals, the share this node
    /// received first wins.
    fn choose_best_share(&mut self) {
        self.best_share = *self
            .shares
            .heaviest_chain_through(&self.best_block)
            .expect("the share of the best block is in the store")
            .id();
    }
}
