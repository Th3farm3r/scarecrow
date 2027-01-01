//! Runs every share rule on a share.

use sc_crypto::share_id;
use sc_pow::ProofOfWork;
use sc_pow::randomx::RandomxError;
use sc_primitives::{Hash256, Network, Share, ShareHeader};

use crate::checkpoint::Vouch;
use crate::error::ShareError;
use crate::rules;
use crate::store::{ShareStore, Work};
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

/// A share that has passed every share rule, or whose work is vouched for and
/// that has passed the others. Only the functions of this module make one, and [`ShareStore::insert`] accepts nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckedShare {
    id: Hash256,
    share: Share,
    work: Work,
    cumulative_difficulty: u128,
}

impl CheckedShare {
    /// The share's ID.
    pub fn id(&self) -> &Hash256 {
        &self.id
    }

    /// What is known of the share's work.
    pub fn work(&self) -> Work {
        self.work
    }

    pub(crate) fn into_parts(self) -> (Hash256, Share, Work, u128) {
        (self.id, self.share, self.work, self.cumulative_difficulty)
    }
}

/// A share that has passed every share rule but the proof of work. Only
/// [`precheck_share`] makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrecheckedShare {
    job: PowJob,
    cumulative_difficulty: u128,
}

impl PrecheckedShare {
    /// The proof-of-work hash the share still needs.
    pub fn job(&self) -> &PowJob {
        &self.job
    }

    /// The proof-of-work hash the share still needs.
    pub fn into_job(self) -> PowJob {
        self.job
    }
}

/// A proof-of-work hash to compute: a share header with a RandomX key.
///
/// [`precheck_share`] makes one with the key the share rules require.
/// Header sync makes one with [`PowJob::for_header`], before the share chain
/// behind the header is known. Either way, [`check_share_with_pow`] compares
/// the key with the one the rules require before it uses the hash.
///
/// A job can be sent to another thread, so that a node computes hashes away
/// from its networking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowJob {
    share_id: Hash256,
    randomx_key: Hash256,
    header: ShareHeader,
}

impl PowJob {
    /// A job for a header under a key the caller derived itself.
    pub fn for_header(header: &ShareHeader, randomx_key: Hash256) -> PowJob {
        PowJob {
            share_id: share_id(header),
            randomx_key,
            header: header.clone(),
        }
    }

    /// The ID of the share whose hash this is.
    pub fn share_id(&self) -> &Hash256 {
        &self.share_id
    }

    /// Computes the hash.
    pub fn run(&self, pow: &mut dyn ProofOfWork) -> Result<ComputedPow, RandomxError> {
        let hash = pow.pow_hash(&self.randomx_key, &self.header)?;
        Ok(ComputedPow {
            share_id: self.share_id,
            randomx_key: self.randomx_key,
            hash,
        })
    }
}

/// The proof-of-work hash of one share, computed by [`PowJob::run`] and by
/// nothing else. It names the share and the key, and the share rules check
/// both before they use the hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComputedPow {
    share_id: Hash256,
    randomx_key: Hash256,
    hash: Hash256,
}

impl ComputedPow {
    /// The ID of the share whose hash this is.
    pub fn share_id(&self) -> &Hash256 {
        &self.share_id
    }

    /// The hash.
    pub fn hash(&self) -> &Hash256 {
        &self.hash
    }

    /// Whether this is what `job` computes: the same share under the same key.
    pub fn is_of(&self, job: &PowJob) -> bool {
        self.share_id == job.share_id && self.randomx_key == job.randomx_key
    }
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

    let heights = store.rule_heights();
    rules::version_is_of_its_height(header, heights)?;
    rules::chain_id_matches(header, network)?;

    // Rule 1: the parent.
    let parent = rules::parent_is_known(store, header)?;
    rules::height_follows_parent(header, parent.header())?;

    // Rule 5: the candidate.
    rules::candidate_names_the_newest_block(&parent, candidate)?;
    rules::commitment_matches_candidate(header, candidate)?;
    let prev_block = blocks.prev_block(&candidate.prev_block);
    rules::candidate_extends_a_known_block(candidate, prev_block.as_ref())?;
    let prev_block = prev_block.expect("the rule above refuses an unknown block");

    // Rule 2, second half: the difficulty.
    let expected_difficulty =
        share_difficulty_after(store, &parent).map_err(ShareError::Difficulty)?;
    rules::share_difficulty_is_correct(header, expected_difficulty)?;

    // Rule 3: the timestamp.
    rules::timestamp_is_after_the_median(header, median_timestamp_after(store, &parent))?;
    rules::timestamp_is_not_too_far_ahead(header, now)?;

    // Rule 4: the uncles.
    let uncles = rules::uncles_are_known(store, header)?;
    rules::uncles_are_not_repeated(header)?;
    let max_depth = heights.max_uncle_depth(header.share_height);
    rules::uncle_heights_are_in_range(header, &uncles, max_depth)?;
    rules::uncles_are_not_ancestors(store, header, &uncles)?;
    if heights.has_deep_uncles(header.share_height) {
        rules::uncle_branches_lost_to_a_block(store, header, &parent, &uncles)?;
    } else {
        rules::uncle_parents_are_ancestors(store, header, &uncles)?;
    }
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
        job: PowJob {
            share_id: share_id(header),
            randomx_key: prev_block.randomx_key,
            header: header.clone(),
        },
        cumulative_difficulty,
    })
}

/// Checks a share against every share rule.
///
/// The rules that only look things up run first, in [`precheck_share`]. The
/// proof-of-work hash, which costs far more than all of them together, is
/// computed next and at most once, so a share that breaks a cheap rule costs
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
    let computed = prechecked
        .job
        .run(pow)
        .map_err(ShareError::ProofOfWorkUnavailable)?;
    finish_check(share, prechecked, &computed)
}

/// Checks a share against every share rule, as [`check_share`] does, with a
/// proof-of-work hash computed beforehand from the share's [`PowJob`].
///
/// The hash must be for this share and under the key the rules require of it
/// now. Otherwise the share is refused with
/// [`ShareError::ProofOfWorkForAnotherShare`].
pub fn check_share_with_pow(
    store: &ShareStore,
    blocks: &dyn KnownBlocks,
    network: Network,
    share: &Share,
    now: u64,
    computed: &ComputedPow,
) -> Result<CheckedShare, ShareError> {
    let prechecked = precheck_share(store, blocks, network, share, now)?;
    finish_check(share, prechecked, computed)
}

/// Checks a share against every share rule but those on its work, for which a
/// release vouches (DECISIONS.md, Q184). `vouch` must be for this share.
pub fn check_vouched_share(
    store: &ShareStore,
    blocks: &dyn KnownBlocks,
    network: Network,
    share: &Share,
    now: u64,
    vouch: Vouch,
) -> Result<CheckedShare, ShareError> {
    let prechecked = precheck_share(store, blocks, network, share, now)?;
    if *vouch.share_id() != prechecked.job.share_id {
        return Err(ShareError::ProofOfWorkForAnotherShare);
    }
    Ok(CheckedShare {
        id: prechecked.job.share_id,
        share: share.clone(),
        work: Work::Vouched {
            is_block: vouch.is_block(),
        },
        cumulative_difficulty: prechecked.cumulative_difficulty,
    })
}

/// The rules that need the proof-of-work hash.
fn finish_check(
    share: &Share,
    prechecked: PrecheckedShare,
    computed: &ComputedPow,
) -> Result<CheckedShare, ShareError> {
    let header = &share.header;
    let job = &prechecked.job;
    if !computed.is_of(job) {
        return Err(ShareError::ProofOfWorkForAnotherShare);
    }

    // Rule 2, first half: the proof of work.
    rules::proof_of_work_meets_share_difficulty(&computed.hash, header)?;

    Ok(CheckedShare {
        id: job.share_id,
        share: share.clone(),
        work: Work::Hashed(computed.hash),
        cumulative_difficulty: prechecked.cumulative_difficulty,
    })
}
