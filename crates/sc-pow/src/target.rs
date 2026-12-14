//! Whether a proof-of-work hash meets a difficulty.

use sc_primitives::Hash256;

/// Rule: a hash meets difficulty D when the hash, read as a 256-bit
/// little-endian integer, times D is less than 2 to the power 256.
///
/// A difficulty of zero is met by no hash. The rule as written would let
/// every hash meet it, and no valid share or block carries it.
pub fn meets_difficulty(hash: &Hash256, difficulty: u128) -> bool {
    if difficulty == 0 {
        return false;
    }

    // The hash as four 64-bit limbs, least significant first.
    let (chunks, _) = hash.as_bytes().as_chunks::<8>();
    let mut hash_limbs = [0u64; 4];
    for (limb, bytes) in hash_limbs.iter_mut().zip(chunks) {
        *limb = u64::from_le_bytes(*bytes);
    }
    // The difficulty as two limbs, least significant first.
    let difficulty_limbs = [low_limb(difficulty), low_limb(difficulty >> 64)];

    // Schoolbook multiplication into six limbs: 256 bits times 128 bits is at
    // most 384 bits, so nothing is lost.
    let mut product = [0u64; 6];
    for (shift, &difficulty_limb) in difficulty_limbs.iter().enumerate() {
        let mut carry: u128 = 0;
        for (index, &hash_limb) in hash_limbs.iter().enumerate() {
            // At most (2^64 - 1)^2 + 2 * (2^64 - 1), which is 2^128 - 1.
            let sum = u128::from(hash_limb) * u128::from(difficulty_limb)
                + u128::from(product[index + shift])
                + carry;
            product[index + shift] = low_limb(sum);
            carry = sum >> 64;
        }
        product[4 + shift] = low_limb(carry);
    }

    // Less than 2^256 means the two top limbs are zero.
    product[4] == 0 && product[5] == 0
}

/// The low 64 bits of a 128-bit value.
fn low_limb(value: u128) -> u64 {
    u64::try_from(value & u128::from(u64::MAX)).expect("masked to 64 bits")
}
