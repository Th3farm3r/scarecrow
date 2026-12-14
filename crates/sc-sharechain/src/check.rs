//! Runs every share rule on a share.

use sc_crypto::share_id;
use sc_pow::ProofOfWork;
use sc_primitives::{Hash256, Network, Share};

use crate::error::ShareError;
use crate::rules;
use crate::store::ShareStore;
use crate::window::{median_timestamp_after, share_difficulty_after};

/// What a share's candidate needs to know about the block it builds on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrevBlock {
    /// The height of that block.
    pub height: u64,
    /// The block difficulty required of its children: the LWMA-1 result for
    /// it.
    pub next_block_difficulty: u128,
    /// The RandomX key for its children: the ID of the key block on its
    /// chain.
    pub randomx_key: Hash256,
}

/// The node's knowledge of valid blocks, as far as the share rules need it.
/// `sc-chain` implements it.
pub trait KnownBlocks {
    /// What is known about the block with this ID, or `None` if it is not a
    /// known valid block.
    fn prev_block(&self, id: &Hash256) -> Option<PrevBlock>;
}

/// A share that has passed every share rule. Only [`check_share`] makes one,
/// and [`ShareStore::insert`] accepts nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckedShare {
    id: Hash256,
    share: Share,
    pow_hash: Hash256,
    cumulative_difficulty: u128,
}

impl CheckedShare {
    /// The share's ID.
    pub fn id(&self) -> &Hash256 {
        &self.id
    }

    /// The share's proof-of-work hash.
    pub fn pow_hash(&self) -> &Hash256 {
        &self.pow_hash
    }

    pub(crate) fn into_parts(self) -> (Hash256, Share, Hash256, u128) {
        (
            self.id,
            self.share,
            self.pow_hash,
            self.cumulative_difficulty,
        )
    }
}

/// A share that has passed every share rule but the proof of work. Only
/// [`precheck_share`] makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrecheckedShare {
    randomx_key: Hash256,
    cumulative_difficulty: u128,
}

/// Checks a share against every share rule except the proof of work: the
/// version, the chain ID, the parent and height, the candidate, the
/// difficulty field, the timestamp and the uncles.
///
/// These rules only look things up, so they cost almost nothing. A node runs
/// them before it decides to spend a proof-of-work check on a share.
///
/// `now` is the node's clock in seconds since the Unix epoch. Only the rule
/// on timestamps ahead of the clock reads it.
pub fn precheck_share(
    store: &ShareStore,
    blocks: &dyn KnownBlocks,
    network: Network,
    share: &Share,
    now: u64,
) -> Result<PrecheckedShare, ShareError> {
    let header = &share.header;
    let candidate = &share.candidate;

    rules::version_is_known(header)?;
    rules::chain_id_matches(header, network)?;

    // Rule 1: the parent.
    let parent = rules::parent_is_known(store, header)?;
    rules::height_follows_parent(header, parent.header())?;

    // Rule 5: the candidate.
    rules::commitment_matches_candidate(header, candidate)?;
    let prev_block = blocks.prev_block(&candidate.prev_block);
    rules::candidate_extends_a_known_block(candidate, prev_block.as_ref())?;
    let prev_block = prev_block.expect("the rule above refuses an unknown block");

    // Rule 2, second half: the difficulty.
    let expected_difficulty =
        share_difficulty_after(store, parent).map_err(ShareError::Difficulty)?;
    rules::share_difficulty_is_correct(header, expected_difficulty)?;

    // Rule 3: the timestamp.
    rules::timestamp_is_after_the_median(header, median_timestamp_after(store, parent))?;
    rules::timestamp_is_not_too_far_ahead(header, now)?;

    // Rule 4: the uncles.
    let uncles = rules::uncles_are_known(store, header)?;
    rules::uncles_are_not_repeated(header)?;
    rules::uncle_heights_are_in_range(header, &uncles)?;
    rules::uncles_are_not_ancestors(store, header, &uncles)?;
    rules::uncle_parents_are_ancestors(store, header, &uncles)?;
    rules::uncles_are_not_already_included(store, header, &uncles)?;

    // Each uncle adds its full difficulty to the chain.
    let mut cumulative_difficulty = parent
        .cumulative_difficulty()
        .checked_add(header.share_difficulty)
        .ok_or(ShareError::CumulativeDifficultyOverflows)?;
    for uncle in &uncles {
        cumulative_difficulty = cumulative_difficulty
            .checked_add(uncle.header().share_difficulty)
            .ok_or(ShareError::CumulativeDifficultyOverflows)?;
    }

    Ok(PrecheckedShare {
        randomx_key: prev_block.randomx_key,
        cumulative_difficulty,
    })
}

/// Checks a share against every share rule.
///
/// The rules that only look things up run first, in [`precheck_share`]. The
/// proof-of-work hash, which costs far more than all of them together, is
/// computed last and at most once, so a share that breaks a cheap rule costs
/// this node almost nothing.
///
/// `now` is the node's clock in seconds since the Unix epoch. Only the rule
/// on timestamps ahead of the clock reads it.
pub fn check_share(
    store: &ShareStore,
    blocks: &dyn KnownBlocks,
    network: Network,
    share: &Share,
    now: u64,
    pow: &mut dyn ProofOfWork,
) -> Result<CheckedShare, ShareError> {
    let prechecked = precheck_share(store, blocks, network, share, now)?;
    let header = &share.header;

    // Rule 2, first half: the proof of work.
    let pow_hash = pow
        .pow_hash(&prechecked.randomx_key, header)
        .map_err(ShareError::ProofOfWorkUnavailable)?;
    rules::proof_of_work_meets_share_difficulty(&pow_hash, header)?;

    Ok(CheckedShare {
        id: share_id(header),
        share: share.clone(),
        pow_hash,
        cumulative_difficulty: prechecked.cumulative_difficulty,
    })
}
