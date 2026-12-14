//! The signature scheme table.
//!
//! Signature checking is dispatched on the scheme ID through one table.
//! Adding a scheme means adding a row to [`SCHEMES`].

use std::fmt;

use sc_primitives::constants::{
    ML_DSA_44_PUBLIC_KEY_LEN, ML_DSA_44_SIGNATURE_LEN, SCHEME_ID_ML_DSA_44,
};

use crate::ml_dsa_44;

/// Longest context string a signature may be bound to, in bytes.
pub const MAX_CONTEXT_LEN: usize = 255;

/// A scheme's verification function. Its arguments are the public key, the
/// message, the context string and the signature.
type VerifyFn = fn(&[u8], &[u8], &[u8], &[u8]) -> bool;

/// One row of the scheme table.
pub struct Scheme {
    /// The scheme ID, the first byte of an address.
    pub id: u8,
    /// The scheme's name, for messages.
    pub name: &'static str,
    /// Exact length of a public key, in bytes.
    pub public_key_len: usize,
    /// Exact length of a signature, in bytes.
    pub signature_len: usize,
    /// Returns whether a signature is valid.
    verify: VerifyFn,
}

/// Every scheme that can sign. Scheme 0x00, the treasury's, is not here: it
/// has no signature rule, so nothing signed under it can be valid.
static SCHEMES: [Scheme; 1] = [Scheme {
    id: SCHEME_ID_ML_DSA_44,
    name: "ML-DSA-44",
    public_key_len: ML_DSA_44_PUBLIC_KEY_LEN,
    signature_len: ML_DSA_44_SIGNATURE_LEN,
    verify: ml_dsa_44::verify,
}];

/// Why a signature was not accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignatureError {
    /// The scheme ID has no row in the table.
    UnknownScheme(u8),
    /// The public key is not the length the scheme requires.
    WrongPublicKeyLength {
        /// Length the scheme requires.
        expected: usize,
        /// Length that was supplied.
        actual: usize,
    },
    /// The signature is not the length the scheme requires.
    WrongSignatureLength {
        /// Length the scheme requires.
        expected: usize,
        /// Length that was supplied.
        actual: usize,
    },
    /// The context string is longer than [`MAX_CONTEXT_LEN`].
    ContextTooLong(usize),
    /// The signature does not verify for this key, message and context.
    Invalid,
}

impl fmt::Display for SignatureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignatureError::UnknownScheme(id) => {
                write!(f, "signature scheme {id:#04x} is not known")
            }
            SignatureError::WrongPublicKeyLength { expected, actual } => {
                write!(f, "public key is {actual} bytes, expected {expected}")
            }
            SignatureError::WrongSignatureLength { expected, actual } => {
                write!(f, "signature is {actual} bytes, expected {expected}")
            }
            SignatureError::ContextTooLong(length) => {
                write!(
                    f,
                    "context is {length} bytes, more than the {MAX_CONTEXT_LEN} allowed"
                )
            }
            SignatureError::Invalid => write!(f, "signature does not verify"),
        }
    }
}

impl std::error::Error for SignatureError {}

/// Looks up a scheme by its ID.
pub fn scheme(scheme_id: u8) -> Option<&'static Scheme> {
    SCHEMES.iter().find(|scheme| scheme.id == scheme_id)
}

/// Checks a signature under the scheme with the given ID.
///
/// Lengths are checked against the scheme table before the library is called.
pub fn verify(
    scheme_id: u8,
    public_key: &[u8],
    message: &[u8],
    context: &[u8],
    signature: &[u8],
) -> Result<(), SignatureError> {
    let scheme = scheme(scheme_id).ok_or(SignatureError::UnknownScheme(scheme_id))?;
    if public_key.len() != scheme.public_key_len {
        return Err(SignatureError::WrongPublicKeyLength {
            expected: scheme.public_key_len,
            actual: public_key.len(),
        });
    }
    if signature.len() != scheme.signature_len {
        return Err(SignatureError::WrongSignatureLength {
            expected: scheme.signature_len,
            actual: signature.len(),
        });
    }
    if context.len() > MAX_CONTEXT_LEN {
        return Err(SignatureError::ContextTooLong(context.len()));
    }
    if (scheme.verify)(public_key, message, context, signature) {
        Ok(())
    } else {
        Err(SignatureError::Invalid)
    }
}
