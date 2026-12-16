//! Block headers for sync: the locator a node sends, the headers a peer
//! answers with, and the checks on them before any block body is fetched.
//!
//! A header is a block's share header and candidate, without the
//! transactions. Before it asks for bodies, a node checks that the headers
//! form a chain from a block it has, that each has the block difficulty
//! LWMA-1 gives, and that each one's proof of work meets it. The full block
//! rules run again on each block when it arrives.

use std::fmt;

use sc_chain::Chain;
use sc_crypto::share_id;
use sc_pow::difficulty::{WindowEntry, next_block_difficulty};
use sc_pow::{ProofOfWork, meets_difficulty, randomx_key_height};
use sc_primitives::constants::BLOCK_DIFFICULTY_WINDOW;
use sc_primitives::{Hash256, Share};
use sc_sharechain::rules::commitment_matches_candidate;
use sc_sharechain::{ComputedPow, PowJob};

/// Why a batch of headers was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeaderError {
    /// The first header does not build on a block this node has.
    UnknownStart(Hash256),
    /// A header does not build on the one before it.
    NotLinked(Hash256),
    /// A header's commitment does not match its candidate.
    CommitmentDoesNotMatch(Hash256),
    /// A header's block difficulty is not the LWMA-1 result.
    WrongDifficulty(Hash256),
    /// A header's proof of work does not meet its block difficulty.
    ProofOfWorkTooWeak(Hash256),
    /// A header's RandomX key is not a block this node has. A batch of at
    /// most 64 headers never needs one it lacks.
    KeyUnknown(Hash256),
    /// The proof of work could not be computed on this machine. This says
    /// nothing about the headers.
    ProofOfWorkUnavailable,
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HeaderError::UnknownStart(id) => write!(f, "header {id} builds on an unknown block"),
            HeaderError::NotLinked(id) => write!(f, "header {id} does not follow the one before"),
            HeaderError::CommitmentDoesNotMatch(id) => {
                write!(f, "header {id} does not commit to its candidate")
            }
            HeaderError::WrongDifficulty(id) => write!(f, "header {id} has the wrong difficulty"),
            HeaderError::ProofOfWorkTooWeak(id) => {
                write!(f, "header {id} does not meet its block difficulty")
            }
            HeaderError::KeyUnknown(id) => write!(f, "the RandomX key of header {id} is unknown"),
            HeaderError::ProofOfWorkUnavailable => write!(f, "proof of work could not be computed"),
        }
    }
}

impl std::error::Error for HeaderError {}

/// The block IDs a node sends to find where its best chain and a peer's
/// meet: its best block, the nine below it, then blocks at doubling
/// distances, and the genesis block last.
pub fn locator(chain: &Chain) -> Vec<Hash256> {
    let best = chain.best_block();
    let mut ids = Vec::new();
    let mut height = best.height();
    let mut step = 1u64;
    loop {
        if let Some(block) = chain.blocks().ancestor_at_height(best.id(), height) {
            ids.push(*block.id());
        }
        if height == 0 {
            break;
        }
        if ids.len() >= 10 {
            step = step.saturating_mul(2);
        }
        height = height.saturating_sub(step);
    }
    ids
}

/// The headers of the blocks on this node's best chain after the first
/// block of `locator` that is on it, oldest first, at most `max` of them.
pub fn headers_after(chain: &Chain, locator: &[Hash256], max: u16) -> Vec<Share> {
    let best = chain.best_block();
    let start = locator
        .iter()
        .filter_map(|id| chain.blocks().get(id))
        .find(|block| {
            chain
                .blocks()
                .ancestor_at_height(best.id(), block.height())
                .is_some_and(|on_best| on_best.id() == block.id())
        })
        .map_or(0, |block| block.height());
    let end = best.height().min(start.saturating_add(u64::from(max)));
    let last = chain.blocks().ancestor_at_height(best.id(), end);
    let mut headers: Vec<Share> = chain
        .blocks()
        .chain_from(last.unwrap_or(best).id())
        .take_while(|block| block.height() > start)
        .map(|block| Share {
            header: block.block().share_header.clone(),
            candidate: block.block().candidate.clone(),
        })
        .collect();
    headers.reverse();
    headers
}

/// One new header whose proof of work is still to be checked.
#[derive(Clone, Debug)]
pub struct HeaderJob {
    /// The block's ID.
    pub id: Hash256,
    /// The hash to compute, under the key the block's height requires.
    pub job: PowJob,
    /// The difficulty the hash must meet.
    pub block_difficulty: u128,
}

/// Checks a batch of headers, oldest first, on everything but their proof of
/// work, and returns a job for each header this node does not have yet.
/// Headers it already has are skipped.
///
/// The checks are linkage, the candidate commitment, and the block
/// difficulty from LWMA-1 over the headers so far. Each costs a lookup or
/// two, so a batch costs almost nothing before its hashes are computed.
pub fn check_headers_before_pow(
    chain: &Chain,
    headers: &[Share],
) -> Result<Vec<HeaderJob>, HeaderError> {
    let new: Vec<&Share> = headers
        .iter()
        .skip_while(|header| chain.blocks().get(&share_id(&header.header)).is_some())
        .collect();
    let Some(first) = new.first() else {
        return Ok(Vec::new());
    };
    let first_id = share_id(&first.header);
    let start = chain
        .blocks()
        .get(&first.candidate.prev_block)
        .ok_or(HeaderError::UnknownStart(first_id))?;

    let full = BLOCK_DIFFICULTY_WINDOW as usize + 1;
    let mut window = chain.blocks().difficulty_window(start);
    let mut previous_id = *start.id();
    let mut previous_height = start.height();
    let mut jobs = Vec::new();
    for header in new {
        let id = share_id(&header.header);
        let candidate = &header.candidate;
        if candidate.prev_block != previous_id
            || Some(candidate.height) != previous_height.checked_add(1)
        {
            return Err(HeaderError::NotLinked(id));
        }
        commitment_matches_candidate(&header.header, candidate)
            .map_err(|_| HeaderError::CommitmentDoesNotMatch(id))?;
        let expected =
            next_block_difficulty(&window).map_err(|_| HeaderError::WrongDifficulty(id))?;
        if candidate.block_difficulty != expected {
            return Err(HeaderError::WrongDifficulty(id));
        }
        let key_height = randomx_key_height(candidate.height);
        if key_height > start.height() {
            return Err(HeaderError::KeyUnknown(id));
        }
        let key = *chain
            .blocks()
            .ancestor_at_height(start.id(), key_height)
            .ok_or(HeaderError::KeyUnknown(id))?
            .id();
        jobs.push(HeaderJob {
            id,
            job: PowJob::for_header(&header.header, key),
            block_difficulty: candidate.block_difficulty,
        });

        window.push(WindowEntry {
            timestamp: header.header.timestamp,
            difficulty: candidate.block_difficulty,
        });
        if window.len() > full {
            window.remove(0);
        }
        previous_id = id;
        previous_height = candidate.height;
    }
    Ok(jobs)
}

/// The last check on a header: its proof-of-work hash meets the block
/// difficulty.
pub fn header_pow_meets_block_difficulty(
    job: &HeaderJob,
    computed: &ComputedPow,
) -> Result<(), HeaderError> {
    if computed.share_id() != &job.id || !meets_difficulty(computed.hash(), job.block_difficulty) {
        return Err(HeaderError::ProofOfWorkTooWeak(job.id));
    }
    Ok(())
}

/// Checks a batch of headers, oldest first, and returns the IDs of those
/// this node does not have yet: [`check_headers_before_pow`], then each
/// hash, computed here with `pow`.
pub fn check_headers(
    chain: &Chain,
    headers: &[Share],
    pow: &mut dyn ProofOfWork,
) -> Result<Vec<Hash256>, HeaderError> {
    let jobs = check_headers_before_pow(chain, headers)?;
    let mut ids = Vec::new();
    for job in jobs {
        let computed = job
            .job
            .run(pow)
            .map_err(|_| HeaderError::ProofOfWorkUnavailable)?;
        header_pow_meets_block_difficulty(&job, &computed)?;
        ids.push(job.id);
    }
    Ok(ids)
}
