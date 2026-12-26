//! What a miner hashes next: a share header and its block candidate, built
//! on the best share and the best block.

use std::fmt;

use sc_crypto::{block_candidate_id, tx_root};
use sc_pow::difficulty::DifficultyError;
use sc_primitives::{Address, Block, BlockCandidate, Hash256, ShareHeader, Transaction};
use sc_sharechain::StoredShare;
use sc_sharechain::uncles::choose_uncles;
use sc_sharechain::window::{median_timestamp_after, share_difficulty_after};

use crate::block_index::StoredBlock;
use crate::block_rules::{BlockError, apply_block};
use crate::chain::Chain;
use crate::state_root::state_root;
use crate::storage::StorageError;

/// Why a template could not be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateError {
    /// A height would pass the 64-bit limit.
    HeightOverflows,
    /// The next difficulty of a chain could not be computed.
    Difficulty(DifficultyError),
    /// The transactions do not form a valid block.
    Block(BlockError),
    /// The state after the parent block could not be read.
    Storage(StorageError),
}

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TemplateError::HeightOverflows => write!(f, "a height passes the 64-bit limit"),
            TemplateError::Difficulty(error) => write!(f, "{error}"),
            TemplateError::Block(error) => write!(f, "{error}"),
            TemplateError::Storage(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for TemplateError {}

/// A block for a miner to hash, with the RandomX key to hash it under. The
/// miner varies the nonce of `block.share_header`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    /// The block, with a nonce of zero.
    pub block: Block,
    /// The RandomX key for this block's height.
    pub randomx_key: Hash256,
}

/// The share header of a child of the share `parent`, with a nonce of zero
/// and an empty `block_commitment`.
///
/// `now` is the miner's clock. The timestamp is the clock, or one second
/// after the median of the last 11 shares if the clock is not later than it.
pub fn share_header_on(
    chain: &Chain,
    parent: &StoredShare,
    miner: Address,
    now: u64,
) -> Result<ShareHeader, TemplateError> {
    let median = median_timestamp_after(chain.shares(), parent);
    let share_height = parent
        .height()
        .checked_add(1)
        .ok_or(TemplateError::HeightOverflows)?;
    Ok(ShareHeader {
        version: chain.rule_heights().share_version(share_height),
        chain_id: chain.network().chain_id(),
        share_height,
        prev_share: *parent.id(),
        uncles: choose_uncles(chain.shares(), parent),
        miner,
        share_difficulty: share_difficulty_after(chain.shares(), parent)
            .map_err(TemplateError::Difficulty)?,
        timestamp: now.max(median.saturating_add(1)),
        block_commitment: Hash256::ZERO,
        nonce: 0,
    })
}

/// The block candidate of a child of the block `parent`, holding the given
/// transactions, for a share with the given header.
///
/// The state root depends on the share header, because the header names the
/// miner who receives rounding dust and the parent share where the payout
/// window ends.
pub fn candidate_on(
    chain: &Chain,
    parent: &StoredBlock,
    share_header: &ShareHeader,
    transactions: &[Transaction],
) -> Result<BlockCandidate, TemplateError> {
    let height = parent
        .height()
        .checked_add(1)
        .ok_or(TemplateError::HeightOverflows)?;
    let parent_state = chain
        .state_after(parent.id())
        .map_err(TemplateError::Storage)?;
    let state = apply_block(
        &parent_state,
        chain.runtime(),
        chain.network(),
        chain.shares(),
        share_header,
        height,
        transactions,
    )
    .map_err(TemplateError::Block)?;
    Ok(BlockCandidate {
        height,
        prev_block: *parent.id(),
        tx_root: tx_root(transactions),
        state_root: state_root(&state),
        block_difficulty: parent
            .next_block_difficulty()
            .map_err(TemplateError::Difficulty)?,
    })
}

/// A full template: the next share on the best share, committing to the next
/// block on the best block.
///
/// The miner builds on the best share and the best block. The best share
/// chain contains the share of the best block, so a block found from this
/// template has its parent block's share as an ancestor.
pub fn build_template(
    chain: &Chain,
    miner: Address,
    now: u64,
    transactions: Vec<Transaction>,
) -> Result<Template, TemplateError> {
    let parent_block = chain.best_block();
    let mut share_header = share_header_on(chain, chain.best_share(), miner, now)?;
    let candidate = candidate_on(chain, parent_block, &share_header, &transactions)?;
    share_header.block_commitment = block_candidate_id(&candidate);
    Ok(Template {
        randomx_key: *parent_block.randomx_key_for_children(),
        block: Block {
            share_header,
            candidate,
            transactions,
        },
    })
}
