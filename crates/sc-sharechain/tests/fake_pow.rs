//! The stand-in for RandomX does what the other tests assume of it.

mod common;

use common::fake_pow::{FakePow, hash_of_quality};
use proptest::prelude::*;
use sc_pow::{ProofOfWork, meets_difficulty};
use sc_primitives::Hash256;

#[test]
fn a_quality_of_one_gives_the_largest_hash() {
    assert_eq!(hash_of_quality(1), Hash256([0xff; 32]));
    assert_eq!(hash_of_quality(0), Hash256([0xff; 32]));
}

#[test]
fn a_quality_of_two_gives_half_the_range() {
    let mut expected = [0xff; 32];
    // Little-endian: the most significant byte is the last one.
    expected[31] = 0x7f;
    assert_eq!(hash_of_quality(2), Hash256(expected));
}

#[test]
fn a_nonce_meets_exactly_the_difficulties_up_to_it() {
    for quality in [1u64, 2, 3, 4_999, 5_000, 60_000, u64::MAX - 1, u64::MAX] {
        let hash = hash_of_quality(quality);
        assert!(meets_difficulty(&hash, u128::from(quality)), "{quality}");
        assert!(
            !meets_difficulty(&hash, u128::from(quality) + 1),
            "{quality}"
        );
        assert!(meets_difficulty(&hash, 1), "{quality}");
        assert!(!meets_difficulty(&hash, 0), "{quality}");
    }
}

#[test]
fn the_stand_in_records_what_it_was_asked() {
    let mut world = common::World::new();
    let share = world.child_of(&world.genesis_id(), common::miner(1), common::START + 10);
    let mut pow = FakePow::new();
    let key = Hash256([3; 32]);
    let hash = pow.pow_hash(&key, &share.header).unwrap();
    assert_eq!(hash, hash_of_quality(share.header.nonce));
    assert_eq!(pow.hashes, 1);
    assert_eq!(pow.last_key, Some(key));
    assert!(pow.keys.contains(&key));
    // The world's own stand-in was not used.
    assert_eq!(world.pow.hashes, 0);
    world.check(&share).unwrap();
    assert_eq!(world.pow.hashes, 1);
}

proptest! {
    #[test]
    fn a_nonce_of_q_meets_d_exactly_when_d_is_at_most_q(quality in 1u64.., difficulty in 1u128..=u128::from(u64::MAX) * 2) {
        let hash = hash_of_quality(quality);
        prop_assert_eq!(meets_difficulty(&hash, difficulty), difficulty <= u128::from(quality));
    }
}
