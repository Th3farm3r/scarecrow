//! Encoding tests: fixed vectors, round trips and malformed input.

use proptest::collection::vec;
use proptest::option;
use proptest::prelude::*;
use sc_primitives::constants::{MAX_TRANSACTION_SIZE, MAX_UNCLES};
use sc_primitives::{
    Address, AuthRecord, Block, BlockCandidate, Hash256, Share, ShareHeader, Transaction,
    TransactionBody, Uncles, Wisps, decode, encode,
};

// --- Fixed vectors ----------------------------------------------------------

/// Returns the bytes of the named vector in `vectors/borsh_golden.txt`.
fn golden(name: &str) -> Vec<u8> {
    let line = include_str!("vectors/borsh_golden.txt")
        .lines()
        .find(|line| line.split(' ').next() == Some(name))
        .unwrap_or_else(|| panic!("no golden vector named {name}"));
    let mut fields = line.split(' ').skip(1);
    let length: usize = fields.next().unwrap().parse().unwrap();
    let hex = fields.next().unwrap();
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    assert_eq!(bytes.len(), length);
    bytes
}

fn address_a() -> Address {
    Address {
        scheme_id: 1,
        key_hash: std::array::from_fn(|i| i as u8),
    }
}

fn address_b() -> Address {
    Address {
        scheme_id: 1,
        key_hash: std::array::from_fn(|i| 32 + i as u8),
    }
}

fn sample_transaction() -> Transaction {
    Transaction {
        body: TransactionBody {
            version: 1,
            chain_id: 2,
            scheme_id: 1,
            sender: address_a(),
            nonce: 5,
            recipient: address_b(),
            amount: 1_000,
            fee: 300_000,
            public_key: None,
        },
        signature: vec![1, 2, 3, 4],
    }
}

fn sample_share_header() -> ShareHeader {
    ShareHeader {
        version: 1,
        chain_id: 2,
        share_height: 10,
        prev_share: Hash256([0x11; 32]),
        uncles: Uncles::new(vec![Hash256([0x22; 32]), Hash256([0x33; 32])]).unwrap(),
        miner: address_a(),
        share_difficulty: 5_000,
        timestamp: 1_800_000_000,
        block_commitment: Hash256([0x44; 32]),
        nonce: 0xdead_beef,
    }
}

fn sample_candidate() -> BlockCandidate {
    BlockCandidate {
        height: 3,
        prev_block: Hash256([0x55; 32]),
        tx_root: Hash256([0x66; 32]),
        state_root: Hash256([0x77; 32]),
        block_difficulty: 60_000,
    }
}

/// Checks a value against its golden bytes in both directions.
fn assert_golden<T>(name: &str, value: &T)
where
    T: borsh::BorshSerialize + borsh::BorshDeserialize + PartialEq + std::fmt::Debug,
{
    let bytes = golden(name);
    assert_eq!(encode(value), bytes, "{name} encodes to the golden bytes");
    assert_eq!(
        &decode::<T>(&bytes).unwrap(),
        value,
        "{name} decodes from them"
    );
}

#[test]
fn address_matches_golden_vector() {
    assert_golden("ADDRESS_A", &address_a());
    assert_eq!(address_a().to_bytes().to_vec(), golden("ADDRESS_A"));
    assert_eq!(Address::from_bytes(address_a().to_bytes()), address_a());
}

#[test]
fn balance_matches_golden_vector() {
    let balance: Wisps = 123_456_789;
    assert_golden("BALANCE", &balance);
}

#[test]
fn auth_record_matches_golden_vectors() {
    let with_key = AuthRecord {
        nonce: 7,
        public_key: Some(vec![0xAA, 0xBB, 0xCC]),
    };
    assert_golden("AUTH_RECORD_WITH_KEY", &with_key);
    assert_golden("AUTH_RECORD_EMPTY", &AuthRecord::default());
}

#[test]
fn transaction_matches_golden_vectors() {
    let transaction = sample_transaction();
    assert_golden("TRANSACTION_BODY", &transaction.body);
    assert_golden("TRANSACTION", &transaction);
}

#[test]
fn signing_bytes_are_the_body_without_the_signature() {
    let transaction = sample_transaction();
    assert_eq!(transaction.signing_bytes(), golden("TRANSACTION_BODY"));
    let encoded = encode(&transaction);
    assert!(encoded.starts_with(&transaction.signing_bytes()));
    assert_eq!(transaction.encoded_len(), encoded.len());
}

#[test]
fn share_header_matches_golden_vector() {
    assert_golden("SHARE_HEADER", &sample_share_header());
}

#[test]
fn block_candidate_matches_golden_vector() {
    assert_golden("BLOCK_CANDIDATE", &sample_candidate());
}

#[test]
fn block_matches_golden_vector() {
    let block = Block {
        share_header: sample_share_header(),
        candidate: sample_candidate(),
        transactions: vec![sample_transaction()],
    };
    assert_golden("BLOCK", &block);
}

#[test]
fn a_share_is_its_header_followed_by_its_candidate() {
    let share = Share {
        header: sample_share_header(),
        candidate: sample_candidate(),
    };
    let mut expected = golden("SHARE_HEADER");
    expected.extend(golden("BLOCK_CANDIDATE"));
    assert_eq!(encode(&share), expected);
    assert_eq!(decode::<Share>(&expected).unwrap(), share);

    // A block with no transactions is the same bytes and an empty list.
    let block = Block {
        share_header: sample_share_header(),
        candidate: sample_candidate(),
        transactions: Vec::new(),
    };
    expected.extend([0, 0, 0, 0]);
    assert_eq!(encode(&block), expected);
}

// --- Malformed input ----------------------------------------------------------

#[test]
fn trailing_bytes_are_rejected() {
    for name in [
        "ADDRESS_A",
        "AUTH_RECORD_WITH_KEY",
        "TRANSACTION",
        "SHARE_HEADER",
        "BLOCK_CANDIDATE",
        "BLOCK",
    ] {
        let mut bytes = golden(name);
        bytes.push(0);
        let rejected = match name {
            "ADDRESS_A" => decode::<Address>(&bytes).is_err(),
            "AUTH_RECORD_WITH_KEY" => decode::<AuthRecord>(&bytes).is_err(),
            "TRANSACTION" => decode::<Transaction>(&bytes).is_err(),
            "SHARE_HEADER" => decode::<ShareHeader>(&bytes).is_err(),
            "BLOCK_CANDIDATE" => decode::<BlockCandidate>(&bytes).is_err(),
            _ => decode::<Block>(&bytes).is_err(),
        };
        assert!(rejected, "{name} with a trailing byte is rejected");
    }
}

#[test]
fn every_truncation_is_rejected() {
    let bytes = golden("BLOCK");
    for length in 0..bytes.len() {
        assert!(
            decode::<Block>(&bytes[..length]).is_err(),
            "a block cut to {length} bytes is rejected"
        );
    }
    let bytes = golden("TRANSACTION");
    for length in 0..bytes.len() {
        assert!(decode::<Transaction>(&bytes[..length]).is_err());
    }
    let bytes = golden("SHARE_HEADER");
    for length in 0..bytes.len() {
        assert!(decode::<ShareHeader>(&bytes[..length]).is_err());
    }
}

#[test]
fn an_option_tag_other_than_0_or_1_is_rejected() {
    // In AUTH_RECORD_EMPTY the option tag of `public_key` is the last byte.
    let mut bytes = golden("AUTH_RECORD_EMPTY");
    *bytes.last_mut().unwrap() = 2;
    assert!(decode::<AuthRecord>(&bytes).is_err());
}

#[test]
fn a_length_prefix_longer_than_the_input_is_rejected() {
    // The signature length is the four bytes before the last four.
    let mut bytes = golden("TRANSACTION");
    let at = bytes.len() - 8;
    bytes[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode::<Transaction>(&bytes).is_err());
}

#[test]
fn more_than_three_uncles_cannot_be_built() {
    let ids = vec![Hash256::ZERO; MAX_UNCLES + 1];
    assert!(Uncles::new(ids).is_none());
    assert!(Uncles::new(vec![Hash256::ZERO; MAX_UNCLES]).is_some());
}

#[test]
fn more_than_three_uncles_are_rejected_when_decoding() {
    // Hand-build a header with four uncles. Uncles follow version (1 byte),
    // chain_id (4), share_height (8) and prev_share (32).
    let good = golden("SHARE_HEADER");
    let count_at = 1 + 4 + 8 + 32;
    let mut bytes = good[..count_at].to_vec();
    bytes.extend_from_slice(&4u32.to_le_bytes());
    bytes.extend_from_slice(&[0x22; 32 * 4]);
    bytes.extend_from_slice(&good[count_at + 4 + 32 * 2..]);
    assert!(decode::<ShareHeader>(&bytes).is_err());
}

#[test]
fn a_transaction_at_the_size_limit_decodes_and_one_byte_more_does_not() {
    let mut transaction = sample_transaction();
    let overhead = transaction.encoded_len() - transaction.signature.len();

    transaction.signature = vec![0; MAX_TRANSACTION_SIZE - overhead];
    let bytes = encode(&transaction);
    assert_eq!(bytes.len(), MAX_TRANSACTION_SIZE);
    assert_eq!(decode::<Transaction>(&bytes).unwrap(), transaction);

    transaction.signature.push(0);
    let bytes = encode(&transaction);
    assert_eq!(bytes.len(), MAX_TRANSACTION_SIZE + 1);
    assert!(decode::<Transaction>(&bytes).is_err());
}

#[test]
fn an_oversized_transaction_is_rejected_inside_a_block() {
    let mut transaction = sample_transaction();
    transaction.signature = vec![0; MAX_TRANSACTION_SIZE];
    let block = Block {
        share_header: sample_share_header(),
        candidate: sample_candidate(),
        transactions: vec![transaction],
    };
    assert!(decode::<Block>(&encode(&block)).is_err());
}

// --- Round trips --------------------------------------------------------------

fn hash256() -> impl Strategy<Value = Hash256> {
    any::<[u8; 32]>().prop_map(Hash256)
}

fn address() -> impl Strategy<Value = Address> {
    (any::<u8>(), any::<[u8; 32]>()).prop_map(|(scheme_id, key_hash)| Address {
        scheme_id,
        key_hash,
    })
}

fn auth_record() -> impl Strategy<Value = AuthRecord> {
    (any::<u64>(), option::of(vec(any::<u8>(), 0..1400)))
        .prop_map(|(nonce, public_key)| AuthRecord { nonce, public_key })
}

/// Transactions of every shape that fits the size limit.
fn transaction() -> impl Strategy<Value = Transaction> {
    (
        (any::<u8>(), any::<u32>(), any::<u8>(), address()),
        (any::<u64>(), address(), any::<u64>(), any::<u64>()),
        option::of(vec(any::<u8>(), 0..1400)),
        vec(any::<u8>(), 0..2500),
    )
        .prop_map(
            |(
                (version, chain_id, scheme_id, sender),
                (nonce, recipient, amount, fee),
                public_key,
                signature,
            )| {
                Transaction {
                    body: TransactionBody {
                        version,
                        chain_id,
                        scheme_id,
                        sender,
                        nonce,
                        recipient,
                        amount,
                        fee,
                        public_key,
                    },
                    signature,
                }
            },
        )
}

fn share_header() -> impl Strategy<Value = ShareHeader> {
    (
        (any::<u8>(), any::<u32>(), any::<u64>(), hash256()),
        vec(hash256(), 0..=MAX_UNCLES),
        (
            address(),
            any::<u128>(),
            any::<u64>(),
            hash256(),
            any::<u64>(),
        ),
    )
        .prop_map(
            |(
                (version, chain_id, share_height, prev_share),
                uncles,
                (miner, share_difficulty, timestamp, block_commitment, nonce),
            )| ShareHeader {
                version,
                chain_id,
                share_height,
                prev_share,
                uncles: Uncles::new(uncles).unwrap(),
                miner,
                share_difficulty,
                timestamp,
                block_commitment,
                nonce,
            },
        )
}

fn candidate() -> impl Strategy<Value = BlockCandidate> {
    (any::<u64>(), hash256(), hash256(), hash256(), any::<u128>()).prop_map(
        |(height, prev_block, tx_root, state_root, block_difficulty)| BlockCandidate {
            height,
            prev_block,
            tx_root,
            state_root,
            block_difficulty,
        },
    )
}

fn block() -> impl Strategy<Value = Block> {
    (share_header(), candidate(), vec(transaction(), 0..4)).prop_map(
        |(share_header, candidate, transactions)| Block {
            share_header,
            candidate,
            transactions,
        },
    )
}

proptest! {
    #[test]
    fn address_round_trips(value in address()) {
        prop_assert_eq!(decode::<Address>(&encode(&value)).unwrap(), value);
        prop_assert_eq!(Address::from_bytes(value.to_bytes()), value);
        prop_assert_eq!(encode(&value), value.to_bytes().to_vec());
    }

    #[test]
    fn auth_record_round_trips(value in auth_record()) {
        prop_assert_eq!(decode::<AuthRecord>(&encode(&value)).unwrap(), value);
    }

    #[test]
    fn transaction_round_trips(value in transaction()) {
        prop_assert_eq!(decode::<Transaction>(&encode(&value)).unwrap(), value);
    }

    #[test]
    fn share_header_round_trips(value in share_header()) {
        prop_assert_eq!(decode::<ShareHeader>(&encode(&value)).unwrap(), value);
    }

    #[test]
    fn share_round_trips(header in share_header(), candidate in candidate()) {
        let value = Share { header, candidate };
        prop_assert_eq!(decode::<Share>(&encode(&value)).unwrap(), value);
    }

    #[test]
    fn block_candidate_round_trips(value in candidate()) {
        prop_assert_eq!(decode::<BlockCandidate>(&encode(&value)).unwrap(), value);
    }

    #[test]
    fn block_round_trips(value in block()) {
        prop_assert_eq!(decode::<Block>(&encode(&value)).unwrap(), value);
    }

    /// Decoding arbitrary bytes never panics, and anything it accepts
    /// encodes back to the same bytes, so there is one encoding per value.
    #[test]
    fn decoding_is_canonical(bytes in vec(any::<u8>(), 0..600)) {
        if let Ok(value) = decode::<Transaction>(&bytes) {
            prop_assert_eq!(encode(&value), bytes.clone());
        }
        if let Ok(value) = decode::<ShareHeader>(&bytes) {
            prop_assert_eq!(encode(&value), bytes.clone());
        }
        if let Ok(value) = decode::<AuthRecord>(&bytes) {
            prop_assert_eq!(encode(&value), bytes.clone());
        }
        if let Ok(value) = decode::<Block>(&bytes) {
            prop_assert_eq!(encode(&value), bytes);
        }
    }
}
