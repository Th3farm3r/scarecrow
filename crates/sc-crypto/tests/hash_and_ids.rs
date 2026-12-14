//! SHA3-256 known answers and the IDs of the golden structures.

mod common;

use common::{hex, vector};
use sc_crypto::hash::sha3_256_of_parts;
use sc_crypto::{block_candidate_id, block_id, sha3_256, share_id, transaction_id};
use sc_primitives::{Block, BlockCandidate, ShareHeader, Transaction, decode};

/// Returns the bytes of a golden structure from the vectors of `sc-primitives`.
fn golden(name: &str) -> Vec<u8> {
    let line = include_str!("../../sc-primitives/tests/vectors/borsh_golden.txt")
        .lines()
        .find(|line| line.split(' ').next() == Some(name))
        .unwrap_or_else(|| panic!("no golden vector named {name}"));
    hex(line.split(' ').nth(2).unwrap())
}

#[test]
fn sha3_256_matches_the_fips_202_answers() {
    // The two standard known answers for SHA3-256.
    assert_eq!(
        sha3_256(b"").to_string(),
        "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a"
    );
    assert_eq!(
        sha3_256(b"abc").to_string(),
        "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"
    );
}

#[test]
fn hashing_parts_equals_hashing_their_concatenation() {
    assert_eq!(sha3_256_of_parts(&[b"a", b"", b"bc"]), sha3_256(b"abc"));
    assert_eq!(sha3_256_of_parts(&[]), sha3_256(b""));
}

#[test]
fn transaction_id_matches_fixed_vector() {
    let transaction: Transaction = decode(&golden("TRANSACTION")).unwrap();
    assert_eq!(
        transaction_id(&transaction).to_string(),
        vector("TRANSACTION_ID")
    );
}

#[test]
fn transaction_id_covers_the_signature() {
    let mut transaction: Transaction = decode(&golden("TRANSACTION")).unwrap();
    let before = transaction_id(&transaction);
    transaction.signature[0] ^= 1;
    assert_ne!(transaction_id(&transaction), before);
}

#[test]
fn share_id_matches_fixed_vector() {
    let share_header: ShareHeader = decode(&golden("SHARE_HEADER")).unwrap();
    assert_eq!(share_id(&share_header).to_string(), vector("SHARE_ID"));
}

#[test]
fn block_candidate_id_matches_fixed_vector() {
    let candidate: BlockCandidate = decode(&golden("BLOCK_CANDIDATE")).unwrap();
    assert_eq!(
        block_candidate_id(&candidate).to_string(),
        vector("BLOCK_CANDIDATE_ID")
    );
}

#[test]
fn block_id_is_the_id_of_its_share_header() {
    let block: Block = decode(&golden("BLOCK")).unwrap();
    assert_eq!(block_id(&block), share_id(&block.share_header));
    assert_eq!(block_id(&block).to_string(), vector("SHARE_ID"));
}
