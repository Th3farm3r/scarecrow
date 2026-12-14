//! Which block supplies the RandomX key.

use proptest::prelude::*;
use sc_pow::randomx_key_height;

#[test]
fn the_key_is_the_genesis_block_up_to_height_2112() {
    for height in [0, 1, 64, 65, 2_047, 2_048, 2_049, 2_111, 2_112] {
        assert_eq!(randomx_key_height(height), 0, "height {height}");
    }
}

#[test]
fn the_key_changes_64_blocks_after_each_multiple_of_2048() {
    // (h - 65) rounded down to a multiple of 2,048.
    assert_eq!(randomx_key_height(2_113), 2_048);
    assert_eq!(randomx_key_height(4_160), 2_048);
    assert_eq!(randomx_key_height(4_161), 4_096);
    assert_eq!(randomx_key_height(6_208), 4_096);
    assert_eq!(randomx_key_height(6_209), 6_144);
    assert_eq!(randomx_key_height(1_000_000), 999_424);
    assert_eq!(
        randomx_key_height(u64::MAX),
        (u64::MAX - 65) / 2_048 * 2_048
    );
}

proptest! {
    /// Above height 2,112 the key block is a multiple of 2,048, at least 65
    /// blocks back, and less than 2,048 blocks older than that.
    #[test]
    fn the_key_height_follows_the_rule(height in 2_113u64..) {
        let key_height = randomx_key_height(height);
        prop_assert_eq!(key_height % 2_048, 0);
        prop_assert!(key_height <= height - 65);
        prop_assert!(height - 65 - key_height < 2_048);
    }

    /// The key never goes back as the chain grows.
    #[test]
    fn the_key_height_never_decreases(height in 0u64..u64::MAX) {
        prop_assert!(randomx_key_height(height) <= randomx_key_height(height + 1));
    }
}
