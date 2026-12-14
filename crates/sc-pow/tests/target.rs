//! Whether a hash meets a difficulty, against vectors computed in Python.

mod common;

use common::{hex, vector_lines};
use proptest::prelude::*;
use sc_pow::meets_difficulty;
use sc_primitives::Hash256;

fn hash_of(value_le: [u8; 32]) -> Hash256 {
    Hash256(value_le)
}

#[test]
fn rule_meets_difficulty_matches_the_python_vectors() {
    let lines = vector_lines("target_vectors.txt");
    assert!(lines.len() > 1_000);
    let mut met_count = 0;
    for line in &lines {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let hash = hash_of(hex(fields[0]).try_into().unwrap());
        let difficulty: u128 = fields[1].parse().unwrap();
        let expected = fields[2] == "1";
        assert_eq!(meets_difficulty(&hash, difficulty), expected, "{line}");
        met_count += usize::from(expected);
    }
    // Both outcomes are well covered.
    assert!(met_count > 300 && lines.len() - met_count > 300);
}

#[test]
fn the_hash_is_read_as_little_endian() {
    // The value 2^248: the last byte is the most significant.
    let mut bytes = [0u8; 32];
    bytes[31] = 1;
    let high = hash_of(bytes);
    assert!(meets_difficulty(&high, 255));
    assert!(!meets_difficulty(&high, 256));

    // The value 1: the first byte is the least significant.
    let mut bytes = [0u8; 32];
    bytes[0] = 1;
    assert!(meets_difficulty(&hash_of(bytes), u128::MAX));
}

#[test]
fn difficulty_one_is_met_by_every_hash() {
    assert!(meets_difficulty(&hash_of([0xFF; 32]), 1));
    assert!(!meets_difficulty(&hash_of([0xFF; 32]), 2));
}

#[test]
fn difficulty_zero_is_met_by_no_hash() {
    assert!(!meets_difficulty(&Hash256::ZERO, 0));
    assert!(!meets_difficulty(&hash_of([0xFF; 32]), 0));
}

proptest! {
    /// A hash that meets a difficulty meets every lower one above zero.
    #[test]
    fn a_lower_difficulty_is_easier(bytes in any::<[u8; 32]>(), shift in 0u32..250, a in 1u128.., b in 1u128..) {
        // Shift the hash down so that hard difficulties are sometimes met.
        let mut value = bytes;
        let zero_bytes = (shift / 8) as usize;
        for byte in value.iter_mut().rev().take(zero_bytes) {
            *byte = 0;
        }
        let hash = hash_of(value);
        let (low, high) = if a <= b { (a, b) } else { (b, a) };
        if meets_difficulty(&hash, high) {
            prop_assert!(meets_difficulty(&hash, low));
        }
    }
}
