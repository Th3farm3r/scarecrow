//! Helpers shared by the test files of this crate.

#![allow(dead_code)]

use ml_dsa::{EncodedSignature, EncodedVerifyingKey, MlDsa44, Signature, VerifyingKey};

/// Decodes a hex string. Panics on anything that is not hex.
pub fn hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "hex string has an odd length");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("valid hex"))
        .collect()
}

/// Returns the value of the named line in `vectors/crypto_vectors.txt`.
pub fn vector(name: &str) -> &'static str {
    include_str!("../vectors/crypto_vectors.txt")
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(' ')?;
            (key == name).then_some(value)
        })
        .unwrap_or_else(|| panic!("no vector named {name}"))
}

/// Verifies with RustCrypto `ml-dsa`, the second implementation that the
/// consensus library is cross-checked against. Malformed input gives `false`.
pub fn reference_verify(
    public_key: &[u8],
    message: &[u8],
    context: &[u8],
    signature: &[u8],
) -> bool {
    let Ok(public_key) = EncodedVerifyingKey::<MlDsa44>::try_from(public_key) else {
        return false;
    };
    let Ok(signature) = EncodedSignature::<MlDsa44>::try_from(signature) else {
        return false;
    };
    let Some(signature) = Signature::<MlDsa44>::decode(&signature) else {
        return false;
    };
    VerifyingKey::<MlDsa44>::decode(&public_key).verify_with_context(message, context, &signature)
}

/// The public key RustCrypto `ml-dsa` derives from a seed.
pub fn reference_public_key(seed: &[u8; 32]) -> Vec<u8> {
    use ml_dsa::Keypair;
    let signing_key = ml_dsa::SigningKey::<MlDsa44>::from_seed(&(*seed).into());
    signing_key.verifying_key().encode().to_vec()
}
