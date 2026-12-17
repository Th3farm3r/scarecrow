//! SHA3-256 hashing, Merkle roots, the signature scheme table and address
//! derivation.
//!
//! All cryptography comes from named libraries. Nothing here is hand-written:
//! this crate only wires the libraries to the types of `sc-primitives`.

#![forbid(unsafe_code)]

pub mod address;
pub mod hash;
pub mod id;
pub mod merkle;
pub mod ml_dsa_87;
pub mod scheme;

pub use address::{
    AddressError, address_from_public_key, decode_address, encode_address, treasury_address,
};
pub use hash::{Sha3Stream, sha3_256};
pub use id::{block_candidate_id, block_id, share_id, transaction_id};
pub use merkle::{merkle_root, tx_root};
pub use scheme::{Scheme, SignatureError, scheme, verify};
