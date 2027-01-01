//! One node's view of both chains: the shares and blocks it knows, which of
//! them are best, and the state after the best block.
//!
//! Everything the chain accepts is written to its database (see
//! [`crate::storage`]) in one transaction per share or per block, before the
//! chain uses it. A chain opened on the same data directory again picks up
//! from the last write that completed.
//!
//! The chain holds the state of the best block in full. The state of any
//! other recent block is found from the stored changes: back along the best
//! chain to the last block both share, then forward along the other branch.
//! A block further back than that is reached by replaying the stored blocks
//! from genesis, without proof-of-work checks.

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use sc_crypto::share_id;
use sc_pow::ProofOfWork;
use sc_primitives::constants::{
    MAX_UNCLE_BRANCH, MAX_UNCLE_DEPTH_DEEP, PAYOUT_WINDOW_SHARES, SHARE_PRUNE_AFTER_SECS,
};
use sc_primitives::{Block, Hash256, Network, RuleHeights, Share, ShareHeader};
use sc_sharechain::{
    ComputedPow, PowJob, PrunePlan, Retention, ShareError, ShareStore, StoredShare, Vouch, Work,
    check_share, check_share_with_pow, check_vouched_share, precheck_share, rules as share_rules,
};

use crate::block_index::{BlockIndex, StoredBlock};
use crate::block_rules::{self, BlockError, apply_block};
use crate::genesis::{NETWORK, genesis_block, genesis_share};
use crate::refused::RefusedBlocks;
use crate::runtime::Runtime;
use crate::state::State;
use crate::state_diff::{StateChange, StateDiff};
use crate::state_root::state_root;
use crate::storage::{Batch, REACHABLE_BLOCKS, Storage, StorageError};

/// Why the chain did not take a share or a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChainError {
    /// The share breaks a share rule.
    Share(ShareError),
    /// The block breaks a block rule.
    Block(BlockError),
    /// The node could not read or write its data. This says nothing about
    /// the share or the block. A chain that returns it must not be used
    /// again: the node stops, and starts again from what it last wrote.
    Storage(StorageError),
}

impl fmt::Display for ChainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChainError::Share(error) => write!(f, "invalid share: {error}"),
            ChainError::Block(error) => write!(f, "invalid block: {error}"),
            ChainError::Storage(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ChainError {}

impl From<StorageError> for ChainError {
    fn from(error: StorageError) -> ChainError {
        ChainError::Storage(error)
    }
}

/// Where a share's proof-of-work hash comes from.
enum PowSource<'a> {
    /// Compute it now.
    Compute(&'a mut dyn ProofOfWork),
    /// Computed beforehand from the share's job.
    Computed(&'a ComputedPow),
    /// None: a release vouches for the work.
    Vouched(Vouch),
    /// The share is held already, and its work is known.
    AlreadyHeld,
}

fn corrupt(what: impl fmt::Display) -> StorageError {
    StorageError::Corrupt(what.to_string())
}

/// The changes of a diff as the stored tree takes them: each key with its
/// new value, or `None` if the entry was removed.
fn tree_changes(diff: &StateDiff) -> Vec<(Vec<u8>, Option<Vec<u8>>)> {
    diff.changes()
        .iter()
        .map(|StateChange { key, after, .. }| (key.clone(), after.clone()))
        .collect()
}

/// The shares and blocks a node knows, with its choice of best block and
/// best share, and the state after the best block.
pub struct Chain {
    network: Network,
    runtime: Box<dyn Runtime>,
    storage: Storage,
    shares: ShareStore,
    retention: Retention,
    blocks: BlockIndex,
    best_block: Hash256,
    best_share: Arc<StoredShare>,
    best_state: State,
    /// The state after the last block this node accepted that did not
    /// become the best block. A node that follows a competing chain checks
    /// each of its blocks on the one before, so this saves finding that
    /// state again for each block.
    last_side_state: Option<(Hash256, State)>,
    next_block_arrival: u64,
    /// Blocks refused for good, so that one sent again costs nothing
    /// (DECISIONS.md, Q149).
    refused: RefusedBlocks,
    /// (timestamp, ID) of each block that is neither kept for good, being
    /// on the best chain, nor pruned yet (Q159).
    undecided_blocks: BTreeSet<(u64, Hash256)>,
    /// How many blocks of the rules from before a change were taken off when
    /// this chain was loaded.
    taken_off: usize,
}

/// How many shares stay in memory below the oldest block that a fork may
/// start from, 720 blocks back (Q176). The rules read no further down from
/// there than a payout window, an uncle and its branch. Older shares are
/// history, and are read from the disk (DECISIONS.md, Q183).
pub const WHOLE_SHARES_BELOW_A_FORK: u64 =
    PAYOUT_WINDOW_SHARES + MAX_UNCLE_DEPTH_DEEP + MAX_UNCLE_BRANCH;

/// The height from which the shares are in memory while `best` is the best
/// block.
fn share_floor(blocks: &BlockIndex, best: &StoredBlock) -> u64 {
    best.height()
        .checked_sub(REACHABLE_BLOCKS)
        .and_then(|height| blocks.ancestor_at_height(best.id(), height))
        .map_or(0, |fork| fork.block().share_header.share_height)
        .saturating_sub(WHOLE_SHARES_BELOW_A_FORK)
}

/// How long a block off the best chain is kept: until the best block is
/// this much newer, as for side shares (DECISIONS.md, Q159).
pub const SIDE_BLOCKS_KEPT_SECS: u64 = SHARE_PRUNE_AFTER_SECS;

/// What one pass of block pruning decided.
#[derive(Debug, Default)]
struct BlockPrunePlan {
    /// Side blocks to remove, children before parents.
    remove: Vec<(u64, Hash256)>,
    /// Blocks on the best chain, kept for good from now on.
    keep: Vec<(u64, Hash256)>,
}

impl Chain {
    /// A chain of the test network held in memory only. Tests use it.
    pub fn new(runtime: Box<dyn Runtime>) -> Chain {
        let storage = Storage::in_memory().expect("a database in memory can be created");
        Chain::with_storage(runtime, storage)
            .expect("a new database in memory holds nothing that can fail to load")
    }

    /// The chain stored in `data_dir`, or a new one holding only the genesis
    /// block if the directory holds none.
    pub fn open(runtime: Box<dyn Runtime>, data_dir: &Path) -> Result<Chain, StorageError> {
        Chain::with_storage(runtime, Storage::open(data_dir)?)
    }

    /// The chain held in `storage`. The host takes its runtime as an
    /// argument.
    pub fn with_storage(
        runtime: Box<dyn Runtime>,
        storage: Storage,
    ) -> Result<Chain, StorageError> {
        Chain::with_rule_heights(runtime, storage, NETWORK.rule_heights())
    }

    /// [`Chain::with_storage`] with rules that change at other heights than
    /// the network's. Tests use it.
    ///
    /// A node that is updated only after the rules changed has blocks of the
    /// old rules above that height, maybe many. They are taken off first: a
    /// stored block isn't checked again, so the node would stay on the old
    /// chain (DECISIONS.md, Q177).
    pub fn with_rule_heights(
        runtime: Box<dyn Runtime>,
        storage: Storage,
        heights: RuleHeights,
    ) -> Result<Chain, StorageError> {
        let mut chain = Chain::load(runtime, storage, heights)?;
        if let Some(blocks) = chain.take_off_blocks_of_other_rules()? {
            chain = Chain::load(chain.runtime, chain.storage, heights)?;
            chain.taken_off = blocks;
        }
        Ok(chain)
    }

    /// The stored shares and blocks were checked when they arrived and are
    /// not checked again. The state of the best block is read back from the
    /// stored tree, and its root must equal both the root of a tree built
    /// from nothing and the block's `state_root`.
    fn load(
        runtime: Box<dyn Runtime>,
        storage: Storage,
        heights: RuleHeights,
    ) -> Result<Chain, StorageError> {
        let genesis_share = genesis_share();
        let genesis_id = share_id(&genesis_share.header);
        storage.prepare(&genesis_id)?;
        storage.index_shares()?;
        let loaded = storage.load()?;

        let retention = Retention::of(loaded.undecided_shares);
        let mut blocks = BlockIndex::new(genesis_id, genesis_block());
        let mut next_block_arrival = 1;
        let mut undecided_blocks = BTreeSet::new();
        for record in loaded.blocks {
            let id = share_id(&record.block.share_header);
            undecided_blocks.insert((record.block.share_header.timestamp, id));
            if blocks.get(&record.block.candidate.prev_block).is_none() {
                return Err(corrupt(format!("block {id} is stored without its parent")));
            }
            next_block_arrival = next_block_arrival.max(record.arrival.saturating_add(1));
            blocks.insert(
                id,
                record.block,
                record.cumulative_difficulty,
                record.arrival,
            );
        }

        let best = blocks
            .get(&loaded.best_block)
            .ok_or_else(|| corrupt("the stored best block is not stored"))?;
        let best_state = storage.state_at(best.height())?;
        let expected = best.block().candidate.state_root;
        if storage.root_at(best.height())? != Some(expected) || state_root(&best_state) != expected
        {
            return Err(corrupt(
                "the stored state of the best block does not have its state root",
            ));
        }
        let shares = ShareStore::on_disk(
            genesis_share,
            heights,
            storage.shares_on_disk(),
            share_floor(&blocks, best),
            loaded.shares,
            loaded.next_share_arrival,
        )?;
        let best_share = shares
            .heaviest_chain_through(&loaded.best_block)
            .ok_or_else(|| corrupt("the share of the best block is not stored"))?;

        Ok(Chain {
            network: NETWORK,
            runtime,
            storage,
            shares,
            retention,
            blocks,
            best_block: loaded.best_block,
            best_share,
            best_state,
            last_side_state: None,
            next_block_arrival,
            refused: RefusedBlocks::default(),
            undecided_blocks,
            taken_off: 0,
        })
    }

    /// How many blocks were taken off when this chain was loaded, because
    /// the rules had changed below them before this version was started
    /// (Q177).
    pub fn taken_off(&self) -> usize {
        self.taken_off
    }

    /// Deletes the stored shares and blocks whose version isn't the one of
    /// their height, after moving the state to the best block that is left.
    /// Returns how many blocks, if there was anything. What this chain holds
    /// in memory is not true to the disk afterwards.
    ///
    /// Every share this version stores follows its rules. So this looks at
    /// them only when another version, or other rules, had this database.
    fn take_off_blocks_of_other_rules(&mut self) -> Result<Option<usize>, StorageError> {
        let heights = self.rule_heights();
        if self.storage.follows_rules(heights)? {
            return Ok(None);
        }
        let is_other =
            |header: &ShareHeader| header.version != heights.share_version(header.share_height);
        let shares = self
            .storage
            .shares_where(|record| is_other(&record.share.header))?;
        if shares.is_empty() {
            let batch = self.storage.begin()?;
            batch.set_follows_rules(heights)?;
            batch.commit()?;
            return Ok(None);
        }
        // A block builds on the newest block below its share, so one that is
        // left never builds on one that goes.
        let (gone, left): (Vec<&StoredBlock>, Vec<&StoredBlock>) = self
            .blocks
            .iter()
            .partition(|block| is_other(&block.block().share_header));
        let best = left
            .into_iter()
            .max_by_key(|block| {
                let earlier = std::cmp::Reverse(block.arrival());
                (block.cumulative_difficulty(), earlier)
            })
            .expect("the genesis block follows the first rules");
        let batch = self.storage.begin()?;
        if *best.id() != self.best_block {
            let state = self.state_after(best.id())?;
            self.move_tree_to(&batch, best.id(), state)?;
            batch.set_best_block(best.id())?;
        }
        let blocks = gone.len();
        for block in gone {
            batch.delete_block(block.id())?;
            batch.delete_diff(block.id())?;
        }
        batch.delete_shares(&shares)?;
        batch.set_follows_rules(heights)?;
        batch.commit()?;
        Ok(Some(blocks))
    }

    /// The heights from which the rules change.
    pub fn rule_heights(&self) -> RuleHeights {
        self.shares.rule_heights()
    }

    /// The network this chain belongs to.
    pub fn network(&self) -> Network {
        self.network
    }

    /// The runtime this host was given.
    pub fn runtime(&self) -> &dyn Runtime {
        self.runtime.as_ref()
    }

    /// The node's database.
    pub fn storage(&self) -> &Storage {
        &self.storage
    }

    /// Every share this node knows.
    pub fn shares(&self) -> &ShareStore {
        &self.shares
    }

    /// Lets go of the shares in memory below this height, or keeps fewer than
    /// it does by itself. What the chain answers and decides is the same with
    /// any number of them, only slower. Tests use it to show that.
    pub fn hold_shares_from(&mut self, height: u64) {
        self.shares.raise_floor(height);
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
        &self.best_share
    }

    /// The state after the best block.
    pub fn best_state(&self) -> &State {
        &self.best_state
    }

    /// The state after a known block.
    ///
    /// For the best block this is a copy. For a block whose last common
    /// block with the best chain is among the last 720, it steps through the
    /// stored changes. For any other block it replays the stored blocks from
    /// genesis.
    pub fn state_after(&self, id: &Hash256) -> Result<State, StorageError> {
        if *id == self.best_block {
            return Ok(self.best_state.clone());
        }
        let fork = self
            .blocks
            .common_ancestor(&self.best_block, id)
            .ok_or_else(|| corrupt(format!("block {id} is not known")))?;
        if fork.height() < self.storage.tree_oldest()? {
            return self.replay(id);
        }
        let fork_height = fork.height();
        let mut state = self.best_state.clone();
        for block in self
            .blocks
            .chain_from(&self.best_block)
            .take_while(|block| block.height() > fork_height)
        {
            self.stored_diff(block.id())?
                .undo(&mut state)
                .map_err(corrupt)?;
        }
        let mut branch: Vec<&StoredBlock> = self
            .blocks
            .chain_from(id)
            .take_while(|block| block.height() > fork_height)
            .collect();
        branch.reverse();
        for block in branch {
            self.stored_diff(block.id())?
                .apply(&mut state)
                .map_err(corrupt)?;
        }
        Ok(state)
    }

    fn stored_diff(&self, id: &Hash256) -> Result<StateDiff, StorageError> {
        self.storage
            .diff(id)?
            .ok_or_else(|| corrupt(format!("the change made by block {id} is not stored")))
    }

    /// The state after a block, computed by applying the stored blocks from
    /// genesis, without proof-of-work checks.
    fn replay(&self, id: &Hash256) -> Result<State, StorageError> {
        let mut state = State::new();
        for block in self.path_from_genesis(id)? {
            state = self.replay_one(&state, block)?;
        }
        Ok(state)
    }

    /// The blocks from the first after genesis to `id`, in order.
    fn path_from_genesis(&self, id: &Hash256) -> Result<Vec<&StoredBlock>, StorageError> {
        let mut path: Vec<&StoredBlock> = self.blocks.chain_from(id).collect();
        if path.last().map(|block| block.id()) != Some(self.blocks.genesis_id()) {
            return Err(corrupt(format!("block {id} does not lead back to genesis")));
        }
        path.pop();
        path.reverse();
        Ok(path)
    }

    /// Applies one stored block to the state before it.
    fn replay_one(&self, before: &State, block: &StoredBlock) -> Result<State, StorageError> {
        let stored = block.block();
        let after = apply_block(
            before,
            self.runtime.as_ref(),
            self.network,
            &self.shares,
            &stored.share_header,
            block.height(),
            &stored.transactions,
        )
        .map_err(|error| {
            corrupt(format!(
                "stored block {} at height {} does not replay: {error}",
                block.id(),
                block.height()
            ))
        })?;
        if state_root(&after) != stored.candidate.state_root {
            return Err(corrupt(format!(
                "stored block {} does not replay to its state root",
                block.id()
            )));
        }
        Ok(after)
    }

    /// Runs every share rule on a share that needs no proof-of-work hash,
    /// and changes nothing. Returns the hash the share still needs, or
    /// `None` if this node already holds the share. The network runs it
    /// before it spends a proof-of-work check on a share.
    pub fn precheck_share(&self, share: &Share, now: u64) -> Result<Option<PowJob>, ShareError> {
        if self.shares.contains(&share_id(&share.header)) {
            return Ok(None);
        }
        precheck_share(&self.shares, &self.blocks, self.network, share, now)
            .map(|prechecked| Some(prechecked.into_job()))
            .map_err(|error| self.naming_refused(error))
    }

    /// A share whose candidate names a block this node refused is refused
    /// itself, not kept waiting for that block (Q149).
    fn naming_refused(&self, error: ShareError) -> ShareError {
        match error {
            ShareError::PrevBlockUnknown(id) if self.refused.contains(&id) => {
                ShareError::PrevBlockRefused(id)
            }
            other => other,
        }
    }

    /// Whether this node refused the block with this ID for good and
    /// remembers it (Q149).
    pub fn refused(&self, id: &Hash256) -> bool {
        self.refused.contains(id)
    }

    /// Runs the checks of [`Chain::precheck_share`] on a block's share, and
    /// the size limit on the block, and changes nothing. Returns the hash
    /// the block still needs, or `None` if this node already holds the
    /// block.
    pub fn precheck_block(&self, block: &Block, now: u64) -> Result<Option<PowJob>, BlockError> {
        let id = share_id(&block.share_header);
        if self.blocks.get(&id).is_some() {
            return Ok(None);
        }
        if self.refused.contains(&id) {
            return Err(BlockError::Refused);
        }
        block_rules::block_is_within_the_size_limit(block)?;
        let share = Share {
            header: block.share_header.clone(),
            candidate: block.candidate.clone(),
        };
        if self.shares.contains(&id) {
            // The share is held but the block is not: it still needs the
            // hash, which the share store kept.
            return Ok(None);
        }
        self.precheck_share(&share, now).map_err(BlockError::Share)
    }

    /// Checks a share and, if it passes every share rule, adds it to the
    /// share chain and stores it. Returns its ID. A share this node already
    /// holds is accepted again without being checked again.
    ///
    /// `now` is the node's clock in seconds since the Unix epoch.
    pub fn add_share(
        &mut self,
        share: &Share,
        now: u64,
        pow: &mut dyn ProofOfWork,
    ) -> Result<Hash256, ChainError> {
        self.add_share_from(share, now, PowSource::Compute(pow))
    }

    /// Adds a share as [`Chain::add_share`] does, with a proof-of-work hash
    /// computed beforehand from the job [`Chain::precheck_share`] returned.
    pub fn add_share_with_pow(
        &mut self,
        share: &Share,
        now: u64,
        computed: &ComputedPow,
    ) -> Result<Hash256, ChainError> {
        self.add_share_from(share, now, PowSource::Computed(computed))
    }

    fn add_share_from(
        &mut self,
        share: &Share,
        now: u64,
        pow: PowSource<'_>,
    ) -> Result<Hash256, ChainError> {
        let id = share_id(&share.header);
        if self.shares.contains(&id) {
            return Ok(id);
        }
        let checked = match pow {
            PowSource::Compute(pow) => {
                check_share(&self.shares, &self.blocks, self.network, share, now, pow)
            }
            PowSource::Computed(computed) => check_share_with_pow(
                &self.shares,
                &self.blocks,
                self.network,
                share,
                now,
                computed,
            ),
            PowSource::Vouched(vouch) => {
                check_vouched_share(&self.shares, &self.blocks, self.network, share, now, vouch)
            }
            // A share not held has no hash to reuse.
            PowSource::AlreadyHeld => Err(ShareError::ProofOfWorkForAnotherShare),
        }
        .map_err(|error| ChainError::Share(self.naming_refused(error)))?;
        let stored = self.shares.insert(checked);
        self.retention.note(&stored);

        let batch = self.storage.begin()?;
        batch.save_share(&stored)?;
        commit(batch, share.header.timestamp, now)?;

        self.choose_best_share();
        Ok(id)
    }

    /// Adds a share as [`Chain::add_share`] does, without its hash: a release
    /// vouches for its work (DECISIONS.md, Q184).
    pub fn add_vouched_share(
        &mut self,
        share: &Share,
        now: u64,
        vouch: Vouch,
    ) -> Result<Hash256, ChainError> {
        self.add_share_from(share, now, PowSource::Vouched(vouch))
    }

    /// Checks a block and, if it passes every block rule, adds it to the
    /// main chain and stores it. Returns its ID. A block this node already
    /// holds is accepted again without being checked again.
    ///
    /// The block's share joins the share chain when it passes the share
    /// rules, even if the block is then refused. A share whose candidate
    /// would not form a valid block is still a share. It is stored on its
    /// own, before the block is checked.
    pub fn add_block(
        &mut self,
        block: &Block,
        now: u64,
        pow: &mut dyn ProofOfWork,
    ) -> Result<Hash256, ChainError> {
        self.add_block_from(block, now, PowSource::Compute(pow))
    }

    /// Adds a block as [`Chain::add_block`] does, with its share's
    /// proof-of-work hash computed beforehand from the job
    /// [`Chain::precheck_block`] returned. When the block's share is already
    /// held, `computed` may be `None`.
    pub fn add_block_with_pow(
        &mut self,
        block: &Block,
        now: u64,
        computed: Option<&ComputedPow>,
    ) -> Result<Hash256, ChainError> {
        let source = match computed {
            Some(computed) => PowSource::Computed(computed),
            None => PowSource::AlreadyHeld,
        };
        self.add_block_from(block, now, source)
    }

    /// Adds a block as [`Chain::add_block`] does, without its share's hash: a
    /// release vouches for its work (DECISIONS.md, Q184).
    pub fn add_vouched_block(
        &mut self,
        block: &Block,
        now: u64,
        vouch: Vouch,
    ) -> Result<Hash256, ChainError> {
        self.add_block_from(block, now, PowSource::Vouched(vouch))
    }

    fn add_block_from(
        &mut self,
        block: &Block,
        now: u64,
        pow: PowSource<'_>,
    ) -> Result<Hash256, ChainError> {
        let id = share_id(&block.share_header);
        if self.blocks.get(&id).is_some() {
            return Ok(id);
        }
        if self.refused.contains(&id) {
            return Err(ChainError::Block(BlockError::Refused));
        }
        let header = &block.share_header;
        let candidate = &block.candidate;
        let invalid = ChainError::Block;

        // Rule 3, first half. It needs no lookup, so it runs first.
        block_rules::block_is_within_the_size_limit(block).map_err(invalid)?;

        // Rule 1, first half: the share header is a valid share.
        share_rules::commitment_matches_candidate(header, candidate)
            .map_err(|error| invalid(BlockError::Share(error)))?;
        let share = Share {
            header: header.clone(),
            candidate: candidate.clone(),
        };
        let added = match pow {
            PowSource::AlreadyHeld if self.shares.contains(&id) => Ok(id),
            PowSource::AlreadyHeld => {
                Err(ChainError::Share(ShareError::ProofOfWorkForAnotherShare))
            }
            pow => self.add_share_from(&share, now, pow),
        };
        added.map_err(|error| match error {
            ChainError::Share(error) => invalid(BlockError::Share(error)),
            other => other,
        })?;
        let (cumulative_difficulty, state, diff) = match self.block_rules_after_share(block, &id) {
            Ok(checked) => checked,
            Err(ChainError::Block(error)) => {
                self.refused.note(id, &error);
                return Err(ChainError::Block(error));
            }
            Err(error) => return Err(error),
        };
        self.accept_block(id, block.clone(), cumulative_difficulty, state, diff, now)?;
        Ok(id)
    }

    /// The block rules that follow the share rules, for a block whose share
    /// is held. Returns the block's cumulative difficulty, the state after
    /// it and the change it makes.
    fn block_rules_after_share(
        &mut self,
        block: &Block,
        id: &Hash256,
    ) -> Result<(u128, State, StateDiff), ChainError> {
        let header = &block.share_header;
        let candidate = &block.candidate;
        let invalid = ChainError::Block;
        let stored_share = self.shares.get(id).expect("the share was just added");
        let work = stored_share
            .work()
            .expect("only the genesis share has no work, and it is a known block");

        // Rule 1, second half.
        match work {
            Work::Hashed(hash) => {
                block_rules::proof_of_work_meets_block_difficulty(&hash, candidate)
            }
            Work::Vouched { is_block: true } => Ok(()),
            Work::Vouched { is_block: false } => Err(BlockError::ProofOfWorkTooWeak),
        }
        .map_err(invalid)?;

        // Rule 2. The share rules have already found the parent block.
        let parent = self
            .blocks
            .get(&candidate.prev_block)
            .expect("the share rules refuse a candidate on an unknown block");
        let expected_difficulty = parent
            .next_block_difficulty()
            .expect("the share rules refuse a candidate on a block nothing can follow");
        block_rules::block_difficulty_is_correct(candidate, expected_difficulty)
            .map_err(invalid)?;

        let cumulative_difficulty =
            block_rules::cumulative_difficulty_after(parent.cumulative_difficulty(), candidate)
                .map_err(invalid)?;

        // Rule 6.
        block_rules::share_descends_from_parent_block_share(&self.shares, header, parent.id())
            .map_err(invalid)?;

        // Rule 4.
        block_rules::tx_root_matches(candidate, &block.transactions).map_err(invalid)?;

        // Rules 3 and 5.
        let parent_id = *parent.id();
        let parent_state = match self.last_side_state.take() {
            Some((side_id, state)) if side_id == parent_id => state,
            _ => self.state_after(&parent_id)?,
        };
        let state = apply_block(
            &parent_state,
            self.runtime.as_ref(),
            self.network,
            &self.shares,
            header,
            candidate.height,
            &block.transactions,
        )
        .map_err(invalid)?;
        block_rules::state_root_matches(candidate, &state).map_err(invalid)?;

        let diff = StateDiff::between(&parent_state, &state);
        Ok((cumulative_difficulty, state, diff))
    }

    /// Adds a valid block, chooses the best chains again and writes all of
    /// it in one transaction.
    fn accept_block(
        &mut self,
        id: Hash256,
        block: Block,
        cumulative_difficulty: u128,
        state: State,
        diff: StateDiff,
        now: u64,
    ) -> Result<(), StorageError> {
        let timestamp = block.share_header.timestamp;
        let arrival = self.next_block_arrival;
        self.next_block_arrival += 1;
        let stored = self
            .blocks
            .insert(id, block, cumulative_difficulty, arrival);
        let record = stored.record();

        let batch = self.storage.begin()?;
        batch.save_block(&id, &record)?;
        batch.save_diff(&id, &diff)?;

        // Fork choice for the main chain: the best chain is the one with the
        // most cumulative block difficulty. Between equals, the block this
        // node received first stays. Only the new block can be heavier.
        self.undecided_blocks.insert((timestamp, id));
        let mut change = None;
        let mut side_state = None;
        if cumulative_difficulty <= self.best_block().cumulative_difficulty() {
            side_state = Some(state);
        } else {
            let new_state = self.move_tree_to(&batch, &id, state)?;
            batch.set_best_block(&id)?;
            let height = self.blocks.get(&id).expect("just inserted").height();
            self.prune_old_states(&batch, height)?;
            let plan = self.plan_share_pruning(&id);
            batch.settle_shares(&plan)?;
            let blocks = self.plan_block_pruning(&id, &plan);
            for (_, pruned) in &blocks.remove {
                batch.delete_block(pruned)?;
                batch.delete_diff(pruned)?;
            }
            change = Some((new_state, plan, blocks));
        }
        commit(batch, timestamp, now)?;

        match change {
            Some((new_state, plan, blocks)) => {
                self.best_block = id;
                self.best_state = new_state;
                self.retention.apply(&mut self.shares, &plan);
                for entry in blocks.keep.iter().chain(&blocks.remove) {
                    self.undecided_blocks.remove(entry);
                }
                for (_, pruned) in &blocks.remove {
                    self.blocks.remove(pruned);
                    if self
                        .last_side_state
                        .as_ref()
                        .is_some_and(|(side, _)| side == pruned)
                    {
                        self.last_side_state = None;
                    }
                }
            }
            None => self.last_side_state = side_state.map(|state| (id, state)),
        }
        self.shares
            .raise_floor(share_floor(&self.blocks, self.best_block()));
        self.choose_best_share();
        Ok(())
    }

    /// Moves the stored tree, and the best state, from the current best
    /// block to `new_best`. `new_state` is the state after `new_best`, which
    /// has just been checked. Returns it.
    ///
    /// When `new_best` extends the best block, the tree gains one version.
    /// Otherwise the tree is rewound to the last block both chains share and
    /// the other branch is written, or, if that block is older than the
    /// stored versions, the tree is rebuilt from genesis.
    fn move_tree_to(
        &self,
        batch: &Batch<'_>,
        new_best: &Hash256,
        new_state: State,
    ) -> Result<State, StorageError> {
        let target = self
            .blocks
            .get(new_best)
            .expect("the new best block is known");
        let fork = self
            .blocks
            .common_ancestor(&self.best_block, new_best)
            .expect("every block leads back to genesis");
        let fork_height = fork.height();

        if fork_height < batch.tree_oldest()? {
            return self.rebuild_tree(batch, new_best, new_state);
        }

        // Step the best state back to the fork, and check that stepping it
        // forward along the new branch gives the state just checked.
        let mut state = self.best_state.clone();
        for block in self
            .blocks
            .chain_from(&self.best_block)
            .take_while(|block| block.height() > fork_height)
        {
            stored_diff_in(batch, block.id())?
                .undo(&mut state)
                .map_err(corrupt)?;
        }
        let mut branch: Vec<&StoredBlock> = self
            .blocks
            .chain_from(new_best)
            .take_while(|block| block.height() > fork_height)
            .collect();
        branch.reverse();

        let mut tree = batch.tree()?;
        tree.rewind_to(fork_height)?;
        for block in branch {
            let diff = stored_diff_in(batch, block.id())?;
            diff.apply(&mut state).map_err(corrupt)?;
            let root = tree.write_version(block.height(), &tree_changes(&diff))?;
            if root != block.block().candidate.state_root {
                return Err(corrupt(format!(
                    "the stored tree gives block {} another root than its state root",
                    block.id()
                )));
            }
        }
        if state != new_state {
            return Err(corrupt(format!(
                "the stored changes do not lead to the state of block {}",
                target.id()
            )));
        }
        Ok(new_state)
    }

    /// Rebuilds the stored tree from genesis to `new_best` by replaying the
    /// stored blocks, and stores the changes of the blocks whose state stays
    /// reachable.
    fn rebuild_tree(
        &self,
        batch: &Batch<'_>,
        new_best: &Hash256,
        new_state: State,
    ) -> Result<State, StorageError> {
        let path = self.path_from_genesis(new_best)?;
        let top = path.last().map_or(0, |block| block.height());
        let reachable_from = top.saturating_sub(REACHABLE_BLOCKS - 1);

        let mut tree = batch.tree()?;
        tree.clear()?;
        tree.write_version(0, &[])?;
        let mut state = State::new();
        for block in path {
            let after = self.replay_one(&state, block)?;
            let diff = StateDiff::between(&state, &after);
            let root = tree.write_version(block.height(), &tree_changes(&diff))?;
            if root != block.block().candidate.state_root {
                return Err(corrupt(format!(
                    "the rebuilt tree gives block {} another root than its state root",
                    block.id()
                )));
            }
            if block.height() >= reachable_from {
                batch.save_diff(block.id(), &diff)?;
            }
            state = after;
        }
        drop(tree);
        if state != new_state {
            return Err(corrupt(
                "the replay does not lead to the state just checked",
            ));
        }
        batch.set_tree_oldest(0)?;
        Ok(new_state)
    }

    /// Prunes the tree versions and the stored changes that the last 720
    /// blocks below `best_height` no longer need.
    fn prune_old_states(&self, batch: &Batch<'_>, best_height: u64) -> Result<(), StorageError> {
        let previous = batch.tree_oldest()?;
        let oldest = previous.max(best_height.saturating_sub(REACHABLE_BLOCKS - 1));
        if oldest <= previous {
            return Ok(());
        }
        batch.tree()?.prune_before(previous, oldest)?;
        for height in previous..oldest {
            for id in self.blocks.ids_at_height(height) {
                batch.delete_diff(id)?;
            }
        }
        batch.set_tree_oldest(oldest)
    }

    /// Which shares to prune once `new_best` is the best block: those older
    /// than 7 days by its timestamp that are off the best share chain.
    fn plan_share_pruning(&self, new_best: &Hash256) -> PrunePlan {
        let best_share = self
            .shares
            .heaviest_chain_through(new_best)
            .expect("the share of a block is in the store");
        let timestamp = self
            .blocks
            .get(new_best)
            .expect("the new best block is known")
            .timestamp();
        self.retention.plan(
            &self.shares,
            best_share.id(),
            timestamp.saturating_sub(SHARE_PRUNE_AFTER_SECS),
        )
    }

    /// Decides on every undecided block older than the side blocks kept
    /// before `new_best`, the new best block: one on its chain is kept for
    /// good, and one off it is removed, unless a block that stays builds on
    /// it (Q159). Children go before their parents.
    ///
    /// A share that is kept for good keeps the block it builds on as well:
    /// the branch of an uncle across a lost block has such a block, and
    /// nobody can check the uncle without its body (Q177). `shares` is what
    /// happens to the shares in the same pass.
    fn plan_block_pruning(&self, new_best: &Hash256, shares: &PrunePlan) -> BlockPrunePlan {
        let cutoff = self
            .blocks
            .get(new_best)
            .expect("the new best block is known")
            .timestamp()
            .saturating_sub(SIDE_BLOCKS_KEPT_SECS);
        let mut plan = BlockPrunePlan::default();
        let mut off_best: Vec<(u64, u64, Hash256)> = Vec::new();
        for &(timestamp, id) in self.undecided_blocks.range(..(cutoff, Hash256::ZERO)) {
            let Some(block) = self.blocks.get(&id) else {
                plan.keep.push((timestamp, id));
                continue;
            };
            let on_best = self
                .blocks
                .ancestor_at_height(new_best, block.height())
                .is_some_and(|on_best| *on_best.id() == id);
            if on_best {
                plan.keep.push((timestamp, id));
            } else {
                off_best.push((block.height(), timestamp, id));
            }
        }
        off_best.sort_unstable_by(|a, b| b.cmp(a));
        let mut removed = BTreeSet::new();
        for (_, timestamp, id) in off_best {
            let block = self.blocks.get(&id).expect("found above");
            let children = self.shares.children_of(&id);
            let mut on_it = children
                .as_slice()
                .iter()
                .filter(|child| !shares.remove.contains(child))
                .filter_map(|child| self.shares.get(child))
                .peekable();
            if on_it.peek().is_some() {
                if on_it.any(|child| self.retention.is_kept(&child, shares)) {
                    plan.keep.push((timestamp, id));
                }
                continue;
            }
            if self
                .blocks
                .children(block)
                .any(|child| !removed.contains(child))
            {
                continue;
            }
            removed.insert(id);
            plan.remove.push((timestamp, id));
        }
        plan
    }

    /// Fork choice for the share chain: the best share chain is the heaviest
    /// one that contains the share of the best main-chain block. Each uncle
    /// adds its full difficulty. Between equals, the share this node
    /// received first wins.
    fn choose_best_share(&mut self) {
        self.best_share = self
            .shares
            .heaviest_chain_through(&self.best_block)
            .expect("the share of the best block is in the store");
    }
}

/// A share or a block whose timestamp is further behind the node's clock than
/// this is old. While the node is synced, none is.
pub const OLD_AFTER_SECS: u64 = 3_600;

/// Commits what follows from a share or a block with this timestamp. What is
/// old was mined long ago, and other nodes hold it, so it need not wait for the
/// disk. Only the node's own clock decides: no peer has a say in it.
fn commit(batch: Batch<'_>, timestamp: u64, now: u64) -> Result<(), StorageError> {
    if timestamp.saturating_add(OLD_AFTER_SECS) < now {
        batch.commit_old()
    } else {
        batch.commit()
    }
}

fn stored_diff_in(batch: &Batch<'_>, id: &Hash256) -> Result<StateDiff, StorageError> {
    batch
        .diff(id)?
        .ok_or_else(|| corrupt(format!("the change made by block {id} is not stored")))
}
