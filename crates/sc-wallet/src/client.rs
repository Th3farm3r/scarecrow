//! The calls the wallet makes to a node's RPC.
//!
//! The wallet reads accounts and blocks and submits transfers. It keeps no
//! index on the node: its history comes from reading blocks.
//!
//! The node answers only callers that hold its token, which it writes to its
//! data directory at each start. The connection is plain HTTP, so the wallet
//! sends the token to a loopback address only.

use std::fmt;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use jsonrpsee_core::client::ClientT;
use jsonrpsee_core::params::ArrayParams;
use jsonrpsee_http_client::transport::Error as TransportError;
use jsonrpsee_http_client::{HeaderMap, HeaderValue, HttpClient, HttpClientBuilder};
use sc_primitives::constants::RPC_COOKIE_FILE;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// The node's default RPC address.
pub const DEFAULT_RPC_URL: &str = "http://127.0.0.1:28281";

/// Why a call to the node failed.
#[derive(Debug)]
pub enum ClientError {
    /// The node could not be reached.
    Unreachable(String),
    /// The URL is not one the wallet may use.
    BadUrl(String),
    /// The node's token could not be read.
    NoToken {
        /// Where the wallet looked for it.
        path: PathBuf,
        /// What went wrong.
        error: String,
    },
    /// The node did not accept the token.
    TokenRefused,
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
            ClientError::BadUrl(url) => write!(
                f,
                "{url} is not an http:// URL of a loopback address: the node's full RPC never \
                 leaves its machine"
            ),
            ClientError::NoToken { path, error } => write!(
                f,
                "the node's token could not be read from {}: {error}. Is the node running? If \
                 it has its own --data-dir, give the same one here",
                path.display()
            ),
            ClientError::TokenRefused => write!(
                f,
                "the node refused the token: --data-dir names another node's data directory"
            ),
            ClientError::Refused { message, .. } => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for ClientError {}

/// Reads an amount, which the node writes as a decimal string of wisps.
fn wisps<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    String::deserialize(deserializer)?
        .parse()
        .map_err(serde::de::Error::custom)
}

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
    #[serde(deserialize_with = "wisps")]
    pub amount: u64,
    /// The height that releases it.
    pub unlocks_at_height: u64,
}

/// `get_account`.
#[derive(Clone, Debug, Deserialize)]
pub struct Account {
    /// The spendable balance.
    #[serde(deserialize_with = "wisps")]
    pub balance: u64,
    /// The nonce of the next transfer, counting those in the node's pool.
    pub next_nonce: u64,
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
    #[serde(deserialize_with = "wisps")]
    pub amount: u64,
    /// The fee.
    #[serde(deserialize_with = "wisps")]
    pub fee: u64,
}

/// A miner's payout.
#[derive(Clone, Debug, Deserialize)]
pub struct Payout {
    /// The miner.
    pub address: String,
    /// The amount.
    #[serde(deserialize_with = "wisps")]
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

impl Account {
    /// Whether the next transfer must carry the public key. The first
    /// transfer carries it, and no later one may.
    pub fn next_carries_key(&self) -> bool {
        self.next_nonce == 0
    }
}

/// Whether `url` is plain HTTP to a loopback name or address.
fn is_loopback_url(url: &str) -> bool {
    let Ok(url) = url.parse::<http::Uri>() else {
        return false;
    };
    let host = url.host().unwrap_or_default();
    // An IPv6 address is in brackets here.
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    url.scheme_str() == Some("http")
        && (host.eq_ignore_ascii_case("localhost")
            || host
                .parse::<IpAddr>()
                .is_ok_and(|address| address.is_loopback()))
}

/// A connection to a node.
pub struct Client {
    runtime: tokio::runtime::Runtime,
    http: HttpClient,
}

impl Client {
    /// A client for the node at `url`, such as [`DEFAULT_RPC_URL`], whose
    /// data directory is `data_dir`.
    pub fn new(url: &str, data_dir: &Path) -> Result<Client, ClientError> {
        if !is_loopback_url(url) {
            return Err(ClientError::BadUrl(url.to_string()));
        }
        let path = data_dir.join(RPC_COOKIE_FILE);
        let no_token = |error: String| ClientError::NoToken {
            path: path.clone(),
            error,
        };
        let token = std::fs::read_to_string(&path).map_err(|error| no_token(error.to_string()))?;
        let mut value = HeaderValue::from_str(&format!("Bearer {}", token.trim()))
            .map_err(|error| no_token(error.to_string()))?;
        value.set_sensitive(true);
        let headers = HeaderMap::from_iter([(http::header::AUTHORIZATION, value)]);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| ClientError::Unreachable(error.to_string()))?;
        let http = {
            let _guard = runtime.enter();
            HttpClientBuilder::default()
                .set_headers(headers)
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
                jsonrpsee_core::client::Error::Transport(error)
                    if matches!(
                        error.downcast_ref(),
                        Some(TransportError::Rejected { status_code: 401 })
                    ) =>
                {
                    ClientError::TokenRefused
                }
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

#[cfg(test)]
mod tests {
    use super::is_loopback_url;

    #[test]
    fn the_token_goes_to_loopback_addresses_only() {
        for url in [
            super::DEFAULT_RPC_URL,
            "http://localhost:28281",
            "http://127.0.0.2:1/",
            "http://[::1]:28281",
        ] {
            assert!(is_loopback_url(url), "{url}");
        }
        for url in [
            "http://192.0.2.1:28281",
            "http://node.example:28281",
            "http://localhost.node.example:28281",
            "http://127.0.0.1@192.0.2.1:28281",
            "https://127.0.0.1:28281",
            "127.0.0.1:28281",
            "",
        ] {
            assert!(!is_loopback_url(url), "{url}");
        }
    }
}
