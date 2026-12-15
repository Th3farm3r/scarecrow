//! SLH-DSA-SHA2-128s against NIST's ACVP vectors.

use serde_json::Value;
use slh_dsa::{Sha2_128s, Signature, SigningKey, VerifyingKey};

fn tests(json: &str) -> Vec<Value> {
    let file: Value = serde_json::from_str(json).unwrap();
    file["testGroups"][0]["tests"].as_array().unwrap().clone()
}

fn bytes(test: &Value, field: &str) -> Vec<u8> {
    hex::decode(test[field].as_str().unwrap()).unwrap()
}

#[test]
fn key_generation_matches_the_nist_vectors() {
    let tests = tests(include_str!("vectors/acvp_slh_dsa_sha2_128s_keygen.json"));
    assert_eq!(tests.len(), 10);
    for test in tests {
        let key = SigningKey::<Sha2_128s>::slh_keygen_internal(
            &bytes(&test, "skSeed"),
            &bytes(&test, "skPrf"),
            &bytes(&test, "pkSeed"),
        );
        assert_eq!(key.to_vec(), bytes(&test, "sk"));
        let public: &VerifyingKey<Sha2_128s> = key.as_ref();
        assert_eq!(public.to_vec(), bytes(&test, "pk"));
    }
}

#[test]
fn signing_and_verification_match_the_nist_vectors() {
    let tests = tests(include_str!("vectors/acvp_slh_dsa_sha2_128s_sigver.json"));
    assert_eq!(tests.len(), 14);
    let mut valid = 0;
    for test in tests {
        let (message, context) = (bytes(&test, "message"), bytes(&test, "context"));
        let given = bytes(&test, "signature");
        let key = VerifyingKey::<Sha2_128s>::try_from(bytes(&test, "pk").as_slice()).unwrap();
        let verified = Signature::try_from(given.as_slice()).is_ok_and(|signature| {
            key.try_verify_with_context(&message, &context, &signature)
                .is_ok()
        });
        let expected = test["testPassed"].as_bool().unwrap();
        assert_eq!(verified, expected, "test {}", test["tcId"]);
        if expected {
            valid += 1;
            // The same key and randomness make the same signature.
            let key = SigningKey::<Sha2_128s>::try_from(bytes(&test, "sk").as_slice()).unwrap();
            let randomness = bytes(&test, "additionalRandomness");
            let signature = key
                .try_sign_with_context(&message, &context, Some(&randomness))
                .unwrap();
            assert_eq!(signature.to_vec(), given, "test {}", test["tcId"]);
        }
    }
    assert_eq!(valid, 2);
}
