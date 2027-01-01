//! Block headers for sync: the locator a node sends, the headers a peer
//! answers with, and the checks on them before any block body is fetched.
//!
//! A header is a block's share header and candidate, without the
//! transactions. Before it asks for bodies, a node checks that the headers
//! form a chain from a block it has, that each has the block difficulty
//! LWMA-1 gives, and that each one's proof of work meets it. The full block
//! rules run again on each block when it arrives.

use std::collections::BTreeSet;
use std::fmt;

use sc_chain::{Chain, StoredBlock};
use sc_crypto::share_id;
use sc_pow::difficulty::{WindowEntry, next_block_difficulty};
use sc_pow::{ProofOfWork, meets_difficulty, randomx_key_height};
use sc_primitives::constants::{BLOCK_DIFFICULTY_WINDOW, TIMESTAMP_FUTURE_LIMIT_SECS};
use sc_primitives::{Checkpoint, Hash256, RuleHeights, Share, ShareHeader};
use sc_sharechain::rules::commitment_matches_candidate;
use sc_sharechain::{ComputedPow, PowJob, VouchedChain};

use crate::protocol::MAX_HEADERS_PER_REQUEST;

/// Why a batch of headers was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeaderError {
    /// The first header does not build on a block this node has.
    UnknownStart(Hash256),
    /// A header does not build on the one before it.
    NotLinked(Hash256),
    /// A header's commitment does not match its candidate.
    CommitmentDoesNotMatch(Hash256),
    /// A header's version is not the one of its height.
    WrongVersion(Hash256),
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
    /// A header of rules this node does not know is stamped ahead of its
    /// clock.
    TooFarAhead(Hash256),
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HeaderError::UnknownStart(id) => write!(f, "header {id} builds on an unknown block"),
            HeaderError::NotLinked(id) => write!(f, "header {id} does not follow the one before"),
            HeaderError::CommitmentDoesNotMatch(id) => {
                write!(f, "header {id} does not commit to its candidate")
            }
            HeaderError::WrongVersion(id) => write!(f, "header {id} has the wrong version"),
            HeaderError::WrongDifficulty(id) => write!(f, "header {id} has the wrong difficulty"),
            HeaderError::ProofOfWorkTooWeak(id) => {
                write!(f, "header {id} does not meet its block difficulty")
            }
            HeaderError::KeyUnknown(id) => write!(f, "the RandomX key of header {id} is unknown"),
            HeaderError::ProofOfWorkUnavailable => write!(f, "proof of work could not be computed"),
            HeaderError::TooFarAhead(id) => write!(f, "header {id} is ahead of this node's clock"),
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
    check_headers_on(chain, None, headers)
}

/// [`check_headers_before_pow`], where the batch may also build on the tip
/// of `side`, a fork followed by its headers alone (Q159). A header `side`
/// holds counts as one the node has.
pub fn check_headers_on(
    chain: &Chain,
    side: Option<&SideHeaders>,
    headers: &[Share],
) -> Result<Vec<HeaderJob>, HeaderError> {
    let heights = chain.rule_heights();
    let wrong = |share: &&Share| {
        let header = &share.header;
        header.version != heights.share_version(header.share_height)
    };
    if let Some(wrong) = headers.iter().find(wrong) {
        return Err(HeaderError::WrongVersion(share_id(&wrong.header)));
    }
    check_linked(chain, side, headers, |stated, expected| stated == expected)
}

/// Whether a header comes from rules newer than this node's: every change
/// of the rules at a height raises the share version (Q170).
pub fn is_newer(header: &ShareHeader, heights: RuleHeights) -> bool {
    header.version > heights.newest_share_version()
}

/// Whether a header follows the rules from before a change below its height.
/// Its miner runs an old release, which knows no better (Q170, Q177).
pub fn is_outdated(header: &ShareHeader, heights: RuleHeights) -> bool {
    heights.is_old_version(header.version, header.share_height)
}

/// [`check_headers_on`] for headers of rules this node does not know, which
/// may build on the tip of `newer`, those it holds already (Q170).
///
/// It cannot say what block difficulty the new rules give. It takes the one
/// each header states, if that is at least half of what LWMA-1 gives here:
/// otherwise headers that state next to nothing would cost nothing to make.
pub fn check_newer_headers(
    chain: &Chain,
    newer: Option<&SideHeaders>,
    headers: &[Share],
    now: u64,
) -> Result<Vec<HeaderJob>, HeaderError> {
    let latest = now.saturating_add(TIMESTAMP_FUTURE_LIMIT_SECS);
    if let Some(ahead) = headers.iter().find(|share| share.header.timestamp > latest) {
        return Err(HeaderError::TooFarAhead(share_id(&ahead.header)));
    }
    check_linked(chain, newer, headers, |stated, expected| {
        stated >= expected.div_ceil(2)
    })
}

/// Checks that headers link, commit to their candidates and state a block
/// difficulty that `fits` the one LWMA-1 gives.
fn check_linked(
    chain: &Chain,
    side: Option<&SideHeaders>,
    headers: &[Share],
    fits: impl Fn(u128, u128) -> bool,
) -> Result<Vec<HeaderJob>, HeaderError> {
    let new: Vec<&Share> = headers
        .iter()
        .skip_while(|header| {
            let id = share_id(&header.header);
            chain.blocks().get(&id).is_some() || side.is_some_and(|side| side.contains(&id))
        })
        .collect();
    let Some(first) = new.first() else {
        return Ok(Vec::new());
    };
    let first_id = share_id(&first.header);
    let on_side = side.filter(|side| side.tip() == first.candidate.prev_block);
    let (mut window, start_id, start_height) = match on_side {
        Some(side) => (side.window.clone(), side.tip(), side.tip_height()),
        None => {
            let start = chain
                .blocks()
                .get(&first.candidate.prev_block)
                .ok_or(HeaderError::UnknownStart(first_id))?;
            (
                chain.blocks().difficulty_window(start),
                *start.id(),
                start.height(),
            )
        }
    };

    let full = BLOCK_DIFFICULTY_WINDOW as usize + 1;
    let mut previous_id = start_id;
    let mut previous_height = start_height;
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
        if !fits(candidate.block_difficulty, expected) {
            return Err(HeaderError::WrongDifficulty(id));
        }
        let key_height = randomx_key_height(candidate.height);
        if key_height > start_height {
            return Err(HeaderError::KeyUnknown(id));
        }
        let key = match on_side {
            Some(side) => side.id_at_height(chain, key_height),
            None => chain
                .blocks()
                .ancestor_at_height(&start_id, key_height)
                .map(|block| *block.id()),
        }
        .ok_or(HeaderError::KeyUnknown(id))?;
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

/// The IDs of a chain of headers from a block this node has up to the height
/// of a checkpoint, before anything is known of their work (DECISIONS.md,
/// Q184).
///
/// It holds IDs only, and no more than the checkpoint's height, whatever a
/// peer sends.
#[derive(Clone, Debug)]
pub struct HeadersToCheckpoint {
    checkpoint: Checkpoint,
    ids: Vec<Hash256>,
    /// The newest header's height, or that of the block the first builds on.
    height: u64,
    window: Vec<WindowEntry>,
}

/// What a batch of headers brought.
#[derive(Debug)]
pub enum Towards {
    /// They go on, and the checkpoint is above them.
    More,
    /// The checkpoint is among them: this is the chain it vouches for.
    Reached(VouchedChain),
    /// This chain does not hold the checkpoint, or ends before it.
    Elsewhere,
}

impl HeadersToCheckpoint {
    /// No headers yet.
    pub fn new(checkpoint: Checkpoint) -> HeadersToCheckpoint {
        HeadersToCheckpoint {
            checkpoint,
            ids: Vec::new(),
            height: 0,
            window: Vec::new(),
        }
    }

    /// The checkpoint they lead to.
    pub fn checkpoint(&self) -> Checkpoint {
        self.checkpoint
    }

    /// The newest header, if there is one: where the next batch begins.
    pub fn tip(&self) -> Option<Hash256> {
        self.ids.last().copied()
    }

    /// Takes the next batch, oldest first, of at most `max` headers. Every
    /// header is checked for all but its work, as [`check_headers_on`] does
    /// it. A batch that is not full and does not reach the checkpoint ends
    /// before it.
    pub fn take(
        &mut self,
        chain: &Chain,
        headers: &[Share],
        max: u16,
    ) -> Result<Towards, HeaderError> {
        let full = BLOCK_DIFFICULTY_WINDOW as usize + 1;
        let heights = chain.rule_heights();
        for share in headers {
            let (header, candidate) = (&share.header, &share.candidate);
            let id = share_id(header);
            let mut previous = self.tip();
            if previous.is_none() {
                // Those this node has already come first.
                if chain.blocks().get(&id).is_some() {
                    continue;
                }
                let start = chain
                    .blocks()
                    .get(&candidate.prev_block)
                    .ok_or(HeaderError::UnknownStart(id))?;
                self.height = start.height();
                self.window = chain.blocks().difficulty_window(start);
                previous = Some(*start.id());
            }
            if header.version != heights.share_version(header.share_height) {
                return Err(HeaderError::WrongVersion(id));
            }
            if Some(candidate.prev_block) != previous
                || Some(candidate.height) != self.height.checked_add(1)
            {
                return Err(HeaderError::NotLinked(id));
            }
            commitment_matches_candidate(header, candidate)
                .map_err(|_| HeaderError::CommitmentDoesNotMatch(id))?;
            if next_block_difficulty(&self.window) != Ok(candidate.block_difficulty) {
                return Err(HeaderError::WrongDifficulty(id));
            }
            self.window.push(WindowEntry {
                timestamp: header.timestamp,
                difficulty: candidate.block_difficulty,
            });
            if self.window.len() > full {
                self.window.remove(0);
            }
            self.ids.push(id);
            self.height = candidate.height;
            if self.height >= self.checkpoint.height {
                return Ok(match VouchedChain::new(self.checkpoint, &self.ids) {
                    Some(chain) => Towards::Reached(chain),
                    None => Towards::Elsewhere,
                });
            }
        }
        Ok(if headers.len() < usize::from(max) {
            Towards::Elsewhere
        } else {
            Towards::More
        })
    }

    /// How many IDs it holds.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether it holds none.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

/// How far below the best block a fork may leave the best chain and still
/// have its blocks fetched before it holds more work: a day of blocks, as
/// far as a node keeps the state to step back through (DECISIONS.md, Q159).
pub const DEEP_FORK_BLOCKS: u64 = sc_primitives::constants::BLOCKS_PER_DAY;

/// How many headers a deeper fork with less work may run past this node's
/// own chain, from the point where they part. A fork longer than that is
/// dropped (Q159). A cheap chain cannot be much longer than the honest one,
/// for its timestamps cannot run ahead of the clock; a fork that is honest
/// passes the cheap chain's work within the length of the cheap chain
/// (to-agent/0086).
pub const SIDE_HEADERS_BEYOND: u64 = 1024;

/// The most memory the headers of a deeper fork may take, in bytes, as
/// [`SideHeaders::bytes`] counts it: more than 100,000 headers.
pub const MAX_SIDE_HEADER_BYTES: usize = 64 << 20;

/// The height at which a fork that builds on `base`, a block this node
/// has, leaves its best chain.
pub fn fork_height(chain: &Chain, base: &Hash256) -> Option<u64> {
    chain
        .blocks()
        .common_ancestor(base, chain.best_block().id())
        .map(StoredBlock::height)
}

/// Whether a fork that builds on `base` leaves the best chain more than
/// [`DEEP_FORK_BLOCKS`] below the best block.
///
/// It looks at the two chains [`DEEP_FORK_BLOCKS`] below the best block and
/// no further down, so it costs the same for a base of any age (Q176).
pub fn is_deep_fork(chain: &Chain, base: &Hash256) -> bool {
    let lowest = lowest_fork(chain);
    let blocks = chain.blocks();
    let at_lowest = |id: &Hash256| {
        blocks
            .ancestor_at_height(id, lowest)
            .map(|block| *block.id())
    };
    blocks
        .get(base)
        .is_some_and(|_| at_lowest(base) != at_lowest(chain.best_block().id()))
}

/// The lowest height at which a fork may leave the best chain and not be a
/// deep one.
pub fn lowest_fork(chain: &Chain) -> u64 {
    chain.best_block().height().saturating_sub(DEEP_FORK_BLOCKS)
}

/// The checked headers of a deep fork with less work than the best chain:
/// held in memory, without their blocks, until the fork holds more work or
/// is dropped (DECISIONS.md, Q159). A node follows one such fork at a time.
#[derive(Clone, Debug)]
pub struct SideHeaders {
    /// The block this node has that the first header builds on.
    start: Hash256,
    start_height: u64,
    /// Where the fork leaves this node's best chain, when it began.
    fork_height: u64,
    /// What its headers take in memory, roughly.
    bytes: usize,
    headers: Vec<Share>,
    ids: Vec<Hash256>,
    known: BTreeSet<Hash256>,
    /// The difficulty window that ends at the tip.
    window: Vec<WindowEntry>,
    /// The cumulative block difficulty at the tip.
    work: u128,
}

impl SideHeaders {
    /// No headers yet, building on `start`.
    pub fn new(chain: &Chain, start: &StoredBlock) -> SideHeaders {
        SideHeaders {
            start: *start.id(),
            start_height: start.height(),
            fork_height: fork_height(chain, start.id()).unwrap_or(0),
            bytes: 0,
            headers: Vec::new(),
            ids: Vec::new(),
            known: BTreeSet::new(),
            window: chain.blocks().difficulty_window(start),
            work: start.cumulative_difficulty(),
        }
    }

    /// Adds a checked header that builds on the tip.
    pub fn push(&mut self, header: Share) {
        let id = share_id(&header.header);
        debug_assert_eq!(header.candidate.prev_block, self.tip());
        self.window.push(WindowEntry {
            timestamp: header.header.timestamp,
            difficulty: header.candidate.block_difficulty,
        });
        if self.window.len() > BLOCK_DIFFICULTY_WINDOW as usize + 1 {
            self.window.remove(0);
        }
        self.work = self.work.saturating_add(header.candidate.block_difficulty);
        // The header as it is held, its ID twice, and the window's share.
        self.bytes += std::mem::size_of::<Share>()
            + std::mem::size_of_val(header.header.uncles.ids())
            + 3 * std::mem::size_of::<Hash256>();
        self.headers.push(header);
        self.ids.push(id);
        self.known.insert(id);
    }

    /// The block the first header builds on.
    pub fn start(&self) -> Hash256 {
        self.start
    }

    /// The newest header's ID, or the start's while there is none.
    pub fn tip(&self) -> Hash256 {
        self.ids.last().copied().unwrap_or(self.start)
    }

    /// The newest header's height.
    pub fn tip_height(&self) -> u64 {
        self.start_height + self.ids.len() as u64
    }

    /// The cumulative block difficulty at the tip.
    pub fn work(&self) -> u128 {
        self.work
    }

    /// The IDs of the headers, oldest first.
    pub fn ids(&self) -> &[Hash256] {
        &self.ids
    }

    /// Whether it has grown past what is held: longer than `best_height`,
    /// the height of this node's best block, from the fork point, and
    /// [`SIDE_HEADERS_BEYOND`] more, or more than [`MAX_SIDE_HEADER_BYTES`].
    pub fn too_long(&self, best_height: u64) -> bool {
        let length = self.tip_height().saturating_sub(self.fork_height);
        let ours = best_height.saturating_sub(self.fork_height);
        length > ours.saturating_add(SIDE_HEADERS_BEYOND) || self.bytes > MAX_SIDE_HEADER_BYTES
    }

    /// Whether one more batch of headers may make it [`too_long`].
    ///
    /// [`too_long`]: SideHeaders::too_long
    pub fn is_full(&self, best_height: u64) -> bool {
        let batch = u64::from(MAX_HEADERS_PER_REQUEST);
        self.too_long(best_height.saturating_sub(batch))
    }

    /// The same fork up to the header `id`, or up to its start: where another
    /// branch of it begins. `None` if it holds no such header, or no longer
    /// has its start.
    pub fn up_to(&self, chain: &Chain, id: &Hash256) -> Option<SideHeaders> {
        if *id == self.tip() {
            return Some(self.clone());
        }
        let length = match self.ids.iter().rposition(|held| held == id) {
            Some(at) => at + 1,
            None if *id == self.start => 0,
            None => return None,
        };
        let mut part = SideHeaders::new(chain, chain.blocks().get(&self.start)?);
        for header in &self.headers[..length] {
            part.push(header.clone());
        }
        Some(part)
    }

    /// Its newest header and others below it, further apart the older they
    /// are, for a [`locator`].
    pub fn locator(&self) -> Vec<Hash256> {
        let mut ids = Vec::new();
        let mut step = 1;
        let mut at = self.ids.len();
        while at > 0 {
            ids.push(self.ids[at - 1]);
            if ids.len() >= 5 {
                step *= 2;
            }
            at = at.saturating_sub(step);
        }
        ids
    }

    /// What its headers take in memory, roughly, in bytes.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// How many headers it holds.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether it holds no headers.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Whether it holds the header with this ID.
    pub fn contains(&self, id: &Hash256) -> bool {
        self.known.contains(id)
    }

    /// The ID of the block at `height` on this fork: a header it holds, or
    /// below its start a block of the chain.
    fn id_at_height(&self, chain: &Chain, height: u64) -> Option<Hash256> {
        if height <= self.start_height {
            return chain
                .blocks()
                .ancestor_at_height(&self.start, height)
                .map(|block| *block.id());
        }
        let index = usize::try_from(height - self.start_height - 1).ok()?;
        self.ids.get(index).copied()
    }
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
