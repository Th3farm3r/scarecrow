//! The JSON-RPC methods and what they return.
//!
//! The local address serves every method. The public address, if there is
//! one, serves the read methods only: submitting transactions, every mining
//! method and those of [`crate::rpc_local`] stay local.
//! [`crate::rpc_server`] serves them.
//!
//! Conventions:
//!
//! - IDs, roots and raw bytes are lower-case hex. Addresses are in their
//!   Bech32m text form.
//! - Amounts are decimal strings of wisps, because JavaScript reads a JSON
//!   number exactly only up to 2^53. Difficulties and weights, which are
//!   128-bit, are decimal strings too.
//! - A share's nonce is any 64-bit number its miner chose, so it is a
//!   decimal string as well.
//! - Heights, account nonces, sizes, counts and timestamps are JSON numbers.
//!   None of them can come near 2^53.
//! - A method that names something unknown fails with code [`NOT_FOUND`].
//!   A transaction the node refuses fails with code [`REJECTED`] and the
//!   reason as the message.
//!
//! The node keeps no address index: an app builds its own from blocks.
//! Every method runs on the node's thread, between its networking steps, so
//! each does a bounded amount of work.

use jsonrpsee::server::RpcModule;
use jsonrpsee::types::{ErrorObjectOwned, Params};
use jsonrpsee::{PendingSubscriptionSink, SubscriptionMessage};
use sc_chain::emission::block_rewards;
use sc_chain::lock_schedule::{bucket_day, maturity_height};
use sc_chain::payout::{Payouts, divide_miner_pool};
use sc_chain::{Chain, StoredBlock};
use sc_crypto::{decode_address, encode_address, transaction_id};
use sc_net::{Node, NodeClient, NodeEvent};
use sc_primitives::constants::PAYOUT_WINDOW_SHARES;
use sc_primitives::{Address, Hash256, Network, Share, Transaction};
use sc_sharechain::StoredShare;
use sc_sharechain::weights::{WeightError, miner_weights, payout_window_weights};
use sc_sharechain::window::share_difficulty_after;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

use crate::memory;
use crate::mining::wallet_can_sign_for;
use crate::mining_control::{CannotMine, MiningControl, MiningState, cores, why_not_mine};
use crate::rpc_local;

/// The error code for a block, share, transaction or address the node does
/// not know.
pub const NOT_FOUND: i32 = 1;
/// The error code for a transaction the node refuses.
pub const REJECTED: i32 = 2;
/// The error code for a node that has stopped.
pub const NODE_STOPPED: i32 = 3;
/// The error code for a machine that cannot mine.
pub const CANNOT_MINE: i32 = 4;
/// JSON-RPC's code for bad parameters.
pub const INVALID_PARAMS: i32 = -32602;

/// How far back `get_transaction` looks for a transaction on the best
/// chain: a week of blocks.
pub const TRANSACTION_SEARCH_BLOCKS: u64 = 7 * 720;

/// The most transactions one page of `get_pool` holds.
pub const POOL_PAGE_TRANSACTIONS: usize = 500;

/// What every method can reach.
#[derive(Clone)]
pub struct RpcContext {
    /// The node.
    pub node: NodeClient,
    /// The switch of the node's miner.
    pub mining: MiningControl,
}

/// Which methods an address serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Every method: the local address.
    Local,
    /// The read methods only: the public address.
    Public,
}

// ---- What the methods return ----

/// An amount in wisps, written as a decimal string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Amount(pub u64);

impl Serialize for Amount {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

/// A block or share named by height and ID.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Tip {
    /// Its height.
    pub height: u64,
    /// Its ID.
    pub id: String,
}

/// The answer to `get_info`.
#[derive(Clone, Debug, Serialize)]
pub struct Info {
    /// The software and its version.
    pub version: String,
    /// The network.
    pub network: String,
    /// The best block.
    pub best_block: Tip,
    /// The best share.
    pub best_share: Tip,
    /// The difficulty the next block must meet.
    pub block_difficulty: String,
    /// The difficulty the next share must meet.
    pub share_difficulty: String,
    /// Connected peers on this network: those that have sent their
    /// handshake. A node of another chain or protocol version is not one.
    pub peers: usize,
    /// How many of them say they run each version: see [`peer_versions`].
    pub peer_versions: BTreeMap<String, usize>,
    /// Whether the node is catching up with its peers.
    pub syncing: bool,
    /// Whether this machine's clock seems slow: most recent shares from peers
    /// are well ahead of it.
    pub clock_warning: bool,
    /// Whether the network has moved on to rules this version does not know:
    /// it needs the newest release.
    pub outdated: bool,
    /// Whether most peers this node dialed offer blocks of newer rules whose
    /// proof of work it can't confirm. It may need a new release, and can't
    /// tell for sure.
    pub maybe_outdated: bool,
    /// The RandomX mode in use: `fast` while the node mines, and `light`
    /// while it only verifies.
    pub randomx_mode: String,
    /// Whether RandomX compiles its programs to machine code. Without it,
    /// hashing is many times slower.
    pub randomx_jit: bool,
    /// Whether the machine has the memory to mine, counting what the miner
    /// already holds. Null if the system does not say.
    pub enough_memory_to_mine: Option<bool>,
    /// Transactions in the pool.
    pub pool_transactions: usize,
}

/// A transaction.
#[derive(Clone, Debug, Serialize)]
pub struct TransactionView {
    /// Its ID.
    pub id: String,
    /// Its sender.
    pub sender: String,
    /// Its recipient.
    pub recipient: String,
    /// The amount, in wisps.
    pub amount: Amount,
    /// The fee, in wisps.
    pub fee: Amount,
    /// The sender's nonce.
    pub nonce: u64,
    /// Its encoded size in bytes.
    pub size: usize,
    /// Whether it carries the sender's public key.
    pub carries_key: bool,
    /// Its Borsh encoding.
    pub raw: String,
}

/// A block's candidate.
#[derive(Clone, Debug, Serialize)]
pub struct CandidateView {
    /// The block height it is for.
    pub height: u64,
    /// The parent block.
    pub prev_block: String,
    /// The transaction root.
    pub tx_root: String,
    /// The state root.
    pub state_root: String,
    /// The block difficulty.
    pub block_difficulty: String,
}

/// A share, with its candidate.
#[derive(Clone, Debug, Serialize)]
pub struct ShareView {
    /// Its ID.
    pub id: String,
    /// Its share height.
    pub share_height: u64,
    /// Its parent share.
    pub prev_share: String,
    /// Its uncles.
    pub uncles: Vec<String>,
    /// The miner it pays.
    pub miner: String,
    /// The share difficulty.
    pub share_difficulty: String,
    /// Its timestamp.
    pub timestamp: u64,
    /// The ID of its candidate.
    pub block_commitment: String,
    /// Its nonce, as a decimal string.
    pub nonce: String,
    /// Its block candidate.
    pub candidate: CandidateView,
    /// Whether it is also a block this node holds.
    pub is_block: bool,
    /// Whether it is on the best share chain.
    pub on_best_share_chain: bool,
}

/// A block, with its transactions.
#[derive(Clone, Debug, Serialize)]
pub struct BlockView {
    /// Its ID, which is its share's ID.
    pub id: String,
    /// Its height.
    pub height: u64,
    /// Its timestamp.
    pub timestamp: u64,
    /// Whether it is on the best chain.
    pub on_best_chain: bool,
    /// Its share header and candidate.
    pub share: ShareView,
    /// Its transactions, in order.
    pub transactions: Vec<TransactionView>,
    /// What it pays, computed from its payout window. Absent when this node
    /// no longer holds the window's shares, which happens only off the best
    /// chain.
    pub payouts: Option<PayoutsView>,
}

/// What a block pays.
#[derive(Clone, Debug, Serialize)]
pub struct PayoutsView {
    /// The newly issued reward, in wisps.
    pub reward: Amount,
    /// The fees of its transactions, in wisps.
    pub fees: Amount,
    /// What the treasury receives, unlocked.
    pub treasury: Amount,
    /// What nobody receives: a fifth of each uncle across a lost block in the
    /// window. The reward and the fees hold it.
    pub burned: Amount,
    /// The height at which the miners' payouts unlock.
    pub unlocks_at_height: u64,
    /// Each miner's payout, locked, in address order.
    pub miners: Vec<Payout>,
}

/// One miner's payout from a block.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Payout {
    /// The miner's address.
    pub address: String,
    /// The amount, in wisps.
    pub amount: Amount,
}

/// A locked bucket of rewards.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct LockedBucket {
    /// The day the rewards were paid: the block height divided by 720.
    pub day: u64,
    /// The amount, in wisps.
    pub amount: Amount,
    /// The block height that releases it.
    pub unlocks_at_height: u64,
}

/// The answer to `get_account`.
#[derive(Clone, Debug, Serialize)]
pub struct AccountView {
    /// The address.
    pub address: String,
    /// The spendable balance, in wisps.
    pub balance: Amount,
    /// Its nonce in the state after the best block: how many transactions
    /// it has sent.
    pub nonce: u64,
    /// The nonce its next transaction must carry, counting its transactions
    /// in the pool. When it is above 0, the public key is stored or on its
    /// way in the pool, and the next transaction must not carry it.
    pub next_nonce: u64,
    /// Whether its public key is stored in the state after the best block.
    pub key_stored: bool,
    /// Its locked rewards, oldest first.
    pub locked: Vec<LockedBucket>,
    /// The height of the best block the answer reflects.
    pub at_height: u64,
}

/// One miner in the payout window.
#[derive(Clone, Debug, Serialize)]
pub struct WindowMiner {
    /// The miner's address.
    pub address: String,
    /// Its weight in the window.
    pub weight: String,
    /// What it would receive from the next block's miner pool, before fees.
    pub next_block_payout: Amount,
}

/// The answer to `get_share_window`.
#[derive(Clone, Debug, Serialize)]
pub struct ShareWindowView {
    /// The share the window ends at: the best share, which the next block
    /// builds on.
    pub ends_at: Tip,
    /// The sum of the weights, what is burned included.
    pub total_weight: String,
    /// The weight whose part of the pool nobody receives.
    pub burned_weight: String,
    /// The next block's miner pool before fees, in wisps.
    pub next_block_miner_pool: Amount,
    /// The miners, in address order.
    pub miners: Vec<WindowMiner>,
}

/// The answer to `get_mining_status`.
#[derive(Clone, Debug, Serialize)]
pub struct MiningStatus {
    /// Whether the node mines.
    pub mining: bool,
    /// The address that receives its rewards.
    pub address: Option<String>,
    /// The miner's threads.
    pub threads: usize,
    /// Hashes a second over the last minute.
    pub hash_rate: u64,
    /// Shares found, blocks included.
    pub shares_found: u64,
    /// Blocks found.
    pub blocks_found: u64,
    /// What the address would receive from the next block's miner pool,
    /// before fees, by its weight in the payout window now.
    pub estimated_next_block_payout: Amount,
    /// Why the miner ended, if it did so by itself.
    pub error: Option<String>,
    /// While the miner waits for the network to start: when it begins, as
    /// a Unix time. It computes nothing until then.
    pub begins_at: Option<u64>,
    /// While the miner waits after the start, why: `peers`, for a peer on
    /// this network, or `catching_up`, until the node has caught up. It
    /// computes nothing meanwhile.
    pub waits_for: Option<&'static str>,
}

/// The answer to `get_transaction`.
#[derive(Clone, Debug, Serialize)]
pub struct TransactionStatus {
    /// `pool`, `block` or `unknown`.
    pub status: &'static str,
    /// The block that includes it, if `block`.
    pub block: Option<Tip>,
    /// The transaction, unless `unknown`.
    pub transaction: Option<TransactionView>,
}

/// One transaction in the answer to `get_pool`. `get_transaction` gives the
/// rest of it.
#[derive(Clone, Debug, Serialize)]
pub struct PoolTransaction {
    /// Its ID.
    pub id: String,
    /// Its sender.
    pub sender: String,
    /// Its recipient.
    pub recipient: String,
    /// The amount, in wisps.
    pub amount: Amount,
    /// The fee, in wisps.
    pub fee: Amount,
    /// Its encoded size in bytes.
    pub size: usize,
}

/// The answer to `get_pool`: one page of the pool.
#[derive(Clone, Debug, Serialize)]
pub struct PoolPage {
    /// How many transactions the pool holds.
    pub total: usize,
    /// The number of this page, from 0.
    pub page: u64,
    /// How many pages the pool fills.
    pub pages: usize,
    /// The transactions on this page, the highest fee per byte first.
    pub transactions: Vec<PoolTransaction>,
}

/// One event of `subscribe`.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventView {
    /// A new share.
    Share {
        /// Its ID.
        id: String,
        /// Its share height.
        height: u64,
        /// Whether it is a block's share.
        is_block: bool,
    },
    /// A new block.
    Block {
        /// Its ID.
        id: String,
        /// Its height.
        height: u64,
    },
    /// A new best block.
    BestChain {
        /// The new best block.
        best: Tip,
        /// The best block before.
        previous: String,
        /// How many blocks of the old best chain were undone.
        undone: u64,
    },
}

impl EventView {
    /// The event as the RPC reports it.
    pub fn from_event(event: &NodeEvent) -> EventView {
        match event {
            NodeEvent::Share {
                id,
                height,
                is_block,
            } => EventView::Share {
                id: id.to_string(),
                height: *height,
                is_block: *is_block,
            },
            NodeEvent::Block { id, height } => EventView::Block {
                id: id.to_string(),
                height: *height,
            },
            NodeEvent::BestChain {
                best,
                height,
                previous,
                undone,
            } => EventView::BestChain {
                best: Tip {
                    height: *height,
                    id: best.to_string(),
                },
                previous: previous.to_string(),
                undone: *undone,
            },
        }
    }
}

// ---- Errors and parameters ----

pub(crate) fn not_found(what: impl std::fmt::Display) -> ErrorObjectOwned {
    ErrorObjectOwned::owned(NOT_FOUND, format!("{what} is not known"), None::<()>)
}

pub(crate) fn invalid(message: impl Into<String>) -> ErrorObjectOwned {
    ErrorObjectOwned::owned(INVALID_PARAMS, message.into(), None::<()>)
}

fn stopped() -> ErrorObjectOwned {
    ErrorObjectOwned::owned(NODE_STOPPED, "the node has stopped", None::<()>)
}

/// The parameters as a list, whether given as one or by position.
fn param_list(params: &Params<'_>) -> Result<Vec<Value>, ErrorObjectOwned> {
    if params.is_object() {
        let map: serde_json::Map<String, Value> = params.parse()?;
        return Ok(map.into_values().collect());
    }
    if params.as_str().is_none() {
        return Ok(Vec::new());
    }
    params.parse()
}

/// The one parameter of a method that takes one.
fn one_param(params: &Params<'_>) -> Result<Value, ErrorObjectOwned> {
    let mut list = param_list(params)?;
    if list.len() != 1 {
        return Err(invalid("this method takes one parameter"));
    }
    Ok(list.remove(0))
}

/// The page a method is asked for: 0 when none is named.
fn page_param(params: &Params<'_>) -> Result<u64, ErrorObjectOwned> {
    match param_list(params)?.as_slice() {
        [] => Ok(0),
        [page] => page
            .as_u64()
            .ok_or_else(|| invalid("a page is a whole number, from 0")),
        _ => Err(invalid("this method takes one parameter")),
    }
}

fn string_param(params: &Params<'_>) -> Result<String, ErrorObjectOwned> {
    match one_param(params)? {
        Value::String(text) => Ok(text),
        _ => Err(invalid("the parameter must be a string")),
    }
}

/// A 32-byte ID from 64 hex digits.
pub fn parse_id(text: &str) -> Result<Hash256, ErrorObjectOwned> {
    let bytes = hex::decode(text).map_err(|_| invalid("an ID is 64 hex digits"))?;
    let bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|_| invalid("an ID is 64 hex digits"))?;
    Ok(Hash256(bytes))
}

// ---- Views ----

fn transaction_view(network: Network, transaction: &Transaction) -> TransactionView {
    let raw = sc_primitives::encode(transaction);
    TransactionView {
        id: transaction_id(transaction).to_string(),
        sender: encode_address(network, &transaction.body.sender),
        recipient: encode_address(network, &transaction.body.recipient),
        amount: Amount(transaction.body.amount),
        fee: Amount(transaction.body.fee),
        nonce: transaction.body.nonce,
        size: raw.len(),
        carries_key: transaction.body.public_key.is_some(),
        raw: hex::encode(raw),
    }
}

fn share_view(chain: &Chain, id: &Hash256, share: &Share) -> ShareView {
    let network = chain.network();
    let best = chain.best_share();
    let header = &share.header;
    let candidate = &share.candidate;
    ShareView {
        id: id.to_string(),
        share_height: header.share_height,
        prev_share: header.prev_share.to_string(),
        uncles: header
            .uncles
            .ids()
            .iter()
            .map(ToString::to_string)
            .collect(),
        miner: encode_address(network, &header.miner),
        share_difficulty: header.share_difficulty.to_string(),
        timestamp: header.timestamp,
        block_commitment: header.block_commitment.to_string(),
        nonce: header.nonce.to_string(),
        candidate: CandidateView {
            height: candidate.height,
            prev_block: candidate.prev_block.to_string(),
            tx_root: candidate.tx_root.to_string(),
            state_root: candidate.state_root.to_string(),
            block_difficulty: candidate.block_difficulty.to_string(),
        },
        is_block: chain.blocks().get(id).is_some(),
        on_best_share_chain: chain
            .shares()
            .ancestor_at_height(best.id(), header.share_height)
            .is_some_and(|ancestor| ancestor.id() == id),
    }
}

fn block_view(chain: &Chain, stored: &StoredBlock) -> BlockView {
    let block = stored.block();
    let share = Share {
        header: block.share_header.clone(),
        candidate: block.candidate.clone(),
    };
    BlockView {
        id: stored.id().to_string(),
        height: stored.height(),
        timestamp: stored.timestamp(),
        on_best_chain: on_best_chain(chain, stored),
        share: share_view(chain, stored.id(), &share),
        transactions: block
            .transactions
            .iter()
            .map(|transaction| transaction_view(chain.network(), transaction))
            .collect(),
        payouts: block_payouts(chain, stored),
    }
}

/// A block's payouts, as the block rules compute them.
fn block_payouts(chain: &Chain, stored: &StoredBlock) -> Option<PayoutsView> {
    let block = stored.block();
    let fees = block
        .transactions
        .iter()
        .try_fold(0u64, |total, transaction| {
            total.checked_add(transaction.body.fee)
        })?;
    let rewards = block_rewards(stored.height(), fees);
    let payouts = if stored.height() == 0 {
        Payouts::default()
    } else {
        let weights = payout_window_weights(chain.shares(), &block.share_header).ok()?;
        divide_miner_pool(rewards.miner_pool, &weights, block.share_header.miner).ok()?
    };
    Some(PayoutsView {
        reward: Amount(rewards.reward),
        fees: Amount(fees),
        treasury: Amount(rewards.treasury),
        burned: Amount(payouts.burned),
        unlocks_at_height: maturity_height(bucket_day(stored.height())),
        miners: payouts
            .miners
            .into_iter()
            .map(|(address, amount)| Payout {
                address: encode_address(chain.network(), &address),
                amount: Amount(amount),
            })
            .collect(),
    })
}

fn on_best_chain(chain: &Chain, stored: &StoredBlock) -> bool {
    chain
        .blocks()
        .ancestor_at_height(chain.best_block().id(), stored.height())
        .is_some_and(|ancestor| ancestor.id() == stored.id())
}

fn best_block_at(chain: &Chain, height: u64) -> Option<&StoredBlock> {
    chain
        .blocks()
        .ancestor_at_height(chain.best_block().id(), height)
}

// ---- The methods, as functions on the node ----

/// Whether the machine has the memory to mine. What a miner holds already
/// counts, so the answer does not change when mining starts.
fn enough_memory_to_mine(mining: &MiningControl) -> Option<bool> {
    if mining.holds_memory() {
        return Some(true);
    }
    memory::enough_to_mine()
}

/// The most versions that [`peer_versions`] names.
const VERSIONS_NAMED: usize = 8;

/// How many peers say they run each version of `scarecrowd`, by what they
/// send in their handshake (DECISIONS.md, Q182).
///
/// It counts nodes and not hash rate, and anybody can claim any version. What
/// is no version of `scarecrowd` is counted as `other` and not repeated, for
/// it is text from strangers. So are the rarest ones past [`VERSIONS_NAMED`].
pub fn peer_versions<'a>(agents: impl Iterator<Item = &'a str>) -> BTreeMap<String, usize> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut other = 0;
    for agent in agents {
        match agent.strip_prefix("scarecrowd/") {
            Some(version) if is_version(version) => {
                *counts.entry(version.to_string()).or_default() += 1;
            }
            _ => other += 1,
        }
    }
    let mut named: Vec<(String, usize)> = counts.into_iter().collect();
    named.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    other += named
        .drain(VERSIONS_NAMED.min(named.len())..)
        .map(|(_, count)| count)
        .sum::<usize>();
    let mut all: BTreeMap<String, usize> = named.into_iter().collect();
    if other > 0 {
        all.insert("other".to_string(), other);
    }
    all
}

/// Whether this is a version such as `0.1.0` or `0.1.0-rc.5`.
fn is_version(text: &str) -> bool {
    let is_number = |part: &str| {
        (1..=4).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    let (release, candidate) = match text.split_once("-rc.") {
        Some((release, candidate)) => (release, Some(candidate)),
        None => (text, None),
    };
    release.split('.').count() == 3
        && release.split('.').all(is_number)
        && candidate.is_none_or(is_number)
}

/// `get_info`. `mines` says whether the node mines, and `enough_memory`
/// whether it could: neither is asked of the machine on the node's thread.
pub fn info(node: &Node, mines: bool, enough_memory: Option<bool>) -> Info {
    let chain = node.chain();
    let best_block = chain.best_block();
    let best_share = chain.best_share();
    Info {
        version: format!("scarecrowd/{}", env!("CARGO_PKG_VERSION")),
        network: "testnet".to_string(),
        best_block: Tip {
            height: best_block.height(),
            id: best_block.id().to_string(),
        },
        best_share: Tip {
            height: best_share.height(),
            id: best_share.id().to_string(),
        },
        block_difficulty: best_block
            .next_block_difficulty()
            .map_or_else(|_| "unknown".to_string(), |d| d.to_string()),
        share_difficulty: share_difficulty_after(chain.shares(), best_share)
            .map_or_else(|_| "unknown".to_string(), |d| d.to_string()),
        peers: node.network_peers(),
        peer_versions: peer_versions(
            node.peer_views()
                .iter()
                .filter_map(|peer| peer.agent.as_deref()),
        ),
        syncing: node.is_syncing(),
        clock_warning: node.clock_seems_slow(),
        outdated: node.is_outdated(),
        maybe_outdated: node.may_be_outdated(),
        randomx_mode: if mines { "fast" } else { "light" }.to_string(),
        randomx_jit: sc_pow::randomx::default_engine() == sc_pow::randomx::Engine::Jit,
        enough_memory_to_mine: enough_memory,
        pool_transactions: node.pool().len(),
    }
}

/// What `get_block` names: a height on the best chain, or an ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockRef {
    /// The block at this height on the best chain.
    Height(u64),
    /// The block with this ID, on the best chain or not.
    Id(Hash256),
}

fn block_ref(value: Value) -> Result<BlockRef, ErrorObjectOwned> {
    match value {
        Value::Number(number) => number
            .as_u64()
            .map(BlockRef::Height)
            .ok_or_else(|| invalid("a height is a whole number")),
        Value::String(text) => parse_id(&text).map(BlockRef::Id),
        _ => Err(invalid("give a height or a block ID")),
    }
}

/// `get_block`.
pub fn block(node: &Node, which: BlockRef) -> Result<BlockView, ErrorObjectOwned> {
    let chain = node.chain();
    let stored = match which {
        BlockRef::Height(height) => {
            best_block_at(chain, height).ok_or_else(|| not_found(format!("block {height}")))?
        }
        BlockRef::Id(id) => chain
            .blocks()
            .get(&id)
            .ok_or_else(|| not_found(format!("block {id}")))?,
    };
    Ok(block_view(chain, stored))
}

/// `get_share`.
pub fn share(node: &Node, id: Hash256) -> Result<ShareView, ErrorObjectOwned> {
    let chain = node.chain();
    let stored: &StoredShare = chain
        .shares()
        .get(&id)
        .ok_or_else(|| not_found(format!("share {id}")))?;
    Ok(share_view(chain, &id, stored.share()))
}

/// `get_account`.
pub fn account(node: &Node, address: Address) -> AccountView {
    let chain = node.chain();
    let state = chain.best_state();
    let nonce = state.nonce(&address);
    let locked = state
        .lock_ledger()
        .filter(|(_, owner, _)| **owner == address)
        .map(|(day, _, amount)| LockedBucket {
            day,
            amount: Amount(amount),
            unlocks_at_height: maturity_height(day),
        })
        .collect();
    AccountView {
        address: encode_address(chain.network(), &address),
        balance: Amount(state.balance(&address)),
        nonce,
        next_nonce: node.pool().next_nonce(&address, nonce),
        key_stored: state.stored_key(&address).is_some(),
        locked,
        at_height: chain.best_block().height(),
    }
}

/// The payout window of a block built now.
struct WindowPayouts {
    /// That block's miner pool before fees.
    pool: u64,
    /// The sum of the weights, what is burned included.
    total: u128,
    /// The weight whose part of the pool nobody receives.
    burned: u128,
    /// Each miner, its weight and its share of the pool, in address order.
    rows: Vec<(Address, u128, u64)>,
}

/// The weights of the payout window of a block built now, and each miner's
/// share of that block's miner pool before fees.
fn window_payouts(chain: &Chain) -> Result<WindowPayouts, ErrorObjectOwned> {
    let best_share = chain.best_share();
    let weights = miner_weights(chain.shares(), best_share.id(), PAYOUT_WINDOW_SHARES)
        .map_err(|error| ErrorObjectOwned::owned(-32603, error.to_string(), None::<()>))?;
    let next_height = chain.best_block().height().saturating_add(1);
    let pool = block_rewards(next_height, 0).miner_pool;
    let total = weights.total().ok_or_else(|| {
        ErrorObjectOwned::owned(-32603, WeightError::WeightOverflows.to_string(), None::<()>)
    })?;
    // Dust and an empty window go to the block's miner; no one in
    // particular here, so the treasury address stands in and is left out.
    let payouts = divide_miner_pool(pool, &weights, sc_crypto::treasury_address())
        .map_err(|error| ErrorObjectOwned::owned(-32603, error.to_string(), None::<()>))?;
    let rows = weights
        .miners
        .iter()
        .map(|(miner, weight)| {
            let paid = payouts
                .miners
                .iter()
                .find(|(address, _)| address == miner)
                .map_or(0, |(_, amount)| *amount);
            (*miner, *weight, paid)
        })
        .collect();
    Ok(WindowPayouts {
        pool,
        total,
        burned: weights.burned,
        rows,
    })
}

/// `get_share_window`.
pub fn share_window(node: &Node) -> Result<ShareWindowView, ErrorObjectOwned> {
    let chain = node.chain();
    let window = window_payouts(chain)?;
    let best = chain.best_share();
    Ok(ShareWindowView {
        ends_at: Tip {
            height: best.height(),
            id: best.id().to_string(),
        },
        total_weight: window.total.to_string(),
        burned_weight: window.burned.to_string(),
        next_block_miner_pool: Amount(window.pool),
        miners: window
            .rows
            .into_iter()
            .map(|(address, weight, payout)| WindowMiner {
                address: encode_address(chain.network(), &address),
                weight: weight.to_string(),
                next_block_payout: Amount(payout),
            })
            .collect(),
    })
}

/// `get_mining_status`.
pub fn mining_status(node: &Node, state: MiningState) -> Result<MiningStatus, ErrorObjectOwned> {
    let Some(mining) = state.running else {
        return Ok(MiningStatus {
            mining: false,
            address: None,
            threads: 0,
            hash_rate: 0,
            shares_found: 0,
            blocks_found: 0,
            estimated_next_block_payout: Amount(0),
            error: state.error,
            begins_at: None,
            waits_for: None,
        });
    };
    let chain = node.chain();
    let estimate = window_payouts(chain)?
        .rows
        .iter()
        .find(|(address, _, _)| *address == mining.address)
        .map_or(0, |(_, _, payout)| *payout);
    let ordering = std::sync::atomic::Ordering::Relaxed;
    Ok(MiningStatus {
        mining: true,
        address: Some(encode_address(chain.network(), &mining.address)),
        threads: mining.threads,
        hash_rate: mining.stats.hash_rate(),
        shares_found: mining.stats.shares.load(ordering) + mining.stats.blocks.load(ordering),
        blocks_found: mining.stats.blocks.load(ordering),
        estimated_next_block_payout: Amount(estimate),
        error: None,
        begins_at: mining.stats.begins(),
        waits_for: mining
            .stats
            .waits_for()
            .map(crate::mining_gate::Waits::name),
    })
}

/// What `start_mining` is given: the address that receives the rewards and
/// the number of threads, by position or by name.
fn mining_params(params: &Params<'_>) -> Result<(Address, usize), ErrorObjectOwned> {
    let usage = || invalid("give an address and a number of threads");
    let (address, threads) = if params.is_object() {
        let mut map: serde_json::Map<String, Value> = params.parse()?;
        let pair = (map.remove("address"), map.remove("threads"));
        if !map.is_empty() {
            return Err(usage());
        }
        pair
    } else {
        let mut list = param_list(params)?.into_iter();
        let pair = (list.next(), list.next());
        if list.next().is_some() {
            return Err(usage());
        }
        pair
    };
    let (Some(Value::String(address)), Some(threads)) = (address, threads) else {
        return Err(usage());
    };
    let address = decode_address(Network::Testnet, &address)
        .map_err(|error| invalid(format!("not an address: {error}")))?;
    let threads = threads
        .as_u64()
        .and_then(|threads| usize::try_from(threads).ok())
        .ok_or_else(usage)?;
    Ok((address, threads))
}

/// `start_mining`: everything that can be refused is refused here, before
/// the miner's thread starts.
pub fn start_mining(
    mining: &MiningControl,
    address: Address,
    threads: usize,
) -> Result<(), ErrorObjectOwned> {
    if !wallet_can_sign_for(&address) {
        return Err(invalid(
            "the wallet cannot sign for that address, so rewards sent there could never be spent",
        ));
    }
    let cannot = |reason: String| ErrorObjectOwned::owned(CANNOT_MINE, reason, None::<()>);
    match why_not_mine(threads, cores(), enough_memory_to_mine(mining)) {
        Some(refusal @ CannotMine::Threads { .. }) => return Err(invalid(refusal.to_string())),
        Some(refusal @ CannotMine::Memory) => return Err(cannot(refusal.to_string())),
        None => {}
    }
    mining
        .start(address, threads)
        .map_err(|error| cannot(format!("the miner did not start: {error}")))
}

/// `get_transaction`: the pool first, then the best chain back from its
/// tip for [`TRANSACTION_SEARCH_BLOCKS`] blocks.
pub fn transaction(node: &Node, id: Hash256) -> TransactionStatus {
    let chain = node.chain();
    let network = chain.network();
    if let Some(transaction) = node
        .pool()
        .transactions()
        .find(|transaction| transaction_id(transaction) == id)
    {
        return TransactionStatus {
            status: "pool",
            block: None,
            transaction: Some(transaction_view(network, transaction)),
        };
    }
    let mut cursor = Some(chain.best_block());
    for _ in 0..TRANSACTION_SEARCH_BLOCKS {
        let Some(stored) = cursor else { break };
        if let Some(transaction) = stored
            .block()
            .transactions
            .iter()
            .find(|transaction| transaction_id(transaction) == id)
        {
            return TransactionStatus {
                status: "block",
                block: Some(Tip {
                    height: stored.height(),
                    id: stored.id().to_string(),
                }),
                transaction: Some(transaction_view(network, transaction)),
            };
        }
        if stored.height() == 0 {
            break;
        }
        cursor = chain.blocks().get(&stored.block().candidate.prev_block);
    }
    TransactionStatus {
        status: "unknown",
        block: None,
        transaction: None,
    }
}

/// `get_pool`: one page of the pool, the highest fee per byte first. Pages
/// are numbered from 0, and one past the last is empty.
pub fn pool(node: &Node, page: u64) -> PoolPage {
    let all = node.pool().by_fee_rate();
    let first = usize::try_from(page)
        .unwrap_or(usize::MAX)
        .saturating_mul(POOL_PAGE_TRANSACTIONS);
    PoolPage {
        total: all.len(),
        page,
        pages: all.len().div_ceil(POOL_PAGE_TRANSACTIONS),
        transactions: all
            .into_iter()
            .skip(first)
            .take(POOL_PAGE_TRANSACTIONS)
            .map(|(id, transaction, size)| PoolTransaction {
                id: id.to_string(),
                sender: encode_address(node.network(), &transaction.body.sender),
                recipient: encode_address(node.network(), &transaction.body.recipient),
                amount: Amount(transaction.body.amount),
                fee: Amount(transaction.body.fee),
                size,
            })
            .collect(),
    }
}

/// `submit_transaction`: the transaction's Borsh encoding in hex.
pub fn submit(node: &mut Node, raw: &str) -> Result<String, ErrorObjectOwned> {
    let bytes = hex::decode(raw).map_err(|_| invalid("the transaction is hex"))?;
    let transaction: Transaction = sc_primitives::decode(&bytes)
        .map_err(|error| invalid(format!("the transaction does not decode: {error}")))?;
    node.submit_transaction(transaction)
        .map(|id| id.to_string())
        .map_err(|error| ErrorObjectOwned::owned(REJECTED, error.to_string(), None::<()>))
}

// ---- The module ----

async fn on_node<R: Send + 'static>(
    context: &RpcContext,
    f: impl FnOnce(&mut Node) -> R + Send + 'static,
) -> Result<R, ErrorObjectOwned> {
    context.node.call_async(f).await.ok_or_else(stopped)
}

/// What every mining method answers: the state after it.
async fn report_mining(context: &RpcContext) -> Result<MiningStatus, ErrorObjectOwned> {
    let state = context.mining.state();
    on_node(context, move |node| mining_status(node, state)).await?
}

/// The methods an address serves.
pub fn module(context: RpcContext, access: Access) -> RpcModule<RpcContext> {
    let mut module = RpcModule::new(context);
    let register = "each method is registered once";

    module
        .register_async_method("get_info", |_, context, _| async move {
            let mines = context.mining.state().running.is_some();
            let enough_memory = enough_memory_to_mine(&context.mining);
            on_node(&context, move |node| info(node, mines, enough_memory)).await
        })
        .expect(register);
    module
        .register_async_method("get_block", |params, context, _| async move {
            let which = block_ref(one_param(&params)?)?;
            on_node(&context, move |node| block(node, which)).await?
        })
        .expect(register);
    module
        .register_async_method("get_share", |params, context, _| async move {
            let id = parse_id(&string_param(&params)?)?;
            on_node(&context, move |node| share(node, id)).await?
        })
        .expect(register);
    module
        .register_async_method("get_account", |params, context, _| async move {
            let text = string_param(&params)?;
            let address = decode_address(Network::Testnet, &text)
                .map_err(|error| invalid(format!("not an address: {error}")))?;
            on_node(&context, move |node| account(node, address)).await
        })
        .expect(register);
    module
        .register_async_method("get_share_window", |_, context, _| async move {
            on_node(&context, |node| share_window(node)).await?
        })
        .expect(register);
    module
        .register_async_method("get_transaction", |params, context, _| async move {
            let id = parse_id(&string_param(&params)?)?;
            on_node(&context, move |node| transaction(node, id)).await
        })
        .expect(register);
    module
        .register_async_method("get_pool", |params, context, _| async move {
            let page = page_param(&params)?;
            on_node(&context, move |node| pool(node, page)).await
        })
        .expect(register);
    module
        .register_subscription(
            "subscribe",
            "event",
            "unsubscribe",
            |_, pending: PendingSubscriptionSink, context, _| async move {
                let Some(mut events) = context.node.call_async(|node| node.subscribe()).await
                else {
                    pending.reject(stopped()).await;
                    return Ok(());
                };
                let sink = pending.accept().await?;
                loop {
                    match events.recv().await {
                        Ok(event) => {
                            let json =
                                serde_json::value::to_raw_value(&EventView::from_event(&event))?;
                            sink.send(SubscriptionMessage::from(json)).await?;
                        }
                        // A slow client misses the oldest events; it can
                        // read the chain to catch up.
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(()),
                    }
                }
            },
        )
        .expect(register);

    if access == Access::Local {
        module
            .register_async_method("submit_transaction", |params, context, _| async move {
                let raw = string_param(&params)?;
                on_node(&context, move |node| submit(node, &raw)).await?
            })
            .expect(register);
        module
            .register_async_method("get_mining_status", |_, context, _| async move {
                report_mining(&context).await
            })
            .expect(register);
        module
            .register_async_method("start_mining", |params, context, _| async move {
                let (address, threads) = mining_params(&params)?;
                start_mining(&context.mining, address, threads)?;
                report_mining(&context).await
            })
            .expect(register);
        module
            .register_async_method("stop_mining", |_, context, _| async move {
                context.mining.stop();
                report_mining(&context).await
            })
            .expect(register);
        register_local(&mut module);
    }
    module
}

/// The methods of [`crate::rpc_local`].
fn register_local(module: &mut RpcModule<RpcContext>) {
    let register = "each method is registered once";
    module
        .register_async_method("get_peers", |_, context, _| async move {
            on_node(&context, |node| rpc_local::peers(node)).await
        })
        .expect(register);
    module
        .register_async_method("get_bans", |_, context, _| async move {
            on_node(&context, |node| rpc_local::bans(node)).await
        })
        .expect(register);
    module
        .register_async_method("ban_peer", |params, context, _| async move {
            let peer = rpc_local::parse_peer(&string_param(&params)?)?;
            on_node(&context, move |node| node.ban_by_hand(&peer)).await
        })
        .expect(register);
    module
        .register_async_method("lift_ban", |params, context, _| async move {
            let target = rpc_local::parse_target(&string_param(&params)?)?;
            on_node(&context, move |node| node.lift_ban(&target)).await
        })
        .expect(register);
    module
        .register_async_method("disconnect_peer", |params, context, _| async move {
            let peer = rpc_local::parse_peer(&string_param(&params)?)?;
            on_node(&context, move |node| node.disconnect(&peer)).await
        })
        .expect(register);
    module
        .register_async_method("get_traffic", |_, context, _| async move {
            on_node(&context, |node| rpc_local::traffic(node)).await
        })
        .expect(register);
    module
        .register_async_method("set_upload_limit", |params, context, _| async move {
            let limit = one_param(&params)?.as_u64().ok_or_else(|| {
                invalid("a limit is a whole number of bytes a second, 0 for none")
            })?;
            on_node(&context, move |node| {
                node.set_upload_limit(Some(limit));
                node.traffic().limit()
            })
            .await
        })
        .expect(register);
    module
        .register_async_method("get_window_at", |params, context, _| async move {
            let height = one_param(&params)?
                .as_u64()
                .ok_or_else(|| invalid("a share height is a whole number"))?;
            on_node(&context, move |node| rpc_local::window_at(node, height)).await?
        })
        .expect(register);
    module
        .register_async_method("get_block_list", |params, context, _| async move {
            let heights: Vec<u64> = param_list(&params)?
                .iter()
                .map(Value::as_u64)
                .collect::<Option<_>>()
                .ok_or_else(|| invalid("give two heights, from and to"))?;
            let [from, to] = heights[..] else {
                return Err(invalid("give two heights, from and to"));
            };
            on_node(&context, move |node| rpc_local::block_list(node, from, to)).await?
        })
        .expect(register);
}
