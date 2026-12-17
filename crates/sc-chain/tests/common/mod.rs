//! Helpers shared by the host tests: keys, signed transfers and funded state.
//!
//! Every coin in these tests comes from the real emission path. A reward is
//! credited to the lock ledger and released eight days later, exactly as on a
//! chain. Nothing writes a balance directly.

#![allow(dead_code)]

use std::sync::LazyLock;

use sc_chain::emission::block_rewards;
use sc_chain::lock_schedule::{bucket_day, maturity_height};
use sc_chain::{State, credit_rewards, release_matured_buckets};
use sc_crypto::address_from_public_key;
use sc_crypto::ml_dsa_87::SigningKey;
use sc_primitives::constants::{
    CHAIN_ID_TESTNET, FEE_RATE_WISPS_PER_BYTE, SCHEME_ID_ML_DSA_87, TRANSACTION_SIGNATURE_CONTEXT,
    TRANSACTION_VERSION,
};
use sc_primitives::{Address, Transaction, TransactionBody, Wisps};

/// Decodes a hex string. Panics on anything that is not hex.
pub fn hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "hex string has an odd length");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("valid hex"))
        .collect()
}

/// A test key with its public key and address.
pub struct Wallet {
    pub signing_key: SigningKey,
    pub public_key: Vec<u8>,
    pub address: Address,
}

impl Wallet {
    /// The wallet whose seed is 32 copies of `fill`.
    pub fn from_fill(fill: u8) -> Wallet {
        let signing_key = SigningKey::from_seed(&[fill; 32]).expect("a seed makes a key");
        let public_key = signing_key.public_key();
        let address = address_from_public_key(SCHEME_ID_ML_DSA_87, &public_key);
        Wallet {
            signing_key,
            public_key,
            address,
        }
    }
}

/// Four wallets, made once for the whole test binary.
pub static WALLETS: LazyLock<Vec<Wallet>> =
    LazyLock::new(|| (1u8..=4).map(Wallet::from_fill).collect());

pub fn alice() -> &'static Wallet {
    &WALLETS[0]
}

pub fn bob() -> &'static Wallet {
    &WALLETS[1]
}

pub fn carol() -> &'static Wallet {
    &WALLETS[2]
}

/// Signs a body with the transaction context string.
pub fn sign(wallet: &Wallet, body: TransactionBody) -> Transaction {
    sign_with_context(wallet, body, TRANSACTION_SIGNATURE_CONTEXT)
}

/// Signs a body with any context string.
pub fn sign_with_context(wallet: &Wallet, body: TransactionBody, context: &[u8]) -> Transaction {
    let mut transaction = Transaction {
        body,
        signature: Vec::new(),
    };
    transaction.signature = wallet
        .signing_key
        .sign(&transaction.signing_bytes(), context)
        .expect("signing works");
    transaction
}

/// The smallest fee the fee rule accepts for a transfer from an ML-DSA-87
/// sender, with or without the public key in it.
pub fn minimum_fee(with_key: bool) -> Wisps {
    // Version, chain ID, scheme ID, two addresses, nonce, amount and fee.
    let fixed = 1 + 4 + 1 + 33 + 8 + 33 + 8 + 8;
    let key = if with_key { 1 + 4 + 2_592 } else { 1 };
    let signature = 4 + 4_627;
    (fixed + key + signature) * FEE_RATE_WISPS_PER_BYTE
}

/// The body of a transfer that pays the minimum fee. It carries the public
/// key exactly when the sender has none stored.
pub fn transfer_body(state: &State, from: &Wallet, to: Address, amount: Wisps) -> TransactionBody {
    let needs_key = state.stored_key(&from.address).is_none();
    TransactionBody {
        version: TRANSACTION_VERSION,
        chain_id: CHAIN_ID_TESTNET,
        scheme_id: SCHEME_ID_ML_DSA_87,
        sender: from.address,
        nonce: state.nonce(&from.address),
        recipient: to,
        amount,
        fee: minimum_fee(needs_key),
        public_key: needs_key.then(|| from.public_key.clone()),
    }
}

/// A valid signed transfer that pays the minimum fee.
pub fn transfer(state: &State, from: &Wallet, to: Address, amount: Wisps) -> Transaction {
    sign(from, transfer_body(state, from, to, amount))
}

/// The height of the block that funds the test state. The ramp is over, so
/// the miner pool is 900,000,000 wisps and the treasury cut 100,000,000.
pub const FUNDING_HEIGHT: u64 = 21_600;

/// The height at which the funding block's reward is released.
pub const RELEASE_HEIGHT: u64 = 27_360;

/// The miner pool of the funding block.
pub const FUNDED: Wisps = 900_000_000;

/// A state in which `address` holds [`FUNDED`] spendable wisps and the
/// treasury holds 100,000,000. The lock ledger is empty.
pub fn funded_state(address: Address) -> State {
    assert_eq!(block_rewards(FUNDING_HEIGHT, 0).miner_pool, FUNDED);
    assert_eq!(maturity_height(bucket_day(FUNDING_HEIGHT)), RELEASE_HEIGHT);
    let mut state = State::new();
    credit_rewards(&mut state, FUNDING_HEIGHT, 0, &[(address, FUNDED)]).unwrap();
    release_matured_buckets(&mut state, RELEASE_HEIGHT).unwrap();
    assert_eq!(state.balance(&address), FUNDED);
    assert_eq!(state.total_locked(), 0);
    state
}

#[path = "../../../../testing/fake_pow.rs"]
pub mod fake_pow;
pub mod model;
pub mod scratch;
pub mod sim;
