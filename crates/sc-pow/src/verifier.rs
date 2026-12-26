//! The proof-of-work hash of a share header, in light mode.

use std::sync::{Arc, Mutex};

use sc_primitives::{Hash256, ShareHeader, encode};

use crate::randomx::{Cache, LightVm, RandomxError, Version};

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

/// The RandomX caches of the last [`MAX_READY_KEYS`] keys, shared by
/// verifiers on several threads.
///
/// A cache costs 256 MB and only ever reads once built, so verifiers on
/// several threads share one per key instead of building their own. Each
/// verifier keeps only its own small virtual machine.
#[derive(Clone, Default)]
pub struct SharedCaches {
    /// The caches with their keys. The most recently used is last.
    caches: Arc<Mutex<Vec<KeyedCache>>>,
}

/// A RandomX cache with the key it was built for.
type KeyedCache = (Hash256, Arc<Cache>);

impl SharedCaches {
    /// No cache yet.
    pub fn new() -> SharedCaches {
        SharedCaches::default()
    }

    /// The cache for a key, built if no verifier has asked for it yet.
    /// Building takes about half a second, during which other verifiers that
    /// need a new key wait.
    fn get(&self, key: &Hash256) -> Result<Arc<Cache>, RandomxError> {
        // A thread that panicked while holding the lock left the list whole:
        // it is only ever changed by a push or a remove.
        let mut caches = self
            .caches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(position) = caches.iter().position(|(ready, _)| ready == key) {
            let entry = caches.remove(position);
            let cache = Arc::clone(&entry.1);
            caches.push(entry);
            return Ok(cache);
        }
        let cache = Arc::new(Cache::new(key.as_bytes())?);
        if caches.len() == MAX_READY_KEYS {
            caches.remove(0);
        }
        caches.push((*key, Arc::clone(&cache)));
        Ok(cache)
    }

    /// The keys whose caches are held, least recently used first.
    pub fn keys(&self) -> Vec<Hash256> {
        self.caches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(key, _)| *key)
            .collect()
    }
}

/// Computes proof-of-work hashes in light mode, as nodes do to verify.
///
/// Building the cache for a key takes about half a second, so the verifier
/// keeps the machines of the last [`MAX_READY_KEYS`] keys it was asked for.
/// Verifiers made with [`Verifier::sharing`] take their caches from a
/// [`SharedCaches`] instead of building their own.
#[derive(Default)]
pub struct Verifier {
    /// Ready machines with their keys. The most recently used is last.
    ready: Vec<(Hash256, LightVm)>,
    /// Where caches come from, if they are shared.
    shared: Option<SharedCaches>,
    /// Whether it hashes with version 2.
    v2: bool,
}

impl Verifier {
    /// A verifier with no key ready, which builds its own caches.
    pub fn new() -> Verifier {
        Verifier::default()
    }

    /// A verifier that takes its caches from `caches`, shared with other
    /// verifiers.
    pub fn sharing(caches: SharedCaches) -> Verifier {
        Verifier {
            ready: Vec::new(),
            shared: Some(caches),
            v2: false,
        }
    }

    /// This verifier, hashing with version 2. For the evaluation only.
    pub fn with_version_2(mut self) -> Verifier {
        self.v2 = true;
        self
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
                let cache = match &self.shared {
                    Some(shared) => shared.get(key)?,
                    None => Arc::new(Cache::new(key.as_bytes())?),
                };
                let version = if self.v2 { Version::V2 } else { Version::V1 };
                let machine = LightVm::of_version(cache, version)?;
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
