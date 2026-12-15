//! The Scarecrow wallet: the recovery phrase, the keys derived from it, the
//! encrypted key file, transfers, and a client for the node's RPC.
//!
//! - [`phrase`]: 32 bytes of entropy as a 24-word BIP39 English phrase.
//! - [`keys`]: the key for address *i*, from the entropy with HKDF-SHA3-256.
//! - [`keyfile`]: the entropy, encrypted under a passphrase with Argon2id and
//!   XChaCha20-Poly1305.
//! - [`transfer`]: amounts, fees and signed transfers.
//! - [`client`]: the calls the wallet makes to a node.
//!
//! The graphical wallet that comes later derives keys the same way, so one
//! phrase restores in either.

#![forbid(unsafe_code)]

pub mod client;
pub mod keyfile;
pub mod keys;
pub mod passphrase;
pub mod phrase;
pub mod transfer;
