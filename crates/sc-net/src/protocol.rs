//! What nodes say to each other: the handshake, the sync requests and the
//! gossip topics.
//!
//! Every message is Borsh, decoded strictly, like everything else on the
//! chain. A request or response is sent with its length in front (see
//! [`crate::codec`]).

use borsh::{BorshDeserialize, BorshSerialize};
use sc_primitives::constants::MAX_BLOCK_SIZE;
use sc_primitives::{Block, Hash256, Network, Share};

/// The version of this protocol. A peer with another version is dropped,
/// as an unknown version is rejected, not ignored.
pub const PROTOCOL_VERSION: u32 = 1;

/// How the node names itself to peers: `scarecrowd/` and its version, and
/// nothing else.
pub const AGENT: &str = concat!("scarecrowd/", env!("CARGO_PKG_VERSION"));

/// Room on top of the largest block for the rest of a message.
pub const MESSAGE_MARGIN_BYTES: usize = 64 * 1024;

/// The largest gossip message: the largest block plus a small margin.
pub const MAX_GOSSIP_BYTES: usize = MAX_BLOCK_SIZE + MESSAGE_MARGIN_BYTES;

/// The largest request.
pub const MAX_REQUEST_BYTES: usize = 64 * 1024;

/// The largest response: [`MAX_BLOCKS_PER_REQUEST`] blocks of the largest
/// size, plus a margin.
pub const MAX_RESPONSE_BYTES: usize =
    MAX_BLOCKS_PER_REQUEST * MAX_BLOCK_SIZE + MESSAGE_MARGIN_BYTES;

/// The most block headers one response carries. At most 64, so that the
/// RandomX key of every header in a batch is a block the node already has:
/// a key block lies at least 65 blocks below the blocks it keys.
pub const MAX_HEADERS_PER_REQUEST: u16 = 64;

/// The most blocks one request asks for.
pub const MAX_BLOCKS_PER_REQUEST: usize = 8;

/// The most shares one request asks for by ID, and the most one share
/// chain response carries.
pub const MAX_SHARES_PER_REQUEST: u16 = 128;

/// The most addresses one peer list response carries.
pub const MAX_PEERS_PER_RESPONSE: usize = 32;

/// The first message on every connection, in both directions. The node that
/// dials sends it as a request, and the other answers with its own.
///
/// It is sent again from time to time, so each side keeps a current view of
/// the other's best heights.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Handshake {
    /// [`PROTOCOL_VERSION`].
    pub protocol_version: u32,
    /// The chain ID of the network the node is on.
    pub chain_id: u32,
    /// [`AGENT`].
    pub agent: String,
    /// The height of the node's best block.
    pub best_block_height: u64,
    /// The height of the node's best share.
    pub best_share_height: u64,
    /// The TCP port the node accepts connections on, or 0 if it accepts
    /// none. A peer that receives a connection from this node joins the
    /// port to the address the connection came from, to share in its peer
    /// list.
    pub listen_port: u16,
}

impl Handshake {
    /// Whether a peer that sent this handshake can talk to a node on
    /// `network`.
    pub fn is_compatible(&self, network: Network) -> bool {
        self.protocol_version == PROTOCOL_VERSION && self.chain_id == network.chain_id()
    }
}

/// A request to a peer.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Request {
    /// The handshake.
    Handshake(Handshake),
    /// The headers of the blocks on the peer's best chain after the first
    /// block in `locator` that is on it. A locator lists block IDs of the
    /// asking node's best chain, newest first, ending at the genesis block.
    Headers {
        /// Block IDs, newest first.
        locator: Vec<Hash256>,
        /// The most headers to send, at most [`MAX_HEADERS_PER_REQUEST`].
        max: u16,
    },
    /// Whole blocks by ID.
    Blocks(Vec<Hash256>),
    /// Shares by ID.
    Shares(Vec<Hash256>),
    /// A share and its ancestors, newest first: from `tip`, or from the
    /// peer's best share if `tip` is `None`.
    ShareChain {
        /// The newest share to send.
        tip: Option<Hash256>,
        /// The most shares to send, at most [`MAX_SHARES_PER_REQUEST`].
        max: u16,
    },
    /// Addresses of other nodes.
    Peers,
}

/// An answer to a [`Request`]. Whatever the peer does not have is left out.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Response {
    /// The answer to [`Request::Handshake`].
    Handshake(Handshake),
    /// Block headers: each block's share header and candidate, oldest
    /// first.
    Headers(Vec<Share>),
    /// Whole blocks.
    Blocks(Vec<Block>),
    /// Shares, in the order asked for.
    Shares(Vec<Share>),
    /// A share chain, newest first.
    ShareChain(Vec<Share>),
    /// Addresses of other nodes, as multiaddress text.
    Peers(Vec<String>),
    /// The request was refused, for example because it came before the
    /// handshake.
    Refused,
}

/// The gossip topic for shares that are not blocks.
pub fn shares_topic(network: Network) -> String {
    format!("/scarecrow/{}/shares", network.chain_id())
}

/// The gossip topic for blocks.
pub fn blocks_topic(network: Network) -> String {
    format!("/scarecrow/{}/blocks", network.chain_id())
}

/// The gossip topic for transactions.
pub fn transactions_topic(network: Network) -> String {
    format!("/scarecrow/{}/transactions", network.chain_id())
}

/// The name of the request-response protocol.
pub fn sync_protocol(network: Network) -> String {
    format!("/scarecrow/{}/sync/{PROTOCOL_VERSION}", network.chain_id())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handshake(network: Network) -> Handshake {
        Handshake {
            protocol_version: PROTOCOL_VERSION,
            chain_id: network.chain_id(),
            agent: AGENT.to_string(),
            best_block_height: 0,
            best_share_height: 0,
            listen_port: 28280,
        }
    }

    #[test]
    fn a_handshake_from_another_chain_is_not_compatible() {
        assert!(handshake(Network::Testnet).is_compatible(Network::Testnet));
        assert!(!handshake(Network::Mainnet).is_compatible(Network::Testnet));
    }

    #[test]
    fn a_handshake_with_another_protocol_version_is_not_compatible() {
        let mut other = handshake(Network::Testnet);
        other.protocol_version += 1;
        assert!(!other.is_compatible(Network::Testnet));
    }

    #[test]
    fn the_node_names_itself_scarecrowd_and_its_version_only() {
        assert_eq!(AGENT, format!("scarecrowd/{}", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn the_gossip_limit_is_the_block_size_limit_plus_a_small_margin() {
        assert_eq!(
            MAX_GOSSIP_BYTES,
            sc_primitives::constants::MAX_BLOCK_SIZE + MESSAGE_MARGIN_BYTES
        );
    }

    #[test]
    fn the_topics_name_the_chain() {
        let id = Network::Testnet.chain_id();
        assert_eq!(
            shares_topic(Network::Testnet),
            format!("/scarecrow/{id}/shares")
        );
        assert_ne!(
            blocks_topic(Network::Testnet),
            blocks_topic(Network::Mainnet)
        );
    }
}
