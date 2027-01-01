//! Helpers shared by the share chain tests: a small world with one known
//! block, a stand-in for RandomX, and builders for valid shares.

#![allow(dead_code)]

#[path = "../../../../testing/fake_pow.rs"]
pub mod fake_pow;

use std::collections::BTreeMap;

use fake_pow::FakePow;
use sc_crypto::{block_candidate_id, share_id};
use sc_primitives::constants::{CHAIN_ID_TESTNET, SHARE_VERSION};
use sc_primitives::{
    Address, BlockCandidate, Hash256, Network, RuleHeights, Share, ShareHeader, Uncles,
};
use sc_sharechain::window::share_difficulty_after;
use sc_sharechain::{CheckedShare, KnownBlocks, PrevBlock, ShareError, ShareStore, check_share};

/// The timestamp of the test genesis share.
pub const START: u64 = 1_800_000_000;
/// The one block the test world knows: the block of the genesis share, so
/// that it lies on every share chain, as share rule 5 requires of the block
/// a candidate names. Its height and difficulty below are made up.
pub fn known_block() -> Hash256 {
    share_id(&genesis().header)
}
/// Its height.
pub const KNOWN_BLOCK_HEIGHT: u64 = 7;
/// The block difficulty required of its children.
pub const BLOCK_DIFFICULTY: u128 = 60_000;
/// The RandomX key of its children.
pub const KEY: Hash256 = Hash256([0x4b; 32]);

/// The blocks the test world knows.
pub struct Blocks(pub BTreeMap<Hash256, PrevBlock>);

impl KnownBlocks for Blocks {
    fn prev_block(&self, id: &Hash256) -> Option<PrevBlock> {
        self.0.get(id).copied()
    }
}

/// A miner's address. Different numbers give different miners.
pub fn miner(number: u8) -> Address {
    Address {
        scheme_id: 3,
        key_hash: [number; 32],
    }
}

/// A candidate on the known block. Its roots are not checked by any share
/// rule.
pub fn candidate() -> BlockCandidate {
    candidate_on(known_block(), KNOWN_BLOCK_HEIGHT)
}

/// A candidate on a block at a height.
pub fn candidate_on(prev_block: Hash256, height: u64) -> BlockCandidate {
    BlockCandidate {
        height: height + 1,
        prev_block,
        tx_root: Hash256([0x71; 32]),
        state_root: Hash256([0x57; 32]),
        block_difficulty: BLOCK_DIFFICULTY,
    }
}

/// The genesis share of the test world. Like the real one it has height 0
/// and a difficulty of zero.
pub fn genesis() -> Share {
    let candidate = BlockCandidate {
        height: 0,
        prev_block: Hash256::ZERO,
        tx_root: Hash256::ZERO,
        state_root: Hash256::ZERO,
        block_difficulty: 0,
    };
    Share {
        header: ShareHeader {
            version: SHARE_VERSION,
            chain_id: CHAIN_ID_TESTNET,
            share_height: 0,
            prev_share: Hash256::ZERO,
            uncles: Uncles::default(),
            miner: miner(0),
            share_difficulty: 0,
            timestamp: START,
            block_commitment: block_candidate_id(&candidate),
            nonce: 0,
        },
        candidate,
    }
}

/// Sets the header's commitment to the ID of the candidate, after a test has
/// changed the candidate.
pub fn seal(share: &mut Share) {
    share.header.block_commitment = block_candidate_id(&share.candidate);
}

/// A share store, the known block, the stand-in for RandomX and a clock.
pub struct World {
    pub store: ShareStore,
    pub blocks: Blocks,
    pub pow: FakePow,
    /// The node's clock. It starts far ahead of every test timestamp.
    pub now: u64,
}

impl World {
    pub fn new() -> World {
        World::with_rule_heights(RuleHeights::default())
    }

    /// A world whose rules change at the given heights.
    pub fn with_rule_heights(heights: RuleHeights) -> World {
        let mut blocks = BTreeMap::new();
        blocks.insert(
            known_block(),
            PrevBlock {
                height: KNOWN_BLOCK_HEIGHT,
                next_block_difficulty: BLOCK_DIFFICULTY,
                randomx_key: KEY,
            },
        );
        World {
            store: ShareStore::new(genesis(), heights),
            blocks: Blocks(blocks),
            pow: FakePow::new(),
            now: START + 100_000_000,
        }
    }

    pub fn genesis_id(&self) -> Hash256 {
        *self.store.genesis_id()
    }

    /// A share that passes every rule: a child of `parent` with no uncles,
    /// the right difficulty and a nonce that just meets it.
    pub fn child_of(&self, parent: &Hash256, miner: Address, timestamp: u64) -> Share {
        self.child_with_uncles(parent, miner, timestamp, Vec::new())
    }

    /// The same, including the given uncles. Whether they pass the uncle
    /// rule is up to the test.
    pub fn child_with_uncles(
        &self,
        parent: &Hash256,
        miner: Address,
        timestamp: u64,
        uncles: Vec<Hash256>,
    ) -> Share {
        let parent = self.store.get(parent).expect("the parent is in the store");
        let share_difficulty = share_difficulty_after(&self.store, &parent).unwrap();
        // On the newest block of its chain, or on the known one if a test has
        // not told the world of that block.
        let on = parent.newest_block();
        let candidate = match self.blocks.0.get(on) {
            Some(block) => candidate_on(*on, block.height),
            None => candidate(),
        };
        let share_height = parent.height() + 1;
        Share {
            header: ShareHeader {
                version: self.store.rule_heights().share_version(share_height),
                chain_id: CHAIN_ID_TESTNET,
                share_height,
                prev_share: *parent.id(),
                uncles: Uncles::new(uncles).expect("at most three uncles"),
                miner,
                share_difficulty,
                timestamp,
                block_commitment: block_candidate_id(&candidate),
                nonce: u64::try_from(share_difficulty).unwrap(),
            },
            candidate,
        }
    }

    /// Runs every share rule on a share.
    pub fn check(&mut self, share: &Share) -> Result<CheckedShare, ShareError> {
        check_share(
            &self.store,
            &self.blocks,
            Network::Testnet,
            share,
            self.now,
            &mut self.pow,
        )
    }

    /// Checks a share and adds it. Panics if a rule refuses it.
    pub fn add(&mut self, share: &Share) -> Hash256 {
        let checked = self
            .check(share)
            .unwrap_or_else(|error| panic!("the share is refused: {error}"));
        *self.store.insert(checked).id()
    }

    /// Adds a valid child of `parent`, ten seconds after it.
    pub fn extend(&mut self, parent: &Hash256, miner: Address) -> Hash256 {
        let timestamp = self.store.get(parent).unwrap().header().timestamp + 10;
        let share = self.child_of(parent, miner, timestamp);
        self.add(&share)
    }

    /// Adds a chain of `count` valid shares on `parent`, all by one miner.
    /// Returns their IDs, oldest first.
    pub fn extend_chain(&mut self, parent: &Hash256, count: usize, miner: Address) -> Vec<Hash256> {
        let mut ids = Vec::new();
        let mut tip = *parent;
        for _ in 0..count {
            tip = self.extend(&tip, miner);
            ids.push(tip);
        }
        ids
    }

    /// Makes a share a block: its hash meets the block difficulty.
    pub fn make_block(share: &mut Share) {
        share.header.nonce = u64::try_from(BLOCK_DIFFICULTY).unwrap();
    }

    /// Adds a valid share that is a block, which later shares build on.
    pub fn add_block(&mut self, share: &Share) -> Hash256 {
        let id = self.add(share);
        assert!(self.store.get(&id).unwrap().is_block_by_work());
        self.blocks.0.insert(
            id,
            PrevBlock {
                height: share.candidate.height,
                next_block_difficulty: BLOCK_DIFFICULTY,
                randomx_key: KEY,
            },
        );
        id
    }

    /// Adds a valid child of `parent` that includes the given uncles.
    pub fn extend_with_uncles(
        &mut self,
        parent: &Hash256,
        miner: Address,
        uncles: Vec<Hash256>,
    ) -> Hash256 {
        let timestamp = self.store.get(parent).unwrap().header().timestamp + 10;
        let share = self.child_with_uncles(parent, miner, timestamp, uncles);
        self.add(&share)
    }
}

/// The ID a share will have.
pub fn id_of(share: &Share) -> Hash256 {
    share_id(&share.header)
}
