//! The keys of a wallet.
//!
//! The key for address number *i* comes from ML-DSA-44 key generation with
//! a 32-byte seed: HKDF-SHA3-256 with the wallet's entropy as input key
//! material, `scarecrow/wallet/v1` as salt, and *i* as a 4-byte
//! little-endian integer as info.

use hkdf::SimpleHkdf;
use sc_crypto::address_from_public_key;
use sc_crypto::ml_dsa_44::SigningKey;
use sc_primitives::Address;
use sc_primitives::constants::SCHEME_ID_ML_DSA_44;
use sha3::Sha3_256;
use zeroize::Zeroizing;

use crate::phrase::Entropy;

/// The HKDF salt.
pub const WALLET_SALT: &[u8] = b"scarecrow/wallet/v1";

/// The seed of the key for address number `index`.
///
/// `SimpleHkdf` is RFC 5869 HKDF over the HMAC that works with any hash; the
/// output equals HKDF with the usual HMAC, as the vectors show.
pub fn key_seed(entropy: &Entropy, index: u32) -> Zeroizing<[u8; 32]> {
    let hkdf = SimpleHkdf::<Sha3_256>::new(Some(WALLET_SALT), entropy.as_bytes());
    let mut seed = Zeroizing::new([0u8; 32]);
    hkdf.expand(&index.to_le_bytes(), seed.as_mut())
        .expect("32 bytes is within HKDF's output limit");
    seed
}

/// The signing key for address number `index`.
pub fn signing_key(entropy: &Entropy, index: u32) -> SigningKey {
    SigningKey::from_seed(&key_seed(entropy, index)).expect("ML-DSA-44 accepts any 32-byte seed")
}

/// Address number `index`, with its key.
pub struct WalletKey {
    /// The address's number in the wallet.
    pub index: u32,
    /// The address.
    pub address: Address,
    /// Its public key.
    pub public_key: Vec<u8>,
    /// Its signing key.
    pub signing_key: SigningKey,
}

/// Address number `index` and its keys.
pub fn wallet_key(entropy: &Entropy, index: u32) -> WalletKey {
    let signing_key = signing_key(entropy, index);
    let public_key = signing_key.public_key();
    WalletKey {
        index,
        address: address_from_public_key(SCHEME_ID_ML_DSA_44, &public_key),
        public_key,
        signing_key,
    }
}
