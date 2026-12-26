//! The heights from which rules change, one table for each network.
//!
//! Every change of the rules at a height raises the share version from that
//! height on (DECISIONS.md, Q170). A share's own height says which rules it
//! follows, so every node judges it alike, whenever it does.

use crate::constants::{
    DEEP_UNCLES_FROM_MAINNET, DEEP_UNCLES_FROM_TESTNET, MAX_UNCLE_DEPTH, MAX_UNCLE_DEPTH_DEEP,
    SHARE_VERSION, SHARE_VERSION_DEEP_UNCLES,
};
use crate::network::Network;

/// The share heights from which rules change. `None` is a change that has no
/// height yet: it is not in force anywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RuleHeights {
    /// The first share that may list uncles across a lost block (Q177).
    pub deep_uncles: Option<u64>,
}

impl Network {
    /// The heights from which this network's rules change.
    pub fn rule_heights(self) -> RuleHeights {
        match self {
            Network::Testnet => RuleHeights {
                deep_uncles: DEEP_UNCLES_FROM_TESTNET,
            },
            Network::Mainnet => RuleHeights {
                deep_uncles: DEEP_UNCLES_FROM_MAINNET,
            },
        }
    }
}

impl RuleHeights {
    /// Whether a share at this height may list uncles across a lost block.
    pub fn has_deep_uncles(self, share_height: u64) -> bool {
        self.deep_uncles.is_some_and(|from| share_height >= from)
    }

    /// The version that a share at this height has.
    pub fn share_version(self, share_height: u64) -> u8 {
        if self.has_deep_uncles(share_height) {
            SHARE_VERSION_DEEP_UNCLES
        } else {
            SHARE_VERSION
        }
    }

    /// Whether a version is one from before the rules changed below this
    /// height. A version that never was is not.
    pub fn is_old_version(self, version: u8, share_height: u64) -> bool {
        (SHARE_VERSION..self.share_version(share_height)).contains(&version)
    }

    /// The highest version this node knows the rules of.
    pub fn newest_share_version(self) -> u8 {
        self.share_version(u64::MAX)
    }

    /// How far below a share at this height an uncle of it may be.
    pub fn max_uncle_depth(self, share_height: u64) -> u64 {
        if self.has_deep_uncles(share_height) {
            MAX_UNCLE_DEPTH_DEEP
        } else {
            MAX_UNCLE_DEPTH
        }
    }

    /// How far above a share at this height a share may be that lists it: no
    /// share further above reaches down to it.
    pub fn max_lister_distance(self, share_height: u64) -> u64 {
        if self.has_deep_uncles(share_height.saturating_add(MAX_UNCLE_DEPTH_DEEP)) {
            MAX_UNCLE_DEPTH_DEEP
        } else {
            MAX_UNCLE_DEPTH
        }
    }
}
