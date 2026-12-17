//! The signature wrapper: the scheme table, signing and verification.

mod common;

use sc_crypto::ml_dsa_87::SigningKey;
use sc_crypto::scheme::MAX_CONTEXT_LEN;
use sc_crypto::{SignatureError, scheme, verify};
use sc_primitives::constants::{
    ML_DSA_87_PUBLIC_KEY_LEN, ML_DSA_87_SIGNATURE_LEN, SCHEME_ID_ML_DSA_87, SCHEME_ID_TREASURY,
    TRANSACTION_SIGNATURE_CONTEXT,
};

const CONTEXT: &[u8] = TRANSACTION_SIGNATURE_CONTEXT;
const MESSAGE: &[u8] = b"a transfer of one wisp";

fn key() -> SigningKey {
    SigningKey::from_seed(&[42; 32]).unwrap()
}

#[test]
fn the_context_string_is_the_one_in_the_specification() {
    assert_eq!(CONTEXT, b"scarecrow/tx/v1");
}

#[test]
fn the_table_has_a_row_for_ml_dsa_87() {
    let row = scheme(SCHEME_ID_ML_DSA_87).unwrap();
    assert_eq!(row.id, 0x03);
    assert_eq!(row.name, "ML-DSA-87");
    assert_eq!(row.public_key_len, 2_592);
    assert_eq!(row.signature_len, 4_627);
}

#[test]
fn key_and_signature_have_the_lengths_in_the_table() {
    let key = key();
    assert_eq!(key.public_key().len(), ML_DSA_87_PUBLIC_KEY_LEN);
    assert_eq!(
        key.sign(MESSAGE, CONTEXT).unwrap().len(),
        ML_DSA_87_SIGNATURE_LEN
    );
}

#[test]
fn a_signature_verifies_for_its_key_message_and_context() {
    let key = key();
    let signature = key.sign(MESSAGE, CONTEXT).unwrap();
    assert_eq!(
        verify(
            SCHEME_ID_ML_DSA_87,
            &key.public_key(),
            MESSAGE,
            CONTEXT,
            &signature
        ),
        Ok(())
    );
}

#[test]
fn a_signature_with_the_wrong_context_string_fails() {
    let key = key();
    let signature = key.sign(MESSAGE, CONTEXT).unwrap();
    for wrong in [&b"scarecrow/tx/v2"[..], b"", b"scarecrow/tx/v1 "] {
        assert_eq!(
            verify(
                SCHEME_ID_ML_DSA_87,
                &key.public_key(),
                MESSAGE,
                wrong,
                &signature
            ),
            Err(SignatureError::Invalid)
        );
    }
    // And a signature made without a context does not pass as a transaction's.
    let bare = key.sign(MESSAGE, b"").unwrap();
    assert_eq!(
        verify(
            SCHEME_ID_ML_DSA_87,
            &key.public_key(),
            MESSAGE,
            CONTEXT,
            &bare
        ),
        Err(SignatureError::Invalid)
    );
}

#[test]
fn a_signature_for_another_message_fails() {
    let key = key();
    let signature = key.sign(MESSAGE, CONTEXT).unwrap();
    assert_eq!(
        verify(
            SCHEME_ID_ML_DSA_87,
            &key.public_key(),
            b"a transfer of two wisps",
            CONTEXT,
            &signature
        ),
        Err(SignatureError::Invalid)
    );
}

#[test]
fn a_signature_under_another_key_fails() {
    let signature = key().sign(MESSAGE, CONTEXT).unwrap();
    let other = SigningKey::from_seed(&[43; 32]).unwrap();
    assert_eq!(
        verify(
            SCHEME_ID_ML_DSA_87,
            &other.public_key(),
            MESSAGE,
            CONTEXT,
            &signature
        ),
        Err(SignatureError::Invalid)
    );
}

#[test]
fn an_unknown_scheme_is_rejected() {
    let key = key();
    let signature = key.sign(MESSAGE, CONTEXT).unwrap();
    for id in [0x01, 0x02, 0x7f, 0xff] {
        assert!(scheme(id).is_none());
        assert_eq!(
            verify(id, &key.public_key(), MESSAGE, CONTEXT, &signature),
            Err(SignatureError::UnknownScheme(id))
        );
    }
}

#[test]
fn the_treasury_scheme_has_no_signature_rule() {
    let key = key();
    let signature = key.sign(MESSAGE, CONTEXT).unwrap();
    assert!(scheme(SCHEME_ID_TREASURY).is_none());
    assert_eq!(
        verify(
            SCHEME_ID_TREASURY,
            &key.public_key(),
            MESSAGE,
            CONTEXT,
            &signature
        ),
        Err(SignatureError::UnknownScheme(0x00))
    );
}

#[test]
fn a_public_key_of_the_wrong_length_is_rejected() {
    let key = key();
    let signature = key.sign(MESSAGE, CONTEXT).unwrap();
    let mut public_key = key.public_key();
    public_key.pop();
    assert_eq!(
        verify(
            SCHEME_ID_ML_DSA_87,
            &public_key,
            MESSAGE,
            CONTEXT,
            &signature
        ),
        Err(SignatureError::WrongPublicKeyLength {
            expected: 2_592,
            actual: 2_591
        })
    );
}

#[test]
fn a_signature_of_the_wrong_length_is_rejected() {
    let key = key();
    let mut signature = key.sign(MESSAGE, CONTEXT).unwrap();
    signature.push(0);
    assert_eq!(
        verify(
            SCHEME_ID_ML_DSA_87,
            &key.public_key(),
            MESSAGE,
            CONTEXT,
            &signature
        ),
        Err(SignatureError::WrongSignatureLength {
            expected: 4_627,
            actual: 4_628
        })
    );
}

#[test]
fn a_context_longer_than_255_bytes_is_rejected() {
    let key = key();
    let longest = vec![b'c'; MAX_CONTEXT_LEN];
    let signature = key.sign(MESSAGE, &longest).unwrap();
    assert_eq!(
        verify(
            SCHEME_ID_ML_DSA_87,
            &key.public_key(),
            MESSAGE,
            &longest,
            &signature
        ),
        Ok(())
    );
    let too_long = vec![b'c'; MAX_CONTEXT_LEN + 1];
    assert!(key.sign(MESSAGE, &too_long).is_err());
    assert_eq!(
        verify(
            SCHEME_ID_ML_DSA_87,
            &key.public_key(),
            MESSAGE,
            &too_long,
            &signature
        ),
        Err(SignatureError::ContextTooLong(256))
    );
}

#[test]
fn signing_is_randomized_and_every_signature_verifies() {
    let key = key();
    let first = key.sign(MESSAGE, CONTEXT).unwrap();
    let second = key.sign(MESSAGE, CONTEXT).unwrap();
    assert_ne!(first, second);
    for signature in [first, second] {
        assert_eq!(
            verify(
                SCHEME_ID_ML_DSA_87,
                &key.public_key(),
                MESSAGE,
                CONTEXT,
                &signature
            ),
            Ok(())
        );
    }
}

#[test]
fn the_same_seed_gives_the_same_key() {
    assert_eq!(key().public_key(), key().public_key());
    assert_ne!(
        key().public_key(),
        SigningKey::from_seed(&[43; 32]).unwrap().public_key()
    );
}
