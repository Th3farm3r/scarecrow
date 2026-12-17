//! The recovery phrase and the keys derived from it, against vectors
//! computed independently: the phrases are BIP39's published vectors, the
//! key seeds come from Python's own HMAC and SHA3-256, and the keys are
//! checked against RustCrypto's ML-DSA as well as the wallet's library.

use ml_dsa::{Keypair, MlDsa87};
use sc_wallet::keys::{key_seed, signing_key, wallet_key};
use sc_wallet::phrase::{Entropy, PhraseError, from_phrase, to_phrase};
use serde_json::Value;

fn vectors() -> Vec<Value> {
    let text = include_str!("vectors/recovery.json");
    let json: Value = serde_json::from_str(text).unwrap();
    json["vectors"].as_array().unwrap().clone()
}

fn entropy_of(vector: &Value) -> Entropy {
    let bytes = hex::decode(vector["entropy"].as_str().unwrap()).unwrap();
    Entropy::from_bytes(bytes.try_into().unwrap())
}

#[test]
fn the_phrase_of_each_entropy_matches_bip39_s_vectors() {
    let vectors = vectors();
    assert_eq!(vectors.len(), 8);
    for vector in &vectors {
        let phrase = to_phrase(&entropy_of(vector));
        assert_eq!(phrase.as_str(), vector["phrase"].as_str().unwrap());
    }
}

#[test]
fn each_phrase_gives_back_its_entropy() {
    for vector in vectors() {
        let entropy = from_phrase(vector["phrase"].as_str().unwrap()).unwrap();
        assert_eq!(entropy.as_bytes(), entropy_of(&vector).as_bytes());
    }
}

#[test]
fn the_key_seeds_match_the_independent_vectors() {
    for vector in vectors() {
        let entropy = entropy_of(&vector);
        for seed in vector["seeds"].as_array().unwrap() {
            let index = u32::try_from(seed["index"].as_u64().unwrap()).unwrap();
            assert_eq!(
                hex::encode(key_seed(&entropy, index).as_ref()),
                seed["seed"].as_str().unwrap(),
                "index {index}"
            );
        }
    }
}

#[test]
fn both_ml_dsa_libraries_make_the_same_key_from_each_seed() {
    for vector in vectors() {
        let entropy = entropy_of(&vector);
        for index in [0u32, 1, 4_294_967_295] {
            let seed = key_seed(&entropy, index);
            let ours = signing_key(&entropy, index).public_key();
            let theirs = ml_dsa::SigningKey::<MlDsa87>::from_seed(&(*seed).into())
                .verifying_key()
                .encode()
                .to_vec();
            assert_eq!(ours, theirs);
        }
    }
}

#[test]
fn a_restored_wallet_derives_the_same_addresses() {
    let entropy = Entropy::generate().unwrap();
    let phrase = to_phrase(&entropy);
    let restored = from_phrase(&phrase).unwrap();
    for index in 0..5 {
        assert_eq!(
            wallet_key(&entropy, index).address,
            wallet_key(&restored, index).address
        );
    }
    // Different numbers give different addresses.
    assert_ne!(
        wallet_key(&entropy, 0).address,
        wallet_key(&entropy, 1).address
    );
}

#[test]
fn case_and_spacing_do_not_matter() {
    let vector = &vectors()[4];
    let phrase = vector["phrase"].as_str().unwrap();
    let shouted = format!("  {}\n", phrase.to_uppercase().replace(' ', "   "));
    assert_eq!(
        from_phrase(&shouted).unwrap().as_bytes(),
        entropy_of(vector).as_bytes()
    );
}

#[test]
fn a_wrong_phrase_is_refused_with_the_reason() {
    let vector = &vectors()[4];
    let words: Vec<&str> = vector["phrase"].as_str().unwrap().split(' ').collect();

    assert_eq!(
        from_phrase(&words[..23].join(" ")).unwrap_err(),
        PhraseError::WrongLength(23)
    );
    let mut unknown = words.clone();
    unknown[3] = "scarecrow";
    assert_eq!(
        from_phrase(&unknown.join(" ")).unwrap_err(),
        PhraseError::UnknownWord("scarecrow".to_string())
    );
    let mut swapped = words.clone();
    swapped.swap(0, 1);
    assert_eq!(
        from_phrase(&swapped.join(" ")).unwrap_err(),
        PhraseError::BadChecksum
    );
}

#[test]
fn new_entropy_differs_each_time() {
    let first = Entropy::generate().unwrap();
    let second = Entropy::generate().unwrap();
    assert_ne!(first.as_bytes(), second.as_bytes());
}
