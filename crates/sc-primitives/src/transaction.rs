//! The transfer, the one kind of transaction in phase 1.

use std::io;

use borsh::{BorshDeserialize, BorshSerialize};

use crate::constants::MAX_TRANSACTION_SIZE;
use crate::{Address, Wisps};

/// Every field of a transaction except its signature, in encoding order.
///
/// The Borsh encoding of this structure is the message that is signed.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct TransactionBody {
    /// Transaction format version. Must be 1.
    pub version: u8,
    /// Must match the network.
    pub chain_id: u32,
    /// Signature scheme of the sender. Must be 0x01.
    pub scheme_id: u8,
    /// Pays the amount and the fee.
    pub sender: Address,
    /// Must equal the sender's account nonce.
    pub nonce: u64,
    /// Receives the amount. Scheme 0x01, or the treasury address.
    pub recipient: Address,
    /// Wisps transferred. At least 1.
    pub amount: Wisps,
    /// Wisps paid as the fee. At least the encoded size times the fee rate.
    pub fee: Wisps,
    /// The sender's public key. Present only when the account has no stored key.
    pub public_key: Option<Vec<u8>>,
}

/// A signed transfer: the body, then the signature over the body.
///
/// The encoding is the body's fields followed by `signature`, so it matches
/// the field order of the specification.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize)]
pub struct Transaction {
    /// The signed fields.
    pub body: TransactionBody,
    /// Signature over [`Transaction::signing_bytes`], with the context string.
    pub signature: Vec<u8>,
}

impl Transaction {
    /// The message that is signed: the Borsh encoding of the body.
    pub fn signing_bytes(&self) -> Vec<u8> {
        crate::encode(&self.body)
    }

    /// The length in bytes of the transaction's encoding.
    pub fn encoded_len(&self) -> usize {
        crate::encode(self).len()
    }
}

impl BorshDeserialize for Transaction {
    /// Decodes a transaction and rejects one longer than
    /// [`MAX_TRANSACTION_SIZE`], wherever it appears.
    fn deserialize_reader<R: io::Read>(reader: &mut R) -> io::Result<Self> {
        let body = TransactionBody::deserialize_reader(reader)?;
        let signature = Vec::<u8>::deserialize_reader(reader)?;
        let transaction = Transaction { body, signature };
        if transaction.encoded_len() > MAX_TRANSACTION_SIZE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "transaction is longer than the maximum transaction size",
            ));
        }
        Ok(transaction)
    }
}
