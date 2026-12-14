//! The change one block makes to the state.
//!
//! A node keeps the whole state only for its best block. For the other
//! recent blocks it keeps each block's change, with the value of every entry
//! before and after, so it can step from the best block's state to the state
//! of any nearby block: back along the best chain, then forward along the
//! other branch. The same changes are what the stored state tree writes as a
//! new version.
//!
//! A change names entries by their state tree key bytes, and holds their
//! value bytes, as in [`crate::state_root`].

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use borsh::{BorshDeserialize, BorshSerialize};

use crate::state::State;
use crate::state_root::state_entries;

/// The change to one entry of the state. `None` means the entry is absent.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct StateChange {
    /// The entry's key bytes.
    pub key: Vec<u8>,
    /// Its value bytes before the block.
    pub before: Option<Vec<u8>>,
    /// Its value bytes after the block.
    pub after: Option<Vec<u8>>,
}

/// Every entry one block changes, in key order, each once.
#[derive(Clone, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct StateDiff {
    changes: Vec<StateChange>,
}

/// Bytes that do not form an entry of the state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryError {
    /// What is wrong with them.
    pub reason: String,
}

impl fmt::Display for EntryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not a state entry: {}", self.reason)
    }
}

impl std::error::Error for EntryError {}

impl StateDiff {
    /// The change that turns `before` into `after`.
    pub fn between(before: &State, after: &State) -> StateDiff {
        let old: BTreeMap<Vec<u8>, Vec<u8>> = state_entries(before).into_iter().collect();
        let new: BTreeMap<Vec<u8>, Vec<u8>> = state_entries(after).into_iter().collect();
        let mut changes = Vec::new();
        let mut old_entries = old.into_iter().peekable();
        let mut new_entries = new.into_iter().peekable();
        loop {
            let order = match (old_entries.peek(), new_entries.peek()) {
                (None, None) => break,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some((old_key, _)), Some((new_key, _))) => old_key.cmp(new_key),
            };
            match order {
                Ordering::Less => {
                    let (key, value) = old_entries.next().expect("peeked");
                    changes.push(StateChange {
                        key,
                        before: Some(value),
                        after: None,
                    });
                }
                Ordering::Greater => {
                    let (key, value) = new_entries.next().expect("peeked");
                    changes.push(StateChange {
                        key,
                        before: None,
                        after: Some(value),
                    });
                }
                Ordering::Equal => {
                    let (key, old_value) = old_entries.next().expect("peeked");
                    let (_, new_value) = new_entries.next().expect("peeked");
                    if old_value != new_value {
                        changes.push(StateChange {
                            key,
                            before: Some(old_value),
                            after: Some(new_value),
                        });
                    }
                }
            }
        }
        StateDiff { changes }
    }

    /// Every changed entry, in key order.
    pub fn changes(&self) -> &[StateChange] {
        &self.changes
    }

    /// Turns the state before the block into the state after it.
    pub fn apply(&self, state: &mut State) -> Result<(), EntryError> {
        for change in &self.changes {
            state.set_entry(&change.key, change.after.as_deref())?;
        }
        Ok(())
    }

    /// Turns the state after the block back into the state before it.
    pub fn undo(&self, state: &mut State) -> Result<(), EntryError> {
        for change in &self.changes {
            state.set_entry(&change.key, change.before.as_deref())?;
        }
        Ok(())
    }
}
