//! A stand-in for RandomX, for tests only.
//!
//! The starting difficulties are consensus constants, so a test that mined
//! with RandomX would need thousands of hashes for each share. This stand-in
//! lets a test decide how good a hash is instead: the hash of a header
//! depends only on its nonce, and a header with nonce `q` meets a difficulty
//! `D` exactly when `D` is at most `q`. A nonce of zero counts as one.
//!
//! This file belongs to no crate. Test code includes it by path, so no
//! library and no binary can contain it. `ci/check-fake-pow.sh` enforces
//! that.

use std::collections::BTreeSet;

use sc_pow::ProofOfWork;
use sc_pow::randomx::RandomxError;
use sc_primitives::{Hash256, ShareHeader};

/// The largest hash that meets the difficulty `quality` and no higher one:
/// 2 to the power 256, minus 1, divided by `quality`, as a little-endian
/// integer.
pub fn hash_of_quality(quality: u64) -> Hash256 {
    let divisor = u128::from(quality.max(1));
    // Long division of four 64-bit digits, most significant first.
    let mut digits = [u64::MAX; 4];
    let mut remainder: u128 = 0;
    for digit in &mut digits {
        let current = (remainder << 64) | u128::from(*digit);
        *digit = u64::try_from(current / divisor).expect("a quotient digit fits in 64 bits");
        remainder = current % divisor;
    }
    let mut bytes = [0u8; 32];
    for (index, digit) in digits.iter().rev().enumerate() {
        bytes[index * 8..index * 8 + 8].copy_from_slice(&digit.to_le_bytes());
    }
    Hash256(bytes)
}

/// The stand-in. It records what it was asked, so a test can check how often
/// a hash was computed and under which keys.
#[derive(Default)]
pub struct FakePow {
    /// How many hashes were asked for.
    pub hashes: u64,
    /// Every key a hash was asked for under.
    pub keys: BTreeSet<Hash256>,
    /// The key of the most recent hash.
    pub last_key: Option<Hash256>,
}

impl FakePow {
    /// A stand-in that has computed nothing.
    pub fn new() -> FakePow {
        FakePow::default()
    }
}

impl ProofOfWork for FakePow {
    fn pow_hash(&mut self, key: &Hash256, header: &ShareHeader) -> Result<Hash256, RandomxError> {
        self.hashes += 1;
        self.keys.insert(*key);
        self.last_key = Some(*key);
        Ok(hash_of_quality(header.nonce))
    }
}
