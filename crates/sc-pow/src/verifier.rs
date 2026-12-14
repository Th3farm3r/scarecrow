//! The proof-of-work hash of a share header, in light mode.

use std::sync::Arc;

use sc_primitives::{Hash256, ShareHeader, encode};

use crate::randomx::{Cache, LightVm, RandomxError};

/// Something that computes the proof-of-work hash of a share header.
///
/// Consensus code takes this as an argument, so the rules that surround the
/// hash can be tested without computing millions of RandomX hashes. A node
/// passes a [`Verifier`], and nothing else in this workspace outside test
/// code implements the trait.
pub trait ProofOfWork {
    /// The proof-of-work hash of a share header under the key `key`.
    fn pow_hash(&mut self, key: &Hash256, header: &ShareHeader) -> Result<Hash256, RandomxError>;
}

impl ProofOfWork for Verifier {
    fn pow_hash(&mut self, key: &Hash256, header: &ShareHeader) -> Result<Hash256, RandomxError> {
        Verifier::pow_hash(self, key, header)
    }
}

/// How many keys a verifier keeps ready. Two cover the change from one key to
/// the next, when shares under both arrive. Each costs 256 MB.
pub const MAX_READY_KEYS: usize = 2;

/// Computes proof-of-work hashes in light mode, as nodes do to verify.
///
/// Building the cache for a key takes about half a second, so the verifier
/// keeps the machines of the last [`MAX_READY_KEYS`] keys it was asked for.
#[derive(Default)]
pub struct Verifier {
    /// Ready machines with their keys. The most recently used is last.
    ready: Vec<(Hash256, LightVm)>,
}

impl Verifier {
    /// A verifier with no key ready.
    pub fn new() -> Verifier {
        Verifier::default()
    }

    /// The proof-of-work hash of a share header: RandomX over its Borsh
    /// encoding, under the key `key`.
    pub fn pow_hash(
        &mut self,
        key: &Hash256,
        header: &ShareHeader,
    ) -> Result<Hash256, RandomxError> {
        self.hash_bytes(key, &encode(header))
    }

    /// The RandomX hash of any bytes under the key `key`.
    pub fn hash_bytes(&mut self, key: &Hash256, input: &[u8]) -> Result<Hash256, RandomxError> {
        let machine = self.machine_for(key)?;
        Ok(Hash256(machine.hash(input)))
    }

    /// The keys that are ready, least recently used first.
    pub fn ready_keys(&self) -> Vec<Hash256> {
        self.ready.iter().map(|(key, _)| *key).collect()
    }

    /// The machine for a key. Builds it if it is not ready, dropping the
    /// least recently used key when there is no room.
    fn machine_for(&mut self, key: &Hash256) -> Result<&mut LightVm, RandomxError> {
        match self.ready.iter().position(|(ready, _)| ready == key) {
            Some(position) => {
                // Move it to the end: it is now the most recently used.
                let entry = self.ready.remove(position);
                self.ready.push(entry);
            }
            None => {
                let cache = Arc::new(Cache::new(key.as_bytes())?);
                let machine = LightVm::new(cache)?;
                if self.ready.len() == MAX_READY_KEYS {
                    self.ready.remove(0);
                }
                self.ready.push((*key, machine));
            }
        }
        let (_, machine) = self
            .ready
            .last_mut()
            .expect("an entry was just placed last");
        Ok(machine)
    }
}
