//! Amounts, fees and signed transfers.

use std::fmt;

use sc_primitives::constants::{
    CHAIN_ID_TESTNET, FEE_RATE_WISPS_PER_BYTE, ML_DSA_87_SIGNATURE_LEN, SCHEME_ID_ML_DSA_87,
    TRANSACTION_SIGNATURE_CONTEXT, TRANSACTION_VERSION, WISPS_PER_STRAW,
};
use sc_primitives::{Address, Transaction, TransactionBody, Wisps};

use crate::keys::WalletKey;

/// The decimal places of a straw.
pub const STRAW_DECIMALS: usize = 8;

/// Why an amount was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AmountError {
    /// Not a number of straw such as `12`, `0.5` or `0.00000001`.
    NotAnAmount(String),
    /// More than 8 decimal places: less than a wisp.
    TooPrecise(String),
    /// Too large to be an amount.
    TooLarge(String),
    /// Zero: a transfer moves at least one wisp.
    Zero,
}

impl fmt::Display for AmountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AmountError::NotAnAmount(text) => write!(f, "{text} is not an amount of straw"),
            AmountError::TooPrecise(text) => {
                write!(
                    f,
                    "{text} has more than 8 decimal places: a wisp is 0.00000001 straw"
                )
            }
            AmountError::TooLarge(text) => write!(f, "{text} is too large"),
            AmountError::Zero => write!(f, "a transfer moves at least one wisp"),
        }
    }
}

impl std::error::Error for AmountError {}

/// Reads an amount of straw, such as `1.5`, as wisps. Integer arithmetic
/// only.
pub fn parse_straw(text: &str) -> Result<Wisps, AmountError> {
    let not = || AmountError::NotAnAmount(text.to_string());
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, fraction),
        None => (text, ""),
    };
    if whole.is_empty() && fraction.is_empty() {
        return Err(not());
    }
    if !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(not());
    }
    if fraction.len() > STRAW_DECIMALS {
        return Err(AmountError::TooPrecise(text.to_string()));
    }
    let too_large = || AmountError::TooLarge(text.to_string());
    let whole: Wisps = if whole.is_empty() {
        0
    } else {
        whole.parse().map_err(|_| too_large())?
    };
    let mut fraction_wisps: Wisps = 0;
    for (position, digit) in fraction.bytes().enumerate() {
        let place = 10u64.pow(u32::try_from(STRAW_DECIMALS - 1 - position).unwrap_or(0));
        fraction_wisps += u64::from(digit - b'0') * place;
    }
    let wisps = whole
        .checked_mul(WISPS_PER_STRAW)
        .and_then(|wisps| wisps.checked_add(fraction_wisps))
        .ok_or_else(too_large)?;
    if wisps == 0 {
        return Err(AmountError::Zero);
    }
    Ok(wisps)
}

/// Writes wisps as straw, with the decimal places it needs.
pub fn format_straw(wisps: Wisps) -> String {
    let whole = wisps / WISPS_PER_STRAW;
    let fraction = wisps % WISPS_PER_STRAW;
    if fraction == 0 {
        return whole.to_string();
    }
    let digits = format!("{fraction:08}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

/// Whether the chain lets an address receive a transfer: an ML-DSA-87
/// address, or the treasury's. An address from before the move to ML-DSA-87
/// is well formed, so only this tells its owner that it is of no use.
pub fn can_receive(address: &Address) -> bool {
    address.scheme_id == SCHEME_ID_ML_DSA_87 || *address == sc_crypto::treasury_address()
}

/// The size of a signed transfer, which sets its fee. It depends only on
/// whether the transfer carries the sender's public key: every other field
/// has a fixed size, and so has an ML-DSA-87 signature.
fn encoded_size(body: &TransactionBody) -> usize {
    let placeholder = Transaction {
        body: body.clone(),
        signature: vec![0; ML_DSA_87_SIGNATURE_LEN],
    };
    sc_primitives::encode(&placeholder).len()
}

/// The fee a transfer needs: its size in bytes times the fee rate.
pub fn minimum_fee(carries_key: bool) -> Wisps {
    let body = TransactionBody {
        version: TRANSACTION_VERSION,
        chain_id: CHAIN_ID_TESTNET,
        scheme_id: SCHEME_ID_ML_DSA_87,
        sender: Address {
            scheme_id: SCHEME_ID_ML_DSA_87,
            key_hash: [0; 32],
        },
        nonce: 0,
        recipient: Address {
            scheme_id: SCHEME_ID_ML_DSA_87,
            key_hash: [0; 32],
        },
        amount: 0,
        fee: 0,
        public_key: carries_key
            .then(|| vec![0; sc_primitives::constants::ML_DSA_87_PUBLIC_KEY_LEN]),
    };
    encoded_size(&body) as Wisps * FEE_RATE_WISPS_PER_BYTE
}

/// A signed transfer of `amount` from `key` to `recipient`, with the
/// smallest fee the rules accept. It carries the public key when the
/// sender has none stored.
pub fn signed_transfer(
    key: &WalletKey,
    nonce: u64,
    key_stored: bool,
    recipient: Address,
    amount: Wisps,
) -> Transaction {
    let body = TransactionBody {
        version: TRANSACTION_VERSION,
        chain_id: CHAIN_ID_TESTNET,
        scheme_id: SCHEME_ID_ML_DSA_87,
        sender: key.address,
        nonce,
        recipient,
        amount,
        fee: minimum_fee(!key_stored),
        public_key: (!key_stored).then(|| key.public_key.clone()),
    };
    let mut transaction = Transaction {
        body,
        signature: Vec::new(),
    };
    transaction.signature = key
        .signing_key
        .sign(&transaction.signing_bytes(), TRANSACTION_SIGNATURE_CONTEXT)
        .expect("signing with a valid key succeeds");
    transaction
}
