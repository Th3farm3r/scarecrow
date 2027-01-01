//! The block a release vouches for (DECISIONS.md, Q184).

use crate::constants::{CHECKPOINT_MAINNET, CHECKPOINT_TESTNET};
use crate::hash::Hash256;
use crate::network::Network;

/// A block that the network checked days before a release was built. The
/// release vouches for the work of every share below the block's own share on
/// its chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    /// The block's ID, which is the ID of its share.
    pub block: Hash256,
    /// The block's height.
    pub height: u64,
}

impl Network {
    /// The checkpoint of this release for this network, if it has one.
    pub fn checkpoint(self) -> Option<Checkpoint> {
        match self {
            Network::Testnet => CHECKPOINT_TESTNET,
            Network::Mainnet => CHECKPOINT_MAINNET,
        }
    }
}
