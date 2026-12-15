//! The share rules, one function each.
//!
//! [`crate::check::check_share`] runs them in order. A rule reads only what
//! it is given, so each can be tested on its own.

use sc_crypto::block_candidate_id;
use sc_pow::meets_difficulty;
use sc_primitives::constants::{MAX_UNCLE_DEPTH, SHARE_VERSION, TIMESTAMP_FUTURE_LIMIT_SECS};
use sc_primitives::{BlockCandidate, Hash256, Network, ShareHeader};

use crate::check::PrevBlock;
use crate::error::ShareError;
use crate::store::{ShareStore, StoredShare};

/// Rule: the header's version is 1. An unknown version is rejected, not
/// ignored.
pub fn version_is_known(header: &ShareHeader) -> Result<(), ShareError> {
    if header.version != SHARE_VERSION {
        return Err(ShareError::UnknownVersion(header.version));
    }
    Ok(())
}

/// Rule: the header's chain ID is this network's.
pub fn chain_id_matches(header: &ShareHeader, network: Network) -> Result<(), ShareError> {
    if header.chain_id != network.chain_id() {
        return Err(ShareError::WrongChainId {
            expected: network.chain_id(),
            actual: header.chain_id,
        });
    }
    Ok(())
}

/// Share rule 1, first half: the parent share is known. Returns it.
pub fn parent_is_known<'a>(
    store: &'a ShareStore,
    header: &ShareHeader,
) -> Result<&'a StoredShare, ShareError> {
    store
        .get(&header.prev_share)
        .ok_or(ShareError::ParentUnknown(header.prev_share))
}

/// Share rule 1, second half: the height is the parent's height plus one.
pub fn height_follows_parent(header: &ShareHeader, parent: &ShareHeader) -> Result<(), ShareError> {
    if parent.share_height.checked_add(1) != Some(header.share_height) {
        return Err(ShareError::HeightDoesNotFollowParent {
            parent_height: parent.share_height,
            height: header.share_height,
        });
    }
    Ok(())
}

/// Rule: the header's `block_commitment` is the ID of the candidate that
/// came with it.
pub fn commitment_matches_candidate(
    header: &ShareHeader,
    candidate: &BlockCandidate,
) -> Result<(), ShareError> {
    if header.block_commitment != block_candidate_id(candidate) {
        return Err(ShareError::CommitmentDoesNotMatchCandidate);
    }
    Ok(())
}

/// Share rule 5: the candidate names a known valid block as `prev_block`,
/// with the next height and the correct `block_difficulty`. That block need
/// not be the tip or on the best chain.
///
/// `prev_block` is what the node knows about the block the candidate names,
/// or `None` if it does not know that block.
pub fn candidate_extends_a_known_block(
    candidate: &BlockCandidate,
    prev_block: Option<&PrevBlock>,
) -> Result<(), ShareError> {
    let prev_block = prev_block.ok_or(ShareError::PrevBlockUnknown(candidate.prev_block))?;
    if prev_block.height.checked_add(1) != Some(candidate.height) {
        return Err(ShareError::CandidateHeightDoesNotFollow {
            prev_height: prev_block.height,
            height: candidate.height,
        });
    }
    if candidate.block_difficulty != prev_block.next_block_difficulty {
        return Err(ShareError::WrongBlockDifficulty {
            expected: prev_block.next_block_difficulty,
            actual: candidate.block_difficulty,
        });
    }
    Ok(())
}

/// Share rule 5, last part: the block the candidate names has its share on
/// this share's own chain. A block's ID is its share's ID, so the named
/// block's share must be the parent share or one of its ancestors.
///
/// Then any block a best-chain share can name lies on the best share chain,
/// which is never pruned, and a new node can always check it.
///
/// The ancestor lookup walks back from the parent, so [`crate::check_share`]
/// runs this rule after the proof of work.
pub fn candidate_block_is_on_the_share_chain(
    store: &ShareStore,
    header: &ShareHeader,
    candidate: &BlockCandidate,
) -> Result<(), ShareError> {
    if store.is_on_chain_of(&candidate.prev_block, &header.prev_share) {
        Ok(())
    } else {
        Err(ShareError::PrevBlockNotOnShareChain(candidate.prev_block))
    }
}

/// Share rule 2, second half: `share_difficulty` equals the LWMA-1 result
/// for the parent share.
pub fn share_difficulty_is_correct(header: &ShareHeader, expected: u128) -> Result<(), ShareError> {
    if header.share_difficulty != expected {
        return Err(ShareError::WrongShareDifficulty {
            expected,
            actual: header.share_difficulty,
        });
    }
    Ok(())
}

/// Share rule 2, first half: the proof-of-work hash meets the share's
/// `share_difficulty`.
pub fn proof_of_work_meets_share_difficulty(
    pow_hash: &Hash256,
    header: &ShareHeader,
) -> Result<(), ShareError> {
    if !meets_difficulty(pow_hash, header.share_difficulty) {
        return Err(ShareError::ProofOfWorkTooWeak);
    }
    Ok(())
}

/// Share rule 3, first half: the timestamp is later than the median of the
/// last 11 shares.
pub fn timestamp_is_after_the_median(header: &ShareHeader, median: u64) -> Result<(), ShareError> {
    if header.timestamp <= median {
        return Err(ShareError::TimestampNotAfterMedian {
            median,
            timestamp: header.timestamp,
        });
    }
    Ok(())
}

/// Share rule 3, second half: the timestamp is no more than 60 seconds ahead
/// of the node's clock. `now` is that clock, in seconds since the Unix
/// epoch. This is the only rule that reads it.
pub fn timestamp_is_not_too_far_ahead(header: &ShareHeader, now: u64) -> Result<(), ShareError> {
    let limit = now.saturating_add(TIMESTAMP_FUTURE_LIMIT_SECS);
    if header.timestamp > limit {
        return Err(ShareError::TimestampTooFarAhead {
            limit,
            timestamp: header.timestamp,
        });
    }
    Ok(())
}

/// Share rule 4, first part: each uncle is a known valid share. Returns the
/// uncles in the order the header lists them.
pub fn uncles_are_known<'a>(
    store: &'a ShareStore,
    header: &ShareHeader,
) -> Result<Vec<&'a StoredShare>, ShareError> {
    header
        .uncles
        .ids()
        .iter()
        .map(|id| store.get(id).ok_or(ShareError::UncleUnknown(*id)))
        .collect()
}

/// Share rule 4, second part: the header lists no uncle twice.
pub fn uncles_are_not_repeated(header: &ShareHeader) -> Result<(), ShareError> {
    let ids = header.uncles.ids();
    for (index, id) in ids.iter().enumerate() {
        if ids[..index].contains(id) {
            return Err(ShareError::UncleRepeated(*id));
        }
    }
    Ok(())
}

/// Share rule 4, third part: an uncle of a share at height n has height
/// n-1, n-2 or n-3.
pub fn uncle_heights_are_in_range(
    header: &ShareHeader,
    uncles: &[&StoredShare],
) -> Result<(), ShareError> {
    for uncle in uncles {
        let depth = header.share_height.checked_sub(uncle.height());
        if !matches!(depth, Some(depth) if (1..=MAX_UNCLE_DEPTH).contains(&depth)) {
            return Err(ShareError::UncleHeightOutOfRange {
                uncle_height: uncle.height(),
                share_height: header.share_height,
            });
        }
    }
    Ok(())
}

/// Share rule 4, fourth part: no uncle is an ancestor of the share.
pub fn uncles_are_not_ancestors(
    store: &ShareStore,
    header: &ShareHeader,
    uncles: &[&StoredShare],
) -> Result<(), ShareError> {
    for uncle in uncles {
        if store.is_on_chain_of(uncle.id(), &header.prev_share) {
            return Err(ShareError::UncleIsAnAncestor(*uncle.id()));
        }
    }
    Ok(())
}

/// Share rule 4, fifth part: each uncle's parent is an ancestor of the
/// share. An uncle is then a child of the share's own chain, so checking it
/// needs only that chain and never an old fork behind it.
pub fn uncle_parents_are_ancestors(
    store: &ShareStore,
    header: &ShareHeader,
    uncles: &[&StoredShare],
) -> Result<(), ShareError> {
    for uncle in uncles {
        if !store.is_on_chain_of(&uncle.header().prev_share, &header.prev_share) {
            return Err(ShareError::UncleParentNotAnAncestor(*uncle.id()));
        }
    }
    Ok(())
}

/// Share rule 4, sixth part: no uncle is already an uncle of an ancestor of
/// the share. Only an ancestor above the uncle's height can have included
/// it.
pub fn uncles_are_not_already_included(
    store: &ShareStore,
    header: &ShareHeader,
    uncles: &[&StoredShare],
) -> Result<(), ShareError> {
    for uncle in uncles {
        let included = store
            .chain_from(&header.prev_share)
            .take_while(|ancestor| ancestor.height() > uncle.height())
            .any(|ancestor| ancestor.header().uncles.ids().contains(uncle.id()));
        if included {
            return Err(ShareError::UncleAlreadyIncluded(*uncle.id()));
        }
    }
    Ok(())
}
