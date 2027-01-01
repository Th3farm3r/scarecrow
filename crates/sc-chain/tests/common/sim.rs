//! One simulated node that mines with the stand-in for RandomX.
//!
//! The simulation keeps a count of the hashes a miner would have computed,
//! and a clock that runs at a fixed hash rate. Finding a share costs its
//! difficulty in hashes, so shares and blocks arrive at the pace the
//! difficulty rule aims for and the difficulties stay near their starting
//! values. A block is found whenever the work since the last block reaches
//! the block difficulty.

use sc_chain::template::{candidate_on, share_header_on};
use sc_chain::{BlockError, Chain, ChainError, NativeRuntime};
use sc_crypto::{block_candidate_id, share_id, tx_root};
use sc_primitives::constants::GENESIS_TIMESTAMP;
use sc_primitives::{Address, Block, BlockCandidate, Hash256, Share, Transaction};
use sc_sharechain::ShareError;

use super::fake_pow::FakePow;

/// The hash rate at which the starting difficulties give the target times:
/// 5,000 hashes in 10 seconds and 60,000 in 120.
pub const HASH_RATE: u128 = 500;

/// What the simulation mined in one step.
pub struct Mined {
    pub id: Hash256,
    pub is_block: bool,
    pub share: Share,
}

pub struct Sim {
    pub chain: Chain,
    pub pow: FakePow,
    /// Hashes computed since the genesis block.
    pub work: u128,
    /// Hashes computed since the last block was found.
    pub work_since_block: u128,
    /// How far the clock of the node that adds shares is ahead of the miners',
    /// in seconds: what it adds is that old.
    pub age: u64,
}

impl Sim {
    pub fn new() -> Sim {
        Sim {
            chain: Chain::new(Box::new(NativeRuntime)),
            pow: FakePow::new(),
            work: 0,
            work_since_block: 0,
            age: 0,
        }
    }

    /// A simulation that goes on with a chain that was opened from disk.
    /// The clock starts at the timestamp of the best share.
    pub fn with_chain(chain: Chain) -> Sim {
        let elapsed = chain.best_share().header().timestamp - GENESIS_TIMESTAMP;
        Sim {
            chain,
            pow: FakePow::new(),
            work: u128::from(elapsed) * HASH_RATE,
            work_since_block: 0,
            age: 0,
        }
    }

    /// Moves the clock on without mining, as if the miners stopped.
    pub fn wait(&mut self, seconds: u64) {
        self.work += u128::from(seconds) * HASH_RATE;
    }

    /// The simulated clock.
    pub fn now(&self) -> u64 {
        GENESIS_TIMESTAMP + u64::try_from(self.work / HASH_RATE).unwrap()
    }

    pub fn best_share(&self) -> Hash256 {
        *self.chain.best_share().id()
    }

    pub fn best_block(&self) -> Hash256 {
        *self.chain.best_block().id()
    }

    pub fn best_height(&self) -> u64 {
        self.chain.best_block().height()
    }

    /// Builds a valid share that is not a block: a child of `parent_share`
    /// whose candidate builds on `parent_block`. The work it costs moves the
    /// clock. The candidate's roots are left empty, because no share rule
    /// reads them.
    pub fn make_share(
        &mut self,
        parent_share: &Hash256,
        parent_block: &Hash256,
        miner: Address,
    ) -> Share {
        let parent = self.chain.shares().get(parent_share).unwrap();
        let block = self.chain.blocks().get(parent_block).unwrap();
        let probe = share_header_on(&self.chain, &parent, miner, 0).unwrap();
        self.work += probe.share_difficulty;
        self.work_since_block += probe.share_difficulty;

        let mut header = share_header_on(&self.chain, &parent, miner, self.now()).unwrap();
        let candidate = BlockCandidate {
            height: block.height() + 1,
            prev_block: *block.id(),
            tx_root: tx_root(&[]),
            state_root: Hash256::ZERO,
            block_difficulty: block.next_block_difficulty().unwrap(),
        };
        assert!(
            header.share_difficulty < candidate.block_difficulty,
            "the simulation expects shares to be easier than blocks"
        );
        header.block_commitment = block_candidate_id(&candidate);
        // With the stand-in, this nonce meets the share difficulty and no
        // higher one.
        header.nonce = u64::try_from(header.share_difficulty).unwrap();
        Share { header, candidate }
    }

    /// Builds a valid block: its share is a child of `parent_share`, and its
    /// candidate builds on `parent_block` and holds the given transactions.
    pub fn make_block(
        &mut self,
        parent_share: &Hash256,
        parent_block: &Hash256,
        miner: Address,
        transactions: Vec<Transaction>,
    ) -> Block {
        let parent = self.chain.shares().get(parent_share).unwrap();
        let block = self.chain.blocks().get(parent_block).unwrap();
        let probe = share_header_on(&self.chain, &parent, miner, 0).unwrap();
        self.work += probe.share_difficulty;

        let mut share_header = share_header_on(&self.chain, &parent, miner, self.now()).unwrap();
        let candidate = candidate_on(&self.chain, block, &share_header, &transactions).unwrap();
        share_header.block_commitment = block_candidate_id(&candidate);
        // This nonce meets the block difficulty, and so the share difficulty.
        share_header.nonce = u64::try_from(
            candidate
                .block_difficulty
                .max(share_header.share_difficulty),
        )
        .unwrap();
        Block {
            share_header,
            candidate,
            transactions,
        }
    }

    pub fn add_share(&mut self, share: &Share) -> Result<Hash256, ShareError> {
        let now = self.now() + self.age;
        match self.chain.add_share(share, now, &mut self.pow) {
            Ok(id) => Ok(id),
            Err(ChainError::Share(error)) => Err(error),
            Err(error) => panic!("the chain could not store a share: {error}"),
        }
    }

    pub fn add_block(&mut self, block: &Block) -> Result<Hash256, BlockError> {
        let now = self.now() + self.age;
        match self.chain.add_block(block, now, &mut self.pow) {
            Ok(id) => Ok(id),
            Err(ChainError::Block(error)) => Err(error),
            Err(error) => panic!("the chain could not store a block: {error}"),
        }
    }

    /// Mines a share that is not a block on the best share, and adds it.
    pub fn mine_share(&mut self, miner: Address) -> Mined {
        let share = self.make_share(&self.best_share(), &self.best_block(), miner);
        let id = self.add_share(&share).unwrap();
        Mined {
            id,
            is_block: false,
            share,
        }
    }

    /// Mines a block on the best share and the best block, and adds it.
    pub fn mine_block(&mut self, miner: Address, transactions: Vec<Transaction>) -> Mined {
        let block = self.make_block(&self.best_share(), &self.best_block(), miner, transactions);
        let id = self.add_block(&block).unwrap();
        self.work_since_block = 0;
        assert_eq!(
            self.best_block(),
            id,
            "a block on the best block is the new best block"
        );
        Mined {
            id,
            is_block: true,
            share: Share {
                header: block.share_header,
                candidate: block.candidate,
            },
        }
    }

    /// Mines the next share as a miner would find it: a block if the work
    /// since the last block has reached the block difficulty, and a plain
    /// share otherwise. The transactions go into the block, if it is one.
    pub fn mine(&mut self, miner: Address, transactions: Vec<Transaction>) -> Mined {
        let block_difficulty = self.chain.best_block().next_block_difficulty().unwrap();
        let share_difficulty = sc_sharechain::window::share_difficulty_after(
            self.chain.shares(),
            self.chain.best_share(),
        )
        .unwrap();
        if self.work_since_block + share_difficulty >= block_difficulty {
            self.mine_block(miner, transactions)
        } else {
            self.mine_share(miner)
        }
    }

    /// Mines plain shares and blocks until `count` more blocks exist.
    pub fn mine_blocks(&mut self, count: u64, miner: Address) {
        let target = self.best_height() + count;
        while self.best_height() < target {
            self.mine(miner, Vec::new());
        }
    }
}

/// The ID of a share.
pub fn id_of(share: &Share) -> Hash256 {
    share_id(&share.header)
}
