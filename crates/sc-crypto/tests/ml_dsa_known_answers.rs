//! ML-DSA-44 known-answer tests, and the cross-check between `aws-lc-rs` and
//! RustCrypto `ml-dsa`.
//!
//! Two libraries that disagree on one signature would split the chain, so
//! every vector here runs through both and both must give the expected answer.

mod common;

use common::{hex, reference_public_key, reference_verify};
use proptest::prelude::*;
use sc_crypto::ml_dsa_44::SigningKey;
use sc_crypto::verify;
use sc_primitives::constants::{SCHEME_ID_ML_DSA_44, TRANSACTION_SIGNATURE_CONTEXT};
use serde_json::Value;

/// Verifies with the consensus library, through the scheme table.
fn consensus_verify(public_key: &[u8], message: &[u8], context: &[u8], signature: &[u8]) -> bool {
    verify(SCHEME_ID_ML_DSA_44, public_key, message, context, signature).is_ok()
}

fn field<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name]
        .as_str()
        .unwrap_or_else(|| panic!("field {name} is missing"))
}

#[test]
fn key_generation_matches_the_nist_vectors_in_both_libraries() {
    let file: Value =
        serde_json::from_str(include_str!("vectors/acvp_ml_dsa_44_keygen.json")).unwrap();
    let tests = file["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 25);
    for test in tests {
        let seed: [u8; 32] = hex(field(test, "seed")).try_into().unwrap();
        let expected = hex(field(test, "pk"));
        let id = &test["tcId"];
        assert_eq!(
            SigningKey::from_seed(&seed).unwrap().public_key(),
            expected,
            "aws-lc-rs, test {id}"
        );
        assert_eq!(reference_public_key(&seed), expected, "ml-dsa, test {id}");
    }
}

#[test]
fn verification_matches_the_nist_vectors_in_both_libraries() {
    let file: Value =
        serde_json::from_str(include_str!("vectors/acvp_ml_dsa_44_sigver.json")).unwrap();
    let tests = file["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 15);
    let mut passing = 0;
    for test in tests {
        let public_key = hex(field(test, "pk"));
        let message = hex(field(test, "message"));
        let context = hex(field(test, "context"));
        let signature = hex(field(test, "signature"));
        let expected = test["testPassed"].as_bool().unwrap();
        let label = format!("test {} ({})", test["tcId"], field(test, "reason"));
        assert_eq!(
            consensus_verify(&public_key, &message, &context, &signature),
            expected,
            "aws-lc-rs, {label}"
        );
        assert_eq!(
            reference_verify(&public_key, &message, &context, &signature),
            expected,
            "ml-dsa, {label}"
        );
        passing += usize::from(expected);
    }
    // The file must exercise both outcomes.
    assert!(passing > 0 && passing < tests.len());
}

#[test]
fn verification_matches_the_wycheproof_vectors_in_both_libraries() {
    let file: Value =
        serde_json::from_str(include_str!("vectors/wycheproof_mldsa_44_verify_test.json")).unwrap();
    assert_eq!(file["algorithm"], "ML-DSA-44");
    let mut count = 0;
    let mut valid = 0;
    for group in file["testGroups"].as_array().unwrap() {
        let public_key = hex(field(group, "publicKey"));
        for test in group["tests"].as_array().unwrap() {
            let message = hex(field(test, "msg"));
            let signature = hex(field(test, "sig"));
            let context = test["ctx"].as_str().map(hex).unwrap_or_default();
            let expected = match field(test, "result") {
                "valid" => true,
                "invalid" => false,
                other => panic!("unexpected result {other}"),
            };
            let label = format!("test {} ({})", test["tcId"], field(test, "comment"));
            assert_eq!(
                consensus_verify(&public_key, &message, &context, &signature),
                expected,
                "aws-lc-rs, {label}"
            );
            assert_eq!(
                reference_verify(&public_key, &message, &context, &signature),
                expected,
                "ml-dsa, {label}"
            );
            count += 1;
            valid += usize::from(expected);
        }
    }
    assert_eq!(count, file["numberOfTests"].as_u64().unwrap() as usize);
    assert_eq!(count, 180);
    assert!(valid > 0 && valid < count);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Both libraries derive the same public key from any seed.
    #[test]
    fn both_libraries_agree_on_keys(seed in any::<[u8; 32]>()) {
        prop_assert_eq!(
            SigningKey::from_seed(&seed).unwrap().public_key(),
            reference_public_key(&seed)
        );
    }

    /// Both libraries accept a fresh signature, and agree on a damaged one.
    #[test]
    fn both_libraries_agree_on_signatures(
        seed in any::<[u8; 32]>(),
        message in proptest::collection::vec(any::<u8>(), 0..200),
        position in 0usize..2420,
        flip in 1u8..=255,
    ) {
        let key = SigningKey::from_seed(&seed).unwrap();
        let public_key = key.public_key();
        let context = TRANSACTION_SIGNATURE_CONTEXT;
        let mut signature = key.sign(&message, context).unwrap();
        prop_assert!(consensus_verify(&public_key, &message, context, &signature));
        prop_assert!(reference_verify(&public_key, &message, context, &signature));

        signature[position] ^= flip;
        let consensus = consensus_verify(&public_key, &message, context, &signature);
        let reference = reference_verify(&public_key, &message, context, &signature);
        prop_assert_eq!(consensus, reference, "damaged at byte {}", position);
    }
}
