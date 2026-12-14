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

// --- Merkle roots -------------------------------------------------------------

/// Entry i of the Merkle vectors is the hash of the one byte i.
fn merkle_entries(count: u8) -> Vec<sc_primitives::Hash256> {
    (0..count).map(|i| sha3_256(&[i])).collect()
}

#[test]
fn merkle_root_matches_the_rfc_6962_vectors() {
    for count in [0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 100] {
        assert_eq!(
            sc_crypto::merkle_root(&merkle_entries(count)).to_string(),
            vector(&format!("MERKLE_ROOT_{count}")),
            "{count} entries"
        );
    }
}

#[test]
fn the_merkle_root_of_no_entries_is_the_hash_of_the_empty_input() {
    assert_eq!(sc_crypto::merkle_root(&[]), sha3_256(b""));
}

#[test]
fn a_leaf_and_a_node_are_hashed_with_different_prefixes() {
    // One entry is hashed with the prefix 0x00.
    let entries = merkle_entries(2);
    let leaf = |entry: &sc_primitives::Hash256| sha3_256_of_parts(&[&[0x00], entry.as_bytes()]);
    assert_eq!(sc_crypto::merkle_root(&entries[..1]), leaf(&entries[0]));
    // Two entries are hashed with the prefix 0x01, so a pair of hashes can
    // never be passed off as one entry.
    assert_eq!(
        sc_crypto::merkle_root(&entries),
        sha3_256_of_parts(&[
            &[0x01],
            leaf(&entries[0]).as_bytes(),
            leaf(&entries[1]).as_bytes()
        ])
    );
}

#[test]
fn the_merkle_root_depends_on_the_order_and_the_count() {
    let entries = merkle_entries(5);
    let root = sc_crypto::merkle_root(&entries);
    let mut swapped = entries.clone();
    swapped.swap(1, 3);
    assert_ne!(sc_crypto::merkle_root(&swapped), root);
    // Repeating the last entry, which some Merkle trees cannot tell apart.
    let mut repeated = entries.clone();
    repeated.push(entries[4]);
    assert_ne!(sc_crypto::merkle_root(&repeated), root);
}

#[test]
fn tx_root_is_the_merkle_root_of_the_transaction_ids() {
    let transaction: Transaction = decode(&golden("TRANSACTION")).unwrap();
    let mut second = transaction.clone();
    second.signature[0] ^= 1;
    let list = vec![transaction.clone(), second.clone()];
    assert_eq!(
        sc_crypto::tx_root(&list),
        sc_crypto::merkle_root(&[transaction_id(&transaction), transaction_id(&second)])
    );
    assert_eq!(sc_crypto::tx_root(&[]), sha3_256(b""));
}

#[test]
fn hashing_in_pieces_equals_hashing_at_once() {
    let mut stream = sc_crypto::Sha3Stream::new();
    stream.update(b"a");
    stream.update(b"");
    stream.update(b"bc");
    assert_eq!(stream.finalize(), sha3_256(b"abc"));
}
