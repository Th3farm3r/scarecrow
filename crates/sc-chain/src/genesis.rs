//! The genesis block of the test network. Every part of it is a constant.

use sc_crypto::{block_candidate_id, sha3_256, share_id, treasury_address, tx_root};
use sc_primitives::constants::{GENESIS_NOTE, GENESIS_TIMESTAMP, SHARE_VERSION};
use sc_primitives::{Block, BlockCandidate, Hash256, Network, Share, ShareHeader, Uncles};

use crate::state::State;
use crate::state_root::state_root;

/// The network this binary serves. One binary serves one network, because
/// the RandomX salt is compiled in.
pub const NETWORK: Network = Network::Testnet;

/// The genesis block candidate: height 0, no transactions and the empty
/// state. Its `prev_block` is the SHA3-256 hash of the genesis note. Its
/// block difficulty is zero, because the genesis block has no proof of work.
pub fn genesis_candidate() -> BlockCandidate {
    BlockCandidate {
        height: 0,
        prev_block: sha3_256(GENESIS_NOTE),
        tx_root: tx_root(&[]),
        state_root: state_root(&State::new()),
        block_difficulty: 0,
    }
}

/// The genesis share: share height 0, no parent, no uncles and the treasury
/// address as its miner. Its share difficulty is zero, because it has no
/// proof of work, so it carries no weight in any payout window and adds
/// nothing to the cumulative difficulty of a chain.
pub fn genesis_share() -> Share {
    let candidate = genesis_candidate();
    Share {
        header: ShareHeader {
            version: SHARE_VERSION,
            chain_id: NETWORK.chain_id(),
            share_height: 0,
            prev_share: Hash256::ZERO,
            uncles: Uncles::default(),
            miner: treasury_address(),
            share_difficulty: 0,
            timestamp: GENESIS_TIMESTAMP,
            block_commitment: block_candidate_id(&candidate),
            nonce: 0,
        },
        candidate,
    }
}

/// The genesis block: the genesis share with no transactions.
pub fn genesis_block() -> Block {
    let share = genesis_share();
    Block {
        share_header: share.header,
        candidate: share.candidate,
        transactions: Vec::new(),
    }
}

/// The ID of the genesis block, which is also the ID of the genesis share.
pub fn genesis_id() -> Hash256 {
    share_id(&genesis_share().header)
}
