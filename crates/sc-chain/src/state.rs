//! The chain state: balances, authentication records and the lock ledger.
//!
//! The state is held in ordered maps, so every walk over it is in one fixed
//! order. Balances are the only part a runtime's output can change, and only
//! through [`crate::checked_output`]. The other two parts belong to the host.
//!
//! A value of zero is never stored. An address with no balance entry has a
//! balance of zero, and an entry is removed when it reaches zero. The state is
//! then a function of who holds what, and not of the history that led there.

use std::collections::BTreeMap;
use std::fmt;

use sc_primitives::constants::{
    STATE_NAMESPACE_AUTH_RECORDS, STATE_NAMESPACE_BALANCES, STATE_NAMESPACE_LOCK_LEDGER,
};
use sc_primitives::{Address, AuthRecord, Wisps, decode};

use crate::state_diff::EntryError;

/// The address that sorts before every other.
const LOWEST_ADDRESS: Address = Address {
    scheme_id: u8::MIN,
    key_hash: [u8::MIN; 32],
};

/// The address that sorts after every other.
const HIGHEST_ADDRESS: Address = Address {
    scheme_id: u8::MAX,
    key_hash: [u8::MAX; 32],
};

/// A host operation that would break the state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateError {
    /// A balance or a bucket would pass the 64-bit limit. Total supply stays
    /// far below it, so this cannot happen on a real chain.
    AmountOverflows,
    /// A nonce would pass the 64-bit limit.
    NonceExhausted,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::AmountOverflows => write!(f, "an amount passes the 64-bit limit"),
            StateError::NonceExhausted => write!(f, "a nonce passes the 64-bit limit"),
        }
    }
}

impl std::error::Error for StateError {}

/// The chain state after some block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// Spendable wisps of each account. The runtime's namespace.
    balances: BTreeMap<Address, Wisps>,
    /// Nonce and stored key of each address that has spent. Host only.
    auth_records: BTreeMap<Address, AuthRecord>,
    /// Wisps under lock, by day and then by address. Host only.
    lock_ledger: BTreeMap<(u64, Address), Wisps>,
}

impl State {
    /// The empty state of the genesis block: no funded accounts.
    pub fn new() -> State {
        State::default()
    }

    // --- Reading ------------------------------------------------------------

    /// The spendable balance of an address. Zero if it has never held coins.
    pub fn balance(&self, address: &Address) -> Wisps {
        self.balances.get(address).copied().unwrap_or(0)
    }

    /// The count of transactions an address has sent.
    pub fn nonce(&self, address: &Address) -> u64 {
        self.auth_records
            .get(address)
            .map_or(0, |record| record.nonce)
    }

    /// The public key stored for an address at its first spend, if any.
    pub fn stored_key(&self, address: &Address) -> Option<&[u8]> {
        self.auth_records
            .get(address)
            .and_then(|record| record.public_key.as_deref())
    }

    /// The wisps an address has under lock in the bucket of one day.
    pub fn locked(&self, address: &Address, day: u64) -> Wisps {
        self.lock_ledger.get(&(day, *address)).copied().unwrap_or(0)
    }

    /// The sum of every balance, the treasury's included.
    pub fn total_balances(&self) -> u128 {
        self.balances.values().map(|&wisps| u128::from(wisps)).sum()
    }

    /// The sum of every bucket in the lock ledger.
    pub fn total_locked(&self) -> u128 {
        self.lock_ledger
            .values()
            .map(|&wisps| u128::from(wisps))
            .sum()
    }

    /// Every balance, in address order.
    pub fn balances(&self) -> impl Iterator<Item = (&Address, Wisps)> {
        self.balances
            .iter()
            .map(|(address, &wisps)| (address, wisps))
    }

    /// Every authentication record, in address order.
    pub fn auth_records(&self) -> impl Iterator<Item = (&Address, &AuthRecord)> {
        self.auth_records.iter()
    }

    /// Every bucket of the lock ledger as (day, address, wisps), in day order
    /// and then address order.
    pub fn lock_ledger(&self) -> impl Iterator<Item = (u64, &Address, Wisps)> {
        self.lock_ledger
            .iter()
            .map(|((day, address), &wisps)| (*day, address, wisps))
    }

    /// A state that holds only the balances and auth records of
    /// `addresses`: enough to apply transfers among them, as the
    /// transaction pool does, without a copy of the whole state
    /// (DECISIONS.md, Q156). Its totals are not the chain's.
    pub fn part_for(&self, addresses: &[Address]) -> State {
        let mut part = State::new();
        for address in addresses {
            if let Some(&wisps) = self.balances.get(address) {
                part.balances.insert(*address, wisps);
            }
            if let Some(record) = self.auth_records.get(address) {
                part.auth_records.insert(*address, record.clone());
            }
        }
        part
    }

    // --- Writing, for the host only -------------------------------------------

    /// Sets a balance. A balance of zero removes the entry.
    pub(crate) fn set_balance(&mut self, address: Address, wisps: Wisps) {
        if wisps == 0 {
            self.balances.remove(&address);
        } else {
            self.balances.insert(address, wisps);
        }
    }

    /// Adds wisps to a balance.
    pub(crate) fn add_to_balance(
        &mut self,
        address: Address,
        wisps: Wisps,
    ) -> Result<(), StateError> {
        let balance = self
            .balance(&address)
            .checked_add(wisps)
            .ok_or(StateError::AmountOverflows)?;
        self.set_balance(address, balance);
        Ok(())
    }

    /// Records one spend: raises the nonce by one, and stores the key if the
    /// transaction supplied it.
    pub(crate) fn record_spend(
        &mut self,
        address: Address,
        supplied_key: Option<&[u8]>,
    ) -> Result<(), StateError> {
        let record = self.auth_records.entry(address).or_default();
        record.nonce = record
            .nonce
            .checked_add(1)
            .ok_or(StateError::NonceExhausted)?;
        if let Some(key) = supplied_key {
            record.public_key = Some(key.to_vec());
        }
        Ok(())
    }

    /// Adds wisps to an address's bucket for a day. Zero wisps add no bucket.
    pub(crate) fn add_to_bucket(
        &mut self,
        day: u64,
        address: Address,
        wisps: Wisps,
    ) -> Result<(), StateError> {
        if wisps == 0 {
            return Ok(());
        }
        let bucket = self.lock_ledger.entry((day, address)).or_insert(0);
        *bucket = bucket
            .checked_add(wisps)
            .ok_or(StateError::AmountOverflows)?;
        Ok(())
    }

    /// Sets one entry from its state tree key bytes and value bytes, as a
    /// stored change gives them. `None` removes the entry. A stored value is
    /// never zero, so a zero balance or bucket is refused.
    pub(crate) fn set_entry(&mut self, key: &[u8], value: Option<&[u8]>) -> Result<(), EntryError> {
        fn bad(reason: impl fmt::Display) -> EntryError {
            EntryError {
                reason: reason.to_string(),
            }
        }
        fn wisps(value: &[u8]) -> Result<Wisps, EntryError> {
            let wisps: Wisps = decode(value).map_err(bad)?;
            if wisps == 0 {
                return Err(bad("a stored amount is zero"));
            }
            Ok(wisps)
        }
        let (&namespace, rest) = key.split_first().ok_or_else(|| bad("an empty key"))?;
        match namespace {
            STATE_NAMESPACE_BALANCES => {
                let address: Address = decode(rest).map_err(bad)?;
                match value {
                    Some(value) => self.balances.insert(address, wisps(value)?),
                    None => self.balances.remove(&address),
                };
            }
            STATE_NAMESPACE_AUTH_RECORDS => {
                let address: Address = decode(rest).map_err(bad)?;
                match value {
                    Some(value) => self
                        .auth_records
                        .insert(address, decode(value).map_err(bad)?),
                    None => self.auth_records.remove(&address),
                };
            }
            STATE_NAMESPACE_LOCK_LEDGER => {
                let (day, address): (u64, Address) = decode(rest).map_err(bad)?;
                match value {
                    Some(value) => self.lock_ledger.insert((day, address), wisps(value)?),
                    None => self.lock_ledger.remove(&(day, address)),
                };
            }
            other => return Err(bad(format!("unknown namespace {other}"))),
        }
        Ok(())
    }

    /// Removes every bucket for a day and returns them, in address order.
    pub(crate) fn take_buckets_for_day(&mut self, day: u64) -> Vec<(Address, Wisps)> {
        let keys: Vec<(u64, Address)> = self
            .lock_ledger
            .range((day, LOWEST_ADDRESS)..=(day, HIGHEST_ADDRESS))
            .map(|(key, _)| *key)
            .collect();
        keys.into_iter()
            .map(|key| {
                let wisps = self
                    .lock_ledger
                    .remove(&key)
                    .expect("the key was just read from the ledger");
                (key.1, wisps)
            })
            .collect()
    }
}
