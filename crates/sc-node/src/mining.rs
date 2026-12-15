//! Mining on a running node.
//!
//! [`run`] takes a template from the node, searches nonces with RandomX in
//! fast mode on threads of its own, and hands what it finds to the node,
//! which checks it like anything else and sends it to peers. It builds a new
//! template whenever the node's best share, best block or pool changes, and
//! between batches of hashes it checks whether one did.
//!
//! The transactions in a template are the pool's, highest fee per byte
//! first, each sender's in nonce order.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use sc_chain::{Template, build_template};
use sc_net::{Clock, NodeHandle};
use sc_pow::meets_difficulty;
use sc_primitives::constants::MAX_BLOCK_SIZE;
use sc_primitives::{Address, Hash256, Share};

use crate::miner::{Miner, MinerError};

/// How many hashes each thread computes between checks for a new best
/// share, best block or pool. In fast mode a batch takes a fraction of a
/// second.
pub const HASHES_PER_THREAD_PER_BATCH: u64 = 256;

/// What the mining loop has done, for logs and measurements.
#[derive(Debug, Default)]
pub struct MiningStats {
    /// Hashes computed.
    pub hashes: AtomicU64,
    /// Shares found that are not blocks.
    pub shares: AtomicU64,
    /// Blocks found.
    pub blocks: AtomicU64,
}

/// What a template was built on. A change in any of them makes it out of
/// date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Basis {
    best_share: Hash256,
    best_block: Hash256,
    pool: u64,
}

/// Why mining stopped.
#[derive(Debug)]
pub enum MiningError {
    /// The node stopped.
    NodeStopped,
    /// The miner failed.
    Miner(MinerError),
}

impl std::fmt::Display for MiningError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MiningError::NodeStopped => write!(f, "the node stopped"),
            MiningError::Miner(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for MiningError {}

/// Mines on `node` for `address` with `threads` threads until `stop` is set
/// or the node stops.
pub fn run(
    node: &NodeHandle,
    address: Address,
    threads: usize,
    clock: Arc<dyn Clock>,
    stop: &AtomicBool,
    stats: &MiningStats,
) -> Result<(), MiningError> {
    let mut miner = Miner::new(threads).map_err(MiningError::Miner)?;
    let batch = HASHES_PER_THREAD_PER_BATCH * threads as u64;
    while !stop.load(Ordering::Relaxed) {
        let now = clock.now();
        let (template, basis) = node
            .call(move |node| {
                let chain = node.chain();
                let transactions = node.pool().select(
                    chain.best_state(),
                    chain.runtime(),
                    node.network(),
                    MAX_BLOCK_SIZE / 2,
                );
                let template = build_template(chain, address, now, transactions);
                let basis = Basis {
                    best_share: *chain.best_share().id(),
                    best_block: *chain.best_block().id(),
                    pool: node.pool().generation(),
                };
                (template, basis)
            })
            .ok_or(MiningError::NodeStopped)?;
        let Template {
            mut block,
            randomx_key,
        } = match template {
            Ok(template) => template,
            Err(error) => {
                tracing::warn!("no mining template: {error}");
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
        };

        // Search this template until a share is found or it is out of date.
        let mut first_nonce = 0u64;
        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let found = miner
                .search(&randomx_key, &block.share_header, first_nonce, batch)
                .map_err(|error| MiningError::Miner(MinerError::Randomx(error)))?;
            if let Some(found) = found {
                stats.hashes.fetch_add(found.hashes, Ordering::Relaxed);
                block.share_header.nonce = found.nonce;
                let is_block = meets_difficulty(&found.pow_hash, block.candidate.block_difficulty);
                let result = if is_block {
                    let block = block.clone();
                    node.call(move |node| node.submit_block(block))
                } else {
                    let share = Share {
                        header: block.share_header.clone(),
                        candidate: block.candidate.clone(),
                    };
                    node.call(move |node| node.submit_share(share))
                }
                .ok_or(MiningError::NodeStopped)?;
                match result {
                    Ok(id) if is_block => {
                        stats.blocks.fetch_add(1, Ordering::Relaxed);
                        tracing::info!(%id, height = block.candidate.height, "mined a block");
                    }
                    Ok(_) => {
                        stats.shares.fetch_add(1, Ordering::Relaxed);
                    }
                    // The node moved on while the search ran.
                    Err(error) => tracing::warn!("a mined share was not taken: {error}"),
                }
                // Wait until the node has taken it, so the next template
                // builds on it.
                let id = sc_crypto::share_id(&block.share_header);
                for _ in 0..200 {
                    let held = node
                        .call(move |node| node.chain().shares().contains(&id))
                        .ok_or(MiningError::NodeStopped)?;
                    if held {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                break;
            }
            stats.hashes.fetch_add(batch, Ordering::Relaxed);
            first_nonce = first_nonce.saturating_add(batch);
            let current = node
                .call(|node| Basis {
                    best_share: *node.chain().best_share().id(),
                    best_block: *node.chain().best_block().id(),
                    pool: node.pool().generation(),
                })
                .ok_or(MiningError::NodeStopped)?;
            if current != basis {
                break;
            }
        }
    }
    Ok(())
}
