//! Peer-to-peer networking and sync.
//!
//! Nodes talk over rust-libp2p: TCP with Noise encryption and Yamux
//! multiplexing, gossipsub for new shares, blocks and transactions, and a
//! request-response protocol for the handshake and for sync.
//!
//! - [`protocol`]: the messages and topics.
//! - [`codec`]: how a request or response travels.
//! - [`headers`]: block headers for sync, and the checks on them.
//! - [`lead`]: how long a chain of rules this node does not know leads.
//! - [`peers`]: the peer list, bans, offences and proof-of-work budgets.
//! - [`pool`]: the transaction pool.
//! - [`transport`]: which local address the node dials from.
//! - [`traffic`]: what the node sends and receives, and the upload limit.
//! - [`verify`]: proof-of-work checks on worker threads.
//! - [`clock`]: the node's clock.
//! - [`node`]: the node and its event loop.

#![forbid(unsafe_code)]

pub mod answers;
pub mod clock;
pub mod codec;
pub mod headers;
pub mod lead;
pub mod node;
pub mod peers;
pub mod pool;
pub mod protocol;
pub mod traffic;
pub mod transport;
pub mod verify;
mod waiting;

pub use clock::{Clock, SystemClock};
pub use node::{
    BanView, CATCHING_UP_AFTER_SECS, Config, HeadersAnswer, MAYBE_OUTDATED, NetError, Node,
    NodeClient, NodeEvent, NodeHandle, NodeStats, OUTDATED, PeerView, start,
};
pub use peers::{GOSSIP_TRANSACTION_BURST, GOSSIP_TRANSACTIONS_A_SECOND};
pub use pool::{PoolError, TxPool};
pub use verify::{PowFactory, catch_up_workers, default_workers};

/// The address type the node uses, from libp2p.
pub use libp2p::{Multiaddr, PeerId};
