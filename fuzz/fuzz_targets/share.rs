//! A share from a peer: decoding never panics, and a share that decodes has
//! exactly one encoding.

#![no_main]

use libfuzzer_sys::fuzz_target;
use sc_primitives::Share;

fuzz_target!(|data: &[u8]| {
    if let Ok(share) = sc_primitives::decode::<Share>(data) {
        assert_eq!(sc_primitives::encode(&share), data, "a share has one encoding");
    }
});
