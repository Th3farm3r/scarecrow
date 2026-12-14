//! The host's transaction rules, one function for each rule.
//!
//! These decide who may act. The rules that decide what a transfer does are
//! the runtime's, in `sc-runtime`.

use std::fmt;

use sc_crypto::{SignatureError, address_from_public_key};
use sc_primitives::constants::{TRANSACTION_SIGNATURE_CONTEXT, TRANSACTION_VERSION};
use sc_primitives::{Network, Transaction, TransactionBody};

/// Why the host refused to let a transaction act.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthError {
    /// The transaction version is not one this node knows.
    UnknownVersion(u8),
    /// The chain ID is another network's.
    WrongChainId {
        /// The chain ID of this network.
        expected: u32,
        /// The chain ID in the transaction.
        actual: u32,
    },
    /// The transaction carries a key, but the sender already has one stored.
    KeySuppliedButAlreadyStored,
    /// The transaction carries no key, and the sender has none stored.
    KeyMissing,
    /// The key does not hash to the sender address.
    KeyDoesNotMatchSender,
    /// The nonce is not the sender's next nonce.
    WrongNonce {
        /// The nonce in the sender's authentication record.
        expected: u64,
        /// The nonce in the transaction.
        actual: u64,
    },
    /// The signature was not accepted.
    Signature(SignatureError),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuthError::UnknownVersion(version) => {
                write!(f, "transaction version {version} is not known")
            }
            AuthError::WrongChainId { expected, actual } => {
                write!(f, "chain ID is {actual}, expected {expected}")
            }
            AuthError::KeySuppliedButAlreadyStored => {
                write!(f, "a public key is supplied but one is already stored")
            }
            AuthError::KeyMissing => {
                write!(f, "no public key is supplied and none is stored")
            }
            AuthError::KeyDoesNotMatchSender => {
                write!(f, "public key does not hash to the sender address")
            }
            AuthError::WrongNonce { expected, actual } => {
                write!(f, "nonce is {actual}, expected {expected}")
            }
            AuthError::Signature(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for AuthError {}

/// Rule: the transaction version is 1. Unknown versions are rejected, not
/// ignored.
pub fn version_is_known(body: &TransactionBody) -> Result<(), AuthError> {
    if body.version != TRANSACTION_VERSION {
        return Err(AuthError::UnknownVersion(body.version));
    }
    Ok(())
}

/// Rule: the chain ID matches the network.
pub fn chain_id_matches(body: &TransactionBody, network: Network) -> Result<(), AuthError> {
    if body.chain_id != network.chain_id() {
        return Err(AuthError::WrongChainId {
            expected: network.chain_id(),
            actual: body.chain_id,
        });
    }
    Ok(())
}

/// Rule: the transaction carries a public key exactly when the sender has no
/// stored key. Returns the key to check the transaction against.
pub fn key_is_supplied_exactly_when_none_is_stored<'a>(
    body: &'a TransactionBody,
    stored_key: Option<&'a [u8]>,
) -> Result<&'a [u8], AuthError> {
    match (body.public_key.as_deref(), stored_key) {
        (Some(_), Some(_)) => Err(AuthError::KeySuppliedButAlreadyStored),
        (None, None) => Err(AuthError::KeyMissing),
        (Some(supplied), None) => Ok(supplied),
        (None, Some(stored)) => Ok(stored),
    }
}

/// Rule: the key hashes to the sender address, under the transaction's scheme.
pub fn key_hashes_to_sender(body: &TransactionBody, key: &[u8]) -> Result<(), AuthError> {
    if address_from_public_key(body.scheme_id, key) != body.sender {
        return Err(AuthError::KeyDoesNotMatchSender);
    }
    Ok(())
}

/// Rule: the nonce equals the nonce in the sender's authentication record.
pub fn nonce_matches(body: &TransactionBody, account_nonce: u64) -> Result<(), AuthError> {
    if body.nonce != account_nonce {
        return Err(AuthError::WrongNonce {
            expected: account_nonce,
            actual: body.nonce,
        });
    }
    Ok(())
}

/// Rule: the signature verifies over every field before it, with the context
/// string, under the transaction's scheme. A scheme with no row in the scheme
/// table, such as the treasury's, fails here.
pub fn signature_verifies(transaction: &Transaction, key: &[u8]) -> Result<(), AuthError> {
    sc_crypto::verify(
        transaction.body.scheme_id,
        key,
        &transaction.signing_bytes(),
        TRANSACTION_SIGNATURE_CONTEXT,
        &transaction.signature,
    )
    .map_err(AuthError::Signature)
}
