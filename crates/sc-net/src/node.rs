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
//! - Shares and blocks that answer the node's own requests are solicited,
//!   and have no height window or budget.
//! - A share or block whose proof of work fails bans the peer that sent it
//!   for 24 hours. Other invalid data counts as an offence, and five
//!   offences end the connection.
//! - A share or block that needs something the node lacks, a parent, an
//!   uncle or the block its candidate names, waits while the node asks the
//!   sender for it.
//!
//! Sync: the node asks a peer whose best block is higher for block headers
//! after the point where their chains meet, checks them, fetches the
//! bodies, and fetches the share chain each block needs. When no peer has a
//! higher block but one has a higher share, it fetches that peer's recent
//! share chain. New data then arrives by gossip.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc as std_mpsc;
use std::time::Duration;

use futures::StreamExt;
use libp2p::core::ConnectedPoint;
use libp2p::gossipsub::{self, IdentTopic, MessageAcceptance, MessageAuthenticity, MessageId};
use libp2p::multiaddr::Protocol;
use libp2p::request_response::{
    self, OutboundFailure, OutboundRequestId, ProtocolSupport, ResponseChannel,
};
use libp2p::swarm::dial_opts::DialOpts;
use libp2p::swarm::{ConnectionId, SwarmEvent};
use libp2p::{
    Multiaddr, PeerId, StreamProtocol, Swarm, allow_block_list, connection_limits, identity, noise,
    tcp, yamux,
};
use sc_chain::{BlockError, Chain, ChainError, NativeRuntime, StorageError};
use sc_crypto::{sha3_256, share_id};
use sc_pow::ProofOfWork;
use sc_primitives::{Block, Hash256, Network, Share, Transaction};
use sc_sharechain::ShareError;
use tokio::sync::mpsc;

use crate::clock::Clock;
use crate::codec::Codec;
use crate::headers::{HeaderError, check_headers, headers_after, locator};
use crate::peers::{AddressBook, AddressRecord, BanRecord, Bans, MAX_OFFENCES, Peer};
use crate::pool::{PoolError, TxPool};
use crate::protocol::{
    AGENT, Handshake, MAX_BLOCKS_PER_REQUEST, MAX_GOSSIP_BYTES, MAX_HEADERS_PER_REQUEST,
    MAX_PEERS_PER_RESPONSE, MAX_SHARES_PER_REQUEST, PROTOCOL_VERSION, Request, Response,
    blocks_topic, shares_topic, sync_protocol, transactions_topic,
};

/// How far, in share heights, an unsolicited share may be from the best
/// share.
pub const UNSOLICITED_HEIGHT_WINDOW: u64 = 64;

/// How far ahead of the node's clock a peer's share may be before it counts
/// towards the warning that the clock is slow.
pub const CLOCK_WARNING_SECONDS: u64 = 30;

/// How many recent shares from peers the clock warning looks at.
const CLOCK_SAMPLES: usize = 20;

/// How long between two clock warnings, in seconds.
const CLOCK_WARNING_EVERY: u64 = 600;

/// The most shares and blocks that wait for something the node lacks.
const MAX_WAITING: usize = 4096;

/// The most requests in flight to one peer.
const MAX_REQUESTS_PER_PEER: u32 = 16;

/// How many housekeeping ticks a new peer has to send its handshake.
const HANDSHAKE_DEADLINE_TICKS: u64 = 30;

/// How many of a peer's newest shares the node asks for to check that it
/// has them.
const RECENT_SHARES: u16 = 16;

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

/// The default port for peer-to-peer connections.
pub const DEFAULT_P2P_PORT: u16 = 28280;

/// How a node is set up.
#[derive(Clone, Debug)]
pub struct Config {
    /// The network. Phase 1 accepts the test network only.
    pub network: Network,
    /// Where the node stores its data, or `None` to hold it in memory.
    pub data_dir: Option<PathBuf>,
    /// The address to accept connections on.
    pub listen: Multiaddr,
    /// Seed addresses to dial first.
    pub seeds: Vec<Multiaddr>,
    /// The most connections this node dials.
    pub max_outbound: u32,
    /// The most connections this node accepts.
    pub max_inbound: u32,
    /// How often the node does its housekeeping: dialing, status, sync.
    pub tick: Duration,
}

impl Config {
    /// The defaults for the test network: listen on every interface on the
    /// default port, at most 8 outbound and 64 inbound connections.
    pub fn testnet(data_dir: Option<PathBuf>, seeds: Vec<Multiaddr>) -> Config {
        Config {
            network: Network::Testnet,
            data_dir,
            listen: format!("/ip4/0.0.0.0/tcp/{DEFAULT_P2P_PORT}")
                .parse()
                .expect("a valid address"),
            seeds,
            max_outbound: 8,
            max_inbound: 64,
            tick: Duration::from_secs(1),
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

impl From<StorageError> for NetError {
    fn from(error: StorageError) -> NetError {
        NetError::Storage(error)
    }
}

/// Counts of what the node has done, for logs and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodeStats {
    /// Proof-of-work checks spent on shares and blocks from peers.
    pub pow_checks: u64,
    /// Unsolicited shares and blocks dropped unchecked past a peer's budget.
    pub dropped_over_budget: u64,
    /// Unsolicited shares and blocks dropped as too far from the best share.
    pub dropped_out_of_window: u64,
    /// Peers banned.
    pub bans: u64,
    /// Offences counted against peers.
    pub offences: u64,
    /// Warnings that the clock seems slow.
    pub clock_warnings: u64,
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

/// A share or a block.
#[derive(Clone, Debug)]
enum Item {
    Share(Share),
    Block(Block),
}

impl Item {
    fn id(&self) -> Hash256 {
        match self {
            Item::Share(share) => share_id(&share.header),
            Item::Block(block) => share_id(&block.share_header),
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
}

/// The kind of an outstanding request.
#[derive(Clone, Debug)]
enum Pending {
    Handshake,
    Headers,
    Blocks(Vec<Hash256>),
    Shares(Vec<Hash256>),
    ShareChain(Option<Hash256>),
    Peers,
}

/// An item that waits.
#[derive(Clone, Debug)]
struct Waiting {
    item: Item,
    from: PeerId,
    unsolicited: bool,
}

/// A node on the network.
pub struct Node {
    config: Config,
    network: Network,
    chain: Chain,
    pool: TxPool,
    pow: Box<dyn ProofOfWork>,
    clock: Arc<dyn Clock>,
    swarm: Swarm<Behaviour>,
    shares_topic: IdentTopic,
    blocks_topic: IdentTopic,
    transactions_topic: IdentTopic,
    peers: BTreeMap<PeerId, Peer>,
    book: AddressBook,
    bans: Bans,
    dialing: BTreeMap<ConnectionId, Multiaddr>,
    requests: BTreeMap<OutboundRequestId, (PeerId, Pending)>,
    requested: BTreeSet<Hash256>,
    waiting: Vec<Waiting>,
    headers_from: Option<PeerId>,
    share_chain_from: Option<PeerId>,
    clock_samples: VecDeque<bool>,
    last_clock_warning: Option<u64>,
    last_best_block: Hash256,
    listen_port: u16,
    paused: bool,
    stats: NodeStats,
    ticks: u64,
    peers_dirty: bool,
}

impl Node {
    fn new(
        config: Config,
        chain: Chain,
        pow: Box<dyn ProofOfWork>,
        clock: Arc<dyn Clock>,
    ) -> Result<Node, NetError> {
        let network = config.network;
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
            .build()
            .map_err(|error| transport(&error))?;
        let gossip = gossipsub::Behaviour::new(MessageAuthenticity::Anonymous, gossip_config)
            .map_err(|error| transport(&error))?;
        let protocol =
            StreamProtocol::try_from_owned(sync_protocol(network)).map_err(|e| transport(&e))?;
        let sync = request_response::Behaviour::with_codec(
            Codec,
            [(protocol, ProtocolSupport::Full)],
            request_response::Config::default().with_request_timeout(Duration::from_secs(30)),
        );
        let limits = connection_limits::Behaviour::new(
            connection_limits::ConnectionLimits::default()
                .with_max_established_incoming(Some(config.max_inbound))
                .with_max_established_outgoing(Some(config.max_outbound))
                // Two, so that when two nodes dial each other at once both
                // connections are made and the node can choose one.
                .with_max_established_per_peer(Some(2)),
        );

        let mut swarm = libp2p::SwarmBuilder::with_existing_identity(keypair)
            .with_tokio()
            .with_tcp(
                tcp::Config::default().nodelay(true),
                noise::Config::new,
                yamux::Config::default,
            )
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

        let shares_topic = IdentTopic::new(shares_topic(network));
        let blocks_topic = IdentTopic::new(blocks_topic(network));
        let transactions_topic = IdentTopic::new(transactions_topic(network));
        for topic in [&shares_topic, &blocks_topic, &transactions_topic] {
            swarm
                .behaviour_mut()
                .gossip
                .subscribe(topic)
                .map_err(|error| transport(&error))?;
        }
        swarm
            .listen_on(config.listen.clone())
            .map_err(|error| transport(&error))?;

        let stored_peers = chain
            .storage()
            .peers()?
            .into_iter()
            .filter_map(|(address, record)| {
                sc_primitives::decode::<AddressRecord>(&record)
                    .ok()
                    .map(|record| (address, record))
            })
            .collect();
        let book = AddressBook::new(&config.seeds, stored_peers);
        let stored_bans = chain
            .storage()
            .bans()?
            .into_iter()
            .filter_map(|(peer, record)| {
                let peer = PeerId::from_bytes(&peer).ok()?;
                let record = sc_primitives::decode::<BanRecord>(&record).ok()?;
                Some((peer, record))
            })
            .collect();
        let bans = Bans::new(stored_bans);
        let now = clock.now();
        let banned: Vec<PeerId> = bans
            .records()
            .filter(|(_, record)| record.until > now)
            .map(|(peer, _)| *peer)
            .collect();
        for peer in banned {
            swarm.behaviour_mut().blocked.block_peer(peer);
        }

        let last_best_block = *chain.best_block().id();
        Ok(Node {
            config,
            network,
            chain,
            pool: TxPool::new(),
            pow,
            clock,
            swarm,
            shares_topic,
            blocks_topic,
            transactions_topic,
            peers: BTreeMap::new(),
            book,
            bans,
            dialing: BTreeMap::new(),
            requests: BTreeMap::new(),
            requested: BTreeSet::new(),
            waiting: Vec::new(),
            headers_from: None,
            share_chain_from: None,
            clock_samples: VecDeque::new(),
            last_clock_warning: None,
            last_best_block,
            listen_port: 0,
            paused: false,
            stats: NodeStats::default(),
            ticks: 0,
            peers_dirty: false,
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

    /// How many connections this node dialed, and how many it accepted.
    pub fn connection_counts(&self) -> (usize, usize) {
        let outbound = self.peers.values().filter(|peer| peer.outbound).count();
        (outbound, self.peers.len() - outbound)
    }

    /// Whether a peer is banned now.
    pub fn is_banned(&self, peer: &PeerId) -> bool {
        self.bans.is_banned(peer, self.clock.now())
    }

    /// The addresses in the peer list.
    pub fn known_addresses(&self) -> Vec<String> {
        self.book
            .records()
            .map(|(address, _)| address.clone())
            .collect()
    }

    /// Dials an address now.
    pub fn dial(&mut self, address: Multiaddr) {
        self.book.learn(&address);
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

    /// Adds a share this node mined and sends it to peers.
    pub fn submit_share(&mut self, share: Share) -> Result<Hash256, ChainError> {
        let now = self.clock.now();
        let id = self.chain.add_share(&share, now, self.pow.as_mut())?;
        self.publish(Item::Share(share));
        self.after_change();
        Ok(id)
    }

    /// Adds a block this node mined and sends it to peers.
    pub fn submit_block(&mut self, block: Block) -> Result<Hash256, ChainError> {
        let now = self.clock.now();
        let id = self.chain.add_block(&block, now, self.pow.as_mut())?;
        self.publish(Item::Block(block));
        self.after_change();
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
        let _ = self.swarm.behaviour_mut().gossip.publish(
            self.transactions_topic.clone(),
            sc_primitives::encode(&transaction),
        );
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
        let _ = self.swarm.behaviour_mut().gossip.publish(
            self.transactions_topic.clone(),
            sc_primitives::encode(transaction),
        );
    }

    fn publish(&mut self, item: Item) {
        let (topic, bytes) = match &item {
            Item::Share(share) => (self.shares_topic.clone(), sc_primitives::encode(share)),
            Item::Block(block) => (self.blocks_topic.clone(), sc_primitives::encode(block)),
        };
        // With no peer subscribed yet, there is no one to send to.
        let _ = self.swarm.behaviour_mut().gossip.publish(topic, bytes);
    }

    /// Runs after anything that can change the best block.
    fn after_change(&mut self) {
        let best = *self.chain.best_block().id();
        if best != self.last_best_block {
            self.last_best_block = best;
            self.pool
                .revalidate(self.chain.best_state(), self.chain.runtime(), self.network);
        }
    }

    fn our_handshake(&self) -> Handshake {
        Handshake {
            protocol_version: PROTOCOL_VERSION,
            chain_id: self.network.chain_id(),
            agent: AGENT.to_string(),
            best_block_height: self.chain.best_block().height(),
            best_share_height: self.chain.best_share().height(),
            listen_port: self.listen_port,
        }
    }

    fn send_request(&mut self, peer: PeerId, request: Request, pending: Pending) -> bool {
        let Some(state) = self.peers.get_mut(&peer) else {
            return false;
        };
        if state.requests_in_flight >= MAX_REQUESTS_PER_PEER {
            return false;
        }
        state.requests_in_flight += 1;
        let id = self.swarm.behaviour_mut().sync.send_request(&peer, request);
        self.requests.insert(id, (peer, pending));
        true
    }

    // ---- Judging peers ----

    fn ban(&mut self, peer: PeerId) {
        let now = self.clock.now();
        self.bans.ban(peer, now);
        self.stats.bans += 1;
        self.peers_dirty = true;
        self.swarm.behaviour_mut().blocked.block_peer(peer);
        let _ = self.swarm.disconnect_peer_id(peer);
        // Whatever else it sent and is still queued is ignored from now on.
        self.on_disconnected(peer);
        tracing::warn!(%peer, "banned for 24 hours: proof of work failed");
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

    /// Checks an item and adds it if it is valid.
    fn process(
        &mut self,
        item: &Item,
        from: PeerId,
        unsolicited: bool,
    ) -> Result<Outcome, NetError> {
        let now = self.clock.now();
        let id = item.id();
        let known = match item {
            Item::Share(_) => self.chain.shares().contains(&id),
            Item::Block(_) => self.chain.blocks().get(&id).is_some(),
        };
        if known {
            return Ok(Outcome::Known);
        }
        if unsolicited {
            let best = self.chain.best_share().height();
            if item.share_height().abs_diff(best) > UNSOLICITED_HEIGHT_WINDOW {
                self.stats.dropped_out_of_window += 1;
                return Ok(Outcome::Dropped);
            }
        }

        let precheck = match item {
            Item::Share(share) => self.chain.precheck_share(share, now),
            Item::Block(block) => match self.chain.precheck_block(block, now) {
                Ok(()) => Ok(()),
                Err(BlockError::Share(error)) => Err(error),
                Err(_) => return Ok(Outcome::Invalid { pow: false }),
            },
        };
        if let Err(error) = precheck {
            return Ok(share_error_outcome(&error));
        }

        if unsolicited {
            let Some(peer) = self.peers.get_mut(&from) else {
                return Ok(Outcome::Dropped);
            };
            if !peer.budget.try_take(now) {
                self.stats.dropped_over_budget += 1;
                return Ok(Outcome::Dropped);
            }
        }
        self.stats.pow_checks += 1;
        let result = match item {
            Item::Share(share) => self.chain.add_share(share, now, self.pow.as_mut()),
            Item::Block(block) => self.chain.add_block(block, now, self.pow.as_mut()),
        };
        match result {
            Ok(_) => {
                self.after_change();
                Ok(Outcome::Added)
            }
            Err(ChainError::Storage(error)) => Err(NetError::Storage(error)),
            Err(ChainError::Share(error)) | Err(ChainError::Block(BlockError::Share(error))) => {
                Ok(share_error_outcome(&error))
            }
            Err(ChainError::Block(BlockError::ProofOfWorkTooWeak)) => {
                Ok(Outcome::Invalid { pow: true })
            }
            Err(ChainError::Block(_)) => Ok(Outcome::Invalid { pow: false }),
        }
    }

    /// Acts on what came of an item from a peer. Returns whether it was
    /// added.
    fn settle(&mut self, item: Item, from: PeerId, unsolicited: bool, outcome: &Outcome) -> bool {
        match outcome {
            Outcome::Added => true,
            Outcome::Known | Outcome::Dropped | Outcome::Ignored => false,
            Outcome::Missing(missing) => {
                self.fetch(*missing, from);
                if self.waiting.len() >= MAX_WAITING {
                    self.waiting.remove(0);
                }
                self.waiting.push(Waiting {
                    item,
                    from,
                    unsolicited,
                });
                false
            }
            Outcome::Invalid { pow: true } => {
                self.ban(from);
                false
            }
            Outcome::Invalid { pow: false } => {
                self.offence(from);
                false
            }
        }
    }

    /// Asks a peer for something an item needs, unless it was asked for
    /// already.
    fn fetch(&mut self, missing: Missing, from: PeerId) {
        let id = missing.id();
        if self.requested.contains(&id) {
            return;
        }
        let (request, pending) = match missing {
            Missing::ShareChain(id) => (
                Request::ShareChain {
                    tip: Some(id),
                    max: MAX_SHARES_PER_REQUEST,
                },
                Pending::ShareChain(Some(id)),
            ),
            Missing::Share(id) => (Request::Shares(vec![id]), Pending::Shares(vec![id])),
            Missing::Block(id) => (Request::Blocks(vec![id]), Pending::Blocks(vec![id])),
        };
        if self.send_request(from, request, pending) {
            self.requested.insert(id);
        }
    }

    /// Tries every waiting item again, until a pass adds nothing.
    fn retry_waiting(&mut self) -> Result<(), NetError> {
        loop {
            let waiting = std::mem::take(&mut self.waiting);
            let mut progress = false;
            for entry in waiting {
                let outcome = self.process(&entry.item, entry.from, entry.unsolicited)?;
                if outcome == Outcome::Added {
                    progress = true;
                    // It reached no one else when it arrived: send it on.
                    if entry.unsolicited {
                        self.publish(entry.item.clone());
                    }
                }
                self.settle(entry.item, entry.from, entry.unsolicited, &outcome);
            }
            if !progress {
                return Ok(());
            }
        }
    }

    /// Takes solicited items, oldest first, then tries waiting items again.
    fn take_solicited(&mut self, items: Vec<Item>, from: PeerId) -> Result<(), NetError> {
        for item in items {
            let outcome = self.process(&item, from, false)?;
            self.settle(item, from, false, &outcome);
        }
        self.retry_waiting()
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
        let acceptance = if !handshaken {
            MessageAcceptance::Ignore
        } else if topic == self.transactions_topic.hash() {
            self.on_gossip_transaction(source, &message.data)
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
                Err(_) => {
                    self.offence(source);
                    MessageAcceptance::Reject
                }
                Ok(item) => self.on_gossip_item(source, item)?,
            }
        };
        self.swarm
            .behaviour_mut()
            .gossip
            .report_message_validation_result(&message_id, &source, acceptance);
        Ok(())
    }

    fn on_gossip_item(
        &mut self,
        source: PeerId,
        item: Item,
    ) -> Result<MessageAcceptance, NetError> {
        let now = self.clock.now();
        self.sample_clock(item.timestamp(), now);
        if let Some(peer) = self.peers.get_mut(&source)
            && let Some(handshake) = peer.handshake.as_mut()
        {
            handshake.best_share_height = handshake.best_share_height.max(item.share_height());
            if let Item::Block(block) = &item {
                handshake.best_block_height =
                    handshake.best_block_height.max(block.candidate.height);
            }
        }
        let outcome = self.process(&item, source, true)?;
        let added = self.settle(item, source, true, &outcome);
        if added {
            self.retry_waiting()?;
        }
        Ok(match outcome {
            Outcome::Added => MessageAcceptance::Accept,
            Outcome::Invalid { .. } => MessageAcceptance::Reject,
            _ => MessageAcceptance::Ignore,
        })
    }

    fn on_gossip_transaction(&mut self, source: PeerId, data: &[u8]) -> MessageAcceptance {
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

    /// Notes whether a share from a peer is well ahead of this node's
    /// clock, and warns when most recent ones are.
    fn sample_clock(&mut self, timestamp: u64, now: u64) {
        self.clock_samples
            .push_back(timestamp > now.saturating_add(CLOCK_WARNING_SECONDS));
        if self.clock_samples.len() > CLOCK_SAMPLES {
            self.clock_samples.pop_front();
        }
        let ahead = self.clock_samples.iter().filter(|ahead| **ahead).count();
        let due = self
            .last_clock_warning
            .is_none_or(|last| now >= last.saturating_add(CLOCK_WARNING_EVERY));
        if self.clock_samples.len() == CLOCK_SAMPLES && ahead * 2 > CLOCK_SAMPLES && due {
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
        let response = match request {
            Request::Handshake(handshake) => {
                self.on_handshake(peer, handshake);
                Response::Handshake(self.our_handshake())
            }
            _ if !handshaken => Response::Refused,
            Request::Headers { locator, max } => Response::Headers(headers_after(
                &self.chain,
                &locator,
                max.min(MAX_HEADERS_PER_REQUEST),
            )),
            Request::Blocks(ids) => Response::Blocks(
                ids.iter()
                    .take(MAX_BLOCKS_PER_REQUEST)
                    .filter(|id| *id != self.chain.blocks().genesis_id())
                    .filter_map(|id| self.chain.blocks().get(id))
                    .map(|block| block.block().clone())
                    .collect(),
            ),
            Request::Shares(ids) => Response::Shares(
                ids.iter()
                    .take(usize::from(MAX_SHARES_PER_REQUEST))
                    .filter(|id| *id != self.chain.shares().genesis_id())
                    .filter_map(|id| self.chain.shares().get(id))
                    .map(|share| share.share().clone())
                    .collect(),
            ),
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
            Request::Peers => Response::Peers(self.book.to_share(MAX_PEERS_PER_RESPONSE)),
        };
        let _ = self
            .swarm
            .behaviour_mut()
            .sync
            .send_response(channel, response);
    }

    fn on_handshake(&mut self, peer: PeerId, handshake: Handshake) {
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
            self.book.learn(&address);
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
        let Some((_, pending)) = self.requests.remove(&request_id) else {
            return Ok(());
        };
        if let Some(state) = self.peers.get_mut(&peer) {
            state.requests_in_flight = state.requests_in_flight.saturating_sub(1);
        }
        self.clear_pending(&pending, peer);
        match (pending, response) {
            (Pending::Handshake, Response::Handshake(handshake)) => {
                self.on_handshake(peer, handshake);
            }
            (Pending::Headers, Response::Headers(headers)) => {
                self.on_headers(peer, headers);
            }
            (Pending::Blocks(_), Response::Blocks(blocks)) => {
                self.take_solicited(blocks.into_iter().map(Item::Block).collect(), peer)?;
            }
            (Pending::Shares(_), Response::Shares(shares)) => {
                self.take_solicited(shares.into_iter().map(Item::Share).collect(), peer)?;
            }
            (Pending::ShareChain(_), Response::ShareChain(mut shares)) => {
                shares.reverse();
                self.take_solicited(shares.into_iter().map(Item::Share).collect(), peer)?;
            }
            (Pending::Peers, Response::Peers(addresses)) => {
                for address in addresses.iter().take(MAX_PEERS_PER_RESPONSE) {
                    if let Ok(address) = address.parse::<Multiaddr>()
                        && is_tcp_address(&address)
                    {
                        self.book.learn(&address);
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
            Pending::ShareChain(tip) => {
                if let Some(tip) = tip {
                    self.requested.remove(tip);
                }
                if self.share_chain_from == Some(peer) {
                    self.share_chain_from = None;
                }
            }
            Pending::Headers => {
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
            self.clear_pending(&pending, peer);
        }
    }

    fn on_headers(&mut self, peer: PeerId, headers: Vec<Share>) {
        if headers.len() > usize::from(MAX_HEADERS_PER_REQUEST) {
            self.offence(peer);
            return;
        }
        if headers.is_empty() {
            return;
        }
        match check_headers(&self.chain, &headers, self.pow.as_mut()) {
            Ok(ids) => {
                self.stats.pow_checks += ids.len() as u64;
                let wanted: Vec<Hash256> = ids
                    .into_iter()
                    .filter(|id| !self.requested.contains(id))
                    .collect();
                for chunk in wanted.chunks(MAX_BLOCKS_PER_REQUEST) {
                    let chunk = chunk.to_vec();
                    if self.send_request(
                        peer,
                        Request::Blocks(chunk.clone()),
                        Pending::Blocks(chunk.clone()),
                    ) {
                        self.requested.extend(chunk);
                    }
                }
            }
            Err(HeaderError::ProofOfWorkTooWeak(_)) => self.ban(peer),
            Err(HeaderError::ProofOfWorkUnavailable) => {}
            Err(_) => self.offence(peer),
        }
    }

    /// Starts sync with a peer that is ahead, if none is running.
    fn maybe_sync(&mut self) {
        let our_block = self.chain.best_block().height();
        let our_share = self.chain.best_share().height();
        if self.headers_from.is_none() && self.requested.is_empty() {
            let ahead = self
                .peers
                .iter()
                .filter_map(|(peer, state)| state.handshake.as_ref().map(|h| (*peer, h)))
                .filter(|(_, handshake)| handshake.best_block_height > our_block)
                .max_by_key(|(_, handshake)| handshake.best_block_height)
                .map(|(peer, _)| peer);
            if let Some(peer) = ahead {
                let request = Request::Headers {
                    locator: locator(&self.chain),
                    max: MAX_HEADERS_PER_REQUEST,
                };
                if self.send_request(peer, request, Pending::Headers) {
                    self.headers_from = Some(peer);
                }
                return;
            }
        }
        if self.headers_from.is_none() && self.share_chain_from.is_none() {
            let ahead = self
                .peers
                .iter()
                .filter_map(|(peer, state)| state.handshake.as_ref().map(|h| (*peer, h)))
                .filter(|(_, handshake)| {
                    handshake.best_block_height <= our_block
                        && handshake.best_share_height > our_share
                })
                .max_by_key(|(_, handshake)| handshake.best_share_height)
                .map(|(peer, _)| peer);
            if let Some(peer) = ahead {
                let request = Request::ShareChain {
                    tip: None,
                    max: MAX_SHARES_PER_REQUEST,
                };
                if self.send_request(peer, request, Pending::ShareChain(None)) {
                    self.share_chain_from = Some(peer);
                }
            }
        }
    }

    /// Asks the peer with the highest best share for its newest shares, if
    /// no sync is running.
    fn check_recent_shares(&mut self) {
        if self.headers_from.is_some() || self.share_chain_from.is_some() {
            return;
        }
        let peer = self
            .peers
            .iter()
            .filter_map(|(peer, state)| state.handshake.as_ref().map(|h| (*peer, h)))
            .max_by_key(|(_, handshake)| handshake.best_share_height)
            .map(|(peer, _)| peer);
        if let Some(peer) = peer {
            let request = Request::ShareChain {
                tip: None,
                max: RECENT_SHARES,
            };
            if self.send_request(peer, request, Pending::ShareChain(None)) {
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
        let (outbound, address) = match endpoint {
            ConnectedPoint::Dialer { address, .. } => {
                self.dialing.remove(&connection);
                self.book.connected(&address, now);
                self.peers_dirty = true;
                (true, address)
            }
            ConnectedPoint::Listener { send_back_addr, .. } => (false, send_back_addr),
        };
        if let Some(existing) = self.peers.get(&peer) {
            // Both nodes dialed. Both keep the connection dialed by the node
            // with the smaller peer ID.
            let local = self.peer_id();
            let dialer_of_new = if outbound { local } else { peer };
            if dialer_of_new < if existing.outbound { local } else { peer } {
                let old = existing.connection;
                self.swarm.close_connection(old);
            } else {
                self.swarm.close_connection(connection);
                return;
            }
        }
        let mut state = Peer::new(connection, outbound, address);
        state.connected_tick = self.ticks;
        self.peers.insert(peer, state);
        let handshake = self.our_handshake();
        self.send_request(peer, Request::Handshake(handshake), Pending::Handshake);
    }

    fn on_connection_closed(&mut self, peer: PeerId, connection: ConnectionId) {
        if self
            .peers
            .get(&peer)
            .is_some_and(|state| state.connection == connection)
        {
            self.on_disconnected(peer);
        }
    }

    fn on_disconnected(&mut self, peer: PeerId) {
        self.peers.remove(&peer);
        if self.headers_from == Some(peer) {
            self.headers_from = None;
        }
        if self.share_chain_from == Some(peer) {
            self.share_chain_from = None;
        }
        let stale: Vec<OutboundRequestId> = self
            .requests
            .iter()
            .filter(|(_, (to, _))| *to == peer)
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            if let Some((_, pending)) = self.requests.remove(&id) {
                self.clear_pending(&pending, peer);
            }
        }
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

    fn tick(&mut self) -> Result<(), NetError> {
        self.ticks += 1;
        let now = self.clock.now();
        for peer in self.bans.expire(now) {
            self.swarm.behaviour_mut().blocked.unblock_peer(peer);
            self.peers_dirty = true;
        }

        if !self.paused {
            let (outbound, _) = self.connection_counts();
            let free =
                (self.config.max_outbound as usize).saturating_sub(outbound + self.dialing.len());
            let candidates: Vec<Multiaddr> = self
                .book
                .dialable(self.ticks)
                .into_iter()
                .filter(|address| !self.is_in_use(address))
                .take(free)
                .collect();
            for address in candidates {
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
                    self.send_request(
                        peer,
                        Request::Handshake(handshake.clone()),
                        Pending::Handshake,
                    );
                }
            }

            // Peer exchange, while there is room for more outbound peers.
            if self.ticks.is_multiple_of(10)
                && outbound < self.config.max_outbound as usize
                && !self.peers.is_empty()
            {
                let index = (self.ticks / 10) as usize % self.peers.len();
                if let Some(peer) = self.peers.keys().nth(index).copied() {
                    self.send_request(peer, Request::Peers, Pending::Peers);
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

        // Ask again for whatever waiting items still lack.
        let needs: Vec<(Missing, PeerId)> = self
            .waiting
            .iter()
            .filter_map(|entry| {
                self.missing_for(&entry.item)
                    .map(|missing| (missing, entry.from))
            })
            .collect();
        for (missing, from) in needs {
            self.fetch(missing, from);
        }
        self.retry_waiting()?;
        self.maybe_sync();

        if self.peers_dirty && self.ticks.is_multiple_of(10) {
            self.save_peers()?;
        }
        Ok(())
    }

    /// What an item still lacks, if anything.
    fn missing_for(&self, item: &Item) -> Option<Missing> {
        let now = self.clock.now();
        let result = match item {
            Item::Share(share) => self.chain.precheck_share(share, now),
            Item::Block(block) => match self.chain.precheck_block(block, now) {
                Err(BlockError::Share(error)) => Err(error),
                _ => Ok(()),
            },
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
            .map(|(peer, record)| (peer.to_bytes(), sc_primitives::encode(&record)))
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

    async fn run(mut self, mut commands: mpsc::UnboundedReceiver<Command>) -> Result<(), NetError> {
        let mut tick = tokio::time::interval(self.config.tick);
        let result = loop {
            tokio::select! {
                event = self.swarm.select_next_some() => {
                    if let Err(error) = self.on_swarm_event(event) {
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
            }
        };
        let saved = self.save_peers();
        result.and(saved)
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
        ShareError::ProofOfWorkTooWeak => Outcome::Invalid { pow: true },
        _ => Outcome::Invalid { pow: false },
    }
}

/// The TCP port of an address, if it has one.
fn tcp_port(address: &Multiaddr) -> Option<u16> {
    address.iter().find_map(|protocol| match protocol {
        Protocol::Tcp(port) => Some(port),
        _ => None,
    })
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
/// `pow` builds the proof-of-work checker on the node's thread: the RandomX
/// verifier in `scarecrowd`, and a stand-in in tests.
pub fn start(
    config: Config,
    pow: Box<dyn FnOnce() -> Box<dyn ProofOfWork> + Send>,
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
                let setup = (|| {
                    let chain = match &config.data_dir {
                        Some(dir) => Chain::open(Box::new(NativeRuntime), dir)?,
                        None => Chain::new(Box::new(NativeRuntime)),
                    };
                    Node::new(config, chain, pow(), clock)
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
                            let _ = ready.send(Err(NetError::Transport(error.to_string())));
                            return Ok(());
                        }
                        _ => {}
                    }
                };
                let _ = ready.send(Ok((node.peer_id(), address)));
                node.run(receiver).await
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
            _ => Err(NetError::Transport("the node thread stopped".to_string())),
        },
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
        let (reply, answer) = std_mpsc::channel();
        let command = Command::Call(Box::new(move |node: &mut Node| {
            let _ = reply.send(f(node));
        }));
        self.commands.send(command).ok()?;
        answer.recv().ok()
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
                .unwrap_or_else(|_| Err(NetError::Transport("the node thread panicked".into()))),
            None => Ok(()),
        }
    }

    fn stop(&mut self) -> Result<(), NetError> {
        let _ = self.commands.send(Command::Shutdown);
        match self.thread.take() {
            Some(thread) => thread
                .join()
                .unwrap_or_else(|_| Err(NetError::Transport("the node thread panicked".into()))),
            None => Ok(()),
        }
    }
}

impl Drop for NodeHandle {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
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
