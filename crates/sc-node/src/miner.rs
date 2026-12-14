//! The built-in miner.
//!
//! A miner takes a template from the chain, searches for a nonce whose
//! RandomX hash meets the share difficulty, and hands the result back to the
//! chain: as a block if the hash also meets the block difficulty, and as a
//! share otherwise. The chain checks it like anything else it receives, with
//! its own hash in light mode.
//!
//! The search is deterministic. It returns the lowest nonce that meets the
//! difficulty, whatever the number of threads, so a run can be repeated.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use sc_chain::{BlockError, Chain, Template, TemplateError, build_template};
use sc_pow::randomx::{Cache, Dataset, FastVm, RandomxError};
use sc_pow::{ProofOfWork, meets_difficulty};
use sc_primitives::{Address, Hash256, Share, ShareHeader, Transaction, encode};
use sc_sharechain::ShareError;

/// Why a mining step failed.
#[derive(Debug)]
pub enum MinerError {
    /// A miner needs at least one thread.
    NoThreads,
    /// No template could be built.
    Template(TemplateError),
    /// RandomX could not be set up.
    Randomx(RandomxError),
    /// The chain refused the share that was found.
    Share(ShareError),
    /// The chain refused the block that was found.
    Block(BlockError),
}

impl fmt::Display for MinerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MinerError::NoThreads => write!(f, "a miner needs at least one thread"),
            MinerError::Template(error) => write!(f, "no template: {error}"),
            MinerError::Randomx(error) => write!(f, "{error}"),
            MinerError::Share(error) => write!(f, "the mined share was refused: {error}"),
            MinerError::Block(error) => write!(f, "the mined block was refused: {error}"),
        }
    }
}

impl std::error::Error for MinerError {}

/// A nonce that meets the share difficulty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    /// The nonce.
    pub nonce: u64,
    /// The proof-of-work hash of the header with that nonce.
    pub pow_hash: Hash256,
    /// How many nonces a search in order would have tried to find it,
    /// counting from the first nonce of the search.
    pub hashes: u64,
}

/// What one mining step did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// No nonce in the range met the share difficulty.
    NothingFound {
        /// How many nonces were tried.
        hashes: u64,
    },
    /// A share that is not a block was found and added to the chain.
    Share {
        /// The share's ID.
        id: Hash256,
        /// How many nonces a search in order would have tried.
        hashes: u64,
    },
    /// A block was found and added to the chain.
    Block {
        /// The block's ID.
        id: Hash256,
        /// How many nonces a search in order would have tried.
        hashes: u64,
    },
}

/// Searches for nonces with RandomX in fast mode.
///
/// The dataset for a key takes about 2 GB and a few seconds to build. The
/// miner keeps the one for the last key it was asked for.
pub struct Miner {
    threads: usize,
    /// The key of the machines below.
    key: Option<Hash256>,
    /// One machine for each thread.
    machines: Vec<FastVm>,
}

impl Miner {
    /// A miner that hashes on `threads` threads.
    pub fn new(threads: usize) -> Result<Miner, MinerError> {
        if threads == 0 {
            return Err(MinerError::NoThreads);
        }
        Ok(Miner {
            threads,
            key: None,
            machines: Vec::new(),
        })
    }

    /// The number of threads.
    pub fn threads(&self) -> usize {
        self.threads
    }

    /// The key the miner is ready to hash under.
    pub fn key(&self) -> Option<&Hash256> {
        self.key.as_ref()
    }

    /// Makes the machines for `key` ready, unless they already are.
    fn prepare(&mut self, key: &Hash256) -> Result<(), RandomxError> {
        if self.key.as_ref() == Some(key) {
            return Ok(());
        }
        // Release the old dataset before building the new one.
        self.machines.clear();
        self.key = None;
        let cache = Cache::new(key.as_bytes())?;
        let dataset = Arc::new(Dataset::new(&cache, self.threads)?);
        for _ in 0..self.threads {
            self.machines.push(FastVm::new(Arc::clone(&dataset))?);
        }
        self.key = Some(*key);
        Ok(())
    }

    /// Searches the nonces from `first_nonce` on, at most `max_hashes` of
    /// them, for one whose hash under `key` meets `share_difficulty`.
    ///
    /// Returns the lowest such nonce in the range, or `None`. The result
    /// does not depend on the number of threads.
    pub fn search(
        &mut self,
        key: &Hash256,
        header: &ShareHeader,
        first_nonce: u64,
        max_hashes: u64,
    ) -> Result<Option<Found>, RandomxError> {
        self.prepare(key)?;
        let ranges = nonce_ranges(first_nonce, max_hashes, self.threads as u64);
        // The lowest nonce found so far. Threads stop once they are past it.
        let lowest = AtomicU64::new(u64::MAX);
        let difficulty = header.share_difficulty;

        let found: Vec<Option<(u64, Hash256)>> = std::thread::scope(|scope| {
            let lowest = &lowest;
            let handles: Vec<_> = self
                .machines
                .iter_mut()
                .zip(ranges)
                .map(|(machine, (start, count))| {
                    let mut header = header.clone();
                    scope.spawn(move || {
                        for offset in 0..count {
                            // `nonce_ranges` keeps every nonce within 64 bits.
                            let nonce = start + offset;
                            if nonce > lowest.load(Ordering::Relaxed) {
                                return None;
                            }
                            header.nonce = nonce;
                            let hash = Hash256(machine.hash(&encode(&header)));
                            if meets_difficulty(&hash, difficulty) {
                                lowest.fetch_min(nonce, Ordering::Relaxed);
                                return Some((nonce, hash));
                            }
                        }
                        None
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("a mining thread does not panic"))
                .collect()
        });

        // Each thread reports the lowest hit of its own range, and the
        // ranges are in order, so the first report is the lowest of all.
        Ok(found
            .into_iter()
            .flatten()
            .next()
            .map(|(nonce, pow_hash)| Found {
                nonce,
                pow_hash,
                hashes: nonce - first_nonce + 1,
            }))
    }
}

/// Divides the nonces from `first_nonce` on, `count` of them, among threads,
/// as (first nonce, count). The ranges are in order and do not overlap. The
/// search stops at the largest 64-bit nonce. `threads` must not be zero.
pub fn nonce_ranges(first_nonce: u64, count: u64, threads: u64) -> Vec<(u64, u64)> {
    // The nonces from `first_nonce` to the largest one.
    let available = (u64::MAX - first_nonce).saturating_add(1);
    let count = count.min(available);
    let per_thread = count / threads;
    let extra = count % threads;
    let mut ranges = Vec::new();
    let mut start = first_nonce;
    for index in 0..threads {
        // The first `extra` threads take one nonce more.
        let size = per_thread + u64::from(index < extra);
        ranges.push((start, size));
        start = start.saturating_add(size);
    }
    ranges
}

/// One step of mining on the best chain.
///
/// Builds a template for `miner_address` at the time `now`, searches at most
/// `max_hashes` nonces, and adds what it finds to the chain: a block if the
/// hash meets the block difficulty, and a share if it does not. The chain
/// checks it with `verifier`, as it checks what other nodes send.
///
/// A caller repeats the step. Each call builds a new template, so the
/// timestamp follows the clock and a new best share is picked up.
pub fn mine_step(
    chain: &mut Chain,
    verifier: &mut dyn ProofOfWork,
    miner: &mut Miner,
    miner_address: Address,
    now: u64,
    transactions: Vec<Transaction>,
    max_hashes: u64,
) -> Result<Step, MinerError> {
    let Template {
        mut block,
        randomx_key,
    } = build_template(chain, miner_address, now, transactions).map_err(MinerError::Template)?;

    let found = miner
        .search(&randomx_key, &block.share_header, 0, max_hashes)
        .map_err(MinerError::Randomx)?;
    let Some(found) = found else {
        return Ok(Step::NothingFound { hashes: max_hashes });
    };
    block.share_header.nonce = found.nonce;

    if meets_difficulty(&found.pow_hash, block.candidate.block_difficulty) {
        let id = chain
            .add_block(&block, now, verifier)
            .map_err(MinerError::Block)?;
        Ok(Step::Block {
            id,
            hashes: found.hashes,
        })
    } else {
        let share = Share {
            header: block.share_header,
            candidate: block.candidate,
        };
        let id = chain
            .add_share(&share, now, verifier)
            .map_err(MinerError::Share)?;
        Ok(Step::Share {
            id,
            hashes: found.hashes,
        })
    }
}
