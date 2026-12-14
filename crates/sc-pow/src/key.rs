//! Which block's ID is the RandomX key.

use sc_primitives::constants::{RANDOMX_KEY_INTERVAL_BLOCKS, RANDOMX_KEY_LAG_BLOCKS};

/// The height of the block whose ID is the RandomX key for a candidate at
/// `height`.
///
/// It is 0 when the height is at most 2,112, and otherwise the height minus
/// 65, rounded down to a multiple of 2,048. The key therefore changes every
/// 2,048 blocks, 64 blocks after the block that supplies it, as in Monero.
pub fn randomx_key_height(height: u64) -> u64 {
    if height <= RANDOMX_KEY_INTERVAL_BLOCKS + RANDOMX_KEY_LAG_BLOCKS {
        return 0;
    }
    let lagged = height - RANDOMX_KEY_LAG_BLOCKS - 1;
    lagged - lagged % RANDOMX_KEY_INTERVAL_BLOCKS
}
