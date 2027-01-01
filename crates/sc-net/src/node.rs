//! A node on the network: the chain, the transaction pool and the peers,
//! driven by one event loop.
//!
//! The node runs on a thread of its own. Everything else talks to it
//! through a [`NodeHandle`], which runs a function on the node's thread
//! with the node in hand. The chain is only ever touched from that thread.
//!
//! What the node does with what it receives:
//!
//! - Shares and blocks from gossip are unsolicited. One is taken only
//!   within 64 heights of the best share. Every cheap rule runs before its
//!   proof of work, and the proof-of-work checks a peer can cause are
//!   budgeted at 30 a minute. Past the budget they are dropped unchecked,
//!   with no penalty.
//! - Proof of work is checked on worker threads ([`crate::verify`]), never
//!   on the event loop. An item waits for its hash while the node goes on
//!   with its networking, and a gossip message gets its verdict, and is
//!   passed on, once the hash is known.
//! - Shares and blocks that answer the node's own requests are solicited,
//!   and have no height window or budget.
//! - A share or block whose proof of work fails bans the peer that sent it,
//!   and its address, for 24 hours. Other invalid data counts as an
//!   offence, and five offences end the connection.
//! - A share or block that needs something the node lacks, a parent, an
//!   uncle or the block its candidate names, waits while the node asks the
//!   sender for it.
//!
//! Sync: the node asks a peer whose best block is higher for block headers
//! after the point where their chains meet, checks them, fetches the
//! bodies, and fetches the share chain each block needs. When no peer has a
//! higher block but one has a higher share, it fetches that peer's recent
//! share chain. New data then arrives by gossip.
//!
//! When a reorganization undoes blocks, their transactions go back into the
//! pool if they are still valid.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc as std_mpsc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use libp2p::core::{ConnectedPoint, upgrade};
use libp2p::gossipsub::{self, IdentTopic, MessageAcceptance, MessageAuthenticity, MessageId};
use libp2p::multiaddr::Protocol;
use libp2p::request_response::{
    self, OutboundFailure, OutboundRequestId, ProtocolSupport, ResponseChannel,
};
use libp2p::swarm::dial_opts::DialOpts;
use libp2p::swarm::{ConnectionId, SwarmEvent};
use libp2p::{
    Multiaddr, PeerId, StreamProtocol, Swarm, Transport, allow_block_list, connection_limits,
    identity, noise, tcp, yamux,
};
use sc_chain::{BlockError, Chain, ChainError, NativeRuntime, Storage, StorageError};
use sc_crypto::{sha3_256, share_id};
use sc_primitives::constants::{
    DEFAULT_P2P_PORT, GENESIS_TIMESTAMP, TIMESTAMP_FUTURE_LIMIT_SECS, TRANSACTION_VERSION,
};
use sc_primitives::{
    Block, BlockCandidate, Checkpoint, Hash256, Network, RuleHeights, Share, ShareHeader,
    Transaction,
};
use sc_sharechain::{ComputedPow, KnownBlocks, PowJob, ShareError, Vouch, VouchedChain};
use tokio::sync::mpsc;

use crate::answers::{Answers, Offer};
use crate::clock::Clock;
use crate::codec::Codec;
use crate::headers::{
    HeaderError, HeaderJob, HeadersToCheckpoint, SideHeaders, Towards, check_headers_on,
    check_newer_headers, header_pow_meets_block_difficulty, headers_after, is_deep_fork, is_newer,
    is_outdated, locator, lowest_fork,
};
use crate::lead::Lead;
use crate::peers::{
    ANCHOR_AFTER, AddressBook, AddressRecord, BanRecord, BanTarget, Bans, MAX_DIAL_FAILURES,
    MAX_OFFENCES, Peer, Slot, book_group, inbound_allowed, ip_of, to_evict,
};
use crate::pool::{PoolError, TxPool};
use crate::protocol::{
    AGENT, Handshake, MAX_AGENT_BYTES, MAX_BLOCKS_PER_REQUEST, MAX_GOSSIP_BYTES,
    MAX_HEADERS_PER_REQUEST, MAX_LOCATOR_IDS, MAX_PEERS_PER_RESPONSE, MAX_SHARES_PER_REQUEST,
    PROTOCOL_VERSION, Request, Response, blocks_topic, shares_topic, sync_protocol,
    transactions_topic,
};
use crate::traffic::{Kind, Meter, Traffic};
use crate::transport::{TcpFromListenAddress, socket_address};
use crate::verify::{PowDone, PowFactory, PowPool, catch_up_workers, default_workers};
use crate::waiting::{Entry, Kept, Limits, WaitingList};

/// How far, in share heights, an unsolicited share may be from the best
/// share.
pub const UNSOLICITED_HEIGHT_WINDOW: u64 = 64;

/// How far ahead of the node's clock a peer's share may be before it counts
/// towards the warning that the clock is slow.
pub const CLOCK_WARNING_SECONDS: u64 = 30;

/// How many recent shares from peers the clock warning looks at.
const CLOCK_SAMPLES: usize = 20;

/// What an outdated node says (DECISIONS.md, Q170). The wallet shows the same
/// words.
pub const OUTDATED: &str = "The network has moved on to rules this version doesn't know. \
                            Get the newest release.";

/// What a node says whose peers offer blocks of newer rules with work it can't
/// confirm (DECISIONS.md, Q170). The wallet shows the same words.
pub const MAYBE_OUTDATED: &str = "Your peers may run newer rules. Look for a new release.";

/// How many of the peers a node dialed must offer such blocks, at least.
const HINTING_PEERS: usize = 2;

/// How long between two warnings that the node is outdated, in seconds.
const OUTDATED_WARNING_EVERY: u64 = 600;

/// How long between two clock warnings, in seconds.
const CLOCK_WARNING_EVERY: u64 = 600;

/// What may wait for something the node lacks (DECISIONS.md, Q153): 4,096
/// items and 64 MiB in all; of what came unasked, 32 items and 2 MiB from
/// one peer, and 8 MiB of blocks from every peer.
const WAITING_LIMITS: Limits = Limits {
    items: 4096,
    bytes: 64 << 20,
    items_per_peer: 32,
    bytes_per_peer: 2 << 20,
    unasked_block_bytes: 8 << 20,
};

/// How many ticks, 5 minutes at the usual tick, an item sent unasked waits
/// at most (Q153).
const UNASKED_WAIT_TICKS: u64 = 300;

/// How many ticks, 30 minutes at the usual tick, an item that was asked for
/// waits at most (Q153).
const ASKED_WAIT_TICKS: u64 = 1_800;

/// The most requests in flight to one peer.
const MAX_REQUESTS_PER_PEER: u32 = 16;

/// How many ticks each peer's bytes a second are measured over.
const RATE_TICKS: u64 = 5;

/// How many housekeeping ticks a new peer has to send its handshake.
const HANDSHAKE_DEADLINE_TICKS: u64 = 30;

/// How long the connection that is not kept stays open after two nodes dialed
/// each other at once. Gossip says what it listens to once, on the first
/// connection to a peer: closed too soon, that is lost for good (DECISIONS.md,
/// Q181).
const SPARE_CONNECTION_TICKS: u64 = 5;

/// A peer that this node doesn't know to listen for shares and blocks after so
/// many ticks is disconnected: it gets nothing by gossip, and a new connection
/// says it again (Q181).
const LISTEN_DEADLINE_TICKS: u64 = 30;
/// How many ticks an item sent by gossip waits for a block's body before it
/// is dropped (DECISIONS.md, Q149).
const BLOCK_WAIT_TICKS: u64 = 60;

/// How many of a peer's newest shares the node asks for to check that it
/// has them.
const RECENT_SHARES: u16 = 16;

/// The most proof-of-work hashes the node keeps that were computed ahead of
/// their share's turn, from headers or from shares it asked for.
const MAX_VERIFIED_AHEAD: usize = 8192;

/// The most peers whose address the node remembers after they disconnect,
/// so that a ban decided after the disconnection still covers the address.
const MAX_DEPARTED: usize = 1024;

/// Room above the inbound limit in libp2p's count of connections: a
/// newcomer to a full node must connect before a peer is evicted for it
/// (Q152).
const INBOUND_ROOM: u32 = 8;

/// How many gossip heartbeats a message waiting for its verdict is held.
/// With the heartbeat of 500 ms, 30 seconds: long enough for the hash to be
/// computed even when the workers are busy with sync.
const GOSSIP_HISTORY_HEARTBEATS: usize = 60;

/// Whether a transaction fails authentication whatever the state: a peer
/// that sends one is at fault. A wrong nonce, a key supplied when one is
/// stored, or a key missing when none is, can each come from a peer whose
/// best block differs from this node's, and are not.
fn is_wrong_in_every_state(error: &sc_chain::transaction_rules::AuthError) -> bool {
    use sc_chain::transaction_rules::AuthError;
    match error {
        AuthError::UnknownVersion(_)
        | AuthError::WrongChainId { .. }
        | AuthError::KeyDoesNotMatchSender
        | AuthError::Signature(_) => true,
        AuthError::WrongNonce { .. }
        | AuthError::KeySuppliedButAlreadyStored
        | AuthError::KeyMissing => false,
    }
}

/// How a node is set up.
#[derive(Clone, Debug)]
pub struct Config {
    /// The network. Phase 1 accepts the test network only.
    pub network: Network,
    /// Where the node stores its data, or `None` to hold it in memory.
    pub data_dir: Option<PathBuf>,
    /// The addresses to accept connections on.
    pub listen: Vec<Multiaddr>,
    /// Seed addresses to dial first.
    pub seeds: Vec<Multiaddr>,
    /// The most connections this node dials.
    pub max_outbound: u32,
    /// The most connections this node accepts.
    pub max_inbound: u32,
    /// How often the node does its housekeeping: dialing, status, sync.
    pub tick: Duration,
    /// How many worker threads check proof of work.
    pub pow_workers: usize,
    /// The heights from which the rules change: the network's own. Tests set
    /// others.
    pub rule_heights: RuleHeights,
    /// The block up to which a new node takes the work of the chain as
    /// checked, if it is on it (DECISIONS.md, Q184): this release's own, or
    /// `None` to check every hash.
    pub checkpoint: Option<Checkpoint>,
    /// How many check, in all, while the node catches up and its miner is
    /// off: the ones beyond `pow_workers` run at a lower priority.
    pub catch_up_workers: usize,
}

impl Config {
    /// The defaults for the test network: listen on every interface on the
    /// default port, at most 8 outbound and 64 inbound connections.
    pub fn testnet(data_dir: Option<PathBuf>, seeds: Vec<Multiaddr>) -> Config {
        Config {
            network: Network::Testnet,
            data_dir,
            listen: vec![
                format!("/ip4/0.0.0.0/tcp/{DEFAULT_P2P_PORT}")
                    .parse()
                    .expect("a valid address"),
            ],
            seeds,
            max_outbound: 8,
            max_inbound: 64,
            tick: Duration::from_secs(1),
            pow_workers: default_workers(),
            rule_heights: Network::Testnet.rule_heights(),
            checkpoint: Network::Testnet.checkpoint(),
            catch_up_workers: catch_up_workers(),
        }
    }
}

/// Why a node could not start or had to stop.
#[derive(Debug)]
pub enum NetError {
    /// The node's database failed. The node stops, and restarts from its
    /// last commit.
    Storage(StorageError),
    /// The network could not be set up.
    Transport(String),
}

impl std::fmt::Display for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetError::Storage(error) => write!(f, "{error}"),
            NetError::Transport(error) => write!(f, "network: {error}"),
        }
    }
}

impl std::error::Error for NetError {}

/// An error with those that caused it. Some of libp2p's errors say nothing
/// themselves, and leave it to their cause.
fn reasons(error: &dyn std::error::Error) -> String {
    let mut reasons: Vec<String> = Vec::new();
    let mut next = Some(error);
    while let Some(error) = next {
        let reason = error.to_string();
        let known = reasons.iter().any(|known| known.contains(&reason));
        if !reason.is_empty() && !known {
            reasons.push(reason);
        }
        next = error.source();
    }
    reasons.join(": ")
}

impl From<StorageError> for NetError {
    fn from(error: StorageError) -> NetError {
        NetError::Storage(error)
    }
}

/// Counts of what the node has done, for logs and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodeStats {
    /// Proof-of-work hashes computed for shares, blocks and headers.
    pub pow_checks: u64,
    /// Shares and blocks taken without a hash, because this release vouches
    /// for their work (Q184).
    pub vouched_for: u64,
    /// Of the hashes, those of shares computed ahead of their turn.
    pub hashed_ahead: u64,
    /// Unsolicited shares and blocks dropped unchecked past a peer's budget.
    pub dropped_over_budget: u64,
    /// Unsolicited shares and blocks dropped as too far from the best share.
    pub dropped_out_of_window: u64,
    /// Peers banned.
    pub bans: u64,
    /// Waiting items dropped to make room for another (Q153).
    pub waiting_dropped: u64,
    /// Items that found no room to wait (Q153).
    pub waiting_refused: u64,
    /// Inbound connections refused: too many from the address or its group,
    /// or no slot free and none to make room in (Q152).
    pub refused_inbound: u64,
    /// Inbound peers evicted to make room for a newcomer (Q152).
    pub evicted: u64,
    /// Offences counted against peers.
    pub offences: u64,
    /// Warnings that the clock seems slow.
    pub clock_warnings: u64,
    /// Requests sent to peers.
    pub requests_sent: u64,
    /// Of those, requests to help with catching up.
    pub catch_up_requests: u64,
    /// Answers that were not what their request asked for: refused whole,
    /// before anything in them is looked at (DECISIONS.md, Q151).
    pub unfit_answers: u64,
    /// Transactions from peers past their budget, dropped unchecked (Q158).
    pub transactions_over_budget: u64,
    /// Shares and blocks received in answers to requests.
    pub items_received: u64,
    /// Of those, blocks that waited here already (Q178).
    pub blocks_received_again: u64,
    /// Headers that came again with a later batch while their blocks waited:
    /// their hashes were known (Q178).
    pub headers_received_again: u64,
    /// Requests not sent because what they would ask for waits already in
    /// this node's list of waiting items.
    pub fetch_skipped: u64,
    /// Times a peer didn't help with catching up: it refused, answered
    /// headers with nothing new while it claimed more blocks, or let a
    /// request run out.
    pub no_help: u64,
    /// Peers disconnected because this node did not know them to listen for
    /// shares and blocks (Q181).
    pub not_listening: u64,
    /// Shares and blocks of deep forks with less work, not taken (Q176).
    pub left_out: u64,
    /// Deep forks with less work dropped when they grew too long (Q159).
    pub side_forks_dropped: u64,
}

mod behaviour {
    // The connection limit and block list behaviours never emit an event,
    // and the derived code that would pass one on is unreachable.
    #![allow(unreachable_code)]

    use libp2p::swarm::NetworkBehaviour;
    use libp2p::{allow_block_list, connection_limits, gossipsub, request_response};

    use crate::codec::Codec;

    /// The behaviours that make up the node's networking.
    #[derive(NetworkBehaviour)]
    pub(super) struct Behaviour {
        pub(super) limits: connection_limits::Behaviour,
        pub(super) blocked: allow_block_list::Behaviour<allow_block_list::BlockedPeers>,
        pub(super) gossip: gossipsub::Behaviour,
        pub(super) sync: request_response::Behaviour<Codec>,
    }
}

use behaviour::{Behaviour, BehaviourEvent};

/// What a test peer answers to a request for headers, by its locator.
#[doc(hidden)]
pub type HeadersAnswer = Box<dyn Fn(&[Hash256]) -> Vec<Share> + Send>;

/// A share or a block.
#[derive(Clone, Debug)]
enum Item {
    Share(Share),
    Block(Block),
}

impl Item {
    /// The size of its encoding: what gossip carries.
    fn encoded_len(&self) -> usize {
        match self {
            Item::Share(share) => borsh::object_length(share),
            Item::Block(block) => borsh::object_length(block),
        }
        .unwrap_or(0)
    }

    fn id(&self) -> Hash256 {
        match self {
            Item::Share(share) => share_id(&share.header),
            Item::Block(block) => share_id(&block.share_header),
        }
    }

    fn header(&self) -> &ShareHeader {
        match self {
            Item::Share(share) => &share.header,
            Item::Block(block) => &block.share_header,
        }
    }

    fn candidate(&self) -> &BlockCandidate {
        match self {
            Item::Share(share) => &share.candidate,
            Item::Block(block) => &block.candidate,
        }
    }

    fn share_height(&self) -> u64 {
        match self {
            Item::Share(share) => share.header.share_height,
            Item::Block(block) => block.share_header.share_height,
        }
    }

    fn timestamp(&self) -> u64 {
        match self {
            Item::Share(share) => share.header.timestamp,
            Item::Block(block) => block.share_header.timestamp,
        }
    }
}

/// What an item needs before it can be checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Missing {
    /// A share and the chain behind it.
    ShareChain(Hash256),
    /// One share, an uncle.
    Share(Hash256),
    /// A block.
    Block(Hash256),
}

impl Missing {
    fn id(self) -> Hash256 {
        match self {
            Missing::ShareChain(id) | Missing::Share(id) | Missing::Block(id) => id,
        }
    }
}

/// What came of an item.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    /// It is valid and now on the chain.
    Added,
    /// The node already had it.
    Known,
    /// It waits for something the node lacks.
    Missing(Missing),
    /// It was dropped unchecked: outside the height window or over budget.
    Dropped,
    /// It was set aside with no judgment on the sender, for example a
    /// timestamp ahead of this node's clock.
    Ignored,
    /// It is invalid. `pow` says whether its proof of work failed.
    Invalid { pow: bool },
    /// Its proof of work is being checked. What comes of it is decided when
    /// the hash comes back.
    Checking,
    /// Its hash is being computed ahead of its turn. It waits for it.
    Wait,
}

/// What the node reports to subscribers, such as the RPC's `subscribe`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeEvent {
    /// A share was added. A block's share is reported too.
    Share {
        /// The share's ID.
        id: Hash256,
        /// Its share height.
        height: u64,
        /// Whether it came with a block.
        is_block: bool,
    },
    /// A block was added, on the best chain or not.
    Block {
        /// The block's ID.
        id: Hash256,
        /// Its height.
        height: u64,
    },
    /// The best block changed.
    BestChain {
        /// The new best block.
        best: Hash256,
        /// Its height.
        height: u64,
        /// The best block before.
        previous: Hash256,
        /// How many blocks of the old best chain were undone: zero when the
        /// new best block extends the old one.
        undone: u64,
    },
}

/// How many events wait for a slow subscriber before it misses some.
const EVENT_BACKLOG: usize = 1024;

/// Where an item came from.
#[derive(Clone, Debug)]
enum Source {
    /// This node mined it.
    Local,
    /// A peer sent it by gossip, and the message waits for a verdict.
    Gossip { peer: PeerId, message: MessageId },
    /// A peer sent it by gossip, and it waited for something the node
    /// lacked. Its message was given its verdict then, so the node
    /// publishes it itself if it is added.
    GossipWaited { peer: PeerId },
    /// A peer sent it in answer to this node's request.
    Sync { peer: PeerId },
}

impl Source {
    fn peer(&self) -> Option<PeerId> {
        match self {
            Source::Local => None,
            Source::Gossip { peer, .. } | Source::GossipWaited { peer } | Source::Sync { peer } => {
                Some(*peer)
            }
        }
    }

    /// Whether the node did not ask for it: the height window and the
    /// proof-of-work budget apply.
    fn unsolicited(&self) -> bool {
        matches!(self, Source::Gossip { .. } | Source::GossipWaited { .. })
    }
}

/// A proof-of-work check in progress.
#[derive(Clone, Debug)]
enum Check {
    /// The hash of an item that waits for it. Boxed: an item is large.
    Item { item: Box<Item>, source: Source },
    /// The hash of one header of a batch.
    Header { batch: u64, index: usize },
    /// A hash computed ahead of its share's turn, for a share `peer` sent
    /// that claims `difficulty`.
    Ahead {
        id: Hash256,
        peer: PeerId,
        difficulty: u128,
    },
}

/// What is known of the chain below the checkpoint (DECISIONS.md, Q184).
#[derive(Debug)]
enum BelowCheckpoint {
    /// Every hash is checked: there is no checkpoint, it is passed, or no peer
    /// has shown a chain with it.
    Nothing,
    /// The IDs of its headers are being fetched from `from`.
    Asking {
        headers: HeadersToCheckpoint,
        from: Option<PeerId>,
        /// When that peer was first asked.
        since: Instant,
        /// The peers whose chain does not hold it, or that did not send it.
        without: BTreeSet<PeerId>,
    },
    /// The chain is known, and the work of its shares is vouched for.
    Known(VouchedChain),
}

/// What is known of an item's work when the other rules have passed.
enum Proof<'a> {
    /// Its share is held already.
    Held,
    Hashed(&'a ComputedPow),
    Vouched(Vouch),
}

/// A batch of headers whose hashes are being checked.
#[derive(Clone, Debug)]
struct HeaderBatch {
    peer: PeerId,
    jobs: Vec<HeaderJob>,
    /// The new headers, one for each job.
    headers: Vec<Share>,
    /// Whether they build on the tip of the side headers (Q159).
    on_side: bool,
    /// Whether their rules are newer than this node's (Q170).
    newer: bool,
    computed: Vec<Option<ComputedPow>>,
    remaining: usize,
    /// A hash could not be computed on this machine.
    unavailable: bool,
}

/// The blocks of the last batch of headers, while they wait for the shares
/// between them (DECISIONS.md, Q178).
#[derive(Debug)]
struct Batch {
    /// Who sent the headers.
    peer: PeerId,
    blocks: Vec<Hash256>,
    /// The best block when it was last looked at, and since when it is that.
    best: Option<(Hash256, Instant)>,
    /// What its blocks lacked and was asked for. The tick asks again.
    asked: BTreeSet<Hash256>,
}

/// A deep fork with less work than the best chain, followed by its headers
/// alone, from one peer (DECISIONS.md, Q159).
#[derive(Debug)]
struct SideFork {
    peer: PeerId,
    headers: SideHeaders,
    /// How many of its blocks have been asked for, once it holds more work.
    asked: usize,
    /// Where the blocks asked for last begin.
    asked_last: usize,
}

/// A deep fork whose headers hold more work than the best chain: its blocks
/// and shares are taken (Q176).
#[derive(Debug)]
struct HeavierFork {
    /// Its blocks, and the one they build on.
    blocks: BTreeSet<Hash256>,
    /// What its shares and blocks lack, and what that lacks in turn: the
    /// branches of its uncles, which build on none of its blocks (Q177).
    needed: BTreeSet<Hash256>,
    work: u128,
}

impl HeavierFork {
    /// Whether the fork has or needs a share or block with this ID, whose
    /// candidate builds on the block `on`.
    fn has(&self, id: &Hash256, on: &Hash256) -> bool {
        [&self.blocks, &self.needed]
            .iter()
            .any(|of_it| of_it.contains(id) || of_it.contains(on))
    }
}

/// How many shares and blocks of deep forks a node remembers having left
/// out, and after how many ticks it forgets them all (Q176).
const MAX_LEFT_OUT: usize = 16_384;
const LEFT_OUT_TICKS: u64 = 600;

/// The most blocks of a side fork asked for at once, once it holds more
/// work than the best chain (Q159).
const SIDE_BLOCKS_AT_ONCE: usize = 64;

/// The kind of an outstanding request.
#[derive(Clone, Debug)]
enum Pending {
    Handshake,
    /// `to_checkpoint`: for their IDs alone, up to the checkpoint (Q184).
    Headers {
        max: u16,
        to_checkpoint: bool,
    },
    Blocks(Vec<Hash256>),
    Shares(Vec<Hash256>),
    /// `ahead`: whether the shares of the answer are hashed ahead of their
    /// turn. Only for catch-up, not for a chain asked for because of
    /// something sent by gossip (Q151).
    ShareChain {
        tip: Option<Hash256>,
        max: u16,
        ahead: bool,
    },
    Peers,
}

impl Pending {
    /// What a request waits for.
    fn of(request: &Request) -> Pending {
        match request {
            Request::Handshake(_) => Pending::Handshake,
            Request::Headers { max, .. } => Pending::Headers {
                max: *max,
                to_checkpoint: false,
            },
            Request::Blocks(ids) => Pending::Blocks(ids.clone()),
            Request::Shares(ids) => Pending::Shares(ids.clone()),
            Request::ShareChain { tip, max } => Pending::ShareChain {
                tip: *tip,
                max: *max,
                ahead: tip.is_none(),
            },
            Request::Peers => Pending::Peers,
        }
    }
}

/// A request for headers unanswered this long holds back all others: sync
/// asks another peer, and a late answer still counts (Q148).
const HEADERS_DEADLINE: Duration = Duration::from_secs(10);

/// A node whose newest block is older than this catches up, and checks
/// proof of work on more cores while its miner is off.
pub const CATCHING_UP_AFTER_SECS: u64 = 3_600;

/// A node on the network.
pub struct Node {
    config: Config,
    network: Network,
    chain: Chain,
    pool: TxPool,
    workers: PowPool,
    clock: Arc<dyn Clock>,
    swarm: Swarm<Behaviour>,
    shares_topic: IdentTopic,
    blocks_topic: IdentTopic,
    transactions_topic: IdentTopic,
    peers: BTreeMap<PeerId, Peer>,
    book: AddressBook,
    bans: Bans,
    dialing: BTreeMap<ConnectionId, Multiaddr>,
    /// Connections to peers that have another one, and the tick at which each
    /// is closed (Q181).
    spare: Vec<(u64, ConnectionId)>,
    requests: BTreeMap<OutboundRequestId, (PeerId, Pending)>,
    requested: BTreeSet<Hash256>,
    waiting: WaitingList<Item, Source>,
    checks: BTreeMap<u64, Check>,
    next_ticket: u64,
    in_check: BTreeSet<Hash256>,
    verified_ahead: BTreeMap<Hash256, ComputedPow>,
    hashing_ahead: BTreeSet<Hash256>,
    /// The waiting shares to hash ahead once a block is added, by that
    /// block: their keys come from it. With the peer that sent each
    /// (DECISIONS.md, Q172).
    ahead_after: BTreeMap<Hash256, Vec<(Hash256, PeerId)>>,
    header_batches: BTreeMap<u64, HeaderBatch>,
    departed: VecDeque<(PeerId, Multiaddr)>,
    headers_from: Option<PeerId>,
    below_checkpoint: BelowCheckpoint,
    share_chain_from: Option<PeerId>,
    /// The blocks header sync asked for: the next headers wait for these,
    /// and for nothing else that was asked (DECISIONS.md, Q154).
    sync_blocks: BTreeSet<Hash256>,
    /// The blocks of the last headers (Q178).
    batch: Option<Batch>,
    /// The headers of a deep fork with less work (Q159).
    side: Option<SideFork>,
    /// The deep fork whose blocks are being fetched, until the best chain
    /// holds as much work.
    heavier: Option<HeavierFork>,
    /// Shares and blocks of deep forks that were not taken, so that what
    /// builds on them is not asked for down to the fork again (Q176).
    left_out: BTreeSet<Hash256>,
    /// The checked headers of blocks whose rules this node does not know
    /// (Q170).
    newer: Option<SideHeaders>,
    lead: Lead,
    /// Whether this node said it is outdated, and when last.
    said_outdated: Option<u64>,
    /// The same for [`MAYBE_OUTDATED`].
    said_maybe: Option<u64>,
    clock_samples: VecDeque<bool>,
    last_clock_warning: Option<u64>,
    last_best_block: Hash256,
    listen_port: u16,
    paused: bool,
    /// Whether this node's miner runs, as the miner says.
    miner_running: bool,
    stats: NodeStats,
    events: tokio::sync::broadcast::Sender<NodeEvent>,
    ticks: u64,
    peers_dirty: bool,
    traffic: Traffic,
    /// When each request in flight was sent, for the peer's answer time.
    asked_at: BTreeMap<OutboundRequestId, Instant>,
    /// Answers to catch-up requests that the upload limit holds back, and
    /// when each may go.
    /// Answers waiting for their peer's rate or the upload limit (Q158).
    answers: Answers<PeerId, (ResponseChannel<Response>, Response, Kind)>,
    /// For tests: heights to claim in handshakes, and whether to keep every
    /// request but handshakes and peer lists without an answer.
    claimed: Option<(u64, u64, u128)>,
    silent: bool,
    /// For tests: what to answer a request for peers with.
    peers_answer: Option<Vec<String>>,
    withheld: Vec<ResponseChannel<Response>>,
    /// Answers every request for headers with what this gives. For tests.
    headers_answer: Option<HeadersAnswer>,
    /// Answers to requests sent with [`Node::ask_raw`], kept for tests.
    raw_answers: Option<Vec<Response>>,
    /// For tests: what to answer a request for a share chain with, from
    /// the tip asked for.
    share_chain_answer: Option<ShareChainAnswer>,
}

/// How a test's peer answers a request for a share chain.
type ShareChainAnswer = Box<dyn Fn(Option<Hash256>) -> Vec<Share> + Send>;

impl Node {
    fn new(
        config: Config,
        chain: Chain,
        workers: PowPool,
        clock: Arc<dyn Clock>,
    ) -> Result<Node, NetError> {
        let network = config.network;
        let genesis = *chain.blocks().genesis_id();
        let transport = |error: &dyn std::fmt::Display| NetError::Transport(error.to_string());

        // A new identity at each start. Bans and the peer list do not need
        // the node to keep one, and a fresh one links nothing across runs.
        let keypair = identity::Keypair::generate_ed25519();

        let gossip_config = gossipsub::ConfigBuilder::default()
            .validation_mode(gossipsub::ValidationMode::Anonymous)
            .validate_messages()
            .message_id_fn(|message: &gossipsub::Message| {
                MessageId::from(sha3_256(&message.data).0.to_vec())
            })
            .max_transmit_size(MAX_GOSSIP_BYTES)
            .heartbeat_interval(Duration::from_millis(500))
            .history_length(GOSSIP_HISTORY_HEARTBEATS)
            .build()
            .map_err(|error| transport(&error))?;
        let gossip = gossipsub::Behaviour::new(MessageAuthenticity::Anonymous, gossip_config)
            .map_err(|error| transport(&error))?;
        let protocol = StreamProtocol::try_from_owned(sync_protocol(network, &genesis))
            .map_err(|e| transport(&e))?;
        let sync = request_response::Behaviour::with_codec(
            Codec,
            [(protocol, ProtocolSupport::Full)],
            request_response::Config::default()
                .with_request_timeout(Duration::from_secs(30))
                // Room for this node's requests and the peer's, 16 each,
                // instead of libp2p's 100 (Q158).
                .with_max_concurrent_streams(2 * MAX_REQUESTS_PER_PEER as usize + 4),
        );
        let limits = connection_limits::Behaviour::new(
            connection_limits::ConnectionLimits::default()
                .with_max_established_incoming(Some(config.max_inbound + INBOUND_ROOM))
                .with_max_established_outgoing(Some(config.max_outbound))
                // Two, so that when two nodes dial each other at once both
                // connections are made and the node can choose one.
                .with_max_established_per_peer(Some(2)),
        );

        // Every connection is counted below the encryption, so that the
        // counts are what the network carries.
        let meter = Meter::default();
        let counting = meter.clone();
        let mut swarm = libp2p::SwarmBuilder::with_existing_identity(keypair)
            .with_tokio()
            .with_other_transport(|keypair| {
                let tcp = tcp::Config::default().nodelay(true);
                Ok(TcpFromListenAddress::new(tcp, &config.listen)
                    .map(move |stream, endpoint: ConnectedPoint| {
                        let (dialed, remote) = match &endpoint {
                            ConnectedPoint::Dialer { address, .. } => (true, address),
                            ConnectedPoint::Listener { send_back_addr, .. } => {
                                (false, send_back_addr)
                            }
                        };
                        counting.count(stream, dialed, socket_address(remote))
                    })
                    .upgrade(upgrade::Version::V1Lazy)
                    .authenticate(noise::Config::new(keypair)?)
                    .multiplex(yamux::Config::default()))
            })
            .map_err(|error| transport(&error))?
            .with_behaviour(|_| Behaviour {
                limits,
                blocked: allow_block_list::Behaviour::default(),
                gossip,
                sync,
            })
            .map_err(|error| transport(&error))?
            .with_swarm_config(|swarm| swarm.with_idle_connection_timeout(Duration::from_secs(120)))
            .build();

        let shares_topic = IdentTopic::new(shares_topic(network, &genesis));
        let blocks_topic = IdentTopic::new(blocks_topic(network, &genesis));
        let transactions_topic = IdentTopic::new(transactions_topic(network, &genesis));
        for topic in [&shares_topic, &blocks_topic, &transactions_topic] {
            swarm
                .behaviour_mut()
                .gossip
                .subscribe(topic)
                .map_err(|error| transport(&error))?;
        }
        for address in &config.listen {
            swarm.listen_on(address.clone()).map_err(|error| {
                NetError::Transport(format!("cannot listen on {address}: {}", reasons(&error)))
            })?;
        }

        let below_checkpoint = match config.checkpoint {
            Some(checkpoint) if chain.best_block().height() < checkpoint.height => {
                BelowCheckpoint::Asking {
                    headers: HeadersToCheckpoint::new(checkpoint),
                    from: None,
                    since: Instant::now(),
                    without: BTreeSet::new(),
                }
            }
            _ => BelowCheckpoint::Nothing,
        };

        let stored_peers = chain
            .storage()
            .peers()?
            .into_iter()
            .filter_map(|(address, record)| {
                AddressRecord::decode(&record).map(|record| (address, record))
            })
            .collect();
        let book = AddressBook::new(&config.seeds, &config.listen, stored_peers);
        let stored_bans = chain
            .storage()
            .bans()?
            .into_iter()
            .filter_map(|(target, record)| {
                let target = sc_primitives::decode::<BanTarget>(&target).ok()?;
                let record = BanRecord::decode(&record)?;
                Some((target, record))
            })
            .collect();
        let bans = Bans::new(stored_bans);
        let now = clock.now();
        for peer in bans.banned_peers(now) {
            swarm.behaviour_mut().blocked.block_peer(peer);
        }

        let last_best_block = *chain.best_block().id();
        Ok(Node {
            config,
            network,
            chain,
            pool: TxPool::new(),
            workers,
            clock,
            swarm,
            shares_topic,
            blocks_topic,
            transactions_topic,
            peers: BTreeMap::new(),
            book,
            bans,
            dialing: BTreeMap::new(),
            spare: Vec::new(),
            requests: BTreeMap::new(),
            requested: BTreeSet::new(),
            waiting: WaitingList::with_limits(WAITING_LIMITS),
            checks: BTreeMap::new(),
            next_ticket: 0,
            in_check: BTreeSet::new(),
            verified_ahead: BTreeMap::new(),
            hashing_ahead: BTreeSet::new(),
            ahead_after: BTreeMap::new(),
            header_batches: BTreeMap::new(),
            departed: VecDeque::new(),
            headers_from: None,
            below_checkpoint,
            share_chain_from: None,
            sync_blocks: BTreeSet::new(),
            batch: None,
            heavier: None,
            left_out: BTreeSet::new(),
            side: None,
            newer: None,
            lead: Lead::default(),
            said_outdated: None,
            said_maybe: None,
            clock_samples: VecDeque::new(),
            last_clock_warning: None,
            last_best_block,
            listen_port: 0,
            paused: false,
            miner_running: false,
            stats: NodeStats::default(),
            events: tokio::sync::broadcast::channel(EVENT_BACKLOG).0,
            ticks: 0,
            peers_dirty: false,
            traffic: Traffic::new(meter, Instant::now()),
            asked_at: BTreeMap::new(),
            answers: Answers::new(Instant::now()),
            claimed: None,
            silent: false,
            peers_answer: None,
            share_chain_answer: None,
            withheld: Vec::new(),
            headers_answer: None,
            raw_answers: None,
        })
    }

    /// The chain.
    pub fn chain(&self) -> &Chain {
        &self.chain
    }

    /// The transaction pool.
    pub fn pool(&self) -> &TxPool {
        &self.pool
    }

    /// What the node has counted.
    pub fn stats(&self) -> NodeStats {
        self.stats
    }

    /// This node's peer ID.
    pub fn peer_id(&self) -> PeerId {
        *self.swarm.local_peer_id()
    }

    /// The peers connected now.
    pub fn connected_peers(&self) -> Vec<PeerId> {
        self.peers.keys().copied().collect()
    }

    /// How many peers are on this node's network: connected, with a
    /// handshake. A node of another chain or protocol version connects, but
    /// its handshake never arrives, and it is dropped.
    pub fn network_peers(&self) -> usize {
        self.peers
            .values()
            .filter(|peer| peer.handshake.is_some())
            .count()
    }

    /// How many peers this node knows to listen for shares and blocks. For
    /// tests.
    #[doc(hidden)]
    pub fn listening_peers(&self) -> usize {
        self.listeners().len()
    }

    /// Stops listening for shares and blocks. For tests of a peer whose word
    /// that it listens was lost.
    #[doc(hidden)]
    pub fn stop_listening(&mut self) {
        let gossip = &mut self.swarm.behaviour_mut().gossip;
        gossip.unsubscribe(&self.shares_topic);
        gossip.unsubscribe(&self.blocks_topic);
    }

    /// Listens again after [`Node::stop_listening`]. For tests.
    #[doc(hidden)]
    pub fn listen_again(&mut self) {
        let gossip = &mut self.swarm.behaviour_mut().gossip;
        for topic in [&self.shares_topic, &self.blocks_topic] {
            gossip.subscribe(topic).expect("a topic of its own");
        }
    }

    /// How many connections this node dialed, and how many it accepted.
    pub fn connection_counts(&self) -> (usize, usize) {
        let outbound = self.peers.values().filter(|peer| peer.outbound).count();
        (outbound, self.peers.len() - outbound)
    }

    /// Whether a peer is banned now.
    pub fn is_banned(&self, peer: &PeerId) -> bool {
        self.bans.is_banned(peer, self.clock.now())
    }

    /// Whether an IP address is banned now.
    pub fn is_address_banned(&self, ip: IpAddr) -> bool {
        self.bans.is_address_banned(ip, self.clock.now())
    }

    /// The network the node is on.
    pub fn network(&self) -> Network {
        self.network
    }

    /// Events from now on: shares, blocks and changes of best chain. A
    /// receiver that falls more than 1,024 events behind misses the oldest.
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<NodeEvent> {
        self.events.subscribe()
    }

    /// Whether the node is catching up: it is fetching headers, or a peer
    /// claims a higher best block and has not yet failed to bring anything
    /// when asked. A peer that claims more than it has counts only until
    /// it is asked (DECISIONS.md, Q157).
    pub fn is_syncing(&self) -> bool {
        let ours = self.chain.best_block().cumulative_difficulty();
        let now = Instant::now();
        self.headers_from.is_some()
            || self.peers.values().any(|peer| {
                peer.rest.is_clean()
                    && !peer.rest.rests(now)
                    && peer
                        .handshake
                        .as_ref()
                        .is_some_and(|handshake| handshake.best_block_work > ours)
            })
    }

    /// Whether the network has moved on to rules this version does not know:
    /// a chain of a higher share version, its proof of work checked, has
    /// been well ahead of this node's own for a while. See [`crate::lead`]
    /// (DECISIONS.md, Q170). The node goes on taking what it can.
    pub fn is_outdated(&self) -> bool {
        self.lead.is_outdated()
    }

    /// Whether the peers may run newer rules, which this node can't tell for
    /// sure: more than half of the peers it dialed itself, and at least two,
    /// claim more work than it has, and what they offer are blocks of a higher
    /// share version whose proof of work it can't confirm. A change of the
    /// proof of work looks like this to it (DECISIONS.md, Q170). It is a hint
    /// and pauses nothing: such headers cost nothing to make.
    pub fn may_be_outdated(&self) -> bool {
        let ours = self.chain.best_block().cumulative_difficulty();
        let (mut dialed, mut hinting) = (0, 0);
        for peer in self.peers.values().filter(|peer| peer.outbound) {
            if let Some(handshake) = &peer.handshake {
                dialed += 1;
                hinting += usize::from(peer.unconfirmed && handshake.best_block_work > ours);
            }
        }
        !self.is_outdated() && hinting >= HINTING_PEERS && 2 * hinting > dialed
    }

    /// Whether that chain is so far ahead, and has been for so long, that
    /// mining on this node's own is work lost.
    pub fn is_left_behind(&self) -> bool {
        self.lead.is_left_behind()
    }

    /// How far the chain of newer rules is ahead of this node's own, in
    /// blocks at this node's current block difficulty, rounded down. Both
    /// share the blocks before they part, so those cancel out.
    pub fn newer_lead(&self) -> u64 {
        let best = self.chain.best_block();
        let (Some(newer), Ok(difficulty)) = (&self.newer, best.next_block_difficulty()) else {
            return 0;
        };
        let ahead = newer.work().saturating_sub(best.cumulative_difficulty());
        u64::try_from(ahead / difficulty.max(1)).unwrap_or(u64::MAX)
    }

    /// Whether this node still wants headers of newer rules: not once it
    /// holds as many as it may.
    fn wants_newer(&self) -> bool {
        let best = self.chain.best_block().height();
        self.newer.as_ref().is_none_or(|newer| !newer.is_full(best))
    }

    /// Whether a share or block waits for something this node lacks.
    pub fn is_waiting(&self, id: &Hash256) -> bool {
        self.waiting.contains(id)
    }

    /// How many proof-of-work checks are in progress.
    pub fn checks_in_progress(&self) -> usize {
        self.checks.len()
    }

    /// How many worker threads check proof of work now.
    pub fn pow_workers(&self) -> usize {
        self.workers.working()
    }

    /// Tells the node whether its miner runs. A miner that starts takes back
    /// at once the cores that catching up was given.
    pub fn set_miner_running(&mut self, running: bool) {
        self.miner_running = running;
        self.open_extra_workers();
    }

    /// Whether the node is told that its miner works: builds its dataset or
    /// hashes.
    pub fn miner_running(&self) -> bool {
        self.miner_running
    }

    /// Whether the node catches up, by its own data alone: its newest block
    /// is more than an hour old. What peers claim plays no part, so that
    /// nobody can keep a computer's every core busy.
    pub fn catches_up(&self) -> bool {
        self.clock
            .now()
            .saturating_sub(self.chain.best_block().timestamp())
            > CATCHING_UP_AFTER_SECS
    }

    /// The extra workers check while the node catches up and does not mine.
    fn open_extra_workers(&self) {
        self.workers
            .open_extra(self.catches_up() && !self.miner_running);
    }

    /// The addresses in the peer list.
    pub fn known_addresses(&self) -> Vec<String> {
        self.book
            .records()
            .map(|(address, _)| address.clone())
            .collect()
    }

    /// The anchor's address (Q175).
    #[doc(hidden)]
    pub fn anchor(&self) -> Option<Multiaddr> {
        self.book.anchor().map(|(address, _)| address)
    }

    /// How many dials of the anchor failed in a row. For tests.
    #[doc(hidden)]
    pub fn anchor_failures(&self) -> Option<u32> {
        self.book.anchor().map(|(_, record)| record.failures)
    }

    /// The connected peers, for the person who runs the node.
    pub fn peer_views(&self) -> Vec<PeerView> {
        let seeds: Vec<_> = self
            .config
            .seeds
            .iter()
            .filter_map(socket_address)
            .collect();
        self.peers
            .iter()
            .map(|(id, state)| {
                let listens_on = state.announced.as_ref().unwrap_or(&state.address);
                let handshake = state.handshake.as_ref();
                PeerView {
                    id: *id,
                    address: state.address.clone(),
                    outbound: state.outbound,
                    seed: socket_address(listens_on)
                        .is_some_and(|address| seeds.contains(&address)),
                    agent: handshake.map(|h| h.agent.clone()),
                    best_block_height: handshake.map(|h| h.best_block_height),
                    best_share_height: handshake.map(|h| h.best_share_height),
                    answer_time: state.answer_time,
                    rate: state.rate,
                    bytes: state
                        .meter
                        .as_ref()
                        .map_or((0, 0), |meter| (meter.received(), meter.sent())),
                    connected_at: state.connected_at,
                    offences: state.offences,
                }
            })
            .collect()
    }

    /// The bans in force, for the person who runs the node.
    pub fn ban_views(&self) -> Vec<BanView> {
        let now = self.clock.now();
        self.bans
            .records()
            .filter(|(_, record)| record.until > now)
            .map(|(target, record)| BanView {
                target: target.clone(),
                by_hand: record.by_hand,
                until: record.until,
            })
            .collect()
    }

    /// Bans a connected peer and its address for a day, by hand. Returns
    /// whether it was connected.
    pub fn ban_by_hand(&mut self, peer: &PeerId) -> bool {
        if !self.peers.contains_key(peer) {
            return false;
        }
        self.ban_with(*peer, true);
        self.write_bans_out();
        tracing::info!(%peer, "banned for 24 hours by hand");
        true
    }

    /// Lifts a ban. Returns whether there was one.
    pub fn lift_ban(&mut self, target: &BanTarget) -> bool {
        if self.bans.records().all(|(stored, _)| stored != target) {
            return false;
        }
        if let Some(peer) = self.bans.lift(target) {
            self.swarm.behaviour_mut().blocked.unblock_peer(peer);
        }
        self.write_bans_out();
        true
    }

    /// Writes what was done to the bans by hand to disk at once, so that it
    /// holds after a stop or a crash right after (Q175). If that
    /// fails, the next tick that saves the peers tries again, and stops the
    /// node if it fails too.
    fn write_bans_out(&mut self) {
        let written = self
            .save_peers()
            .and_then(|()| Ok(self.chain.storage().write_out()?));
        if let Err(error) = written {
            tracing::error!(%error, "cannot write the bans now");
            self.peers_dirty = true;
        }
    }

    /// Closes the connection to a peer, which may connect again. Returns
    /// whether it was connected.
    pub fn disconnect(&mut self, peer: &PeerId) -> bool {
        self.peers.contains_key(peer) && self.swarm.disconnect_peer_id(*peer).is_ok()
    }

    /// What the node has sent and received.
    pub fn traffic(&self) -> &Traffic {
        &self.traffic
    }

    /// Sets the upload limit for answers to nodes that catch up, in bytes a
    /// second. `None` or zero: no limit.
    pub fn set_upload_limit(&mut self, limit: Option<u64>) {
        self.traffic.set_limit(limit, Instant::now());
        self.answers.set_limit(self.traffic.limit(), Instant::now());
    }

    /// Dials an address now.
    pub fn dial(&mut self, address: Multiaddr) {
        self.book.learn(&address, None);
        let options = DialOpts::unknown_peer_id().address(address.clone()).build();
        let connection = options.connection_id();
        if self.swarm.dial(options).is_ok() {
            self.dialing.insert(connection, address);
        }
    }

    /// Stops all networking until [`Node::resume`]: closes every connection,
    /// refuses new ones and dials nobody. Tests use it to split a network.
    pub fn pause(&mut self) {
        self.paused = true;
        let peers: Vec<PeerId> = self.peers.keys().copied().collect();
        for peer in peers {
            let _ = self.swarm.disconnect_peer_id(peer);
        }
    }

    /// Ends a [`Node::pause`].
    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Checks a share this node mined and, once its proof of work is
    /// checked, adds it and sends it to peers. Returns its ID as soon as the
    /// rules that need no hash pass. A node checks its own shares like any
    /// other, because peers ban a node that sends a failed proof of work.
    pub fn submit_share(&mut self, share: Share) -> Result<Hash256, ChainError> {
        self.submit(Item::Share(share))
    }

    /// Checks a block this node mined and, once its proof of work is
    /// checked, adds it and sends it to peers. See [`Node::submit_share`].
    pub fn submit_block(&mut self, block: Block) -> Result<Hash256, ChainError> {
        self.submit(Item::Block(block))
    }

    /// The first 64 answers to requests sent with [`Node::ask_raw`].
    #[doc(hidden)]
    pub fn raw_answers(&self) -> Vec<Response> {
        self.raw_answers.clone().unwrap_or_default()
    }

    /// Answers every request for headers with what `answer` gives for its
    /// locator. For tests of peers that send forks.
    #[doc(hidden)]
    pub fn answer_headers_with(&mut self, answer: HeadersAnswer) {
        self.headers_answer = Some(answer);
    }

    /// Claims these block and share heights in handshakes. For tests of
    /// peers that lie.
    #[doc(hidden)]
    pub fn claim_heights(&mut self, block: u64, share: u64) {
        // The work claimed goes with the height: up to this node's own, the
        // work of its own chain there; above, far more than any test chain
        // holds.
        let best = self.chain.best_block();
        let work = if block <= best.height() {
            self.chain
                .blocks()
                .ancestor_at_height(best.id(), block)
                .map_or(0, |block| block.cumulative_difficulty())
        } else {
            u128::from(block) << 64
        };
        self.claim(block, share, work);
    }

    /// Claims these heights and this work in handshakes. For tests.
    #[doc(hidden)]
    pub fn claim(&mut self, block: u64, share: u64, work: u128) {
        self.claimed = Some((block, share, work));
    }

    /// Sends `request` to `peer` `count` times, outside the node's own
    /// limits and bookkeeping: their answers are dropped. For tests of
    /// peers that ask too much.
    #[doc(hidden)]
    pub fn ask_raw(&mut self, peer: PeerId, request: crate::protocol::Request, count: usize) {
        self.raw_answers.get_or_insert_with(Vec::new);
        for _ in 0..count {
            let _ = self
                .swarm
                .behaviour_mut()
                .sync
                .send_request(&peer, request.clone());
        }
    }

    /// Answers every request for peers with `addresses`. For tests of peers
    /// that fill peer lists.
    #[doc(hidden)]
    pub fn answer_peers_with(&mut self, addresses: Vec<String>) {
        self.peers_answer = Some(addresses);
    }

    /// Keeps every request but handshakes and peer lists without an answer.
    /// For tests of peers that give nothing.
    #[doc(hidden)]
    pub fn answer_nothing(&mut self) {
        self.silent = true;
    }

    /// Answers every request for a share chain with what `answer` makes of
    /// the tip asked for. For tests of peers that answer with what was not
    /// asked for.
    #[doc(hidden)]
    pub fn answer_share_chains_with(
        &mut self,
        answer: impl Fn(Option<Hash256>) -> Vec<Share> + Send + 'static,
    ) {
        self.share_chain_answer = Some(Box::new(answer));
    }

    /// Runs one tick now. For tests whose node ticks too seldom to matter.
    #[doc(hidden)]
    pub fn tick_now(&mut self) -> Result<(), NetError> {
        self.tick()
    }

    /// Takes a share as if `peer` had sent it in answer to a request. For
    /// tests that need items in a chosen order.
    #[doc(hidden)]
    pub fn take_share_from(&mut self, share: Share, peer: PeerId) -> Result<(), NetError> {
        self.take_solicited(vec![Item::Share(share)], peer)
    }

    /// Takes a share chain, oldest first, as if `peer` had sent it in answer
    /// to a request for catch-up. See [`Node::take_share_from`].
    #[doc(hidden)]
    pub fn take_share_chain_from(
        &mut self,
        shares: Vec<Share>,
        peer: PeerId,
    ) -> Result<(), NetError> {
        self.take_solicited_chain(shares, peer)
    }

    /// Takes a block as if `peer` had sent it in answer to a request. See
    /// [`Node::take_share_from`].
    #[doc(hidden)]
    pub fn take_block_from(&mut self, block: Block, peer: PeerId) -> Result<(), NetError> {
        self.take_solicited(vec![Item::Block(block)], peer)
    }

    fn submit(&mut self, item: Item) -> Result<Hash256, ChainError> {
        let id = item.id();
        let now = self.clock.now();
        let job = match &item {
            Item::Share(share) => self
                .chain
                .precheck_share(share, now)
                .map_err(ChainError::Share)?,
            Item::Block(block) => self
                .chain
                .precheck_block(block, now)
                .map_err(ChainError::Block)?,
        };
        match job {
            Some(job) => self.check_pow(
                job,
                Check::Item {
                    item: Box::new(item),
                    source: Source::Local,
                },
            ),
            None => {
                // Held already, or a block whose share is held: no hash is
                // needed.
                let outcome = self.finish_item(&item, Proof::Held)?;
                self.chain.storage().write_out()?;
                let added = item.id();
                if self.judge(item, Source::Local, outcome) {
                    let _ = self.retry_for(added);
                }
            }
        }
        Ok(id)
    }

    /// Checks a transaction against the current state, adds it to the pool
    /// and sends it to peers.
    pub fn submit_transaction(&mut self, transaction: Transaction) -> Result<Hash256, PoolError> {
        let id = self.pool.insert(
            transaction.clone(),
            self.chain.best_state(),
            self.chain.runtime(),
            self.network,
        )?;
        self.broadcast_transaction(&transaction);
        Ok(id)
    }

    /// Sends a share to peers without checking it or adding it. A node
    /// sends its own shares with [`Node::submit_share`]. This exists for
    /// tests that play a peer that misbehaves.
    pub fn broadcast_share(&mut self, share: &Share) {
        self.publish(Item::Share(share.clone()));
    }

    /// Sends a block to peers without checking it or adding it. See
    /// [`Node::broadcast_share`].
    pub fn broadcast_block(&mut self, block: &Block) {
        self.publish(Item::Block(block.clone()));
    }

    /// Sends a transaction to peers without checking it. See
    /// [`Node::broadcast_share`].
    pub fn broadcast_transaction(&mut self, transaction: &Transaction) {
        let topic = self.transactions_topic.clone();
        self.publish_bytes(Kind::Transfers, topic, sc_primitives::encode(transaction));
    }

    fn publish(&mut self, item: Item) {
        let (kind, topic, bytes) = match &item {
            Item::Share(share) => (
                Kind::Shares,
                self.shares_topic.clone(),
                sc_primitives::encode(share),
            ),
            Item::Block(block) => (
                Kind::Blocks,
                self.blocks_topic.clone(),
                sc_primitives::encode(block),
            ),
        };
        self.publish_bytes(kind, topic, bytes);
    }

    fn publish_bytes(&mut self, kind: Kind, topic: IdentTopic, bytes: Vec<u8>) {
        let size = bytes.len();
        // Gossip sends a node's own messages to every peer on the topic.
        let hash = topic.hash();
        let peers = self
            .swarm
            .behaviour()
            .gossip
            .all_peers()
            .filter(|(_, topics)| topics.contains(&&hash))
            .count();
        // With no peer subscribed yet, there is no one to send to.
        if self
            .swarm
            .behaviour_mut()
            .gossip
            .publish(topic, bytes)
            .is_ok()
        {
            self.traffic.sent(kind, size * peers);
        }
    }

    /// Counts what gossip passes on of a message it accepted from `source`:
    /// it goes to the other peers of the topic's mesh.
    fn count_passed_on(
        &mut self,
        kind: Kind,
        topic: &gossipsub::TopicHash,
        source: &PeerId,
        size: usize,
    ) {
        let peers = self
            .swarm
            .behaviour()
            .gossip
            .mesh_peers(topic)
            .filter(|peer| *peer != source)
            .count();
        self.traffic.sent(kind, size * peers);
    }

    /// Runs after anything that can change the best block: checks the pool
    /// against the new state, and puts back the transactions of any blocks
    /// a reorganization undid.
    fn after_change(&mut self) {
        let best = *self.chain.best_block().id();
        if best == self.last_best_block {
            return;
        }
        let old = std::mem::replace(&mut self.last_best_block, best);
        // Each new block of its own shortens the lead (Q170).
        self.watch_lead();
        let height = self.chain.best_block().height();
        tracing::info!(height, id = %best, "new best block");
        let (undone, returned) = self.undone_blocks(&old, &best);
        let _ = self.events.send(NodeEvent::BestChain {
            best,
            height,
            previous: old,
            undone,
        });
        if returned.is_empty() {
            self.pool
                .revalidate(self.chain.best_state(), self.chain.runtime(), self.network);
        } else {
            tracing::info!(
                count = returned.len(),
                "a reorganization undid blocks; their transactions go back into the pool"
            );
            self.pool.restore(
                returned,
                self.chain.best_state(),
                self.chain.runtime(),
                self.network,
            );
        }
    }

    /// How many blocks on the chain of `old` are not on the chain of `new`,
    /// and their transactions, oldest block first.
    fn undone_blocks(&self, old: &Hash256, new: &Hash256) -> (u64, Vec<Transaction>) {
        let blocks = self.chain.blocks();
        let mut undone = Vec::new();
        let mut cursor = blocks.get(old);
        while let Some(block) = cursor {
            let on_new_chain = blocks
                .ancestor_at_height(new, block.height())
                .is_some_and(|ancestor| ancestor.id() == block.id());
            if on_new_chain {
                break;
            }
            undone.push(block);
            cursor = blocks.get(&block.block().candidate.prev_block);
        }
        let count = undone.len() as u64;
        let transactions = undone
            .into_iter()
            .rev()
            .flat_map(|block| block.block().transactions.iter().cloned())
            .collect();
        (count, transactions)
    }

    fn our_handshake(&self) -> Handshake {
        Handshake {
            protocol_version: PROTOCOL_VERSION,
            chain_id: self.network.chain_id(),
            agent: AGENT.to_string(),
            best_block_height: self
                .claimed
                .map_or(self.chain.best_block().height(), |c| c.0),
            best_share_height: self
                .claimed
                .map_or(self.chain.best_share().height(), |c| c.1),
            best_block_work: self
                .claimed
                .map_or(self.chain.best_block().cumulative_difficulty(), |c| c.2),
            listen_port: self.listen_port,
        }
    }

    fn send_request(&mut self, peer: PeerId, request: Request) -> bool {
        let pending = Pending::of(&request);
        self.send_request_as(peer, request, pending)
    }

    fn send_request_as(&mut self, peer: PeerId, request: Request, pending: Pending) -> bool {
        let Some(state) = self.peers.get_mut(&peer) else {
            return false;
        };
        if state.requests_in_flight >= MAX_REQUESTS_PER_PEER {
            return false;
        }
        state.requests_in_flight += 1;
        self.stats.requests_sent += 1;
        if is_catch_up(&pending) {
            self.stats.catch_up_requests += 1;
        }
        let id = self.swarm.behaviour_mut().sync.send_request(&peer, request);
        self.requests.insert(id, (peer, pending));
        self.asked_at.insert(id, Instant::now());
        true
    }

    // ---- Judging peers ----

    fn ban(&mut self, peer: PeerId) {
        // Its other checks may fail after the first one: it is banned once.
        if self.bans.is_banned(&peer, self.clock.now()) {
            return;
        }
        self.ban_with(peer, false);
        tracing::warn!(%peer, "banned for 24 hours: proof of work failed");
    }

    fn ban_with(&mut self, peer: PeerId, by_hand: bool) {
        let now = self.clock.now();
        let address = self
            .peers
            .get(&peer)
            .map(|state| &state.address)
            .or_else(|| {
                self.departed
                    .iter()
                    .find(|(departed, _)| *departed == peer)
                    .map(|(_, address)| address)
            })
            .and_then(ip_of);
        self.bans.ban_for(&peer, address, now, by_hand);
        // No slot is kept for a banned peer, also where only its ID is
        // banned, as on loopback (Q175).
        let anchor = self.book.anchor().and_then(|(anchor, _)| ip_of(&anchor));
        if anchor.is_some() && anchor == address {
            self.book.set_anchor(None);
        }
        // Its checks still queued are not worth computing.
        let queued: Vec<u64> = self
            .checks
            .iter()
            .filter(|(_, check)| match check {
                Check::Item { source, .. } => source.peer() == Some(peer),
                Check::Header { batch, .. } => self
                    .header_batches
                    .get(batch)
                    .is_some_and(|entry| entry.peer == peer),
                Check::Ahead { peer: sender, .. } => *sender == peer,
            })
            .map(|(ticket, _)| *ticket)
            .collect();
        self.workers.cancel(queued);
        // What it sent and still waits is not asked of other peers: the
        // parents it lacks may be made up (Q151).
        self.waiting
            .remove_where(|source| source.peer() == Some(peer));
        self.stats.bans += 1;
        self.peers_dirty = true;
        self.swarm.behaviour_mut().blocked.block_peer(peer);
        let _ = self.swarm.disconnect_peer_id(peer);
        // Whatever else it sent and is still queued is ignored from now on.
        self.on_disconnected(peer);
        // Every other peer on that address goes too.
        if let Some(ip) = address.filter(|ip| self.bans.is_address_banned(*ip, now)) {
            let same_address: Vec<PeerId> = self
                .peers
                .iter()
                .filter(|(_, state)| ip_of(&state.address) == Some(ip))
                .map(|(other, _)| *other)
                .collect();
            for other in same_address {
                let _ = self.swarm.disconnect_peer_id(other);
            }
        }
    }

    fn offence(&mut self, peer: PeerId) {
        self.stats.offences += 1;
        let Some(state) = self.peers.get_mut(&peer) else {
            return;
        };
        state.offences += 1;
        if state.offences >= MAX_OFFENCES {
            tracing::info!(%peer, "disconnected after repeated offences");
            let _ = self.swarm.disconnect_peer_id(peer);
        }
    }

    // ---- Shares and blocks ----

    /// Takes one check from the budget of the peer that sent an unsolicited
    /// item. Returns whether there was one; an item without one is dropped.
    fn take_budget(&mut self, source: &Source, now: u64) -> bool {
        let Some(peer) = source.peer().and_then(|peer| self.peers.get_mut(&peer)) else {
            return false;
        };
        if !peer.budget.try_take(now) {
            self.stats.dropped_over_budget += 1;
            return false;
        }
        true
    }

    /// Runs the checks on an item that need no hash, and sends it for its
    /// proof-of-work check if they pass.
    fn process(&mut self, item: &Item, source: &Source) -> Result<Outcome, NetError> {
        let now = self.clock.now();
        let id = item.id();
        let known = match item {
            Item::Share(_) => self.chain.shares().contains(&id),
            Item::Block(_) => self.chain.blocks().get(&id).is_some(),
        };
        // An item being checked is judged when its hash comes back.
        if known || self.in_check.contains(&id) {
            return Ok(Outcome::Known);
        }
        // Rules this node does not know: it can neither take the item nor
        // blame its sender (Q170). The same goes for the rules from before a
        // change: their sender doesn't know yet that they changed, and a ban
        // would keep it from the blocks that tell it (Q177).
        if self.is_of_other_rules(item.header()) {
            return Ok(Outcome::Ignored);
        }
        if source.unsolicited() {
            let best = self.chain.best_share().height();
            if item.share_height().abs_diff(best) > UNSOLICITED_HEIGHT_WINDOW {
                self.stats.dropped_out_of_window += 1;
                return Ok(Outcome::Dropped);
            }
        }

        if !matches!(source, Source::Local)
            && self.is_on_a_deep_fork(&id, item.header(), item.candidate())
        {
            self.leave_out(id);
            return Ok(Outcome::Dropped);
        }

        let job = match item {
            Item::Share(share) => self.chain.precheck_share(share, now),
            Item::Block(block) => match self.chain.precheck_block(block, now) {
                Ok(job) => Ok(job),
                Err(BlockError::Share(error)) => Err(error),
                Err(_) => return Ok(Outcome::Invalid { pow: false }),
            },
        };
        let job = match job {
            Err(error) => {
                let outcome = share_error_outcome(&error);
                // An item sent by gossip that lacks something makes this
                // node ask its sender, and an answer can bring up to 128
                // shares to hash ahead. So it takes from the budget, once,
                // when it first comes (Q151).
                if matches!(outcome, Outcome::Missing(_))
                    && matches!(source, Source::Gossip { .. })
                    && !self.take_budget(source, now)
                {
                    return Ok(Outcome::Dropped);
                }
                return Ok(outcome);
            }
            Ok(job) => job,
        };
        let Some(job) = job else {
            // A block whose share is held: its hash is known, but its body
            // still costs a check. Sent unasked, it takes from the budget
            // like any other item (DECISIONS.md, Q149).
            if source.unsolicited() && !self.take_budget(source, now) {
                return Ok(Outcome::Dropped);
            }
            return Ok(self.finish_item(item, Proof::Held)?);
        };
        if let Some(vouch) = self.vouch_for(&id) {
            self.stats.vouched_for += 1;
            return Ok(self.finish_item(item, Proof::Vouched(vouch))?);
        }
        // A hash computed ahead, from its header or from a share this node
        // asked for. The share rules check that it is for this share and
        // under the right key.
        if let Some(computed) = self.verified_ahead.remove(&id) {
            return Ok(self.finish_item(item, Proof::Hashed(&computed))?);
        }
        if self.hashing_ahead.contains(&id) {
            return Ok(Outcome::Wait);
        }

        if source.unsolicited() && !self.take_budget(source, now) {
            return Ok(Outcome::Dropped);
        }
        self.check_pow(
            job,
            Check::Item {
                item: Box::new(item.clone()),
                source: source.clone(),
            },
        );
        Ok(Outcome::Checking)
    }

    /// Whether a header follows newer rules than this node knows, or the ones
    /// from before a change below its height.
    fn is_of_other_rules(&self, header: &ShareHeader) -> bool {
        let heights = self.chain.rule_heights();
        is_newer(header, heights) || is_outdated(header, heights)
    }

    /// Whether a share or block belongs to a fork that leaves the best chain
    /// more than [`DEEP_FORK_BLOCKS`] below the best block, and whose
    /// headers don't hold more work. Such a fork is followed by its headers
    /// alone (Q159), so its shares are not taken either: they would bring
    /// its blocks with them (Q176).
    ///
    /// [`DEEP_FORK_BLOCKS`]: crate::headers::DEEP_FORK_BLOCKS
    fn is_on_a_deep_fork(
        &self,
        id: &Hash256,
        header: &ShareHeader,
        candidate: &BlockCandidate,
    ) -> bool {
        let on = &candidate.prev_block;
        if let Some(fork) = &self.heavier
            && fork.has(id, on)
        {
            return false;
        }
        if self.left_out.contains(id) || self.left_out.contains(&header.prev_share) {
            return true;
        }
        if self.chain.blocks().get(on).is_some() {
            return is_deep_fork(&self.chain, on);
        }
        // Its block is unknown, but the fork leaves below it.
        candidate.height <= lowest_fork(&self.chain)
    }

    /// Remembers an item of a deep fork, and takes out what waits for it:
    /// that belongs to the fork as well.
    fn leave_out(&mut self, id: Hash256) {
        let mut queue = vec![id];
        while let Some(id) = queue.pop() {
            self.stats.left_out += 1;
            if self.left_out.len() < MAX_LEFT_OUT {
                self.left_out.insert(id);
            }
            let above = self.waiting.take_lacking(&id);
            queue.extend(above.iter().map(|entry| entry.item.id()));
        }
    }

    /// Sends a job to the workers.
    fn check_pow(&mut self, job: PowJob, check: Check) {
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        if let Check::Item { item, .. } = &check {
            self.in_check.insert(item.id());
        }
        self.workers.submit(ticket, job);
        self.checks.insert(ticket, check);
    }

    /// Whether this release vouches for the work of the share with this ID.
    fn vouch_for(&self, id: &Hash256) -> Option<Vouch> {
        match &self.below_checkpoint {
            BelowCheckpoint::Known(chain) => chain.vouch_for(id),
            _ => None,
        }
    }

    /// Adds an item whose hash is known, or not needed.
    fn finish_item(&mut self, item: &Item, proof: Proof<'_>) -> Result<Outcome, StorageError> {
        let now = self.clock.now();
        let share_was_new = !self.chain.shares().contains(&item.id());
        let result = match (item, proof) {
            (Item::Share(share), Proof::Hashed(computed)) => {
                self.chain.add_share_with_pow(share, now, computed)
            }
            (Item::Share(share), Proof::Vouched(vouch)) => {
                self.chain.add_vouched_share(share, now, vouch)
            }
            (Item::Share(share), Proof::Held) => Ok(share_id(&share.header)),
            (Item::Block(block), Proof::Hashed(computed)) => {
                self.chain.add_block_with_pow(block, now, Some(computed))
            }
            (Item::Block(block), Proof::Vouched(vouch)) => {
                self.chain.add_vouched_block(block, now, vouch)
            }
            (Item::Block(block), Proof::Held) => self.chain.add_block_with_pow(block, now, None),
        };
        match result {
            Ok(id) => {
                self.added_below_checkpoint(&id);
                if share_was_new {
                    let _ = self.events.send(NodeEvent::Share {
                        id,
                        height: item.share_height(),
                        is_block: matches!(item, Item::Block(_)),
                    });
                }
                if let Item::Block(block) = item {
                    let _ = self.events.send(NodeEvent::Block {
                        id,
                        height: block.candidate.height,
                    });
                }
                self.after_change();
                Ok(Outcome::Added)
            }
            Err(ChainError::Storage(error)) => Err(error),
            Err(ChainError::Share(error)) | Err(ChainError::Block(BlockError::Share(error))) => {
                Ok(share_error_outcome(&error))
            }
            Err(ChainError::Block(BlockError::ProofOfWorkTooWeak)) => {
                Ok(Outcome::Invalid { pow: true })
            }
            Err(ChainError::Block(_)) => Ok(Outcome::Invalid { pow: false }),
        }
    }

    /// A hash came back from the workers.
    fn on_pow_done(&mut self, done: PowDone) -> Result<(), NetError> {
        let Some(check) = self.checks.remove(&done.ticket) else {
            return Ok(());
        };
        if done.result.is_some() {
            self.stats.pow_checks += 1;
        }
        match check {
            Check::Item { item, source } => {
                self.in_check.remove(&item.id());
                let outcome = match done.result {
                    Some(Ok(computed)) => self.finish_item(&item, Proof::Hashed(&computed))?,
                    // A failure on this machine says nothing about the item.
                    Some(Err(error)) => {
                        tracing::error!("a proof-of-work hash could not be computed: {error}");
                        Outcome::Ignored
                    }
                    // Its sender was banned while it waited.
                    None => Outcome::Ignored,
                };
                // What this node mined is on disk before anyone hears of it:
                // no one else could give it back after a crash.
                if matches!(source, Source::Local) {
                    self.chain.storage().write_out()?;
                }
                let added = item.id();
                if self.judge(*item, source, outcome) {
                    self.retry_for(added)?;
                }
            }
            Check::Header { batch, index } => self.on_header_hash(batch, index, done.result),
            Check::Ahead {
                id,
                peer,
                difficulty,
            } => {
                self.hashing_ahead.remove(&id);
                // A hash that misses the difficulty its share claims fails
                // whatever comes before the share: its sender is banned,
                // and the rest of what it sent is not hashed (Q151).
                if let Some(Ok(computed)) = &done.result
                    && !sc_pow::meets_difficulty(computed.hash(), difficulty)
                {
                    self.ban(peer);
                    return Ok(());
                }
                if let Some(Ok(computed)) = done.result {
                    if self.verified_ahead.len() >= MAX_VERIFIED_AHEAD {
                        self.verified_ahead.clear();
                    }
                    self.verified_ahead.insert(id, computed);
                }
                // Its share may wait for it. If the hash failed here, the
                // share's own check computes it again.
                self.retry_one(&id)?;
            }
        }
        self.maybe_sync();
        Ok(())
    }

    /// Acts on what came of an item: reports a gossip message's verdict,
    /// sends on what this node mined, keeps what waits, and judges the
    /// sender. Returns whether the item was added.
    fn judge(&mut self, item: Item, mut source: Source, outcome: Outcome) -> bool {
        if let Source::Gossip { peer, message } = &source {
            let verdict = match outcome {
                Outcome::Added => Some(MessageAcceptance::Accept),
                Outcome::Invalid { .. } => Some(MessageAcceptance::Reject),
                // The hash comes back in moments: the verdict waits for it.
                Outcome::Checking => None,
                // It may wait long, past the time gossip holds the message.
                // It is not passed on now, and is published if it is added.
                Outcome::Missing(_) | Outcome::Wait => Some(MessageAcceptance::Ignore),
                Outcome::Known | Outcome::Dropped | Outcome::Ignored => {
                    Some(MessageAcceptance::Ignore)
                }
            };
            if let Some(verdict) = verdict {
                let accepted = matches!(verdict, MessageAcceptance::Accept);
                self.swarm
                    .behaviour_mut()
                    .gossip
                    .report_message_validation_result(message, peer, verdict);
                if accepted {
                    let (kind, topic) = match &item {
                        Item::Share(_) => (Kind::Shares, self.shares_topic.hash()),
                        Item::Block(_) => (Kind::Blocks, self.blocks_topic.hash()),
                    };
                    let size = item.encoded_len();
                    self.count_passed_on(kind, &topic, peer, size);
                }
            }
            if matches!(outcome, Outcome::Missing(_) | Outcome::Wait) {
                source = Source::GossipWaited { peer: *peer };
            }
        }
        match outcome {
            Outcome::Added => {
                if let Some(state) = source.peer().and_then(|peer| self.peers.get_mut(&peer)) {
                    state.brought += 1;
                }
                if matches!(source, Source::Local | Source::GossipWaited { .. }) {
                    self.publish(item);
                }
                true
            }
            Outcome::Known | Outcome::Dropped | Outcome::Ignored | Outcome::Checking => false,
            Outcome::Missing(missing) => {
                if let Some(peer) = source.peer() {
                    let for_sync = matches!(source, Source::Sync { .. });
                    let shares = self.shares_to_ask(&item);
                    self.fetch(missing, shares, peer, for_sync);
                }
                let on = item.candidate().prev_block;
                if let Some(fork) = &mut self.heavier
                    && fork.has(&item.id(), &on)
                {
                    fork.needed.extend([missing.id(), on]);
                }
                self.keep_waiting(item, source, missing.id());
                false
            }
            Outcome::Wait => {
                // It waits for its own hash, computed ahead.
                let id = item.id();
                self.keep_waiting(item, source, id);
                false
            }
            Outcome::Invalid { pow } => {
                match source.peer() {
                    Some(peer) if pow => self.ban(peer),
                    Some(peer) => self.offence(peer),
                    None => tracing::error!("this node made an invalid share or block"),
                }
                false
            }
        }
    }

    /// Keeps an item until `lacks` is added. The oldest item makes room. A
    /// bare share does not take the place of its waiting block.
    fn keep_waiting(&mut self, item: Item, source: Source, lacks: Hash256) {
        let rank = match item {
            Item::Share(_) => 0,
            Item::Block(_) => 1,
        };
        let size = item.encoded_len();
        let unasked_from = match source {
            Source::Gossip { peer, .. } | Source::GossipWaited { peer } => Some(peer),
            Source::Sync { .. } | Source::Local => None,
        };
        match self
            .waiting
            .push_sized(item.id(), lacks, rank, item, source, size, unasked_from)
        {
            Kept::Yes | Kept::No => {}
            Kept::DroppingTheOldest => self.stats.waiting_dropped += 1,
            Kept::NoRoom => self.stats.waiting_refused += 1,
        }
    }

    /// How many shares an item may lack behind it: those above the block it
    /// builds on, if this node has that block or it waits. That block brings
    /// or asks for what lies below itself. Without it, as many as one
    /// request may ask for (Q174).
    fn shares_to_ask(&self, item: &Item) -> u16 {
        let on = &item.candidate().prev_block;
        let block_height = match self.chain.blocks().get(on) {
            Some(block) => Some(block.block().share_header.share_height),
            None => self.waiting.get(on).map(|entry| entry.item.share_height()),
        };
        block_height
            .and_then(|height| item.share_height().checked_sub(height)?.checked_sub(1))
            .and_then(|count| u16::try_from(count).ok())
            .map_or(MAX_SHARES_PER_REQUEST, |count| {
                count.clamp(1, MAX_SHARES_PER_REQUEST)
            })
    }

    /// Asks a peer for something an item needs, unless it was asked for
    /// already, is being checked, or waits itself. What waits is asked for
    /// by the end of its own chain of waiting items, and the tick asks again
    /// for it once it is dropped (Q147). `shares` is how many to ask for if
    /// a share chain is missing.
    fn fetch(&mut self, missing: Missing, shares: u16, from: PeerId, for_sync: bool) {
        let id = missing.id();
        if self.requested.contains(&id)
            || self.in_check.contains(&id)
            || self.hashing_ahead.contains(&id)
        {
            return;
        }
        let waits = match missing {
            Missing::ShareChain(_) | Missing::Share(_) => self.waiting.contains(&id),
            // A waiting bare share does not bring the block's transactions.
            Missing::Block(_) => self.waiting.rank_of(&id) == Some(1),
        };
        if waits {
            self.stats.fetch_skipped += 1;
            return;
        }
        // A share chain is help with catching up: not from a peer that rests
        // (Q148). The tick asks another one.
        if matches!(missing, Missing::ShareChain(_))
            && self
                .peers
                .get(&from)
                .is_some_and(|state| state.rest.rests(Instant::now()))
        {
            return;
        }
        let request = match missing {
            Missing::ShareChain(id) => Request::ShareChain {
                tip: Some(id),
                max: shares,
            },
            Missing::Share(id) => Request::Shares(vec![id]),
            Missing::Block(id) => Request::Blocks(vec![id]),
        };
        let mut pending = Pending::of(&request);
        if let Pending::ShareChain { ahead, .. } = &mut pending {
            *ahead = for_sync;
        }
        if self.send_request_as(from, request, pending) {
            self.requested.insert(id);
        }
    }

    /// Tries again the waiting items `ids`, for what the keyed retries
    /// cannot see, such as an item added some other way. What it adds frees
    /// what waited for it. Each item is taken out alone, and the others stay
    /// in the list meanwhile: an item whose parent waits further on does not
    /// ask a peer for it (Q147).
    fn retry_waiting(&mut self, ids: Vec<Hash256>) -> Result<(), NetError> {
        for id in ids {
            // Gone already if an earlier item freed it.
            let Some(entry) = self.waiting.take(&id) else {
                continue;
            };
            let outcome = self.process(&entry.item, &entry.source)?;
            if self.judge(entry.item, entry.source, outcome) {
                self.retry_for(id)?;
            }
        }
        Ok(())
    }

    /// Tries again only the items that waited for `added`, and in turn those
    /// that waited for each of them that is added.
    fn retry_for(&mut self, added: Hash256) -> Result<(), NetError> {
        let mut queue = vec![added];
        while let Some(id) = queue.pop() {
            for entry in self.waiting.take_lacking(&id) {
                let item_id = entry.item.id();
                let outcome = self.process(&entry.item, &entry.source)?;
                if self.judge(entry.item, entry.source, outcome) {
                    queue.push(item_id);
                }
            }
            self.hash_ahead_after(&id);
        }
        Ok(())
    }

    /// A block was added: the shares that wait on top of it are hashed ahead
    /// now, on all the workers at once. Without this, each would be hashed
    /// only once the share before it was added (Q172).
    fn hash_ahead_after(&mut self, added: &Hash256) {
        for (id, peer) in self.ahead_after.remove(added).unwrap_or_default() {
            // The first of a peer's hashes that fails ends the rest.
            if self.bans.is_banned(&peer, self.clock.now()) {
                continue;
            }
            if let Some(entry) = self.waiting.get(&id)
                && let Item::Share(share) = &entry.item
            {
                let share = share.clone();
                self.hash_ahead(&share, peer);
            }
        }
    }

    /// Tries the waiting item with this ID again, now that its hash is here,
    /// and what waited for it if it is added.
    fn retry_one(&mut self, id: &Hash256) -> Result<(), NetError> {
        let Some(entry) = self.waiting.take(id) else {
            return Ok(());
        };
        let outcome = self.process(&entry.item, &entry.source)?;
        if self.judge(entry.item, entry.source, outcome) {
            self.retry_for(*id)?;
        }
        Ok(())
    }

    /// Takes solicited items, oldest first, then tries waiting items again.
    fn take_solicited(&mut self, items: Vec<Item>, from: PeerId) -> Result<(), NetError> {
        self.take_solicited_with(items, from, &[])
    }

    /// Takes a share chain that answers a request for catch-up, oldest
    /// first. It links, so every share but the first has its parent in the
    /// answer, and is hashed ahead (Q151).
    fn take_solicited_chain(&mut self, shares: Vec<Share>, from: PeerId) -> Result<(), NetError> {
        let ahead: Vec<Share> = shares.iter().skip(1).cloned().collect();
        let items = shares.into_iter().map(Item::Share).collect();
        self.take_solicited_with(items, from, &ahead)
    }

    fn take_solicited_with(
        &mut self,
        items: Vec<Item>,
        from: PeerId,
        ahead: &[Share],
    ) -> Result<(), NetError> {
        let source = Source::Sync { peer: from };
        self.stats.items_received += items.len() as u64;
        self.note_below_checkpoint(&items);
        let mut added = Vec::new();
        let mut waits = BTreeSet::new();
        for item in items {
            let id = item.id();
            if matches!(item, Item::Block(_)) && self.waiting.rank_of(&id) == Some(1) {
                self.stats.blocks_received_again += 1;
            }
            let outcome = self.process(&item, &source)?;
            if matches!(outcome, Outcome::Missing(_)) {
                waits.insert(id);
            }
            if self.judge(item, source.clone(), outcome) {
                added.push(id);
            }
        }
        // Only shares that wait for their parents: not one that failed.
        for share in ahead {
            if waits.contains(&share_id(&share.header)) {
                self.hash_ahead(share, from);
            }
        }
        for id in added {
            self.retry_for(id)?;
        }
        Ok(())
    }

    /// Computes a share's hash ahead of its turn, if the key is known. A
    /// share that waits for its parent can have its hash computed now, on
    /// all the workers at once, when the block its candidate names is known:
    /// the key comes from that block. If it is not known yet, the share is
    /// hashed ahead once it is added (Q172). Only a share whose parent came in the
    /// same answer to a request for catch-up, and that claims at least a
    /// quarter of the best share's difficulty, is hashed ahead: one that
    /// claims less is still checked in its turn (Q151).
    fn hash_ahead(&mut self, share: &Share, from: PeerId) {
        let id = share_id(&share.header);
        let floor = self.chain.best_share().share().header.share_difficulty / 4;
        if share.header.share_difficulty < floor
            || self.vouch_for(&id).is_some()
            || self.chain.shares().contains(&id)
            || self.in_check.contains(&id)
            || self.hashing_ahead.contains(&id)
            || self.verified_ahead.contains_key(&id)
        {
            return;
        }
        let on = share.candidate.prev_block;
        let Some(prev_block) = self.chain.blocks().prev_block(&on) else {
            let after = self.ahead_after.entry(on).or_default();
            if !after.contains(&(id, from)) {
                after.push((id, from));
            }
            return;
        };
        self.hashing_ahead.insert(id);
        self.stats.hashed_ahead += 1;
        self.check_pow(
            PowJob::for_header(&share.header, prev_block.randomx_key),
            Check::Ahead {
                id,
                peer: from,
                difficulty: share.header.share_difficulty,
            },
        );
    }

    // ---- Gossip ----

    fn on_gossip(
        &mut self,
        source: PeerId,
        message_id: MessageId,
        message: gossipsub::Message,
    ) -> Result<(), NetError> {
        let handshaken = self
            .peers
            .get(&source)
            .is_some_and(|peer| peer.handshake.is_some())
            && !self.bans.is_banned(&source, self.clock.now());
        let topic = message.topic;
        let kind = if topic == self.transactions_topic.hash() {
            Kind::Transfers
        } else if topic == self.blocks_topic.hash() {
            Kind::Blocks
        } else {
            Kind::Shares
        };
        self.traffic.received(kind, message.data.len());
        let acceptance = if !handshaken {
            Some(MessageAcceptance::Ignore)
        } else if topic == self.transactions_topic.hash() {
            Some(self.on_gossip_transaction(source, &message.data))
        } else {
            let item = if topic == self.shares_topic.hash() {
                sc_primitives::decode::<Share>(&message.data).map(Item::Share)
            } else if topic == self.blocks_topic.hash() {
                sc_primitives::decode::<Block>(&message.data).map(Item::Block)
            } else {
                // A topic this node never subscribed to.
                return Ok(());
            };
            match item {
                // A block of rules this node does not know may hold what it
                // cannot read. Its header says so (Q170).
                Err(_)
                    if starts_with_a_newer_header(
                        &message.data,
                        self.network,
                        self.chain.rule_heights(),
                    ) =>
                {
                    Some(MessageAcceptance::Ignore)
                }
                Err(_) => {
                    self.offence(source);
                    Some(MessageAcceptance::Reject)
                }
                Ok(item) => {
                    // The verdict is given in `judge`, perhaps once the
                    // hash comes back.
                    self.on_gossip_item(source, message_id.clone(), item)?;
                    None
                }
            }
        };
        if let Some(acceptance) = acceptance {
            let accepted = matches!(acceptance, MessageAcceptance::Accept);
            self.swarm
                .behaviour_mut()
                .gossip
                .report_message_validation_result(&message_id, &source, acceptance);
            if accepted {
                self.count_passed_on(kind, &topic, &source, message.data.len());
            }
        }
        Ok(())
    }

    fn on_gossip_item(
        &mut self,
        source: PeerId,
        message: MessageId,
        item: Item,
    ) -> Result<(), NetError> {
        let now = self.clock.now();
        self.sample_clock(item.timestamp(), now);
        // The work the block shows its sender has: exact on a parent this
        // node has, and on another at least this node's own, if it is
        // higher (Q159).
        let shown_work = match &item {
            Item::Block(block) => {
                let candidate = &block.candidate;
                match self.chain.blocks().get(&candidate.prev_block) {
                    Some(parent) => Some(parent.cumulative_difficulty()),
                    None => (candidate.height > self.chain.best_block().height())
                        .then(|| self.chain.best_block().cumulative_difficulty()),
                }
                .map(|below| below.saturating_add(candidate.block_difficulty))
            }
            _ => None,
        };
        if let Some(peer) = self.peers.get_mut(&source)
            && let Some(handshake) = peer.handshake.as_mut()
        {
            handshake.best_share_height = handshake.best_share_height.max(item.share_height());
            if let Item::Block(block) = &item {
                handshake.best_block_height =
                    handshake.best_block_height.max(block.candidate.height);
            }
            if let Some(work) = shown_work {
                handshake.best_block_work = handshake.best_block_work.max(work);
            }
        }
        let from = Source::Gossip {
            peer: source,
            message,
        };
        let outcome = self.process(&item, &from)?;
        let added = item.id();
        if self.judge(item, from, outcome) {
            self.retry_for(added)?;
        }
        Ok(())
    }

    fn on_gossip_transaction(&mut self, source: PeerId, data: &[u8]) -> MessageAcceptance {
        let now = Instant::now();
        if !self
            .peers
            .get_mut(&source)
            .is_some_and(|peer| peer.transactions.take(now))
        {
            self.stats.transactions_over_budget += 1;
            return MessageAcceptance::Ignore;
        }
        // A kind of transaction this node does not know. Its version comes
        // first, whatever follows (Q170).
        if data
            .first()
            .is_some_and(|version| *version > TRANSACTION_VERSION)
        {
            return MessageAcceptance::Ignore;
        }
        let Ok(transaction) = sc_primitives::decode::<Transaction>(data) else {
            self.offence(source);
            return MessageAcceptance::Reject;
        };
        match self.pool.insert(
            transaction,
            self.chain.best_state(),
            self.chain.runtime(),
            self.network,
        ) {
            Ok(_) => MessageAcceptance::Accept,
            Err(PoolError::Invalid(sc_chain::TransactionError::Auth(error)))
                if is_wrong_in_every_state(&error) =>
            {
                self.offence(source);
                MessageAcceptance::Reject
            }
            Err(_) => MessageAcceptance::Ignore,
        }
    }

    /// Whether most recent shares from peers are more than
    /// [`CLOCK_WARNING_SECONDS`] ahead of this node's clock.
    pub fn clock_seems_slow(&self) -> bool {
        let ahead = self.clock_samples.iter().filter(|ahead| **ahead).count();
        self.clock_samples.len() == CLOCK_SAMPLES && ahead * 2 > CLOCK_SAMPLES
    }

    /// Notes whether a share from a peer is well ahead of this node's
    /// clock, and warns when most recent ones are.
    ///
    /// Shares of a network's first minute don't count. Miners begin before
    /// the genesis time with shares stamped after it, so those are ahead of
    /// every right clock (DECISIONS.md, Q168).
    fn sample_clock(&mut self, timestamp: u64, now: u64) {
        if timestamp <= GENESIS_TIMESTAMP + TIMESTAMP_FUTURE_LIMIT_SECS {
            return;
        }
        self.clock_samples
            .push_back(timestamp > now.saturating_add(CLOCK_WARNING_SECONDS));
        if self.clock_samples.len() > CLOCK_SAMPLES {
            self.clock_samples.pop_front();
        }
        let due = self
            .last_clock_warning
            .is_none_or(|last| now >= last.saturating_add(CLOCK_WARNING_EVERY));
        if self.clock_seems_slow() && due {
            self.last_clock_warning = Some(now);
            self.stats.clock_warnings += 1;
            tracing::warn!(
                "most shares from peers are more than {CLOCK_WARNING_SECONDS} seconds ahead \
                 of this machine's clock, which is probably slow"
            );
        }
    }

    // ---- Requests and responses ----

    fn on_request(&mut self, peer: PeerId, request: Request, channel: ResponseChannel<Response>) {
        let handshaken = self
            .peers
            .get(&peer)
            .is_some_and(|state| state.handshake.is_some());
        let kind = kind_of_request(&request);
        let response = match request {
            Request::Handshake(handshake) => {
                self.on_handshake(peer, handshake);
                Response::Handshake(self.our_handshake())
            }
            _ if !handshaken => Response::Refused,
            // Not even built for a peer that has asked for all it may (Q158).
            Request::Blocks(_)
            | Request::Shares(_)
            | Request::Headers { .. }
            | Request::ShareChain { .. }
                if self.answers.over(&peer, Instant::now()) =>
            {
                Response::Refused
            }
            Request::Blocks(_)
            | Request::Shares(_)
            | Request::Headers { .. }
            | Request::ShareChain { .. }
                if self.silent =>
            {
                self.withheld.push(channel);
                return;
            }
            Request::Headers { locator, .. } if locator.len() > MAX_LOCATOR_IDS => {
                self.offence(peer);
                Response::Refused
            }
            Request::Headers { locator, .. } if self.headers_answer.is_some() => {
                let answer = self.headers_answer.as_ref().expect("checked above");
                Response::Headers(answer(&locator))
            }
            Request::Headers { locator, max } => Response::Headers(headers_after(
                &self.chain,
                &locator,
                max.min(MAX_HEADERS_PER_REQUEST),
            )),
            // An ID asked for twice is answered once (Q158).
            Request::Blocks(ids) => Response::Blocks(
                distinct(&ids)
                    .take(MAX_BLOCKS_PER_REQUEST)
                    .filter(|id| *id != self.chain.blocks().genesis_id())
                    .filter_map(|id| self.chain.blocks().get(id))
                    .map(|block| block.block().clone())
                    .collect(),
            ),
            Request::Shares(ids) => Response::Shares(
                distinct(&ids)
                    .take(usize::from(MAX_SHARES_PER_REQUEST))
                    .filter(|id| *id != self.chain.shares().genesis_id())
                    .filter_map(|id| self.chain.shares().get(id))
                    .map(|share| share.share().clone())
                    .collect(),
            ),
            Request::ShareChain { tip, .. } if self.share_chain_answer.is_some() => {
                let answer = self.share_chain_answer.as_ref().expect("checked above");
                Response::ShareChain(answer(tip))
            }
            Request::ShareChain { tip, max } => {
                let tip = tip.unwrap_or(*self.chain.best_share().id());
                let genesis = *self.chain.shares().genesis_id();
                Response::ShareChain(
                    self.chain
                        .shares()
                        .chain_from(&tip)
                        .take_while(|share| *share.id() != genesis)
                        .take(usize::from(max.min(MAX_SHARES_PER_REQUEST)))
                        .map(|share| share.share().clone())
                        .collect(),
                )
            }
            Request::Peers if self.peers_answer.is_some() => {
                Response::Peers(self.peers_answer.clone().unwrap_or_default())
            }
            Request::Peers => Response::Peers(self.book.to_share(MAX_PEERS_PER_RESPONSE)),
        };
        let Some(kind) = kind.filter(|_| !matches!(response, Response::Refused)) else {
            let _ = self
                .swarm
                .behaviour_mut()
                .sync
                .send_response(channel, response);
            return;
        };
        // Every answer keeps to its peer's rate, and to the upload limit
        // if one is set, a single share or block too (Q158).
        let size = response.encoded_len();
        match self
            .answers
            .offer(peer, size, (channel, response, kind), Instant::now())
        {
            Offer::Now((channel, response, kind)) => {
                self.traffic.sent(kind, size);
                let _ = self
                    .swarm
                    .behaviour_mut()
                    .sync
                    .send_response(channel, response);
            }
            Offer::Later => {}
            Offer::Refused((channel, _, _)) => {
                let _ = self
                    .swarm
                    .behaviour_mut()
                    .sync
                    .send_response(channel, Response::Refused);
            }
        }
    }

    /// Sends the waiting answers whose time has come.
    fn send_held(&mut self) {
        for (channel, response, kind) in self.answers.due(Instant::now()) {
            self.traffic.sent(kind, response.encoded_len());
            let _ = self
                .swarm
                .behaviour_mut()
                .sync
                .send_response(channel, response);
        }
    }

    fn on_handshake(&mut self, peer: PeerId, handshake: Handshake) {
        if handshake.agent.len() > MAX_AGENT_BYTES {
            self.offence(peer);
            return;
        }
        if !handshake.is_compatible(self.network) {
            tracing::info!(%peer, "disconnected: another network or protocol version");
            let _ = self.swarm.disconnect_peer_id(peer);
            return;
        }
        let Some(state) = self.peers.get_mut(&peer) else {
            return;
        };
        if !state.outbound
            && handshake.listen_port != 0
            && let Some(address) = with_port(&state.address, handshake.listen_port)
        {
            state.announced = Some(address.clone());
            let source = ip_of(&state.address);
            self.book.learn(&address, source);
            self.peers_dirty = true;
        }
        state.handshake = Some(handshake);
    }

    fn on_response(
        &mut self,
        peer: PeerId,
        request_id: OutboundRequestId,
        response: Response,
    ) -> Result<(), NetError> {
        let asked_at = self.asked_at.remove(&request_id);
        let Some((_, pending)) = self.requests.remove(&request_id) else {
            if let Some(raw) = self.raw_answers.as_mut().filter(|raw| raw.len() < 64) {
                raw.push(response);
            }
            return Ok(());
        };
        if let Some(state) = self.peers.get_mut(&peer) {
            state.requests_in_flight = state.requests_in_flight.saturating_sub(1);
            // Handshakes measure the time best: they ask the peer for no work.
            if let (Pending::Handshake, Some(asked_at)) = (&pending, asked_at) {
                state.answer_time = Some(asked_at.elapsed());
            }
        }
        if let Some(kind) = kind_of_response(&response) {
            self.traffic.received(kind, response.encoded_len());
        }
        // An answer that is not what was asked is an offence, and nothing in
        // it is looked at, let alone hashed (DECISIONS.md, Q151).
        if !answer_fits(&pending, &response) {
            self.stats.unfit_answers += 1;
            self.clear_pending(&pending, peer);
            if is_catch_up(&pending) {
                self.no_help(peer);
            }
            self.offence(peer);
            self.maybe_sync();
            return Ok(());
        }
        // A peer that doesn't help with catching up is left alone for a
        // while, and the first answer that brings something new ends that
        // (Q148).
        if is_catch_up(&pending) {
            let heights = self.chain.rule_heights();
            let brings_new = match &response {
                Response::Headers(headers) => headers.iter().any(|share| {
                    let id = share_id(&share.header);
                    self.chain.blocks().get(&id).is_none()
                        && !is_outdated(&share.header, heights)
                        // Of newer rules, what it can still hold (Q170).
                        && !(is_newer(&share.header, heights)
                            && (!self.wants_newer()
                                || self.newer.as_ref().is_some_and(|newer| newer.contains(&id))))
                        && !self
                            .side
                            .as_ref()
                            .is_some_and(|side| side.headers.contains(&id))
                }),
                Response::Blocks(blocks) => blocks.iter().any(|block| {
                    let id = share_id(&block.share_header);
                    !self.is_of_other_rules(&block.share_header)
                        && self.chain.blocks().get(&id).is_none()
                        && !self.is_on_a_deep_fork(&id, &block.share_header, &block.candidate)
                }),
                Response::Shares(shares) | Response::ShareChain(shares) => {
                    shares.iter().any(|share| {
                        let id = share_id(&share.header);
                        !self.is_of_other_rules(&share.header)
                            && !self.chain.shares().contains(&id)
                            && !self.is_on_a_deep_fork(&id, &share.header, &share.candidate)
                    })
                }
                _ => false,
            };
            let no_help = matches!(response, Response::Refused)
                || (matches!(pending, Pending::Headers { .. })
                    && !brings_new
                    && self.claims_more_blocks(&peer))
                || (matches!(pending, Pending::ShareChain { tip: None, .. })
                    && !brings_new
                    && self.claims_more_shares(&peer));
            if no_help {
                self.no_help(peer);
            } else if brings_new && let Some(state) = self.peers.get_mut(&peer) {
                state.rest.helped();
            }
        }
        self.clear_pending(&pending, peer);
        match (pending, response) {
            (Pending::Handshake, Response::Handshake(handshake)) => {
                self.on_handshake(peer, handshake);
            }
            (
                Pending::Headers {
                    max,
                    to_checkpoint: true,
                },
                Response::Headers(headers),
            ) => self.on_headers_to_checkpoint(peer, &headers, max),
            (Pending::Headers { .. }, Response::Headers(headers)) => {
                self.on_headers(peer, headers);
            }
            (Pending::Blocks(_), Response::Blocks(blocks)) => {
                self.take_solicited(blocks.into_iter().map(Item::Block).collect(), peer)?;
            }
            (Pending::Shares(_), Response::Shares(shares)) => {
                self.take_solicited(shares.into_iter().map(Item::Share).collect(), peer)?;
            }
            (Pending::ShareChain { ahead, .. }, Response::ShareChain(mut shares)) => {
                // Oldest first.
                shares.reverse();
                if ahead {
                    self.take_solicited_chain(shares, peer)?;
                } else {
                    self.take_solicited(shares.into_iter().map(Item::Share).collect(), peer)?;
                }
            }
            (Pending::Peers, Response::Peers(addresses)) => {
                let source = self
                    .peers
                    .get(&peer)
                    .and_then(|state| ip_of(&state.address));
                for address in addresses.iter().take(MAX_PEERS_PER_RESPONSE) {
                    if let Ok(address) = address.parse::<Multiaddr>()
                        && is_tcp_address(&address)
                        && self.book.learn(&address, source)
                    {
                        self.peers_dirty = true;
                    }
                }
            }
            (_, Response::Refused) => {}
            _ => self.offence(peer),
        }
        self.maybe_sync();
        Ok(())
    }

    /// Forgets that the IDs of a request are being fetched, so a later need
    /// can ask again.
    fn clear_pending(&mut self, pending: &Pending, peer: PeerId) {
        match pending {
            Pending::Blocks(ids) | Pending::Shares(ids) => {
                for id in ids {
                    self.requested.remove(id);
                }
            }
            Pending::ShareChain { tip, .. } => {
                if let Some(tip) = tip {
                    self.requested.remove(tip);
                }
                if self.share_chain_from == Some(peer) {
                    self.share_chain_from = None;
                }
            }
            Pending::Headers { .. } => {
                if self.headers_from == Some(peer) {
                    self.headers_from = None;
                }
            }
            Pending::Handshake | Pending::Peers => {}
        }
    }

    fn on_request_failed(
        &mut self,
        peer: PeerId,
        request_id: OutboundRequestId,
        error: &OutboundFailure,
    ) {
        self.asked_at.remove(&request_id);
        if let Some((_, pending)) = self.requests.remove(&request_id) {
            if matches!(pending, Pending::Handshake)
                && matches!(error, OutboundFailure::UnsupportedProtocols)
            {
                // A peer that does not speak this chain's sync protocol is on
                // another chain or runs another protocol version. Other
                // failures, such as a duplicate connection being closed,
                // are not the peer's fault: a peer that never answers is
                // dropped at the handshake deadline.
                let _ = self.swarm.disconnect_peer_id(peer);
            }
            if let Some(state) = self.peers.get_mut(&peer) {
                state.requests_in_flight = state.requests_in_flight.saturating_sub(1);
            }
            // A peer that claims more and lets a request to help with
            // catching up run out rests (Q148), and so does one that lets a
            // request for shares or blocks by ID run out (Q154).
            if matches!(error, OutboundFailure::Timeout)
                && ((is_catch_up(&pending)
                    && (self.claims_more_blocks(&peer) || self.claims_more_shares(&peer)))
                    || matches!(pending, Pending::Shares(_) | Pending::Blocks(_)))
            {
                self.no_help(peer);
            }
            // An answer too large for its kind, or that does not decode, is
            // not what was asked: an offence (Q151).
            if matches!(error, OutboundFailure::Io(io) if io.kind() == std::io::ErrorKind::InvalidData)
            {
                self.stats.unfit_answers += 1;
                if is_catch_up(&pending) {
                    self.no_help(peer);
                }
                self.offence(peer);
            }
            self.clear_pending(&pending, peer);
        }
    }

    /// Asks one of the peers that are ahead for the headers up to the
    /// checkpoint, if they are still to be fetched. Returns whether sync waits
    /// for them (DECISIONS.md, Q184).
    ///
    /// A peer whose own chain is shorter than that is not asked. If there is
    /// no other, sync goes on without, and asks the next time.
    fn ask_to_checkpoint(&mut self, ahead: &[PeerId]) -> bool {
        let BelowCheckpoint::Asking {
            headers,
            from,
            without,
            ..
        } = &mut self.below_checkpoint
        else {
            return false;
        };
        let checkpoint = headers.checkpoint();
        if self.chain.best_block().height() >= checkpoint.height {
            self.below_checkpoint = BelowCheckpoint::Nothing;
            return false;
        }
        let reaches = |peer: &&PeerId| {
            self.peers
                .get(peer)
                .and_then(|state| state.handshake.as_ref())
                .is_some_and(|handshake| handshake.best_block_height >= checkpoint.height)
        };
        let reach: Vec<PeerId> = ahead.iter().filter(reaches).copied().collect();
        let mut to_ask: Vec<PeerId> = reach
            .iter()
            .filter(|peer| !without.contains(peer))
            .copied()
            .collect();
        if to_ask.is_empty() {
            if !reach.is_empty() {
                tracing::warn!(
                    height = checkpoint.height,
                    block = %checkpoint.block,
                    "no peer has the block that this release names: every hash is checked"
                );
                self.below_checkpoint = BelowCheckpoint::Nothing;
            }
            return false;
        }
        // The one that sent the last headers goes on. Another starts anew.
        match from.and_then(|from| to_ask.iter().position(|peer| *peer == from)) {
            Some(at) => to_ask.swap(0, at),
            None => *headers = HeadersToCheckpoint::new(checkpoint),
        }
        let tip = headers.tip();
        for (index, peer) in to_ask.into_iter().enumerate() {
            let tip = tip.filter(|_| index == 0);
            let mut ids = locator(&self.chain);
            if let Some(tip) = tip {
                ids.insert(0, tip);
                ids.truncate(MAX_LOCATOR_IDS);
            }
            let request = Request::Headers {
                locator: ids,
                max: MAX_HEADERS_PER_REQUEST,
            };
            let pending = Pending::Headers {
                max: MAX_HEADERS_PER_REQUEST,
                to_checkpoint: true,
            };
            if self.send_request_as(peer, request, pending) {
                self.headers_from = Some(peer);
                if let BelowCheckpoint::Asking {
                    headers,
                    from,
                    since,
                    ..
                } = &mut self.below_checkpoint
                {
                    if tip.is_none() {
                        *headers = HeadersToCheckpoint::new(checkpoint);
                        *since = Instant::now();
                    }
                    *from = Some(peer);
                }
                return true;
            }
        }
        // Their request slots are full: they are asked in a moment.
        true
    }

    /// Takes headers on the way to the checkpoint. Nothing in them is hashed
    /// or kept but their IDs. A peer without the checkpoint is not blamed: its
    /// chain is followed like any other (DECISIONS.md, Q184).
    fn on_headers_to_checkpoint(&mut self, peer: PeerId, headers: &[Share], max: u16) {
        let BelowCheckpoint::Asking {
            headers: held,
            from,
            since,
            without,
        } = &mut self.below_checkpoint
        else {
            return;
        };
        if *from != Some(peer) {
            return;
        }
        match held.take(&self.chain, headers, max) {
            // Made-up headers cost their sender nothing, so it must not keep
            // this node waiting with them for long.
            Ok(Towards::More) if since.elapsed() <= time_to_checkpoint(held.len()) => {}
            Ok(Towards::Reached(chain)) => {
                let checkpoint = chain.checkpoint();
                tracing::info!(
                    height = checkpoint.height,
                    block = %checkpoint.block,
                    "the work below this block is not checked again: this release vouches for it"
                );
                self.below_checkpoint = BelowCheckpoint::Known(chain);
            }
            Ok(Towards::More | Towards::Elsewhere) | Err(_) => {
                without.insert(peer);
                *from = None;
            }
        }
    }

    /// Takes note of what came for the chain below the checkpoint: a share
    /// that is vouched for vouches for its parent. An answer with a chain of
    /// shares is gone through from its newest.
    fn note_below_checkpoint(&mut self, items: &[Item]) {
        let BelowCheckpoint::Known(chain) = &mut self.below_checkpoint else {
            return;
        };
        for item in items.iter().rev() {
            if !self.chain.shares().contains(&item.header().prev_share) {
                chain.note(item.header());
            }
        }
    }

    /// An item was added. Once the checkpoint's own block is, nothing below it
    /// is to come.
    fn added_below_checkpoint(&mut self, id: &Hash256) {
        let BelowCheckpoint::Known(chain) = &mut self.below_checkpoint else {
            return;
        };
        chain.added(id);
        if self.chain.best_block().height() >= chain.checkpoint().height {
            tracing::info!(
                shares = self.stats.vouched_for,
                "caught up past the block that this release vouches for: \
                 every hash is checked from here on"
            );
            self.below_checkpoint = BelowCheckpoint::Nothing;
        }
    }

    fn on_headers(&mut self, peer: PeerId, mut headers: Vec<Share>) {
        let heights = self.chain.rule_heights();
        // The peer hasn't heard that the rules changed, and nothing it has
        // above that height counts (Q177). If that is all it has to offer, it
        // is left alone for a while.
        if let Some(at) = headers
            .iter()
            .position(|share| is_outdated(&share.header, heights))
        {
            headers.truncate(at);
            let is_here = |share: &Share| {
                let id = share_id(&share.header);
                self.chain.blocks().get(&id).is_some()
            };
            if headers.iter().all(is_here) {
                self.no_help(peer);
                return;
            }
        }
        // Headers of newer rules are looked at once this node has every
        // block before them (Q170).
        if let Some(at) = headers
            .iter()
            .position(|share| is_newer(&share.header, heights))
        {
            let newer = headers.split_off(at);
            if headers
                .iter()
                .all(|share| self.chain.blocks().get(&share_id(&share.header)).is_some())
            {
                self.on_newer_headers(peer, newer);
                return;
            }
        } else {
            self.set_unconfirmed(peer, false);
        }
        let side = self
            .side
            .as_ref()
            .filter(|side| side.peer == peer)
            .map(|side| &side.headers);
        match check_headers_on(&self.chain, side, &headers) {
            Ok(jobs) if jobs.is_empty() => {}
            Ok(jobs) => {
                let new = headers[headers.len() - jobs.len()..].to_vec();
                let on_side = side.is_some_and(|side| side.tip() == new[0].candidate.prev_block);
                self.check_header_hashes(peer, jobs, new, on_side, false);
            }
            Err(_) => self.offence(peer),
        }
    }

    /// Computes the hashes of a batch of new headers on the workers. Sync
    /// with this peer goes on once they are all back.
    ///
    /// A block that waits for its shares is no block of the chain yet, so its
    /// header comes again with the next batch. The hash this node has of it
    /// already is used, and not computed again (Q178).
    fn check_header_hashes(
        &mut self,
        peer: PeerId,
        jobs: Vec<HeaderJob>,
        headers: Vec<Share>,
        on_side: bool,
        newer: bool,
    ) {
        let computed: Vec<Option<ComputedPow>> = jobs
            .iter()
            .map(|job| {
                let held = self.verified_ahead.get(&job.id)?;
                held.is_of(&job.job).then_some(*held)
            })
            .collect();
        let batch = self.next_ticket;
        self.next_ticket += 1;
        self.stats.headers_received_again += computed.iter().flatten().count() as u64;
        let mut remaining = 0;
        for (index, job) in jobs.iter().enumerate() {
            if computed[index].is_none() && (newer || self.vouch_for(&job.id).is_none()) {
                remaining += 1;
                self.check_pow(job.job.clone(), Check::Header { batch, index });
            }
        }
        let entry = HeaderBatch {
            peer,
            jobs,
            headers,
            on_side,
            newer,
            computed,
            remaining,
            unavailable: false,
        };
        if remaining == 0 {
            self.finish_headers(entry);
            return;
        }
        self.header_batches.insert(batch, entry);
        self.headers_from = Some(peer);
    }

    /// Headers of blocks whose rules this node does not know. It checks what
    /// it can, to learn whether the network has moved on. Nothing in them is
    /// held against the peer: they may be right in ways this node cannot see
    /// (DECISIONS.md, Q170).
    fn on_newer_headers(&mut self, peer: PeerId, mut headers: Vec<Share>) {
        if !self.wants_newer() {
            return;
        }
        let run = headers
            .iter()
            .take_while(|share| is_newer(&share.header, self.chain.rule_heights()))
            .count();
        headers.truncate(run);
        // The first it lacks may build on any header it holds: a chain of
        // newer rules has branches too.
        let base = self.newer.as_ref().and_then(|newer| {
            headers
                .iter()
                .find(|share| !newer.contains(&share_id(&share.header)))
                .and_then(|share| newer.up_to(&self.chain, &share.candidate.prev_block))
        });
        let held = base.as_ref().or(self.newer.as_ref());
        match check_newer_headers(&self.chain, held, &headers, self.clock.now()) {
            Ok(jobs) if jobs.is_empty() => {}
            Ok(jobs) => {
                let new = headers.split_off(run - jobs.len());
                self.check_header_hashes(peer, jobs, new, false, true);
            }
            // The peer is left alone for a while, and no more.
            Err(_) => {
                self.set_unconfirmed(peer, true);
                self.no_help(peer);
            }
        }
    }

    /// Notes whether a peer offers blocks of newer rules whose work this node
    /// can't confirm.
    fn set_unconfirmed(&mut self, peer: PeerId, unconfirmed: bool) {
        if let Some(state) = self.peers.get_mut(&peer) {
            state.unconfirmed = unconfirmed;
        }
        self.watch_hint();
    }

    /// Every hash of a batch of newer headers is back. They count only if
    /// each meets the difficulty it states, and the chain they make is kept
    /// only if it is heavier than the one held.
    fn take_newer(&mut self, entry: HeaderBatch) {
        let worked = entry
            .jobs
            .iter()
            .zip(&entry.computed)
            .all(|(job, computed)| {
                computed.as_ref().is_some_and(|computed| {
                    header_pow_meets_block_difficulty(job, computed).is_ok()
                })
            });
        self.set_unconfirmed(entry.peer, !worked);
        let base = entry.headers[0].candidate.prev_block;
        let start = self
            .newer
            .as_ref()
            .and_then(|newer| newer.up_to(&self.chain, &base))
            .or_else(|| {
                let start = self.chain.blocks().get(&base)?;
                Some(SideHeaders::new(&self.chain, start))
            });
        let Some(mut newer) = start.filter(|_| worked) else {
            self.no_help(entry.peer);
            return;
        };
        for header in entry.headers {
            newer.push(header);
        }
        if newer.too_long(self.chain.best_block().height())
            || self
                .newer
                .as_ref()
                .is_some_and(|held| newer.work() <= held.work())
        {
            self.no_help(entry.peer);
            return;
        }
        self.newer = Some(newer);
        self.watch_lead();
    }

    /// Looks at the lead of the newer chain, and says when this node has
    /// become outdated, again every [`OUTDATED_WARNING_EVERY`] seconds, and
    /// when it no longer is.
    fn watch_lead(&mut self) {
        let now = self.clock.now();
        let blocks = self.newer_lead();
        self.lead.look(now, blocks, self.network_peers() > 0);
        match (self.is_outdated(), self.said_outdated) {
            (true, said)
                if said.is_none_or(|at| now >= at.saturating_add(OUTDATED_WARNING_EVERY)) =>
            {
                self.said_outdated = Some(now);
                tracing::warn!(blocks, "{OUTDATED}");
            }
            (false, Some(_)) => {
                self.said_outdated = None;
                tracing::info!("this node's own chain has caught up again: it is not outdated");
            }
            _ => {}
        }
    }

    /// Says that the peers may run newer rules, again every
    /// [`OUTDATED_WARNING_EVERY`] seconds, and when it no longer looks so.
    fn watch_hint(&mut self) {
        let now = self.clock.now();
        match (self.may_be_outdated(), self.said_maybe) {
            (true, said)
                if said.is_none_or(|at| now >= at.saturating_add(OUTDATED_WARNING_EVERY)) =>
            {
                self.said_maybe = Some(now);
                tracing::warn!("{MAYBE_OUTDATED}");
            }
            (false, Some(_)) => {
                self.said_maybe = None;
                tracing::info!("the peers no longer look as if they ran newer rules");
            }
            _ => {}
        }
    }

    /// One hash of a batch of headers came back.
    fn on_header_hash(
        &mut self,
        batch: u64,
        index: usize,
        result: Option<Result<ComputedPow, sc_pow::randomx::RandomxError>>,
    ) {
        let Some(entry) = self.header_batches.get_mut(&batch) else {
            return;
        };
        match result {
            Some(Ok(computed)) => entry.computed[index] = Some(computed),
            // Cancelled because the peer was banned, or not computable here.
            Some(Err(_)) | None => entry.unavailable = true,
        }
        entry.remaining -= 1;
        if entry.remaining > 0 {
            return;
        }
        let entry = self
            .header_batches
            .remove(&batch)
            .expect("the batch was just found");
        if self.headers_from == Some(entry.peer) {
            self.headers_from = None;
        }
        if entry.unavailable {
            // A failure on this machine says nothing about the peer.
            return;
        }
        self.finish_headers(entry);
    }

    /// Every hash of a batch of headers is known.
    fn finish_headers(&mut self, entry: HeaderBatch) {
        if entry.newer {
            self.take_newer(entry);
            return;
        }
        let mut wanted = Vec::new();
        for (job, computed) in entry.jobs.iter().zip(&entry.computed) {
            // Without a hash, this release vouches for it (Q184).
            if let Some(computed) = computed {
                if let Err(HeaderError::ProofOfWorkTooWeak(_)) =
                    header_pow_meets_block_difficulty(job, computed)
                {
                    self.ban(entry.peer);
                    return;
                }
                // The block's own check uses this hash, so sync computes each
                // block's hash once.
                if self.verified_ahead.len() >= MAX_VERIFIED_AHEAD {
                    self.verified_ahead.clear();
                }
                self.verified_ahead.insert(job.id, *computed);
            }
            // A block that waits is here: only what it lacks is missing.
            if !self.requested.contains(&job.id) && self.waiting.rank_of(&job.id) != Some(1) {
                wanted.push(job.id);
            }
        }
        // A deep fork with less work is followed by its headers alone, and
        // its blocks are fetched once it holds more (Q159).
        let base = entry.headers[0].candidate.prev_block;
        if entry.on_side || is_deep_fork(&self.chain, &base) {
            self.follow_side(entry.peer, entry.on_side, base, entry.headers);
            return;
        }
        self.batch = Some(Batch {
            peer: entry.peer,
            blocks: entry.jobs.iter().map(|job| job.id).collect(),
            best: None,
            asked: BTreeSet::new(),
        });
        for chunk in wanted.chunks(MAX_BLOCKS_PER_REQUEST) {
            let chunk = chunk.to_vec();
            if self.send_request(entry.peer, Request::Blocks(chunk.clone())) {
                self.sync_blocks.extend(chunk.iter().copied());
                self.requested.extend(chunk);
            }
        }
    }

    /// Adds checked headers of a deep fork to the side headers, or starts
    /// them anew from `base`. A fork that grows too long with less work
    /// ([`SideHeaders::too_long`]) is dropped, and its peer has not helped
    /// (Q159).
    fn follow_side(&mut self, peer: PeerId, on_side: bool, base: Hash256, headers: Vec<Share>) {
        let mut side = match self.side.take() {
            Some(side) if on_side && side.peer == peer && side.headers.tip() == base => side,
            _ => {
                let Some(start) = self.chain.blocks().get(&base) else {
                    return;
                };
                SideFork {
                    peer,
                    headers: SideHeaders::new(&self.chain, start),
                    asked: 0,
                    asked_last: 0,
                }
            }
        };
        for header in headers {
            side.headers.push(header);
        }
        let best = self.chain.best_block();
        let heavier = side.headers.work() > best.cumulative_difficulty();
        if side.headers.too_long(best.height()) && !heavier {
            self.stats.side_forks_dropped += 1;
            self.no_help(peer);
            return;
        }
        self.side = Some(side);
    }

    /// Asks for the next blocks of the side fork, once it holds more work
    /// than the best chain. Returns whether it asked, or the fork waits for
    /// its peer to have room.
    fn fetch_side_blocks(&mut self) -> bool {
        let Some(mut side) = self.side.take() else {
            return false;
        };
        if side.headers.work() <= self.chain.best_block().cumulative_difficulty() {
            // Once all its blocks are here, it is no side fork any more.
            if self.chain.blocks().get(&side.headers.tip()).is_none() {
                self.side = Some(side);
            }
            return false;
        }
        if self
            .heavier
            .as_ref()
            .is_none_or(|fork| !fork.blocks.contains(&side.headers.tip()))
        {
            let mut blocks: BTreeSet<Hash256> = side.headers.ids().iter().copied().collect();
            blocks.insert(side.headers.start());
            self.heavier = Some(HeavierFork {
                blocks,
                needed: BTreeSet::new(),
                work: side.headers.work(),
            });
            self.left_out.clear();
        }
        // The blocks asked for last may be here and wait for the shares
        // between them. Until those have come, nothing more is asked for, and
        // the peer has done its part (Q176).
        let last = &side.headers.ids()[side.asked_last..side.asked];
        let is_here = |id: &Hash256| self.chain.blocks().get(id).is_some();
        if last.iter().any(|id| {
            !is_here(id)
                && (self.waiting.contains(id)
                    || self.in_check.contains(id)
                    || self.requested.contains(id))
        }) {
            self.side = Some(side);
            return false;
        }
        // A peer that sent none of them has not helped, and the fork is
        // dropped. So it is once all were asked for and nothing more comes,
        // though the best chain is not on it: a block was left out, or broke
        // a rule.
        if (!last.is_empty() && !last.iter().any(is_here)) || side.asked == side.headers.len() {
            self.no_help(side.peer);
            return false;
        }
        side.asked_last = side.asked;
        let ids: Vec<Hash256> = side.headers.ids()[side.asked..]
            .iter()
            .take(SIDE_BLOCKS_AT_ONCE)
            .copied()
            .collect();
        let mut asked = false;
        for chunk in ids.chunks(MAX_BLOCKS_PER_REQUEST) {
            let wanted: Vec<Hash256> = chunk
                .iter()
                .filter(|id| self.chain.blocks().get(id).is_none() && !self.requested.contains(id))
                .copied()
                .collect();
            if !wanted.is_empty() {
                if !self.send_request(side.peer, Request::Blocks(wanted.clone())) {
                    break;
                }
                self.sync_blocks.extend(wanted.iter().copied());
                self.requested.extend(wanted);
            }
            side.asked += chunk.len();
            asked = true;
        }
        self.side = Some(side);
        asked
    }

    /// Whether hashes from sync are still being checked. No new sync
    /// request goes out until they are back, so that a slow machine is not
    /// sent the same shares again before it has checked them.
    fn sync_checks_pending(&self) -> bool {
        self.checks.values().any(|check| match check {
            Check::Item { source, .. } => matches!(source, Source::Sync { .. }),
            Check::Header { .. } | Check::Ahead { .. } => true,
        })
    }

    /// Whether more than half of the blocks of the last headers still wait for
    /// the shares between them, or are to come from another peer. What the
    /// waiting ones lack is asked for here, as many at once as their peer
    /// takes, and the next headers are not: they would be mostly the same ones
    /// (DECISIONS.md, Q178). It asks once for each: if the answer didn't help,
    /// the tick asks again.
    ///
    /// If no block is added for [`HEADERS_DEADLINE`], the headers are asked
    /// for again, of the best peer there is then.
    fn batch_waits(&mut self) -> bool {
        let Some(mut batch) = self.batch.take() else {
            return false;
        };
        let best = *self.chain.best_block().id();
        let since = match batch.best {
            Some((was, since)) if was == best => since,
            _ => Instant::now(),
        };
        batch.best = Some((best, since));
        let waiting: Vec<&Entry<Item, Source>> = batch
            .blocks
            .iter()
            .filter(|id| self.waiting.rank_of(id) == Some(1))
            .filter_map(|id| self.waiting.get(id))
            .collect();
        let asked_for = |id: &&Hash256| self.requested.contains(id);
        let to_come = waiting.len() + batch.blocks.iter().filter(asked_for).count();
        if 2 * to_come <= batch.blocks.len() || since.elapsed() > HEADERS_DEADLINE {
            return false;
        }
        let needs: Vec<(Missing, u16, PeerId)> = waiting
            .iter()
            .filter(|entry| !batch.asked.contains(entry.lacks()))
            .filter_map(|entry| {
                let Source::Sync { peer } = entry.source else {
                    return None;
                };
                let missing = self.missing_for(&entry.item)?;
                Some((missing, self.shares_to_ask(&entry.item), peer))
            })
            .collect();
        for (missing, shares, peer) in needs {
            let id = missing.id();
            self.fetch(missing, shares, peer, true);
            if self.requested.contains(&id) {
                batch.asked.insert(id);
            }
        }
        self.batch = Some(batch);
        true
    }

    /// Starts sync with a peer that is ahead, if none is running.
    fn maybe_sync(&mut self) {
        if self.sync_checks_pending() {
            return;
        }
        let our_work = self.chain.best_block().cumulative_difficulty();
        let our_share = self.chain.best_share().height();
        let now = Instant::now();
        // Only the blocks header sync asked for hold the next headers back:
        // a request for anything else, which a peer may leave unanswered,
        // does not (Q154).
        let requested = &self.requested;
        self.sync_blocks.retain(|id| requested.contains(id));
        if self.headers_from.is_none() && self.sync_blocks.is_empty() {
            // A side fork with more work has its blocks fetched before
            // any more headers are asked for (Q159).
            if self.fetch_side_blocks()
                || self
                    .side
                    .as_ref()
                    .is_some_and(|side| side.headers.work() > our_work)
            {
                return;
            }
            if self.batch_waits() {
                return;
            }
            // By work, not height: a fork may be higher and lighter, or
            // as high and heavier (Q159).
            let mut ahead = self.sync_candidates(now, |handshake| {
                (handshake.best_block_work > our_work).then_some(handshake.best_block_work)
            });
            if self.ask_to_checkpoint(&ahead) {
                return;
            }
            // The peer of the side headers is asked first, for the headers
            // after their tip (Q159).
            if let Some(side) = &self.side
                && let Some(at) = ahead.iter().position(|peer| *peer == side.peer)
            {
                let peer = ahead.remove(at);
                ahead.insert(0, peer);
            }
            // A peer that cannot be asked now, its request slots full, is
            // passed by for the next (Q154).
            for peer in &ahead {
                let mut ids = locator(&self.chain);
                if let Some(side) = self.side.as_ref().filter(|side| side.peer == *peer) {
                    ids.insert(0, side.headers.tip());
                } else if let Some(newer) = self.newer.as_ref().filter(|_| self.wants_newer()) {
                    // The headers of newer rules after those it holds.
                    ids.splice(0..0, newer.locator());
                }
                let request = Request::Headers {
                    locator: ids,
                    max: MAX_HEADERS_PER_REQUEST,
                };
                if self.send_request(*peer, request) {
                    self.headers_from = Some(*peer);
                    return;
                }
            }
            if !ahead.is_empty() {
                return;
            }
        }
        if self.headers_from.is_none() && self.share_chain_from.is_none() {
            let ahead = self.sync_candidates(now, |handshake| {
                (handshake.best_block_work <= our_work && handshake.best_share_height > our_share)
                    .then_some(u128::from(handshake.best_share_height))
            });
            for peer in ahead {
                let request = Request::ShareChain {
                    tip: None,
                    max: MAX_SHARES_PER_REQUEST,
                };
                if self.send_request(peer, request) {
                    self.share_chain_from = Some(peer);
                    return;
                }
            }
        }
    }

    /// The peers to catch up from, best first: those that do not rest and
    /// for whose handshake `height` gives a height, the clean ones first
    /// (Q148), then by that height.
    fn sync_candidates(
        &self,
        now: Instant,
        height: impl Fn(&Handshake) -> Option<u128>,
    ) -> Vec<PeerId> {
        let mut ahead: Vec<(bool, u128, PeerId)> = self
            .peers
            .iter()
            .filter(|(_, state)| !state.rest.rests(now))
            .filter_map(|(peer, state)| {
                let height = height(state.handshake.as_ref()?)?;
                Some((state.rest.is_clean(), height, *peer))
            })
            .collect();
        ahead.sort_unstable_by(|a, b| b.cmp(a));
        ahead.into_iter().map(|(_, _, peer)| peer).collect()
    }

    /// Asks the peer with the highest best share for its newest shares, if
    /// no sync is running. Not while a peer has more blocks: its newest
    /// shares build on blocks this node lacks, so they could only wait, and
    /// every block that sync adds would try all of them again.
    fn check_recent_shares(&mut self) {
        if self.headers_from.is_some()
            || self.share_chain_from.is_some()
            || self.sync_checks_pending()
        {
            return;
        }
        let our_work = self.chain.best_block().cumulative_difficulty();
        let now = Instant::now();
        let peer = self
            .peers
            .iter()
            .filter(|(_, state)| !state.rest.rests(now))
            .filter_map(|(peer, state)| state.handshake.as_ref().map(|h| (*peer, h)))
            .filter(|(_, handshake)| handshake.best_block_work <= our_work)
            .max_by_key(|(_, handshake)| handshake.best_share_height)
            .map(|(peer, _)| peer);
        if let Some(peer) = peer {
            let request = Request::ShareChain {
                tip: None,
                max: RECENT_SHARES,
            };
            if self.send_request(peer, request) {
                self.share_chain_from = Some(peer);
            }
        }
    }

    // ---- Connections ----

    fn on_connected(&mut self, peer: PeerId, endpoint: ConnectedPoint, connection: ConnectionId) {
        let now = self.clock.now();
        if self.paused || self.bans.is_banned(&peer, now) {
            let _ = self.swarm.disconnect_peer_id(peer);
            return;
        }
        let remote = match &endpoint {
            ConnectedPoint::Dialer { address, .. } => address,
            ConnectedPoint::Listener { send_back_addr, .. } => send_back_addr,
        };
        if ip_of(remote).is_some_and(|ip| self.bans.is_address_banned(ip, now)) {
            tracing::info!(%peer, "refused: its address is banned");
            let _ = self.swarm.disconnect_peer_id(peer);
            return;
        }
        let (outbound, address) = match endpoint {
            ConnectedPoint::Dialer { address, .. } => {
                self.dialing.remove(&connection);
                self.book.connected(&address, now);
                self.peers_dirty = true;
                (true, address)
            }
            ConnectedPoint::Listener { send_back_addr, .. } => (false, send_back_addr),
        };
        let mut replaced = None;
        if let Some(existing) = self.peers.get(&peer) {
            // Both nodes dialed. Both keep the connection dialed by the node
            // with the smaller peer ID.
            let local = self.peer_id();
            let dialer_of_new = if outbound { local } else { peer };
            if dialer_of_new >= if existing.outbound { local } else { peer } {
                self.close_later(connection);
                return;
            }
            replaced = Some((existing.connection, existing.outbound));
        }
        // An inbound connection takes a slot unless it replaces an inbound
        // one, also when it replaces an outbound one (Q152).
        let takes_slot = !outbound && replaced.is_none_or(|(_, was_outbound)| was_outbound);
        if takes_slot && !self.make_room(&address) {
            self.stats.refused_inbound += 1;
            tracing::debug!(%peer, "refused: no inbound slot for its address");
            self.swarm.close_connection(connection);
            return;
        }
        if let Some((old, _)) = replaced {
            self.close_later(old);
        }
        let meter = self
            .traffic
            .meter()
            .find(outbound, socket_address(&address));
        let mut state = Peer::new(connection, outbound, address);
        state.connected_tick = self.ticks;
        state.connected_at = now;
        state.meter = meter;
        self.peers.insert(peer, state);
        let handshake = self.our_handshake();
        self.send_request(peer, Request::Handshake(handshake));
    }

    /// Closes a connection to a peer that has another one, once gossip on both
    /// sides had the time to say what it listens to.
    fn close_later(&mut self, connection: ConnectionId) {
        let at = self.ticks + SPARE_CONNECTION_TICKS;
        self.spare.push((at, connection));
    }

    /// The peers this node knows to listen for shares and blocks: what it
    /// sends by gossip reaches these, and no others.
    fn listeners(&self) -> BTreeSet<PeerId> {
        let topics = [self.shares_topic.hash(), self.blocks_topic.hash()];
        let peers = self.swarm.behaviour().gossip.all_peers();
        peers
            .filter(|(_, listens)| topics.iter().all(|topic| listens.contains(&topic)))
            .map(|(peer, _)| *peer)
            .collect()
    }

    /// Whether a newcomer that dialed from `address` may have an inbound
    /// slot, evicting a peer to make room if they are full (Q152).
    fn make_room(&mut self, address: &Multiaddr) -> bool {
        let inbound: Vec<Slot<PeerId>> = self
            .peers
            .iter()
            .filter(|(_, state)| !state.outbound)
            .map(|(peer, state)| Slot {
                key: *peer,
                ip: ip_of(&state.address),
                brought: state.brought,
                connected_tick: state.connected_tick,
            })
            .collect();
        if !inbound_allowed(ip_of(address), &inbound) {
            return false;
        }
        if inbound.len() < self.config.max_inbound as usize {
            return true;
        }
        let Some(victim) = to_evict(&inbound) else {
            return false;
        };
        self.stats.evicted += 1;
        tracing::debug!(peer = %victim, "evicted to make room for a newcomer");
        let _ = self.swarm.disconnect_peer_id(victim);
        self.on_disconnected(victim);
        true
    }

    fn on_connection_closed(&mut self, peer: PeerId, connection: ConnectionId) {
        if self
            .peers
            .get(&peer)
            .is_some_and(|state| state.connection == connection)
        {
            // A spare one may still be open. The peer goes with the one kept.
            let _ = self.swarm.disconnect_peer_id(peer);
            self.on_disconnected(peer);
        }
    }

    fn on_disconnected(&mut self, peer: PeerId) {
        self.answers.forget(&peer);
        if let Some(state) = self.peers.remove(&peer) {
            if self.departed.len() >= MAX_DEPARTED {
                self.departed.pop_front();
            }
            self.departed.push_back((peer, state.address));
        }
        if self.headers_from == Some(peer) {
            self.headers_from = None;
        }
        self.forget_batch(&peer);
        if self.side.as_ref().is_some_and(|side| side.peer == peer) {
            self.side = None;
        }
        if self.share_chain_from == Some(peer) {
            self.share_chain_from = None;
        }
        // What this peer sent by gossip and still waits was never asked for.
        // It leaves, and sync brings the real items. Its needs are not asked
        // of other peers, so nobody can make this node trouble honest peers
        // with invented shares (Q147).
        self.waiting.remove_where(
            |source| matches!(source, Source::GossipWaited { peer: from } if *from == peer),
        );
        let stale: Vec<OutboundRequestId> = self
            .requests
            .iter()
            .filter(|(_, (to, _))| *to == peer)
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.asked_at.remove(&id);
            if let Some((_, pending)) = self.requests.remove(&id) {
                self.clear_pending(&pending, peer);
            }
        }
        // Hashes it asked this node to compute ahead are not worth it any
        // more: a share that waits is hashed when its turn comes (Q151).
        let ahead: Vec<u64> = self
            .checks
            .iter()
            .filter(|(_, check)| matches!(check, Check::Ahead { peer: from, .. } if *from == peer))
            .map(|(ticket, _)| *ticket)
            .collect();
        self.workers.cancel(ahead);
    }

    /// Whether an address belongs to this node or to a connected peer.
    fn is_in_use(&self, address: &Multiaddr) -> bool {
        self.swarm.listeners().any(|own| own == address)
            || self
                .peers
                .values()
                .any(|peer| &peer.address == address || peer.announced.as_ref() == Some(address))
            || self.dialing.values().any(|dialing| dialing == address)
    }

    // ---- Housekeeping ----

    /// Chooses the anchor: of the outbound peers that are not on the machine
    /// of a seed, have been connected for [`ANCHOR_AFTER`] and brought
    /// something new, the one connected the longest. It stays the anchor
    /// until it is banned, or has failed [`MAX_DIAL_FAILURES`] dials while
    /// such a peer is there to follow it (Q175).
    fn choose_anchor(&mut self, now: u64) {
        // With a single slot, it would keep the node from the seeds.
        if self.config.max_outbound < 2 {
            self.book.set_anchor(None);
            return;
        }
        if let Some((address, record)) = self.book.anchor() {
            if ip_of(&address).is_some_and(|ip| self.bans.is_address_banned(ip, now)) {
                self.book.set_anchor(None);
                self.peers_dirty = true;
            } else if record.failures < MAX_DIAL_FAILURES || self.is_in_use(&address) {
                return;
            }
        }
        let longest = self
            .peers
            .values()
            .filter(|state| {
                state.outbound
                    && state.brought > 0
                    && now.saturating_sub(state.connected_at) >= ANCHOR_AFTER
                    && self.book.may_be_anchor(&state.address)
            })
            .min_by_key(|state| state.connected_at)
            .map(|state| state.address.clone());
        if let Some(address) = longest {
            self.book.set_anchor(Some(&address));
            self.peers_dirty = true;
        }
    }

    fn tick(&mut self) -> Result<(), NetError> {
        self.ticks += 1;
        let now = self.clock.now();
        let instant = Instant::now();
        self.traffic.sample(instant, now);
        if self.ticks.is_multiple_of(RATE_TICKS) {
            for state in self.peers.values_mut() {
                state.sample_rate(instant);
            }
        }
        self.open_extra_workers();
        self.watch_lead();
        self.watch_hint();
        for peer in self.bans.expire(now) {
            self.swarm.behaviour_mut().blocked.unblock_peer(peer);
            self.peers_dirty = true;
        }

        if !self.paused {
            let (outbound, _) = self.connection_counts();
            let free =
                (self.config.max_outbound as usize).saturating_sub(outbound + self.dialing.len());
            // At most one outbound connection to each group (Q155).
            let mut groups: BTreeSet<Vec<u8>> = self
                .peers
                .values()
                .filter(|state| state.outbound)
                .map(|state| &state.address)
                .chain(self.dialing.values())
                .filter_map(ip_of)
                .map(book_group)
                .collect();
            // One slot is kept for the anchor while it is away, and it is
            // dialed first (Q175).
            self.choose_anchor(now);
            let mut free = free;
            let mut anchor = None;
            if let Some((address, _)) = self.book.anchor()
                && !self.is_in_use(&address)
                && ip_of(&address).is_some_and(|ip| groups.insert(book_group(ip)))
                && free > 0
            {
                free -= 1;
                anchor = Some(address).filter(|address| self.book.may_dial(address, self.ticks));
            }
            let others: Vec<Multiaddr> = self
                .book
                .dialable(self.ticks)
                .into_iter()
                .filter(|address| !self.is_in_use(address))
                .filter(|address| {
                    ip_of(address).is_none_or(|ip| !self.bans.is_address_banned(ip, now))
                })
                .filter(|address| ip_of(address).is_none_or(|ip| groups.insert(book_group(ip))))
                .take(free)
                .collect();
            for address in anchor.into_iter().chain(others) {
                let options = DialOpts::unknown_peer_id().address(address.clone()).build();
                let connection = options.connection_id();
                if self.swarm.dial(options).is_ok() {
                    self.dialing.insert(connection, address);
                } else {
                    self.book.failed(&address, self.ticks);
                }
            }

            // Now and then, the newest shares of the peer with the highest
            // share, in case its share chain has moved on in ways the
            // heights do not show, as after a reorganization.
            if self.ticks.is_multiple_of(5) {
                self.check_recent_shares();
            }

            // Status: a fresh handshake to every peer now and then.
            if self.ticks.is_multiple_of(5) {
                let handshake = self.our_handshake();
                let peers: Vec<PeerId> = self.peers.keys().copied().collect();
                for peer in peers {
                    self.send_request(peer, Request::Handshake(handshake.clone()));
                }
            }

            // Peer exchange, while there is room for more outbound peers.
            if self.ticks.is_multiple_of(10)
                && outbound < self.config.max_outbound as usize
                && !self.peers.is_empty()
            {
                let index = (self.ticks / 10) as usize % self.peers.len();
                if let Some(peer) = self.peers.keys().nth(index).copied() {
                    self.send_request(peer, Request::Peers);
                }
            }
        }

        // Every connection starts with a handshake. A peer that has sent
        // none within the deadline is dropped.
        let silent: Vec<PeerId> = self
            .peers
            .iter()
            .filter(|(_, state)| {
                state.handshake.is_none()
                    && self.ticks.saturating_sub(state.connected_tick) > HANDSHAKE_DEADLINE_TICKS
            })
            .map(|(peer, _)| *peer)
            .collect();
        for peer in silent {
            let _ = self.swarm.disconnect_peer_id(peer);
        }

        // Connections that are not needed any more (Q181).
        let ticks = self.ticks;
        for (_, connection) in self.spare.extract_if(.., |(at, _)| *at <= ticks) {
            self.swarm.close_connection(connection);
        }
        let listeners = self.listeners();
        let deaf: Vec<PeerId> = self
            .peers
            .iter()
            .filter(|(peer, state)| {
                self.ticks.saturating_sub(state.connected_tick) > LISTEN_DEADLINE_TICKS
                    && !listeners.contains(peer)
            })
            .map(|(peer, _)| *peer)
            .collect();
        for peer in deaf {
            self.stats.not_listening += 1;
            tracing::debug!(%peer, "disconnected: it does not listen for shares and blocks");
            let _ = self.swarm.disconnect_peer_id(peer);
        }

        // An item sent by gossip that waits for a block's body waits a
        // while, not for ever: the share of that block may have come
        // without its body, which may never come (Q149). What it lacks is
        // a block, not a share, when this node holds the share of that ID.
        self.waiting.set_clock(self.ticks);
        let shares = self.chain.shares();
        self.waiting.remove_stale(BLOCK_WAIT_TICKS, |entry| {
            !matches!(entry.source, Source::Sync { .. } | Source::Local)
                && shares.contains(entry.lacks())
        });
        // Nothing waits for ever (Q153).
        let unasked =
            |source: &Source| matches!(source, Source::Gossip { .. } | Source::GossipWaited { .. });
        self.waiting
            .remove_stale(UNASKED_WAIT_TICKS, |entry| unasked(&entry.source));
        self.waiting
            .remove_stale(ASKED_WAIT_TICKS, |entry| !unasked(&entry.source));

        if self.ticks.is_multiple_of(LEFT_OUT_TICKS) {
            self.left_out.clear();
        }
        let work = self.chain.best_block().cumulative_difficulty();
        if self.heavier.as_ref().is_some_and(|fork| fork.work <= work) {
            self.heavier = None;
        }

        let waiting = &self.waiting;
        self.ahead_after.retain(|_, shares| {
            shares.retain(|(id, _)| waiting.contains(id));
            !shares.is_empty()
        });

        // Ask again for whatever waiting items still lack. Only the ends of
        // chains of waiting items ask: `fetch` skips what waits itself. An
        // item that lacks something else now, or nothing, is tried again;
        // the others are not, so that no block is encoded again at every
        // tick (Q153).
        let mut needs: Vec<(Missing, u16, PeerId, bool)> = Vec::new();
        let mut changed = Vec::new();
        for entry in self.waiting.iter() {
            match self.missing_for(&entry.item) {
                Some(missing) if missing.id() == *entry.lacks() => {
                    if let Some(peer) = self.whom_to_ask(&entry.source, entry.item.share_height()) {
                        let for_sync = matches!(entry.source, Source::Sync { .. });
                        let shares = self.shares_to_ask(&entry.item);
                        needs.push((missing, shares, peer, for_sync));
                    }
                }
                _ => changed.push(entry.item.id()),
            }
        }
        for (missing, shares, from, for_sync) in needs {
            self.fetch(missing, shares, from, for_sync);
        }
        self.retry_waiting(changed)?;
        // Sync asks one peer for headers at a time. One that leaves the
        // request unanswered rests, and the next peer is asked.
        if let Some(peer) = self.headers_from {
            let late = self.requests.iter().any(|(id, (to, pending))| {
                *to == peer
                    && matches!(pending, Pending::Headers { .. })
                    && self
                        .asked_at
                        .get(id)
                        .is_some_and(|at| at.elapsed() > HEADERS_DEADLINE)
            });
            if late {
                self.headers_from = None;
                self.no_help(peer);
            }
        }
        self.maybe_sync();

        if self.peers_dirty && self.ticks.is_multiple_of(10) {
            self.save_peers()?;
        }
        Ok(())
    }

    /// Whom to ask for what a waiting item lacks. For an item a peer sent by
    /// gossip, that peer. For one this node asked for, its sender and, tick
    /// by tick in turn, every connected peer whose handshake shows a share
    /// as high, in case the sender has gone or refuses (Q147). A peer that
    /// rests after refusing is passed over (Q148).
    fn whom_to_ask(&self, source: &Source, share_height: u64) -> Option<PeerId> {
        let Source::Sync { peer: sender } = source else {
            return source.peer();
        };
        let now = Instant::now();
        let mut others: Vec<PeerId> = self
            .peers
            .iter()
            .filter(|(peer, state)| {
                *peer != sender
                    && !state.rest.rests(now)
                    && state
                        .handshake
                        .as_ref()
                        .is_some_and(|handshake| handshake.best_share_height >= share_height)
            })
            .map(|(peer, _)| *peer)
            .collect();
        others.sort_unstable();
        let mut turns = Vec::with_capacity(others.len() + 1);
        if self.helps(sender) {
            turns.push(*sender);
        }
        turns.extend(others);
        if turns.is_empty() {
            return None;
        }
        Some(turns[(self.ticks % turns.len() as u64) as usize])
    }

    /// Nothing waits any longer for the blocks of headers `peer` sent: it has
    /// gone or rests, and another peer is asked.
    fn forget_batch(&mut self, peer: &PeerId) {
        self.batch.take_if(|batch| batch.peer == *peer);
    }

    /// A peer didn't help with catching up: it rests (Q148).
    fn no_help(&mut self, peer: PeerId) {
        if self.side.as_ref().is_some_and(|side| side.peer == peer) {
            self.side = None;
        }
        self.forget_batch(&peer);
        if let Some(state) = self.peers.get_mut(&peer) {
            self.stats.no_help += 1;
            state.rest.no_help(Instant::now());
        }
    }

    /// Whether a peer's handshake claims more blocks than this node has.
    fn claims_more_blocks(&self, peer: &PeerId) -> bool {
        let ours = self.chain.best_block().cumulative_difficulty();
        self.peers
            .get(peer)
            .and_then(|state| state.handshake.as_ref())
            .is_some_and(|handshake| handshake.best_block_work > ours)
    }

    /// Whether a peer's handshake claims a higher best share than this
    /// node's.
    fn claims_more_shares(&self, peer: &PeerId) -> bool {
        let ours = self.chain.best_share().height();
        self.peers
            .get(peer)
            .and_then(|state| state.handshake.as_ref())
            .is_some_and(|handshake| handshake.best_share_height > ours)
    }

    /// Whether a connected peer may be asked to help with catching up now:
    /// it does not rest after it didn't help.
    fn helps(&self, peer: &PeerId) -> bool {
        self.peers
            .get(peer)
            .is_some_and(|state| !state.rest.rests(Instant::now()))
    }

    /// What an item still lacks, if anything.
    fn missing_for(&self, item: &Item) -> Option<Missing> {
        let now = self.clock.now();
        let result = match item {
            Item::Share(share) => self.chain.precheck_share(share, now).map(|_| ()),
            // As `precheck_block`, but without its size rule: a block's size
            // was checked when it came, and stays (Q153).
            Item::Block(block) => {
                let id = share_id(&block.share_header);
                if self.chain.blocks().get(&id).is_some()
                    || self.chain.refused(&id)
                    || self.chain.shares().contains(&id)
                {
                    Ok(())
                } else {
                    let share = Share {
                        header: block.share_header.clone(),
                        candidate: block.candidate.clone(),
                    };
                    self.chain.precheck_share(&share, now).map(|_| ())
                }
            }
        };
        match result {
            Err(error) => match share_error_outcome(&error) {
                Outcome::Missing(missing) => Some(missing),
                _ => None,
            },
            Ok(()) => None,
        }
    }

    fn save_peers(&mut self) -> Result<(), NetError> {
        let peers: Vec<(String, Vec<u8>)> = self
            .book
            .records()
            .map(|(address, record)| (address.clone(), sc_primitives::encode(record)))
            .collect();
        self.chain.storage().save_peers(&peers)?;
        let bans: Vec<(Vec<u8>, Vec<u8>)> = self
            .bans
            .records()
            .map(|(target, record)| {
                (
                    sc_primitives::encode(target),
                    sc_primitives::encode(&record),
                )
            })
            .collect();
        self.chain.storage().save_bans(&bans)?;
        self.peers_dirty = false;
        Ok(())
    }

    fn on_swarm_event(&mut self, event: SwarmEvent<BehaviourEvent>) -> Result<(), NetError> {
        match event {
            SwarmEvent::NewListenAddr { address, .. } => {
                if self.listen_port == 0
                    && let Some(port) = tcp_port(&address)
                {
                    self.listen_port = port;
                }
            }
            SwarmEvent::ConnectionEstablished {
                peer_id,
                endpoint,
                connection_id,
                ..
            } => self.on_connected(peer_id, endpoint, connection_id),
            SwarmEvent::ConnectionClosed {
                peer_id,
                connection_id,
                ..
            } => self.on_connection_closed(peer_id, connection_id),
            SwarmEvent::OutgoingConnectionError { connection_id, .. } => {
                if let Some(address) = self.dialing.remove(&connection_id) {
                    self.book.failed(&address, self.ticks);
                    self.peers_dirty = true;
                }
            }
            SwarmEvent::Behaviour(BehaviourEvent::Gossip(gossipsub::Event::Message {
                propagation_source,
                message_id,
                message,
            })) => self.on_gossip(propagation_source, message_id, message)?,
            SwarmEvent::Behaviour(BehaviourEvent::Sync(event)) => match event {
                request_response::Event::Message { peer, message, .. } => match message {
                    request_response::Message::Request {
                        request, channel, ..
                    } => self.on_request(peer, request, channel),
                    request_response::Message::Response {
                        request_id,
                        response,
                    } => self.on_response(peer, request_id, response)?,
                },
                request_response::Event::OutboundFailure {
                    peer,
                    request_id,
                    error,
                    ..
                } => self.on_request_failed(peer, request_id, &error),
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }

    async fn run(
        mut self,
        mut commands: mpsc::UnboundedReceiver<Command>,
        mut pow_done: mpsc::UnboundedReceiver<PowDone>,
    ) -> Result<(), NetError> {
        let mut tick = tokio::time::interval(self.config.tick);
        let result = loop {
            let write_out_at = self.chain.storage().write_out_at();
            let held_until = self.answers.wake_at();
            tokio::select! {
                event = self.swarm.select_next_some() => {
                    if let Err(error) = self.on_swarm_event(event) {
                        break Err(error);
                    }
                }
                Some(done) = pow_done.recv() => {
                    if let Err(error) = self.on_pow_done(done) {
                        break Err(error);
                    }
                }
                command = commands.recv() => match command {
                    Some(Command::Call(call)) => call(&mut self),
                    Some(Command::Shutdown) | None => break Ok(()),
                },
                _ = tick.tick() => {
                    if let Err(error) = self.tick() {
                        break Err(error);
                    }
                }
                // Old data need not wait for the disk, but not for long. The
                // timer does not depend on more of it coming.
                () = until(held_until) => self.send_held(),
                () = until(write_out_at) => {
                    if let Err(error) = self.chain.storage().write_out() {
                        break Err(error.into());
                    }
                }
            }
        };
        let written = self.chain.storage().write_out();
        let saved = self.save_peers();
        result.and(written.map_err(NetError::from)).and(saved)
    }
}

/// Waits until `time`, or for ever.
async fn until(time: Option<std::time::Instant>) {
    match time {
        Some(time) => tokio::time::sleep_until(time.into()).await,
        None => std::future::pending().await,
    }
}

/// Whether an answer is what its request asked for (DECISIONS.md, Q151):
/// - the right kind, or a refusal;
/// - blocks and shares that were asked for, each once, and no more of them
///   than were asked for;
/// - a share chain of at most the shares asked for, that starts at the tip
///   asked for and links, each share the child of the next;
/// - at most the headers asked for, and at most [`MAX_PEERS_PER_RESPONSE`]
///   addresses;
/// - a handshake whose agent is at most [`MAX_AGENT_BYTES`] long.
fn answer_fits(pending: &Pending, response: &Response) -> bool {
    fn asked_once(asked: &[Hash256], given: impl Iterator<Item = Hash256>) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        given
            .into_iter()
            .all(|id| asked.contains(&id) && seen.insert(id))
    }
    match (pending, response) {
        (_, Response::Refused) => true,
        (Pending::Handshake, Response::Handshake(handshake)) => {
            handshake.agent.len() <= MAX_AGENT_BYTES
        }
        (Pending::Headers { max, .. }, Response::Headers(headers)) => {
            headers.len() <= usize::from((*max).min(MAX_HEADERS_PER_REQUEST))
        }
        (Pending::Blocks(ids), Response::Blocks(blocks)) => {
            blocks.len() <= ids.len()
                && asked_once(
                    ids,
                    blocks.iter().map(|block| share_id(&block.share_header)),
                )
        }
        (Pending::Shares(ids), Response::Shares(shares)) => {
            shares.len() <= ids.len()
                && asked_once(ids, shares.iter().map(|share| share_id(&share.header)))
        }
        (Pending::ShareChain { tip, max, .. }, Response::ShareChain(shares)) => {
            if shares.len() > usize::from((*max).min(MAX_SHARES_PER_REQUEST)) {
                return false;
            }
            let starts_at_tip = match (tip, shares.first()) {
                (Some(tip), Some(first)) => share_id(&first.header) == *tip,
                _ => true,
            };
            starts_at_tip
                && shares.windows(2).all(|pair| {
                    pair[0].header.prev_share == share_id(&pair[1].header)
                        && pair[1].header.share_height.checked_add(1)
                            == Some(pair[0].header.share_height)
                })
        }
        (Pending::Peers, Response::Peers(addresses)) => addresses.len() <= MAX_PEERS_PER_RESPONSE,
        _ => false,
    }
}

/// What a share error means for the item that caused it.
fn share_error_outcome(error: &ShareError) -> Outcome {
    match error {
        ShareError::ParentUnknown(id) => Outcome::Missing(Missing::ShareChain(*id)),
        ShareError::UncleUnknown(id) => Outcome::Missing(Missing::Share(*id)),
        ShareError::PrevBlockUnknown(id) => Outcome::Missing(Missing::Block(*id)),
        // A share ahead of this node's clock may be honest, if this clock is
        // slow.
        ShareError::TimestampTooFarAhead { .. } => Outcome::Ignored,
        // A failure on this machine says nothing about the share.
        ShareError::ProofOfWorkUnavailable(_) => Outcome::Ignored,
        // A hash computed ahead under a key this node guessed wrong: its
        // own mistake, not the sender's.
        ShareError::ProofOfWorkForAnotherShare => Outcome::Ignored,
        ShareError::ProofOfWorkTooWeak => Outcome::Invalid { pow: true },
        _ => Outcome::Invalid { pow: false },
    }
}

/// Whether a block that does not decode begins with a header of rules newer
/// than this node's. A block's header and candidate come first, laid out as
/// in a share, and no change of the rules changes that (DECISIONS.md, Q170).
fn starts_with_a_newer_header(mut data: &[u8], network: Network, heights: RuleHeights) -> bool {
    <Share as borsh::BorshDeserialize>::deserialize(&mut data).is_ok_and(|share| {
        is_newer(&share.header, heights) && share.header.chain_id == network.chain_id()
    })
}

/// The TCP port of an address, if it has one.
fn tcp_port(address: &Multiaddr) -> Option<u16> {
    address.iter().find_map(|protocol| match protocol {
        Protocol::Tcp(port) => Some(port),
        _ => None,
    })
}

/// A connected peer, as [`Node::peer_views`] describes it.
#[derive(Clone, Debug)]
pub struct PeerView {
    /// Its peer ID, new at each of its starts.
    pub id: PeerId,
    /// The address of the connection.
    pub address: Multiaddr,
    /// Whether this node dialed it.
    pub outbound: bool,
    /// Whether it is one of the seeds this node was given.
    pub seed: bool,
    /// The program it says it is, once it has sent its handshake.
    pub agent: Option<String>,
    /// The height of its best block, as it last said.
    pub best_block_height: Option<u64>,
    /// The height of its best share, as it last said.
    pub best_share_height: Option<u64>,
    /// How long it took to answer the last handshake.
    pub answer_time: Option<Duration>,
    /// Bytes a second on the wire: (received, sent).
    pub rate: (u64, u64),
    /// Bytes on the wire since it connected: (received, sent).
    pub bytes: (u64, u64),
    /// When it connected, by the node's clock.
    pub connected_at: u64,
    /// Its offences on this connection.
    pub offences: u32,
}

/// A ban in force, as [`Node::ban_views`] describes it.
#[derive(Clone, Debug)]
pub struct BanView {
    /// What it covers.
    pub target: BanTarget,
    /// Whether the person running the node decided it.
    pub by_hand: bool,
    /// When it ends, by the node's clock.
    pub until: u64,
}

/// The IDs of a request, each once, in the order first asked.
fn distinct(ids: &[Hash256]) -> impl Iterator<Item = &Hash256> {
    let mut seen = HashSet::new();
    ids.iter().filter(move |id| seen.insert(**id))
}

/// What a request asks for, for the traffic counts: `None` for the
/// handshake and peer lists.
fn kind_of_request(request: &Request) -> Option<Kind> {
    match request {
        Request::Handshake(_) | Request::Peers => None,
        Request::Headers { .. } | Request::ShareChain { .. } => Some(Kind::CatchUp),
        Request::Blocks(ids) if ids.len() == 1 => Some(Kind::Blocks),
        Request::Shares(ids) if ids.len() == 1 => Some(Kind::Shares),
        Request::Blocks(_) | Request::Shares(_) => Some(Kind::CatchUp),
    }
}

/// How long a peer may take to send so many headers on the way to the
/// checkpoint: ten seconds, and half a second for each answer. At the rate
/// of answers to one peer (Q158) one takes a tenth of a second.
fn time_to_checkpoint(headers: usize) -> Duration {
    let answers = headers / usize::from(MAX_HEADERS_PER_REQUEST);
    HEADERS_DEADLINE + Duration::from_millis(500) * u32::try_from(answers).unwrap_or(u32::MAX)
}

/// Whether a request asks for help with catching up, as the upload limit
/// counts it on the serving side: headers, share chains, and more than one
/// block or share. A single new share or block is not, nor are handshakes
/// and peer lists.
fn is_catch_up(pending: &Pending) -> bool {
    match pending {
        Pending::Headers { .. } | Pending::ShareChain { .. } => true,
        Pending::Blocks(ids) | Pending::Shares(ids) => ids.len() > 1,
        Pending::Handshake | Pending::Peers => false,
    }
}

/// What an answer holds, likewise.
fn kind_of_response(response: &Response) -> Option<Kind> {
    match response {
        Response::Handshake(_) | Response::Peers(_) | Response::Refused => None,
        Response::Headers(_) | Response::ShareChain(_) => Some(Kind::CatchUp),
        Response::Blocks(blocks) if blocks.len() == 1 => Some(Kind::Blocks),
        Response::Shares(shares) if shares.len() == 1 => Some(Kind::Shares),
        Response::Blocks(_) | Response::Shares(_) => Some(Kind::CatchUp),
    }
}

/// Whether an address is an IP address and a TCP port, and nothing else.
fn is_tcp_address(address: &Multiaddr) -> bool {
    let parts: Vec<Protocol<'_>> = address.iter().collect();
    matches!(
        parts.as_slice(),
        [Protocol::Ip4(_) | Protocol::Ip6(_), Protocol::Tcp(_)]
    )
}

/// The address with its TCP port replaced.
fn with_port(address: &Multiaddr, port: u16) -> Option<Multiaddr> {
    let ip = address.iter().find_map(|protocol| match protocol {
        Protocol::Ip4(ip) => Some(Protocol::Ip4(ip)),
        Protocol::Ip6(ip) => Some(Protocol::Ip6(ip)),
        _ => None,
    })?;
    Some(Multiaddr::empty().with(ip).with(Protocol::Tcp(port)))
}

/// A message to the node's thread.
enum Command {
    Call(Box<dyn FnOnce(&mut Node) + Send>),
    Shutdown,
}

/// A running node, on a thread of its own.
pub struct NodeHandle {
    commands: mpsc::UnboundedSender<Command>,
    thread: Option<std::thread::JoinHandle<Result<(), NetError>>>,
    peer_id: PeerId,
    listen_address: Multiaddr,
}

/// Starts a node on a thread of its own and returns once it accepts
/// connections.
///
/// `pow` builds a proof-of-work checker on each worker thread: a RandomX
/// verifier in `scarecrowd`, and a stand-in in tests.
pub fn start(
    config: Config,
    pow: PowFactory,
    clock: Arc<dyn Clock>,
) -> Result<NodeHandle, NetError> {
    let (commands, receiver) = mpsc::unbounded_channel();
    let (ready, started) = std_mpsc::channel::<Result<(PeerId, Multiaddr), NetError>>();
    let thread = std::thread::Builder::new()
        .name("scarecrow-node".to_string())
        .spawn(move || -> Result<(), NetError> {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = ready.send(Err(NetError::Transport(error.to_string())));
                    return Ok(());
                }
            };
            runtime.block_on(async move {
                let (done, pow_done) = mpsc::unbounded_channel();
                let setup = (|| {
                    let storage = match &config.data_dir {
                        Some(dir) => Storage::open(dir)?,
                        None => Storage::in_memory()?,
                    };
                    let runtime = Box::new(NativeRuntime);
                    let chain = Chain::with_rule_heights(runtime, storage, config.rule_heights)?;
                    if chain.taken_off() > 0 {
                        tracing::warn!(
                            blocks = chain.taken_off(),
                            "the rules had changed before this version was started: \
                             what the old ones added since is taken off"
                        );
                    }
                    let extra = config
                        .catch_up_workers
                        .saturating_sub(config.pow_workers.max(1));
                    let workers = PowPool::start_with_extra(config.pow_workers, extra, pow, done)
                        .map_err(|error| NetError::Transport(error.to_string()))?;
                    Node::new(config, chain, workers, clock)
                })();
                let mut node = match setup {
                    Ok(node) => node,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return Ok(());
                    }
                };
                // Wait for the listening address.
                let address = loop {
                    match node.swarm.select_next_some().await {
                        SwarmEvent::NewListenAddr { address, .. } => {
                            node.listen_port = tcp_port(&address).unwrap_or(0);
                            break address;
                        }
                        SwarmEvent::ListenerError { error, .. } => {
                            let _ = ready.send(Err(NetError::Transport(reasons(&error))));
                            return Ok(());
                        }
                        _ => {}
                    }
                };
                let _ = ready.send(Ok((node.peer_id(), address)));
                node.run(receiver, pow_done).await
            })
        })
        .map_err(|error| NetError::Transport(error.to_string()))?;
    match started.recv() {
        Ok(Ok((peer_id, listen_address))) => Ok(NodeHandle {
            commands,
            thread: Some(thread),
            peer_id,
            listen_address,
        }),
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        }
        Err(_) => match thread.join() {
            Ok(Err(error)) => Err(error),
            Ok(Ok(())) => Err(NetError::Transport("the node thread stopped".to_string())),
            Err(reason) => Err(why_it_ended(reason)),
        },
    }
}

/// Why the node's thread ended before its time. Reading an old share from the
/// disk ends it with the database's error if it fails (DECISIONS.md, Q183).
fn why_it_ended(reason: Box<dyn std::any::Any + Send>) -> NetError {
    match reason.downcast::<StorageError>() {
        Ok(error) => NetError::Storage(*error),
        Err(_) => NetError::Transport("the node thread panicked".to_string()),
    }
}

impl NodeHandle {
    /// The node's peer ID.
    pub fn peer_id(&self) -> PeerId {
        self.peer_id
    }

    /// The first address the node accepts connections on.
    pub fn listen_address(&self) -> &Multiaddr {
        &self.listen_address
    }

    /// Runs `f` on the node's thread with the node in hand, and returns its
    /// result. Returns `None` if the node has stopped.
    pub fn call<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Node) -> R + Send + 'static,
    ) -> Option<R> {
        self.client().call(f)
    }

    /// A client that other threads can use to call the node: the miner and
    /// the RPC server.
    pub fn client(&self) -> NodeClient {
        NodeClient {
            commands: self.commands.clone(),
        }
    }

    /// Stops the node, saves its peer list, and waits for its thread.
    pub fn shutdown(mut self) -> Result<(), NetError> {
        self.stop()
    }

    /// Waits for the node to stop by itself, which it does only on an error,
    /// and returns that error.
    pub fn wait(mut self) -> Result<(), NetError> {
        match self.thread.take() {
            Some(thread) => thread
                .join()
                .unwrap_or_else(|reason| Err(why_it_ended(reason))),
            None => Ok(()),
        }
    }

    fn stop(&mut self) -> Result<(), NetError> {
        let _ = self.commands.send(Command::Shutdown);
        match self.thread.take() {
            Some(thread) => thread
                .join()
                .unwrap_or_else(|reason| Err(why_it_ended(reason))),
            None => Ok(()),
        }
    }
}

/// Calls a running node from any thread. Unlike [`NodeHandle`], it can be
/// cloned, and dropping it does not stop the node.
#[derive(Clone)]
pub struct NodeClient {
    commands: mpsc::UnboundedSender<Command>,
}

impl NodeClient {
    /// Runs `f` on the node's thread with the node in hand, and returns its
    /// result. Returns `None` if the node has stopped.
    pub fn call<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Node) -> R + Send + 'static,
    ) -> Option<R> {
        let (reply, answer) = std_mpsc::channel();
        let command = Command::Call(Box::new(move |node: &mut Node| {
            let _ = reply.send(f(node));
        }));
        self.commands.send(command).ok()?;
        answer.recv().ok()
    }

    /// Runs `f` on the node's thread, for async code: the RPC server waits
    /// for the answer without blocking its runtime.
    pub async fn call_async<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Node) -> R + Send + 'static,
    ) -> Option<R> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let command = Command::Call(Box::new(move |node: &mut Node| {
            let _ = reply.send(f(node));
        }));
        self.commands.send(command).ok()?;
        answer.await.ok()
    }
}

impl Drop for NodeHandle {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
    mod answers {
        use sc_primitives::{Address, BlockCandidate, Hash256, Share, ShareHeader, Uncles};

        use super::super::{Pending, Response, answer_fits, share_id};
        use crate::protocol::Handshake;

        fn share(height: u64, parent: Hash256) -> Share {
            Share {
                header: ShareHeader {
                    version: 1,
                    chain_id: 2,
                    share_height: height,
                    prev_share: parent,
                    uncles: Uncles::new(Vec::new()).unwrap(),
                    miner: Address {
                        scheme_id: 3,
                        key_hash: [0; 32],
                    },
                    share_difficulty: 1,
                    timestamp: 0,
                    block_commitment: Hash256::ZERO,
                    nonce: height,
                },
                candidate: BlockCandidate {
                    height: 1,
                    prev_block: Hash256::ZERO,
                    tx_root: Hash256::ZERO,
                    state_root: Hash256::ZERO,
                    block_difficulty: 1,
                },
            }
        }

        /// A chain of `count` shares that link, newest first.
        fn chain(count: u64) -> Vec<Share> {
            let mut parent = Hash256::ZERO;
            let mut shares = Vec::new();
            for height in 1..=count {
                let next = share(height, parent);
                parent = share_id(&next.header);
                shares.push(next);
            }
            shares.reverse();
            shares
        }

        fn id(share: &Share) -> Hash256 {
            share_id(&share.header)
        }

        #[test]
        fn a_share_chain_must_start_at_the_tip_and_link() {
            let shares = chain(10);
            let tip = id(&shares[0]);
            let asked = |tip, max| Pending::ShareChain {
                tip,
                max,
                ahead: true,
            };
            let fits = |pending: &Pending, shares: &[Share]| {
                answer_fits(pending, &Response::ShareChain(shares.to_vec()))
            };
            assert!(fits(&asked(Some(tip), 128), &shares));
            assert!(fits(&asked(None, 128), &shares));
            assert!(fits(&asked(Some(tip), 128), &[]));
            // Another tip.
            assert!(!fits(&asked(Some(id(&shares[1])), 128), &shares));
            // More than asked.
            assert!(!fits(&asked(Some(tip), 9), &shares));
            // A gap.
            let mut gap = shares.clone();
            gap.remove(4);
            assert!(!fits(&asked(Some(tip), 128), &gap));
            // Oldest first.
            let mut reversed = shares.clone();
            reversed.reverse();
            assert!(!fits(&asked(None, 128), &reversed));
            // A link whose height does not step by one.
            let mut wrong = chain(2);
            wrong[1].header.share_height = 7;
            wrong[0].header.prev_share = id(&wrong[1]);
            assert!(!fits(&asked(None, 128), &wrong));
        }

        /// A block whose transactions this node cannot read still says in its
        /// header that its rules are newer (Q170).
        #[test]
        fn an_unreadable_block_of_newer_rules_is_told_from_an_unreadable_one() {
            use sc_primitives::{Block, Network};

            use crate::node::starts_with_a_newer_header;

            let bytes = |version: u8, chain_id: u32| {
                let mut share = chain(1).remove(0);
                share.header.version = version;
                share.header.chain_id = chain_id;
                let mut bytes = sc_primitives::encode(&share);
                // One transaction, laid out in no way this node knows.
                bytes.extend([1, 0, 0, 0, 2, 7, 7, 7]);
                bytes
            };
            let network = Network::Testnet;
            let heights = network.rule_heights();
            let today = heights.newest_share_version();
            let newer = bytes(today + 1, network.chain_id());
            assert!(sc_primitives::decode::<Block>(&newer).is_err());
            assert!(starts_with_a_newer_header(&newer, network, heights));
            let known = bytes(today, network.chain_id());
            assert!(!starts_with_a_newer_header(&known, network, heights));
            let elsewhere = bytes(today + 1, network.chain_id() + 1);
            assert!(!starts_with_a_newer_header(&elsewhere, network, heights));
            assert!(!starts_with_a_newer_header(&newer[..40], network, heights));
        }

        #[test]
        fn shares_and_blocks_must_be_the_ones_asked_for_each_once() {
            let shares = chain(3);
            let ids: Vec<Hash256> = shares.iter().map(id).collect();
            let fits = |asked: &[Hash256], given: &[Share]| {
                answer_fits(
                    &Pending::Shares(asked.to_vec()),
                    &Response::Shares(given.to_vec()),
                )
            };
            assert!(fits(&ids, &shares));
            assert!(fits(&ids, &shares[..1]));
            assert!(fits(&ids, &[]));
            assert!(!fits(&ids[..2], &shares));
            assert!(!fits(&ids, &[shares[0].clone(), shares[0].clone()]));
            assert!(!fits(&ids[1..], &shares[..1]));
            assert!(!answer_fits(
                &Pending::Blocks(ids.clone()),
                &Response::Shares(shares.clone())
            ));
        }

        #[test]
        fn lists_are_no_longer_than_asked_and_kinds_must_match() {
            let asked_headers = |max| Pending::Headers {
                max,
                to_checkpoint: false,
            };
            let headers = |count| Response::Headers(chain(count));
            assert!(answer_fits(&asked_headers(64), &headers(64)));
            assert!(!answer_fits(&asked_headers(64), &headers(65)));
            assert!(!answer_fits(&asked_headers(8), &headers(9)));
            let peers = |count| Response::Peers(vec![String::new(); count]);
            assert!(answer_fits(&Pending::Peers, &peers(32)));
            assert!(!answer_fits(&Pending::Peers, &peers(33)));
            assert!(!answer_fits(&Pending::Peers, &headers(1)));
            assert!(answer_fits(&Pending::Peers, &Response::Refused));
            let handshake = |agent: &str| {
                Response::Handshake(Handshake {
                    protocol_version: 1,
                    chain_id: 2,
                    agent: agent.to_owned(),
                    best_block_height: 0,
                    best_share_height: 0,
                    best_block_work: 0,
                    listen_port: 0,
                })
            };
            assert!(answer_fits(
                &Pending::Handshake,
                &handshake(&"a".repeat(64))
            ));
            assert!(!answer_fits(
                &Pending::Handshake,
                &handshake(&"a".repeat(65))
            ));
        }
    }

    use sc_chain::transaction_rules::AuthError;

    use super::is_wrong_in_every_state;

    #[test]
    fn only_failures_that_hold_in_every_state_are_a_peer_s_fault() {
        assert!(is_wrong_in_every_state(&AuthError::UnknownVersion(9)));
        assert!(is_wrong_in_every_state(&AuthError::WrongChainId {
            expected: 1,
            actual: 2
        }));
        assert!(is_wrong_in_every_state(&AuthError::KeyDoesNotMatchSender));
        assert!(!is_wrong_in_every_state(&AuthError::WrongNonce {
            expected: 1,
            actual: 0
        }));
        assert!(!is_wrong_in_every_state(&AuthError::KeyMissing));
        assert!(!is_wrong_in_every_state(
            &AuthError::KeySuppliedButAlreadyStored
        ));
    }
}
