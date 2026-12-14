//! The networks a chain ID and an address prefix can belong to.

use crate::constants::{
    ADDRESS_PREFIX_MAINNET, ADDRESS_PREFIX_TESTNET, CHAIN_ID_MAINNET, CHAIN_ID_TESTNET,
};

/// A Scarecrow network. Phase 1 runs only the test network. The main network
/// is listed because its chain ID and address prefix are already reserved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    /// The public test network.
    Testnet,
    /// The main network, reserved for phase 2.
    Mainnet,
}

impl Network {
    /// The chain ID carried by transactions, shares and the handshake.
    pub fn chain_id(self) -> u32 {
        match self {
            Network::Testnet => CHAIN_ID_TESTNET,
            Network::Mainnet => CHAIN_ID_MAINNET,
        }
    }

    /// The human-readable prefix of Bech32m addresses.
    pub fn address_prefix(self) -> &'static str {
        match self {
            Network::Testnet => ADDRESS_PREFIX_TESTNET,
            Network::Mainnet => ADDRESS_PREFIX_MAINNET,
        }
    }
}
