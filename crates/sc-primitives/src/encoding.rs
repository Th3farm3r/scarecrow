//! The one canonical binary encoding for everything hashed or signed.

use std::fmt;

use borsh::{BorshDeserialize, BorshSerialize};

/// Why a byte string is not the encoding of a structure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError {
    reason: String,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "malformed encoding: {}", self.reason)
    }
}

impl std::error::Error for DecodeError {}

/// Encodes a structure with Borsh.
pub fn encode<T: BorshSerialize>(value: &T) -> Vec<u8> {
    // Writing to a `Vec` cannot fail, and no type in this crate has a
    // serializer that returns an error.
    borsh::to_vec(value).expect("Borsh encoding to memory does not fail")
}

/// Decodes a structure from exactly `bytes`.
///
/// Fails on a truncated input, on trailing bytes, and on any structural limit
/// a type enforces while decoding, such as the uncle limit.
pub fn decode<T: BorshDeserialize>(bytes: &[u8]) -> Result<T, DecodeError> {
    T::try_from_slice(bytes).map_err(|error| DecodeError {
        reason: error.to_string(),
    })
}
