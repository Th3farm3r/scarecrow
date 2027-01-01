//! The block rules, one function each.
//!
//! [`crate::chain::Chain::add_block`] runs them in order. Rule 3, that every
//! transaction is valid in the order listed, is enforced by
//! [`apply_block`], which applies them one by one.

use std::fmt;

use sc_crypto::tx_root;
use sc_pow::meets_difficulty;
use sc_primitives::constants::MAX_BLOCK_SIZE;
use sc_primitives::{
    Block, BlockCandidate, Hash256, Network, ShareHeader, Transaction, Wisps, encode,
};
use sc_sharechain::{ShareError, ShareStore, WeightError, payout_window_weights};

use crate::emission::block_rewards;
use crate::payout::{PayoutError, divide_miner_pool};
use crate::runtime::Runtime;
use crate::state::{State, StateError};
use crate::state_root::state_root;
use crate::transition::{
    RewardError, TransactionError, apply_transaction, credit_rewards_and_burn, host_settings,
    release_matured_buckets,
};

/// Why a block is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockError {
    /// The block's share header is not a valid share.
    Share(ShareError),
    /// The encoded block is larger than the size limit.
    TooLarge {
        /// The encoded size of the block, in bytes.
        size: usize,
    },
    /// The proof-of-work hash meets the share difficulty and not the block
    /// difficulty. This is a share, not a block.
    ProofOfWorkTooWeak,
    /// `block_difficulty` is not the LWMA-1 result for the parent block.
    WrongBlockDifficulty {
        /// The LWMA-1 result.
        expected: u128,
        /// The difficulty in the candidate.
        actual: u128,
    },
    /// The block's share does not have its parent block's share as an
    /// ancestor.
    ShareNotOnParentBlockShareChain,
    /// `tx_root` does not match the transactions.
    WrongTxRoot,
    /// A transaction is invalid where the block lists it.
    Transaction {
        /// Position of the transaction in the block.
        index: usize,
        /// Why it is invalid.
        error: TransactionError,
    },
    /// The fees of the block add up past the 64-bit limit.
    FeesOverflow,
    /// The cumulative difficulty of the chain would pass the 128-bit limit.
    CumulativeDifficultyOverflows,
    /// A matured bucket could not be released.
    Release(StateError),
    /// The weights of the payout window could not be added up.
    Weights(WeightError),
    /// The miner pool could not be divided.
    Payout(PayoutError),
    /// The rewards could not be credited.
    Rewards(RewardError),
    /// Applying the block to the parent state does not give `state_root`.
    WrongStateRoot {
        /// The root of the state this node computed.
        expected: Hash256,
        /// The root in the candidate.
        actual: Hash256,
    },
    /// This node refused the block before, and remembers it (DECISIONS.md,
    /// Q149).
    Refused,
}

impl fmt::Display for BlockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BlockError::Share(error) => write!(f, "{error}"),
            BlockError::TooLarge { size } => {
                write!(f, "block is {size} bytes, the limit is {MAX_BLOCK_SIZE}")
            }
            BlockError::ProofOfWorkTooWeak => {
                write!(f, "proof of work does not meet the block difficulty")
            }
            BlockError::WrongBlockDifficulty { expected, actual } => {
                write!(f, "block difficulty is {actual}, expected {expected}")
            }
            BlockError::ShareNotOnParentBlockShareChain => write!(
                f,
                "the block's share does not descend from its parent block's share"
            ),
            BlockError::WrongTxRoot => write!(f, "tx_root does not match the transactions"),
            BlockError::Transaction { index, error } => {
                write!(f, "transaction {index} is invalid: {error}")
            }
            BlockError::FeesOverflow => write!(f, "fees pass the 64-bit limit"),
            BlockError::CumulativeDifficultyOverflows => {
                write!(f, "cumulative block difficulty passes the 128-bit limit")
            }
            BlockError::Release(error) => write!(f, "{error}"),
            BlockError::Weights(error) => write!(f, "{error}"),
            BlockError::Payout(error) => write!(f, "{error}"),
            BlockError::Rewards(error) => write!(f, "{error}"),
            BlockError::WrongStateRoot { expected, actual } => {
                write!(f, "state root is {actual}, expected {expected}")
            }
            BlockError::Refused => write!(f, "the block was refused before"),
        }
    }
}

impl std::error::Error for BlockError {}

/// Block rule 1, second half: the proof-of-work hash of the block's share
/// also meets the candidate's `block_difficulty`. The first half, that the
/// share header is a valid share, is the share rules.
pub fn proof_of_work_meets_block_difficulty(
    pow_hash: &Hash256,
    candidate: &BlockCandidate,
) -> Result<(), BlockError> {
    if !meets_difficulty(pow_hash, candidate.block_difficulty) {
        return Err(BlockError::ProofOfWorkTooWeak);
    }
    Ok(())
}

/// Block rule 2: `block_difficulty` equals the LWMA-1 result for the parent
/// block. `expected` is that result.
pub fn block_difficulty_is_correct(
    candidate: &BlockCandidate,
    expected: u128,
) -> Result<(), BlockError> {
    if candidate.block_difficulty != expected {
        return Err(BlockError::WrongBlockDifficulty {
            expected,
            actual: candidate.block_difficulty,
        });
    }
    Ok(())
}

/// Block rule 3, first half: the encoded block is within the size limit.
pub fn block_is_within_the_size_limit(block: &Block) -> Result<(), BlockError> {
    let size = encode(block).len();
    if size > MAX_BLOCK_SIZE {
        return Err(BlockError::TooLarge { size });
    }
    Ok(())
}

/// Block rule 4: `tx_root` matches the transactions.
pub fn tx_root_matches(
    candidate: &BlockCandidate,
    transactions: &[Transaction],
) -> Result<(), BlockError> {
    if candidate.tx_root != tx_root(transactions) {
        return Err(BlockError::WrongTxRoot);
    }
    Ok(())
}

/// Block rule 5: applying the transactions and the rewards to the parent
/// state gives `state_root`. `state` is the state after the block.
pub fn state_root_matches(candidate: &BlockCandidate, state: &State) -> Result<(), BlockError> {
    let expected = state_root(state);
    if candidate.state_root != expected {
        return Err(BlockError::WrongStateRoot {
            expected,
            actual: candidate.state_root,
        });
    }
    Ok(())
}

/// Block rule 6: the block's share has its parent block's share as an
/// ancestor, so the blocks of a chain all lie on one share chain.
///
/// A block's ID is the ID of its share, so `parent_block` names both the
/// parent block and that block's share. Without this rule a miner could keep
/// a private share chain, and each of that miner's blocks would pay its whole
/// reward to that miner.
///
/// Since Q149 the share rules already require more: the parent block is the
/// newest block on the share's chain. This rule checks the same stored
/// pointer, so it needs no walk along the chain.
pub fn share_descends_from_parent_block_share(
    shares: &ShareStore,
    share_header: &ShareHeader,
    parent_block: &Hash256,
) -> Result<(), BlockError> {
    let newest = shares
        .get(&share_header.prev_share)
        .map(|parent| *parent.newest_block());
    if newest != Some(*parent_block) {
        return Err(BlockError::ShareNotOnParentBlockShareChain);
    }
    Ok(())
}

/// The cumulative block difficulty of a chain after a block: that of its
/// parent block plus the block's own. A sum past the 128-bit limit makes the
/// block invalid.
pub fn cumulative_difficulty_after(
    parent_cumulative_difficulty: u128,
    candidate: &BlockCandidate,
) -> Result<u128, BlockError> {
    parent_cumulative_difficulty
        .checked_add(candidate.block_difficulty)
        .ok_or(BlockError::CumulativeDifficultyOverflows)
}

/// The state after a block, given the state of its parent block.
///
/// The three steps run in the order the specification gives:
///
/// 1. The host releases the lock ledger buckets that mature at this height.
/// 2. The transactions are applied in the order listed. Block rule 3, second
///    half: one invalid transaction makes the block invalid.
/// 3. The host credits the block's rewards. The miner pool is divided by the
///    weights of the payout window, which ends at the parent of the block's
///    own share. The part of uncles across a lost block that nobody earns is
///    burned (Q177).
///
/// The parent state is not changed.
pub fn apply_block(
    parent_state: &State,
    runtime: &dyn Runtime,
    network: Network,
    shares: &ShareStore,
    share_header: &ShareHeader,
    height: u64,
    transactions: &[Transaction],
) -> Result<State, BlockError> {
    let mut state = parent_state.clone();

    release_matured_buckets(&mut state, height).map_err(BlockError::Release)?;

    let settings = host_settings();
    let mut total_fees: Wisps = 0;
    for (index, transaction) in transactions.iter().enumerate() {
        let fee = apply_transaction(&mut state, runtime, &settings, network, transaction)
            .map_err(|error| BlockError::Transaction { index, error })?;
        total_fees = total_fees
            .checked_add(fee)
            .ok_or(BlockError::FeesOverflow)?;
    }

    let weights = payout_window_weights(shares, share_header).map_err(BlockError::Weights)?;
    let rewards = block_rewards(height, total_fees);
    let payouts = divide_miner_pool(rewards.miner_pool, &weights, share_header.miner)
        .map_err(BlockError::Payout)?;
    credit_rewards_and_burn(
        &mut state,
        height,
        total_fees,
        &payouts.miners,
        payouts.burned,
    )
    .map_err(BlockError::Rewards)?;

    Ok(state)
}
