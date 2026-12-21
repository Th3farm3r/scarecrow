//! The transaction pool: valid transactions waiting for a block.
//!
//! Each transaction is checked against the state after the best block before
//! it enters, with the sender's earlier transactions in the pool applied
//! first, so a sender can queue several in nonce order. The pool holds at
//! most 16 MB of encoded transactions. When it is full, the transaction with
//! the lowest fee per byte is evicted first, together with any later
//! transactions of the same sender, which depend on it.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use sc_chain::transaction_rules::{
    chain_id_matches, key_hashes_to_sender, key_is_supplied_exactly_when_none_is_stored,
    version_is_known,
};
use sc_chain::{Rejection, Runtime, State, TransactionError, apply_transaction, host_settings};
use sc_crypto::transaction_id;
use sc_primitives::{Address, Hash256, Network, Transaction};

/// The most bytes of encoded transactions the pool holds.
pub const POOL_CAPACITY_BYTES: usize = 16 * 1024 * 1024;

/// Why a transaction did not enter the pool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PoolError {
    /// The pool already holds it.
    AlreadyKnown,
    /// Its nonce is not the next one after the sender's state and its
    /// transactions already in the pool.
    NonceNotNext {
        /// The nonce the pool expects next.
        expected: u64,
        /// The nonce of the transaction.
        actual: u64,
    },
    /// It is invalid against the current state.
    Invalid(TransactionError),
    /// The pool is full, and its fee per byte is not above the lowest.
    Full,
}

impl fmt::Display for PoolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PoolError::AlreadyKnown => write!(f, "the transaction is already in the pool"),
            PoolError::NonceNotNext { expected, actual } => {
                write!(f, "nonce is {actual}, the pool expects {expected}")
            }
            PoolError::Invalid(error) => write!(f, "invalid transaction: {error}"),
            PoolError::Full => write!(f, "the pool is full and the fee per byte is too low"),
        }
    }
}

impl std::error::Error for PoolError {}

#[derive(Clone, Debug)]
struct Entry {
    transaction: Transaction,
    size: usize,
}

impl Entry {
    fn fee(&self) -> u64 {
        self.transaction.body.fee
    }
}

/// Orders two entries by fee per byte, comparing `fee_a * size_b` with
/// `fee_b * size_a` so that no division rounds.
fn compare_fee_rate(a: &Entry, b: &Entry) -> Ordering {
    let left = u128::from(a.fee()) * b.size as u128;
    let right = u128::from(b.fee()) * a.size as u128;
    left.cmp(&right)
}

/// The transaction pool.
#[derive(Clone, Debug)]
pub struct TxPool {
    entries: BTreeMap<Hash256, Entry>,
    /// Each sender's transactions by nonce.
    by_sender: BTreeMap<Address, BTreeMap<u64, Hash256>>,
    bytes: usize,
    capacity: usize,
    /// Counts the changes to the pool, so a miner can tell that its
    /// template is out of date.
    generation: u64,
}

impl Default for TxPool {
    fn default() -> TxPool {
        TxPool::with_capacity(POOL_CAPACITY_BYTES)
    }
}

impl TxPool {
    /// An empty pool of [`POOL_CAPACITY_BYTES`].
    pub fn new() -> TxPool {
        TxPool::default()
    }

    /// An empty pool that holds at most `capacity` bytes. Tests use a small
    /// one.
    pub fn with_capacity(capacity: usize) -> TxPool {
        TxPool {
            entries: BTreeMap::new(),
            by_sender: BTreeMap::new(),
            bytes: 0,
            capacity,
            generation: 0,
        }
    }

    /// How many transactions the pool holds.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the pool is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The encoded size of everything in the pool.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// A number that grows whenever the pool changes.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether the pool holds the transaction with this ID.
    pub fn contains(&self, id: &Hash256) -> bool {
        self.entries.contains_key(id)
    }

    /// The nonce the next transaction of `sender` must carry, counting its
    /// transactions in the pool. `state_nonce` is its nonce in the state
    /// after the best block.
    pub fn next_nonce(&self, sender: &Address, state_nonce: u64) -> u64 {
        self.by_sender
            .get(sender)
            .and_then(|queued| queued.keys().next_back())
            .map_or(state_nonce, |last| last.saturating_add(1))
    }

    /// The part of the state a transfer from `sender` to `recipient` needs,
    /// with the sender's pooled transactions applied (Q156).
    fn state_for_sender(
        &self,
        state: &State,
        runtime: &dyn Runtime,
        network: Network,
        sender: &Address,
        recipient: &Address,
    ) -> State {
        let mut addresses = vec![*sender, *recipient];
        if let Some(queued) = self.by_sender.get(sender) {
            addresses.extend(
                queued
                    .values()
                    .map(|id| self.entries[id].transaction.body.recipient),
            );
        }
        let mut scratch = state.part_for(&addresses);
        let settings = host_settings();
        if let Some(queued) = self.by_sender.get(sender) {
            for id in queued.values() {
                let transaction = &self.entries[id].transaction;
                // Pooled transactions were valid on entry and are checked
                // again after every block, so this does not fail.
                let _ = apply_transaction(&mut scratch, runtime, &settings, network, transaction);
            }
        }
        scratch
    }

    /// The checks that read the state and copy nothing, with the sender's
    /// pooled transactions counted: the version, the chain, the nonce, the
    /// key and its hash, and whether the balance can pay (Q156). A
    /// transaction from an address that holds nothing, or with a nonce out
    /// of turn, fails here, before its signature is checked.
    fn cheap_checks(
        &self,
        transaction: &Transaction,
        state: &State,
        network: Network,
    ) -> Result<(), PoolError> {
        let body = &transaction.body;
        let auth = |error| PoolError::Invalid(TransactionError::Auth(error));
        version_is_known(body).map_err(auth)?;
        chain_id_matches(body, network).map_err(auth)?;
        let sender = &body.sender;
        let expected = self.next_nonce(sender, state.nonce(sender));
        if body.nonce != expected {
            return Err(PoolError::NonceNotNext {
                expected,
                actual: body.nonce,
            });
        }
        let queued: Vec<&Transaction> = self
            .by_sender
            .get(sender)
            .map(|queued| {
                queued
                    .values()
                    .map(|id| &self.entries[id].transaction)
                    .collect()
            })
            .unwrap_or_default();
        // The first of the sender's pooled transactions carries its key, if
        // none is stored.
        let stored = state.stored_key(sender).or_else(|| {
            queued
                .first()
                .and_then(|first| first.body.public_key.as_deref())
        });
        let key = key_is_supplied_exactly_when_none_is_stored(body, stored).map_err(auth)?;
        key_hashes_to_sender(body, key).map_err(auth)?;
        // What is left once its pooled transactions have paid, as the
        // runtime would find it.
        let pooled: u128 = queued
            .iter()
            .map(|queued| u128::from(queued.body.amount) + u128::from(queued.body.fee))
            .sum();
        let available = u128::from(state.balance(sender)).saturating_sub(pooled);
        let needed = u128::from(body.amount) + u128::from(body.fee);
        if needed > available {
            return Err(PoolError::Invalid(TransactionError::Rejected(
                Rejection::InsufficientBalance {
                    needed,
                    available: u64::try_from(available).unwrap_or(u64::MAX),
                },
            )));
        }
        Ok(())
    }

    /// Checks a transaction against `state`, the state after the best
    /// block, and adds it if it is valid. Returns its ID.
    pub fn insert(
        &mut self,
        transaction: Transaction,
        state: &State,
        runtime: &dyn Runtime,
        network: Network,
    ) -> Result<Hash256, PoolError> {
        let id = transaction_id(&transaction);
        if self.entries.contains_key(&id) {
            return Err(PoolError::AlreadyKnown);
        }
        let sender = transaction.body.sender;
        self.cheap_checks(&transaction, state, network)?;
        let recipient = transaction.body.recipient;
        let mut scratch = self.state_for_sender(state, runtime, network, &sender, &recipient);
        apply_transaction(
            &mut scratch,
            runtime,
            &host_settings(),
            network,
            &transaction,
        )
        .map_err(PoolError::Invalid)?;

        let nonce = transaction.body.nonce;
        let size = transaction.encoded_len();
        self.entries.insert(id, Entry { transaction, size });
        self.by_sender.entry(sender).or_default().insert(nonce, id);
        self.bytes += size;
        self.generation += 1;

        while self.bytes > self.capacity {
            let lowest = *self
                .entries
                .iter()
                .min_by(|(a_id, a), (b_id, b)| {
                    // Between equal rates, the newest entry goes first.
                    compare_fee_rate(a, b).then_with(|| {
                        let a_new = **a_id == id;
                        let b_new = **b_id == id;
                        b_new.cmp(&a_new)
                    })
                })
                .map(|(lowest, _)| lowest)
                .expect("a pool over its capacity is not empty");
            self.evict_with_successors(&lowest);
            if !self.entries.contains_key(&id) {
                return Err(PoolError::Full);
            }
        }
        Ok(id)
    }

    /// Removes a transaction and every later one of the same sender.
    fn evict_with_successors(&mut self, id: &Hash256) {
        let Some(entry) = self.entries.get(id) else {
            return;
        };
        let sender = entry.transaction.body.sender;
        let nonce = entry.transaction.body.nonce;
        let Some(queued) = self.by_sender.get_mut(&sender) else {
            return;
        };
        let later: Vec<u64> = queued.range(nonce..).map(|(n, _)| *n).collect();
        for n in later {
            if let Some(removed) = queued.remove(&n)
                && let Some(entry) = self.entries.remove(&removed)
            {
                self.bytes -= entry.size;
                self.generation += 1;
            }
        }
        if queued.is_empty() {
            self.by_sender.remove(&sender);
        }
    }

    /// Checks every transaction again against the state after a new best
    /// block, and drops those that are no longer valid: those the block
    /// included, and any that depend on them.
    pub fn revalidate(&mut self, state: &State, runtime: &dyn Runtime, network: Network) {
        let settings = host_settings();
        let mut scratch = state.clone();
        let mut invalid = Vec::new();
        for queued in self.by_sender.values() {
            for id in queued.values() {
                let transaction = &self.entries[id].transaction;
                if apply_transaction(&mut scratch, runtime, &settings, network, transaction)
                    .is_err()
                {
                    invalid.push(*id);
                    break;
                }
            }
        }
        for id in invalid {
            self.evict_with_successors(&id);
        }
    }

    /// Puts back the transactions of blocks that a reorganization undid,
    /// after a new best block, and checks every transaction against the new
    /// state.
    ///
    /// The returned transactions and those already in the pool are inserted
    /// again, each sender's in nonce order, so a sender whose transaction
    /// returns keeps the later ones it had queued. Those that are no longer
    /// valid, for example because the new chain includes them, are dropped.
    pub fn restore(
        &mut self,
        returned: Vec<Transaction>,
        state: &State,
        runtime: &dyn Runtime,
        network: Network,
    ) {
        let mut all: Vec<Transaction> = returned;
        all.extend(
            std::mem::take(&mut self.entries)
                .into_values()
                .map(|entry| entry.transaction),
        );
        self.by_sender.clear();
        self.bytes = 0;
        self.generation += 1;
        // Stable, so between two transactions with the same sender and
        // nonce the returned one comes first.
        all.sort_by_key(|transaction| (transaction.body.sender, transaction.body.nonce));
        for transaction in all {
            let _ = self.insert(transaction, state, runtime, network);
        }
    }

    /// Every transaction in the pool, each sender's in nonce order.
    pub fn transactions(&self) -> impl Iterator<Item = &Transaction> {
        self.by_sender
            .values()
            .flat_map(|queued| queued.values())
            .map(|id| &self.entries[id].transaction)
    }

    /// Every transaction in the pool with its ID and encoded size, the
    /// highest fee per byte first. Equal rates are in the order of their IDs.
    pub fn by_fee_rate(&self) -> Vec<(&Hash256, &Transaction, usize)> {
        let mut entries: Vec<_> = self.entries.iter().collect();
        // Stable, and the entries start in the order of their IDs.
        entries.sort_by(|(_, a), (_, b)| compare_fee_rate(b, a));
        entries
            .into_iter()
            .map(|(id, entry)| (id, &entry.transaction, entry.size))
            .collect()
    }

    /// Transactions for a block, up to `max_bytes` of them: the highest fee
    /// per byte first, keeping each sender's transactions in nonce order.
    pub fn select(
        &self,
        state: &State,
        runtime: &dyn Runtime,
        network: Network,
        max_bytes: usize,
    ) -> Vec<Transaction> {
        let settings = host_settings();
        let mut scratch = state.clone();
        // The next transaction of each sender.
        let mut heads: BTreeMap<Address, u64> = self
            .by_sender
            .iter()
            .filter_map(|(sender, queued)| queued.keys().next().map(|nonce| (*sender, *nonce)))
            .collect();
        let mut chosen = Vec::new();
        let mut used = 0;
        loop {
            let best = heads
                .iter()
                .map(|(sender, nonce)| &self.entries[&self.by_sender[sender][nonce]])
                .filter(|entry| used + entry.size <= max_bytes)
                .max_by(|a, b| compare_fee_rate(a, b));
            let Some(entry) = best else {
                break;
            };
            let sender = entry.transaction.body.sender;
            let nonce = entry.transaction.body.nonce;
            if apply_transaction(
                &mut scratch,
                runtime,
                &settings,
                network,
                &entry.transaction,
            )
            .is_ok()
            {
                used += entry.size;
                chosen.push(entry.transaction.clone());
                match self.by_sender[&sender].range(nonce + 1..).next() {
                    Some((next, _)) => {
                        heads.insert(sender, *next);
                    }
                    None => {
                        heads.remove(&sender);
                    }
                }
            } else {
                heads.remove(&sender);
            }
        }
        chosen
    }
}
