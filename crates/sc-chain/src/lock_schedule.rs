//! The reward lock schedule: which bucket a reward enters and when it matures.

use sc_primitives::constants::{LOCK_BUCKET_BLOCKS, LOCK_RELEASE_AFTER_BUCKETS};

/// The day whose bucket holds a reward credited at `height`: the height
/// divided by 720, rounded down.
pub fn bucket_day(height: u64) -> u64 {
    height / LOCK_BUCKET_BLOCKS
}

/// The height at which the bucket for `day` matures: (day + 8) times 720.
///
/// The arithmetic saturates, so no input can wrap it. A real height is far
/// below the 64-bit limit.
pub fn maturity_height(day: u64) -> u64 {
    day.saturating_add(LOCK_RELEASE_AFTER_BUCKETS)
        .saturating_mul(LOCK_BUCKET_BLOCKS)
}

/// The day whose bucket matures in the block at `height`, if any.
///
/// One day matures at each height that is a multiple of 720, starting with
/// day 0 at height 5,760.
pub fn day_maturing_at(height: u64) -> Option<u64> {
    if !height.is_multiple_of(LOCK_BUCKET_BLOCKS) {
        return None;
    }
    (height / LOCK_BUCKET_BLOCKS).checked_sub(LOCK_RELEASE_AFTER_BUCKETS)
}
