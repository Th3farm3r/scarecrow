//! Why a share is refused.

use std::fmt;

use sc_pow::difficulty::DifficultyError;
use sc_pow::randomx::RandomxError;
use sc_primitives::Hash256;

/// Why a share is refused. Each rule has its own reasons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareError {
    /// The header's version is not one this node knows, or not yet the one
    /// of its height.
    UnknownVersion(u8),
    /// The rules have changed below the header's height, and its version is
    /// the one from before. Its miner runs an old release, and breaks no rule
    /// that release knows.
    OldVersion(u8),
    /// The header is for another network.
    WrongChainId {
        /// The chain ID of this network.
        expected: u32,
        /// The chain ID in the header.
        actual: u32,
    },
    /// The parent share is not known.
    ParentUnknown(Hash256),
    /// The share's height is not its parent's height plus one.
    HeightDoesNotFollowParent {
        /// The parent's height.
        parent_height: u64,
        /// The height in the header.
        height: u64,
    },
    /// The header's `block_commitment` is not the ID of the candidate.
    CommitmentDoesNotMatchCandidate,
    /// The candidate's `prev_block` is not a known valid block.
    PrevBlockUnknown(Hash256),
    /// The candidate does not name the newest block on the share's own
    /// chain (DECISIONS.md, Q149).
    PrevBlockNotNewest {
        /// The newest block on the parent share's chain.
        expected: Hash256,
        /// The block the candidate names.
        actual: Hash256,
    },
    /// The candidate names a block this node refused (Q149).
    PrevBlockRefused(Hash256),
    /// The candidate's height is not its parent block's height plus one.
    CandidateHeightDoesNotFollow {
        /// The parent block's height.
        prev_height: u64,
        /// The height in the candidate.
        height: u64,
    },
    /// The candidate's `block_difficulty` is not the LWMA-1 result for its
    /// parent block.
    WrongBlockDifficulty {
        /// The LWMA-1 result.
        expected: u128,
        /// The difficulty in the candidate.
        actual: u128,
    },
    /// The header's `share_difficulty` is not the LWMA-1 result for its
    /// parent share.
    WrongShareDifficulty {
        /// The LWMA-1 result.
        expected: u128,
        /// The difficulty in the header.
        actual: u128,
    },
    /// The difficulty could not be computed from the parent's window.
    Difficulty(DifficultyError),
    /// The proof-of-work hash does not meet the share difficulty.
    ProofOfWorkTooWeak,
    /// The proof-of-work hash could not be computed on this machine. This
    /// says nothing about the share.
    ProofOfWorkUnavailable(RandomxError),
    /// The timestamp is not later than the median of the last 11 shares.
    TimestampNotAfterMedian {
        /// The median.
        median: u64,
        /// The timestamp in the header.
        timestamp: u64,
    },
    /// The timestamp is more than 60 seconds ahead of this node's clock. The
    /// share may become acceptable later.
    TimestampTooFarAhead {
        /// The latest timestamp this node accepts now.
        limit: u64,
        /// The timestamp in the header.
        timestamp: u64,
    },
    /// An uncle is not a known valid share.
    UncleUnknown(Hash256),
    /// The header lists the same uncle twice.
    UncleRepeated(Hash256),
    /// An uncle's height is not one, two or three below the share's, or, once
    /// uncles across a lost block count, not 1 to 36.
    UncleHeightOutOfRange {
        /// The uncle's height.
        uncle_height: u64,
        /// The height in the header.
        share_height: u64,
    },
    /// An uncle is an ancestor of the share.
    UncleIsAnAncestor(Hash256),
    /// An uncle's parent is not an ancestor of the share that lists it.
    UncleParentNotAnAncestor(Hash256),
    /// An uncle's branch did not lose to a block of the share's chain.
    UncleBranchDidNotLose(Hash256),
    /// An uncle's branch leaves the share's chain more than 360 shares below
    /// the share.
    UncleBranchTooLong(Hash256),
    /// An uncle is already an uncle of an ancestor of the share.
    UncleAlreadyIncluded(Hash256),
    /// The chain's cumulative difficulty would pass the 128-bit limit.
    CumulativeDifficultyOverflows,
    /// A proof-of-work hash computed beforehand was for another share, or
    /// under another key.
    ProofOfWorkForAnotherShare,
}

impl fmt::Display for ShareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShareError::UnknownVersion(version) => write!(f, "unknown share version {version}"),
            ShareError::OldVersion(version) => write!(
                f,
                "share version {version} is from before the rules changed"
            ),
            ShareError::WrongChainId { expected, actual } => {
                write!(f, "share is for chain {actual}, this is chain {expected}")
            }
            ShareError::ParentUnknown(id) => write!(f, "parent share {id} is not known"),
            ShareError::HeightDoesNotFollowParent {
                parent_height,
                height,
            } => write!(
                f,
                "share height {height} does not follow parent height {parent_height}"
            ),
            ShareError::CommitmentDoesNotMatchCandidate => {
                write!(f, "block commitment does not match the candidate")
            }
            ShareError::PrevBlockUnknown(id) => {
                write!(f, "candidate builds on block {id}, which is not known")
            }
            ShareError::PrevBlockNotNewest { expected, actual } => write!(
                f,
                "candidate builds on block {actual}, not on {expected}, the newest block on its chain"
            ),
            ShareError::PrevBlockRefused(id) => {
                write!(f, "candidate builds on block {id}, which was refused")
            }
            ShareError::CandidateHeightDoesNotFollow {
                prev_height,
                height,
            } => write!(
                f,
                "candidate height {height} does not follow block height {prev_height}"
            ),
            ShareError::WrongBlockDifficulty { expected, actual } => {
                write!(f, "block difficulty is {actual}, expected {expected}")
            }
            ShareError::WrongShareDifficulty { expected, actual } => {
                write!(f, "share difficulty is {actual}, expected {expected}")
            }
            ShareError::Difficulty(error) => write!(f, "{error}"),
            ShareError::ProofOfWorkTooWeak => {
                write!(f, "proof of work does not meet the share difficulty")
            }
            ShareError::ProofOfWorkUnavailable(error) => {
                write!(f, "proof of work could not be computed: {error}")
            }
            ShareError::TimestampNotAfterMedian { median, timestamp } => write!(
                f,
                "timestamp {timestamp} is not later than the median {median}"
            ),
            ShareError::TimestampTooFarAhead { limit, timestamp } => {
                write!(f, "timestamp {timestamp} is ahead of the limit {limit}")
            }
            ShareError::UncleUnknown(id) => write!(f, "uncle {id} is not known"),
            ShareError::UncleRepeated(id) => write!(f, "uncle {id} is listed twice"),
            ShareError::UncleHeightOutOfRange {
                uncle_height,
                share_height,
            } => write!(
                f,
                "uncle at height {uncle_height} is out of range for a share at height {share_height}"
            ),
            ShareError::UncleIsAnAncestor(id) => write!(f, "uncle {id} is an ancestor"),
            ShareError::UncleParentNotAnAncestor(id) => {
                write!(f, "the parent of uncle {id} is not an ancestor")
            }
            ShareError::UncleBranchDidNotLose(id) => {
                write!(f, "the branch of uncle {id} did not lose to a block")
            }
            ShareError::UncleBranchTooLong(id) => {
                write!(f, "the branch of uncle {id} leaves the chain too far below")
            }
            ShareError::UncleAlreadyIncluded(id) => {
                write!(f, "uncle {id} is already an uncle in this chain")
            }
            ShareError::CumulativeDifficultyOverflows => {
                write!(f, "cumulative difficulty passes the 128-bit limit")
            }
            ShareError::ProofOfWorkForAnotherShare => {
                write!(
                    f,
                    "the proof-of-work hash given is for another share or key"
                )
            }
        }
    }
}

impl std::error::Error for ShareError {}
