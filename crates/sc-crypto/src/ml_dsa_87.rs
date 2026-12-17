//! ML-DSA-87 (FIPS 204), from `aws-lc-rs`.
//!
//! This file is the only place that names the signature library. Context
//! strings sit behind the library's `unstable` feature, so the workspace pins
//! its exact version.

use std::fmt;

use aws_lc_rs::signature::{
    KeyPair, ML_DSA_87, ML_DSA_87_SIGNING, ParsedPublicKey, PqdsaKeyPair, PqdsaVerifier,
};
use sc_primitives::constants::ML_DSA_87_SIGNATURE_LEN;

/// Bytes in the seed an ML-DSA-87 key is generated from.
pub const SEED_LEN: usize = 32;

/// Returns whether `signature` is a valid ML-DSA-87 signature of `message`
/// under `public_key`, bound to `context`.
///
/// Any malformed input gives `false`. Callers go through
/// [`crate::scheme::verify`], which checks lengths first.
pub(crate) fn verify(public_key: &[u8], message: &[u8], context: &[u8], signature: &[u8]) -> bool {
    let Ok(parsed) = ParsedPublicKey::new(&ML_DSA_87, public_key) else {
        return false;
    };
    let Ok(verifier) = PqdsaVerifier::new(&parsed) else {
        return false;
    };
    verifier
        .verify_with_context(message, context, signature)
        .is_ok()
}

/// The library refused to build a key or to sign.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyError;

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the signature library rejected the key or the request")
    }
}

impl std::error::Error for KeyError {}

/// An ML-DSA-87 signing key.
///
/// It does not implement `Debug`, so a key cannot reach a log by accident.
pub struct SigningKey {
    key_pair: PqdsaKeyPair,
}

impl SigningKey {
    /// Builds the key that FIPS 204 key generation derives from `seed`.
    pub fn from_seed(seed: &[u8; SEED_LEN]) -> Result<SigningKey, KeyError> {
        let key_pair = PqdsaKeyPair::from_seed(&ML_DSA_87_SIGNING, seed).map_err(|_| KeyError)?;
        Ok(SigningKey { key_pair })
    }

    /// The 2,592-byte public key.
    pub fn public_key(&self) -> Vec<u8> {
        self.key_pair.public_key().as_ref().to_vec()
    }

    /// Signs `message`, bound to `context`.
    ///
    /// Signing is randomized, so two signatures of one message differ.
    pub fn sign(&self, message: &[u8], context: &[u8]) -> Result<Vec<u8>, KeyError> {
        let mut signature = vec![0; ML_DSA_87_SIGNATURE_LEN];
        let length = self
            .key_pair
            .sign_with_context(message, context, &mut signature)
            .map_err(|_| KeyError)?;
        signature.truncate(length);
        Ok(signature)
    }
}
