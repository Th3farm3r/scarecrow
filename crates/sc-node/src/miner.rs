//! The built-in miner.
//!
//! A miner takes a template from the chain, searches for a nonce whose
//! RandomX hash meets the share difficulty, and hands the result back to the
//! chain: as a block if the hash also meets the block difficulty, and as a
//! share otherwise. The chain checks it like anything else it receives, with
//! its own hash in light mode.
//!
//! [`Miner::search`] is deterministic. It returns the lowest nonce that meets
//! the difficulty, whatever the number of threads, so a run can be repeated.
//! A miner on a running node uses [`Miner::search_while`] instead, which goes
//! on until there is something else to do.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use sc_chain::{Chain, ChainError, Template, TemplateError, build_template};
use sc_pow::randomx::{Cache, Dataset, FastVm, HASH_LEN, RandomxError};
use sc_pow::{ProofOfWork, meets_difficulty};
use sc_primitives::{Address, Hash256, Share, ShareHeader, Transaction, encode};

/// Why a mining step failed.
#[derive(Debug)]
pub enum MinerError {
    /// A miner needs at least one thread.
    NoThreads,
    /// No template could be built.
    Template(TemplateError),
    /// RandomX could not be set up.
    Randomx(RandomxError),
    /// The chain did not take the share that was found.
    Share(ChainError),
    /// The chain did not take the block that was found.
    Block(ChainError),
}

impl fmt::Display for MinerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MinerError::NoThreads => write!(f, "a miner needs at least one thread"),
            MinerError::Template(error) => write!(f, "no template: {error}"),
            MinerError::Randomx(error) => write!(f, "{error}"),
            MinerError::Share(error) => write!(f, "the mined share was not taken: {error}"),
            MinerError::Block(error) => write!(f, "the mined block was not taken: {error}"),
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

/// What a mining thread hashes with: a RandomX machine in fast mode, or a
/// stand-in in tests.
pub trait Machine: Send {
    /// The hash of `input`.
    fn hash(&mut self, input: &[u8]) -> [u8; HASH_LEN];
}

impl Machine for FastVm {
    fn hash(&mut self, input: &[u8]) -> [u8; HASH_LEN] {
        FastVm::hash(self, input)
    }
}

/// Makes the machines for a key, one for each thread.
pub type MakeMachines =
    dyn FnMut(&Hash256, usize) -> Result<Vec<Box<dyn Machine>>, RandomxError> + Send;

/// How a search ended that went on until something else was to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Searched {
    /// A nonce that meets the share difficulty, with its hash.
    pub found: Option<(u64, Hash256)>,
    /// The hashes computed since the last look.
    pub hashes: u64,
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
    machines: Vec<Box<dyn Machine>>,
    make: Box<MakeMachines>,
}

/// The machines of a real miner. They share one dataset.
fn fast_machines(key: &Hash256, threads: usize) -> Result<Vec<Box<dyn Machine>>, RandomxError> {
    let cache = Cache::new(key.as_bytes())?;
    let dataset = Arc::new(Dataset::new(&cache, threads)?);
    let machine = |_| Ok(Box::new(FastVm::new(Arc::clone(&dataset))?) as Box<dyn Machine>);
    (0..threads).map(machine).collect()
}

impl Miner {
    /// A miner that hashes on `threads` threads.
    pub fn new(threads: usize) -> Result<Miner, MinerError> {
        Miner::with_machines(threads, Box::new(fast_machines))
    }

    /// A miner whose machines `make` makes. For tests: a real one comes from
    /// [`Miner::new`].
    pub fn with_machines(threads: usize, make: Box<MakeMachines>) -> Result<Miner, MinerError> {
        if threads == 0 {
            return Err(MinerError::NoThreads);
        }
        Ok(Miner {
            threads,
            key: None,
            machines: Vec::new(),
            make,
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
    pub fn prepare(&mut self, key: &Hash256) -> Result<(), RandomxError> {
        if self.key.as_ref() == Some(key) {
            return Ok(());
        }
        // Release the old dataset before building the new one.
        self.machines.clear();
        self.key = None;
        self.machines = (self.make)(key, self.threads)?;
        self.key = Some(*key);
        Ok(())
    }

    /// Searches until a hash under `key` meets the header's share difficulty,
    /// or `look` says to stop.
    ///
    /// `look` runs every `look_every`, beside the threads, with the number of
    /// hashes computed since it last ran. The threads don't wait for it, nor
    /// for each other: if they met after every batch of hashes, each would
    /// stand still until the slowest is there. Each thread ends with the hash
    /// it is at.
    pub fn search_while<E>(
        &mut self,
        header: &ShareHeader,
        look_every: Duration,
        mut look: impl FnMut(u64) -> Result<bool, E>,
    ) -> Result<Searched, E> {
        let (stop, hashes) = (AtomicBool::new(false), AtomicU64::new(0));
        let threads = self.machines.len();
        let (found, finds) = mpsc::channel();
        let looked = std::thread::scope(|scope| {
            for (first, machine) in self.machines.iter_mut().enumerate() {
                let (stop, hashes, found) = (&stop, &hashes, found.clone());
                let mut header = header.clone();
                scope.spawn(move || {
                    // Thread 2 of 16 tries 2, 18, 34 and so on.
                    for nonce in (first as u64..=u64::MAX).step_by(threads) {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        header.nonce = nonce;
                        let hash = Hash256(machine.hash(&encode(&header)));
                        hashes.fetch_add(1, Ordering::Relaxed);
                        if meets_difficulty(&hash, header.share_difficulty) {
                            stop.store(true, Ordering::Relaxed);
                            // The search may be over already.
                            let _ = found.send((nonce, hash));
                            return;
                        }
                    }
                });
            }
            drop(found);
            let looked = loop {
                match finds.recv_timeout(look_every) {
                    Ok(find) => break Ok(Some(find)),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break Ok(None),
                }
                match look(hashes.swap(0, Ordering::Relaxed)) {
                    Ok(true) => {}
                    Ok(false) => break Ok(None),
                    Err(error) => break Err(error),
                }
            };
            stop.store(true, Ordering::Relaxed);
            looked
        })?;
        Ok(Searched {
            // One found while the look said to stop is not thrown away.
            found: looked.or_else(|| finds.try_recv().ok()),
            hashes: hashes.into_inner(),
        })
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
