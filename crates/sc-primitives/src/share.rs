//! The share header, which every mining attempt hashes.

use std::io;

use borsh::{BorshDeserialize, BorshSerialize};

use crate::constants::MAX_UNCLES;
use crate::{Address, BlockCandidate, Hash256};

/// The uncle list of a share: at most [`MAX_UNCLES`] share IDs.
///
/// The limit is part of the type. A longer list cannot be built or decoded.
#[derive(Clone, Debug, Default, PartialEq, Eq, BorshSerialize)]
pub struct Uncles(Vec<Hash256>);

impl Uncles {
    /// Builds an uncle list. Returns `None` if it holds more than
    /// [`MAX_UNCLES`] IDs.
    pub fn new(ids: Vec<Hash256>) -> Option<Uncles> {
        (ids.len() <= MAX_UNCLES).then_some(Uncles(ids))
    }

    /// The uncle IDs, in the order the header lists them.
    pub fn ids(&self) -> &[Hash256] {
        &self.0
    }
}

impl BorshDeserialize for Uncles {
    /// Decodes an uncle list and rejects one longer than [`MAX_UNCLES`]
    /// before reading any ID.
    fn deserialize_reader<R: io::Read>(reader: &mut R) -> io::Result<Self> {
        let count = u32::deserialize_reader(reader)?;
        if count as usize > MAX_UNCLES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "share lists more uncles than the maximum",
            ));
        }
        let mut ids = Vec::with_capacity(count as usize);
        for _ in 0..count {
            ids.push(Hash256::deserialize_reader(reader)?);
        }
        Ok(Uncles(ids))
    }
}

/// A share header. Its proof-of-work hash is RandomX over its Borsh encoding,
/// and its ID is SHA3-256 of the same bytes.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ShareHeader {
    /// Share format version. Must be 1.
    pub version: u8,
    /// Must match the network.
    pub chain_id: u32,
    /// Position in the share chain.
    pub share_height: u64,
    /// ID of the parent share.
    pub prev_share: Hash256,
    /// Recent shares that lost a race.
    pub uncles: Uncles,
    /// Receives this share's weight.
    pub miner: Address,
    /// Required difficulty for a share.
    pub share_difficulty: u128,
    /// Seconds since the Unix epoch.
    pub timestamp: u64,
    /// ID of the block candidate this share commits to.
    pub block_commitment: Hash256,
    /// Varied by the miner.
    pub nonce: u64,
}

/// A share as peers exchange it: a share header and the block candidate it
/// commits to.
///
/// A share whose hash also meets the candidate's block difficulty becomes a
/// block once its transactions are attached.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Share {
    /// The header that was hashed.
    pub header: ShareHeader,
    /// The candidate named by the header's `block_commitment`.
    pub candidate: BlockCandidate,
}
