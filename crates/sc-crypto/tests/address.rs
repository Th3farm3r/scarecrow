//! Address derivation and Bech32m text, against independent fixed vectors.

mod common;

use common::{hex, vector};
use proptest::prelude::*;
use sc_crypto::ml_dsa_87::SigningKey;
use sc_crypto::{
    AddressError, address_from_public_key, decode_address, encode_address, treasury_address,
};
use sc_primitives::constants::{SCHEME_ID_ML_DSA_87, SCHEME_ID_TREASURY};
use sc_primitives::{Address, Network};

fn key_address() -> Address {
    let seed: [u8; 32] = hex(vector("KEY_SEED")).try_into().unwrap();
    let public_key = SigningKey::from_seed(&seed).unwrap().public_key();
    address_from_public_key(SCHEME_ID_ML_DSA_87, &public_key)
}

#[test]
fn treasury_address_matches_fixed_vector() {
    let treasury = treasury_address();
    assert_eq!(treasury.scheme_id, SCHEME_ID_TREASURY);
    assert_eq!(treasury.to_bytes().to_vec(), hex(vector("TREASURY_BYTES")));
    assert_eq!(
        encode_address(Network::Testnet, &treasury),
        vector("TREASURY_TESTNET")
    );
    assert_eq!(
        encode_address(Network::Mainnet, &treasury),
        vector("TREASURY_MAINNET")
    );
}

#[test]
fn address_of_a_public_key_matches_fixed_vector() {
    let address = key_address();
    assert_eq!(address.scheme_id, SCHEME_ID_ML_DSA_87);
    assert_eq!(
        address.to_bytes().to_vec(),
        hex(vector("KEY_ADDRESS_BYTES"))
    );
    assert_eq!(
        encode_address(Network::Testnet, &address),
        vector("KEY_ADDRESS_TESTNET")
    );
    assert_eq!(
        encode_address(Network::Mainnet, &address),
        vector("KEY_ADDRESS_MAINNET")
    );
}

#[test]
fn the_scheme_id_is_part_of_the_hash() {
    let public_key = [7u8; 2592];
    let one = address_from_public_key(1, &public_key);
    let two = address_from_public_key(2, &public_key);
    assert_ne!(one.key_hash, two.key_hash);
}

#[test]
fn fixed_vectors_decode_back_to_their_addresses() {
    assert_eq!(
        decode_address(Network::Testnet, vector("TREASURY_TESTNET")),
        Ok(treasury_address())
    );
    assert_eq!(
        decode_address(Network::Mainnet, vector("KEY_ADDRESS_MAINNET")),
        Ok(key_address())
    );
}

#[test]
fn an_address_of_another_network_is_rejected() {
    assert_eq!(
        decode_address(Network::Testnet, vector("TREASURY_MAINNET")),
        Err(AddressError::WrongPrefix)
    );
    assert_eq!(
        decode_address(Network::Mainnet, vector("TREASURY_TESTNET")),
        Err(AddressError::WrongPrefix)
    );
}

#[test]
fn an_upper_case_address_is_rejected() {
    let upper = vector("TREASURY_TESTNET").to_uppercase();
    assert_eq!(
        decode_address(Network::Testnet, &upper),
        Err(AddressError::NotCanonical)
    );
}

#[test]
fn a_changed_character_is_rejected() {
    let text = vector("KEY_ADDRESS_TESTNET");
    let at = text.len() - 10;
    let replacement = if &text[at..=at] == "q" { "p" } else { "q" };
    let changed = format!("{}{}{}", &text[..at], replacement, &text[at + 1..]);
    assert_eq!(
        decode_address(Network::Testnet, &changed),
        Err(AddressError::NotBech32m)
    );
}

#[test]
fn the_older_bech32_checksum_is_rejected() {
    let prefix = bech32::Hrp::parse("tscrw").unwrap();
    let text = bech32::encode::<bech32::Bech32>(prefix, &treasury_address().to_bytes()).unwrap();
    assert_eq!(
        decode_address(Network::Testnet, &text),
        Err(AddressError::NotBech32m)
    );
}

#[test]
fn data_of_the_wrong_length_is_rejected() {
    let prefix = bech32::Hrp::parse("tscrw").unwrap();
    for length in [0usize, 32, 34] {
        let text = bech32::encode::<bech32::Bech32m>(prefix, &vec![1u8; length]).unwrap();
        assert_eq!(
            decode_address(Network::Testnet, &text),
            Err(AddressError::WrongLength(length))
        );
    }
}

#[test]
fn text_that_is_not_bech32_at_all_is_rejected() {
    for text in ["", "tscrw", "tscrw1", "not an address", "tscrw1b"] {
        assert_eq!(
            decode_address(Network::Testnet, text),
            Err(AddressError::NotBech32m),
            "{text:?}"
        );
    }
}

proptest! {
    #[test]
    fn every_address_round_trips_through_text(scheme_id in any::<u8>(), key_hash in any::<[u8; 32]>()) {
        let address = Address { scheme_id, key_hash };
        for network in [Network::Testnet, Network::Mainnet] {
            let text = encode_address(network, &address);
            prop_assert_eq!(decode_address(network, &text), Ok(address));
        }
    }

    /// Decoding never panics, and whatever it accepts is the canonical text.
    #[test]
    fn decoding_arbitrary_text_is_safe_and_canonical(text in "\\PC{0,80}") {
        if let Ok(address) = decode_address(Network::Testnet, &text) {
            prop_assert_eq!(encode_address(Network::Testnet, &address), text);
        }
    }
}
