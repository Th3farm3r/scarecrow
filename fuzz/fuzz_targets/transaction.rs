//! A transaction from a peer or the RPC: decoding never panics, a
//! transaction that decodes has exactly one encoding, and its signing
//! bytes can be computed.

#![no_main]

use libfuzzer_sys::fuzz_target;
use sc_primitives::Transaction;

fuzz_target!(|data: &[u8]| {
    if let Ok(transaction) = sc_primitives::decode::<Transaction>(data) {
        assert_eq!(
            sc_primitives::encode(&transaction),
            data,
            "a transaction has one encoding"
        );
        let _ = transaction.signing_bytes();
    }
});
