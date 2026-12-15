//! Release signatures: SLH-DSA-SHA2-128s (FIPS 205) over a `SHA256SUMS`
//! file.
//!
//! SLH-DSA rests on its hash function alone, so a release signature stays
//! good even if the lattice problem behind the chain's ML-DSA signatures
//! falls. Every signature covers the context string [`CONTEXT`], so one made
//! for anything else never passes for a release.
//!
//! - The public key file is the 32-byte key as 64 hex digits.
//! - The signature file is the 7,856 bytes of the signature, as FIPS 205
//!   writes them.
//! - The secret key file is encrypted under a passphrase, as the wallet's
//!   key file is.

#![forbid(unsafe_code)]

use std::fmt;

use getrandom::SysRng;
use getrandom::rand_core::UnwrapErr;
use sc_wallet::keyfile::{
    ARGON2_LANES, ARGON2_MEMORY_KIB, ARGON2_PASSES, KeyFileError, open_secret, seal_secret,
};
use slh_dsa::{Sha2_128s, Signature};
use zeroize::Zeroizing;

/// The context string of every release signature.
pub const CONTEXT: &[u8] = b"scarecrow/release/v1";

/// The first bytes of a secret key file.
pub const MAGIC: [u8; 8] = *b"SCRELKEY";

/// Why a key or signature was refused.
#[derive(Debug)]
pub enum ReleaseError {
    /// The secret key file could not be opened.
    KeyFile(KeyFileError),
    /// The public key is not 64 hex digits that make a key.
    NotAPublicKey,
    /// The system gave no random numbers.
    NoRandomness,
    /// The signature is not one of this key over this file.
    BadSignature,
}

impl fmt::Display for ReleaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReleaseError::KeyFile(error) => write!(f, "{error}"),
            ReleaseError::NotAPublicKey => write!(f, "this is not a release public key"),
            ReleaseError::NoRandomness => write!(f, "the system gave no random numbers"),
            ReleaseError::BadSignature => write!(
                f,
                "BAD SIGNATURE: this key did not sign this file. Do not use the release"
            ),
        }
    }
}

impl std::error::Error for ReleaseError {}

/// The secret key that signs releases.
pub struct ReleaseKey(slh_dsa::SigningKey<Sha2_128s>);

impl ReleaseKey {
    /// A new key from the system's random source. It stops the program if
    /// the system gives no random numbers, which leaves no key behind.
    pub fn generate() -> ReleaseKey {
        ReleaseKey(slh_dsa::SigningKey::new(&mut UnwrapErr(SysRng)))
    }

    /// The key file's bytes, encrypted under the passphrase.
    pub fn seal(&self, passphrase: &str) -> Result<Vec<u8>, ReleaseError> {
        let secret = Zeroizing::new(self.0.to_vec());
        seal_secret(
            MAGIC,
            &secret,
            passphrase,
            ARGON2_MEMORY_KIB,
            ARGON2_PASSES,
            ARGON2_LANES,
        )
        .map_err(ReleaseError::KeyFile)
    }

    /// The key in a key file.
    pub fn open(bytes: &[u8], passphrase: &str) -> Result<ReleaseKey, ReleaseError> {
        let secret = open_secret(MAGIC, bytes, passphrase).map_err(ReleaseError::KeyFile)?;
        slh_dsa::SigningKey::try_from(secret.as_slice())
            .map(ReleaseKey)
            .map_err(|_| ReleaseError::KeyFile(KeyFileError::NotAKeyFile))
    }

    /// The public key, as its file holds it.
    pub fn public_key(&self) -> String {
        let key: &slh_dsa::VerifyingKey<Sha2_128s> = self.0.as_ref();
        hex::encode(key.to_bytes())
    }

    /// Signs a file's bytes, and checks the signature before giving it out.
    pub fn sign(&self, message: &[u8]) -> Result<Vec<u8>, ReleaseError> {
        let mut randomness = [0u8; 16];
        getrandom::fill(&mut randomness).map_err(|_| ReleaseError::NoRandomness)?;
        let signature = self
            .0
            .try_sign_with_context(message, CONTEXT, Some(&randomness))
            .expect("the context string is under 256 bytes")
            .to_vec();
        verify(&self.public_key(), message, &signature)?;
        Ok(signature)
    }
}

/// Checks a release signature. `public_key` is the public key file's text.
pub fn verify(public_key: &str, message: &[u8], signature: &[u8]) -> Result<(), ReleaseError> {
    let key = hex::decode(public_key.trim()).map_err(|_| ReleaseError::NotAPublicKey)?;
    let key = slh_dsa::VerifyingKey::<Sha2_128s>::try_from(key.as_slice())
        .map_err(|_| ReleaseError::NotAPublicKey)?;
    let signature =
        Signature::<Sha2_128s>::try_from(signature).map_err(|_| ReleaseError::BadSignature)?;
    key.try_verify_with_context(message, CONTEXT, &signature)
        .map_err(|_| ReleaseError::BadSignature)
}
