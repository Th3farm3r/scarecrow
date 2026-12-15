//! A block from a peer: decoding never panics, and a block that decodes has
//! exactly one encoding, so its ID cannot be changed by re-encoding it.

#![no_main]

use libfuzzer_sys::fuzz_target;
use sc_primitives::Block;

fuzz_target!(|data: &[u8]| {
    if let Ok(block) = sc_primitives::decode::<Block>(data) {
        assert_eq!(sc_primitives::encode(&block), data, "a block has one encoding");
    }
});
