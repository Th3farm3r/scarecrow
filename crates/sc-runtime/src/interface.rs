//! What crosses the boundary between the host and the runtime.

use alloc::vec::Vec;
use core::fmt;

use sc_primitives::{Address, TransactionBody, Wisps};

/// The current settings. The host supplies them with every call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Minimum fee for each byte of an encoded transaction.
    pub fee_rate_wisps_per_byte: Wisps,
    /// The treasury address. The runtime links no hash function, so it cannot
    /// derive this address and is told it.
    pub treasury_address: Address,
}

/// Everything the runtime is given for one transfer.
#[derive(Clone, Debug)]
pub struct TransferInput<'a> {
    /// The transaction without its signature.
    pub body: &'a TransactionBody,
    /// Length in bytes of the whole encoded transaction, signature included.
    /// The runtime never sees the signature, so the host supplies the length.
    pub encoded_len: u64,
    /// The sender's spendable balance before the transfer.
    pub sender_balance: Wisps,
    /// The recipient's spendable balance before the transfer.
    pub recipient_balance: Wisps,
    /// The current settings.
    pub settings: &'a Settings,
}

/// One change the runtime asks the host to make to a balance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BalanceChange {
    /// The account whose balance changes.
    pub address: Address,
    /// Wisps to add. A negative value takes wisps away.
    pub delta: i128,
}

/// Why the runtime refused a transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// The amount is zero.
    AmountIsZero,
    /// The fee is below the encoded size times the fee rate.
    FeeTooLow {
        /// The smallest fee that would be accepted.
        minimum: u128,
        /// The fee the transaction offers.
        offered: Wisps,
    },
    /// The recipient is neither a scheme 0x01 address nor the treasury.
    RecipientNotAllowed,
    /// The amount plus the fee is more than the sender's balance.
    InsufficientBalance {
        /// The amount plus the fee.
        needed: u128,
        /// The sender's balance.
        available: Wisps,
    },
    /// The recipient's balance cannot hold the amount.
    RecipientBalanceOverflows,
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Rejection::AmountIsZero => write!(f, "amount is zero"),
            Rejection::FeeTooLow { minimum, offered } => {
                write!(
                    f,
                    "fee of {offered} wisps is below the minimum of {minimum}"
                )
            }
            Rejection::RecipientNotAllowed => write!(f, "recipient is not an allowed address"),
            Rejection::InsufficientBalance { needed, available } => {
                write!(
                    f,
                    "amount plus fee is {needed} wisps, balance is {available}"
                )
            }
            Rejection::RecipientBalanceOverflows => {
                write!(f, "recipient balance cannot hold the amount")
            }
        }
    }
}

impl core::error::Error for Rejection {}

/// What the runtime returns: balance changes, or the reason it refused.
pub type RuntimeOutput = Result<Vec<BalanceChange>, Rejection>;
