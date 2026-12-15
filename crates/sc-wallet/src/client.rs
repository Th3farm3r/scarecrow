//! The calls the wallet makes to a node's RPC.
//!
//! The wallet reads accounts and blocks and submits transfers. It keeps no
//! index on the node: its history comes from reading blocks.

use std::fmt;

use jsonrpsee_core::client::ClientT;
use jsonrpsee_core::params::ArrayParams;
use jsonrpsee_http_client::{HttpClient, HttpClientBuilder};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The node's default RPC address.
pub const DEFAULT_RPC_URL: &str = "http://127.0.0.1:28281";

/// Why a call to the node failed.
#[derive(Debug)]
pub enum ClientError {
    /// The node could not be reached.
    Unreachable(String),
    /// The node answered with an error.
    Refused {
        /// The JSON-RPC error code.
        code: i32,
        /// The node's message.
        message: String,
    },
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::Unreachable(error) => write!(f, "the node could not be reached: {error}"),
            ClientError::Refused { message, .. } => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for ClientError {}

/// A tip of a chain.
#[derive(Clone, Debug, Deserialize)]
pub struct Tip {
    /// Its height.
    pub height: u64,
    /// Its ID.
    pub id: String,
}

/// Part of `get_info`.
#[derive(Clone, Debug, Deserialize)]
pub struct Info {
    /// The best block.
    pub best_block: Tip,
    /// Whether the node is catching up.
    pub syncing: bool,
}

/// A locked bucket.
#[derive(Clone, Debug, Deserialize)]
pub struct LockedBucket {
    /// The amount, in wisps.
    pub amount: u64,
    /// The height that releases it.
    pub unlocks_at_height: u64,
}

/// `get_account`.
#[derive(Clone, Debug, Deserialize)]
pub struct Account {
    /// The spendable balance.
    pub balance: u64,
    /// The next nonce.
    pub nonce: u64,
    /// Whether the public key is stored.
    pub key_stored: bool,
    /// Locked rewards.
    pub locked: Vec<LockedBucket>,
}

/// A transaction in a block.
#[derive(Clone, Debug, Deserialize)]
pub struct BlockTransaction {
    /// Its ID.
    pub id: String,
    /// The sender.
    pub sender: String,
    /// The recipient.
    pub recipient: String,
    /// The amount.
    pub amount: u64,
    /// The fee.
    pub fee: u64,
}

/// A miner's payout.
#[derive(Clone, Debug, Deserialize)]
pub struct Payout {
    /// The miner.
    pub address: String,
    /// The amount.
    pub amount: u64,
}

/// What a block pays.
#[derive(Clone, Debug, Deserialize)]
pub struct Payouts {
    /// When the miners' payouts unlock.
    pub unlocks_at_height: u64,
    /// The miners' payouts.
    pub miners: Vec<Payout>,
}

/// `get_block`.
#[derive(Clone, Debug, Deserialize)]
pub struct Block {
    /// Its height.
    pub height: u64,
    /// Its timestamp.
    pub timestamp: u64,
    /// Its transactions.
    pub transactions: Vec<BlockTransaction>,
    /// What it pays.
    pub payouts: Option<Payouts>,
}

/// A connection to a node.
pub struct Client {
    runtime: tokio::runtime::Runtime,
    http: HttpClient,
}

impl Client {
    /// A client for the node at `url`, such as [`DEFAULT_RPC_URL`].
    pub fn new(url: &str) -> Result<Client, ClientError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| ClientError::Unreachable(error.to_string()))?;
        let http = {
            let _guard = runtime.enter();
            HttpClientBuilder::default()
                .build(url)
                .map_err(|error| ClientError::Unreachable(error.to_string()))?
        };
        Ok(Client { runtime, http })
    }

    fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Vec<Value>,
    ) -> Result<T, ClientError> {
        let mut list = ArrayParams::new();
        for param in params {
            list.insert(param)
                .map_err(|error| ClientError::Unreachable(error.to_string()))?;
        }
        self.runtime
            .block_on(self.http.request::<T, _>(method, list))
            .map_err(|error| match error {
                jsonrpsee_core::client::Error::Call(error) => ClientError::Refused {
                    code: error.code(),
                    message: error.message().to_string(),
                },
                other => ClientError::Unreachable(other.to_string()),
            })
    }

    /// `get_info`.
    pub fn info(&self) -> Result<Info, ClientError> {
        self.call("get_info", Vec::new())
    }

    /// `get_account` for an address in its text form.
    pub fn account(&self, address: &str) -> Result<Account, ClientError> {
        self.call("get_account", vec![address.into()])
    }

    /// `get_block` at a height of the best chain.
    pub fn block_at(&self, height: u64) -> Result<Block, ClientError> {
        self.call("get_block", vec![height.into()])
    }

    /// `submit_transaction`: returns the transaction's ID.
    pub fn submit(&self, transaction: &sc_primitives::Transaction) -> Result<String, ClientError> {
        let raw = hex::encode(sc_primitives::encode(transaction));
        self.call("submit_transaction", vec![raw.into()])
    }
}
