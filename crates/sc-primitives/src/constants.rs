//! Every consensus number, in one file.
//!
//! All consensus math uses integers. Percentages are written as a numerator
//! and a denominator, never as a fraction.

use crate::Wisps;

// --- Coin ---------------------------------------------------------------

/// Wisps in one straw.
pub const WISPS_PER_STRAW: Wisps = 100_000_000;

// --- Networks -----------------------------------------------------------

/// Chain ID of the test network.
pub const CHAIN_ID_TESTNET: u32 = 2;
/// Chain ID reserved for the main network.
pub const CHAIN_ID_MAINNET: u32 = 1;
/// Bech32m address prefix on the test network.
pub const ADDRESS_PREFIX_TESTNET: &str = "tscrw";
/// Bech32m address prefix on the main network.
pub const ADDRESS_PREFIX_MAINNET: &str = "scrw";
/// Default peer-to-peer port.
pub const DEFAULT_P2P_PORT: u16 = 28280;
/// The test network's public seed nodes, as IP address and port. A node
/// dials them unless it is given other seeds.
pub const TESTNET_SEEDS: [&str; 2] = ["51.222.73.158:28280", "107.175.213.57:28280"];
/// Default RPC port.
pub const DEFAULT_RPC_PORT: u16 = 28281;
/// The file in the node's data directory that holds the token the full RPC
/// asks for. The node writes a new one at each start.
pub const RPC_COOKIE_FILE: &str = "rpc-cookie";

// --- Versions -----------------------------------------------------------

/// The only transaction version phase 1 accepts.
pub const TRANSACTION_VERSION: u8 = 1;
/// The share header version of the first rules.
pub const SHARE_VERSION: u8 = 1;
/// The version of shares that may list uncles across a lost block.
pub const SHARE_VERSION_DEEP_UNCLES: u8 = 2;

// --- Rules at a height ----------------------------------------------------

/// The share height from which the test network's shares may list uncles
/// across a lost block (DECISIONS.md, Q177), or `None` while it has none. It
/// is set when the release is built: at least 48 hours of shares after the
/// planned release time, rounded up to a multiple of 1,000.
pub const DEEP_UNCLES_FROM_TESTNET: Option<u64> = None;
/// The same on the main network. It stays unset until it is decided.
pub const DEEP_UNCLES_FROM_MAINNET: Option<u64> = None;

/// The block of the test network that this release vouches for
/// (DECISIONS.md, Q184), or `None`. It is set when the release is built, to a
/// block at least three days old. It is no rule: a chain without it is
/// followed all the same.
pub const CHECKPOINT_TESTNET: Option<crate::Checkpoint> = None;
/// The same on the main network.
pub const CHECKPOINT_MAINNET: Option<crate::Checkpoint> = None;

// --- Genesis ------------------------------------------------------------

/// Timestamp of the genesis block: 2026-12-24 16:39:00 UTC.
pub const GENESIS_TIMESTAMP: u64 = 1_798_130_340;
/// The genesis note. The genesis candidate's `prev_block` is its SHA3-256
/// hash.
pub const GENESIS_NOTE: &[u8] = b"Scarecrow test network, phase 1. Bitcoin 981322 00000000000000000000ffbeca369a6631fc27578208fad4db6c92ceb480898b.";

// --- Timing -------------------------------------------------------------

/// Target seconds between blocks.
pub const BLOCK_TIME_TARGET_SECS: u64 = 120;
/// Target seconds between shares.
pub const SHARE_TIME_TARGET_SECS: u64 = 10;
/// Blocks in one day at the target block time.
pub const BLOCKS_PER_DAY: u64 = 720;
/// A share's timestamp must be later than the median of this many ancestors.
pub const TIMESTAMP_MEDIAN_WINDOW: usize = 11;
/// A share's timestamp may be at most this many seconds ahead of the node's
/// clock. Every block is a share, so this one limit covers both chains.
pub const TIMESTAMP_FUTURE_LIMIT_SECS: u64 = 60;

// --- Emission -----------------------------------------------------------

/// The full block reward, reached at the end of the ramp.
pub const FULL_BLOCK_REWARD: Wisps = 10 * WISPS_PER_STRAW;
/// Blocks over which the reward ramps up from zero. This is 30 days.
pub const REWARD_RAMP_BLOCKS: u64 = 21_600;
/// The treasury receives the block reward divided by this number, which is 10%.
pub const TREASURY_REWARD_DIVISOR: u64 = 10;

// --- Fees ---------------------------------------------------------------

/// Minimum fee for each byte of an encoded transaction.
pub const FEE_RATE_WISPS_PER_BYTE: Wisps = 100;
/// The treasury receives total fees divided by this number, which is half.
pub const TREASURY_FEE_DIVISOR: u64 = 2;

// --- Share chain and payouts ----------------------------------------------

/// Direct ancestor shares in the payout window. This is about 6 hours.
pub const PAYOUT_WINDOW_SHARES: u64 = 2_160;
/// Most uncles one share may include.
pub const MAX_UNCLES: usize = 3;
/// An uncle of a share at height n has a height from n-1 down to n minus this.
pub const MAX_UNCLE_DEPTH: u64 = 3;
/// The same for shares that may list uncles across a lost block.
pub const MAX_UNCLE_DEPTH_DEEP: u64 = 36;
/// The branch of an uncle across a lost block leaves the chain at most this
/// many shares below the share that lists it. This is about an hour, and
/// always fewer blocks than a node follows a fork for (Q159, Q177).
pub const MAX_UNCLE_BRANCH: u64 = 360;
/// Percentage of an uncle's difficulty credited to the uncle's own miner.
pub const UNCLE_WEIGHT_PERCENT: u128 = 80;
/// Percentage of an uncle's difficulty credited to the miner that included it.
pub const UNCLE_INCLUDER_WEIGHT_PERCENT: u128 = 20;
/// Shares that no best-chain block's payout depends on are pruned after this
/// many seconds, which is 7 days.
pub const SHARE_PRUNE_AFTER_SECS: u64 = 7 * 24 * 60 * 60;

// --- Reward lock ----------------------------------------------------------

/// Blocks in one lock bucket. A bucket covers one day.
pub const LOCK_BUCKET_BLOCKS: u64 = BLOCKS_PER_DAY;
/// A bucket is released this many bucket-lengths after it opens, so every
/// reward waits at least 7 days.
pub const LOCK_RELEASE_AFTER_BUCKETS: u64 = 8;

// --- State tree -----------------------------------------------------------

/// First byte of a state tree key that holds a balance.
pub const STATE_NAMESPACE_BALANCES: u8 = 0x01;
/// First byte of a state tree key that holds an authentication record.
pub const STATE_NAMESPACE_AUTH_RECORDS: u8 = 0x02;
/// First byte of a state tree key that holds a lock ledger bucket.
pub const STATE_NAMESPACE_LOCK_LEDGER: u8 = 0x03;

// --- Difficulty -----------------------------------------------------------

/// LWMA-1 window for the main chain, in blocks.
pub const BLOCK_DIFFICULTY_WINDOW: u64 = 60;
/// LWMA-1 window for the share chain, in shares.
pub const SHARE_DIFFICULTY_WINDOW: u64 = 120;
/// Block difficulty until the block window is full.
pub const STARTING_BLOCK_DIFFICULTY: u128 = 60_000;
/// Share difficulty until the share window is full.
pub const STARTING_SHARE_DIFFICULTY: u128 = 5_000;

// --- Proof of work ----------------------------------------------------------

/// The RandomX key changes every this many blocks.
pub const RANDOMX_KEY_INTERVAL_BLOCKS: u64 = 2_048;
/// A new RandomX key takes effect this many blocks after the block it names.
pub const RANDOMX_KEY_LAG_BLOCKS: u64 = 64;
/// The Argon salt compiled into RandomX. It is the only change from the
/// library's default configuration.
pub const RANDOMX_ARGON_SALT: &str = "ScarecrowTestRX";

// --- Size limits ------------------------------------------------------------

/// Largest encoded block, in bytes.
pub const MAX_BLOCK_SIZE: usize = 1_000_000;
/// Largest encoded transaction, in bytes.
pub const MAX_TRANSACTION_SIZE: usize = 8_192;

// --- Signatures and addresses -------------------------------------------------

/// Scheme ID of the treasury address. It has no signature rule, so no
/// transaction from it can ever be valid.
pub const SCHEME_ID_TREASURY: u8 = 0x00;
/// Scheme ID of ML-DSA-87.
pub const SCHEME_ID_ML_DSA_87: u8 = 0x03;
/// Bytes in an ML-DSA-87 public key.
pub const ML_DSA_87_PUBLIC_KEY_LEN: usize = 2_592;
/// Bytes in an ML-DSA-87 signature.
pub const ML_DSA_87_SIGNATURE_LEN: usize = 4_627;
/// Context string bound into every transaction signature.
pub const TRANSACTION_SIGNATURE_CONTEXT: &[u8] = b"scarecrow/tx/v1";
/// Text hashed to give the treasury address.
pub const TREASURY_ADDRESS_TEXT: &[u8] = b"scarecrow/treasury";
/// Bytes in an address: the scheme ID, then a 32-byte hash.
pub const ADDRESS_LEN: usize = 33;
