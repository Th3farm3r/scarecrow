//! Shares and blocks that wait for something the node lacks.
//!
//! Each is kept by the ID of what it lacks: its parent share, an uncle, a
//! block, or its own hash being computed ahead. When that ID is added, only
//! the items that waited for it are tried again. Trying every waiting item
//! after every addition cost the node's thread about W² checks for W items
//! while catching up (to-agent/0070).

use std::collections::{BTreeMap, HashMap};

use sc_primitives::Hash256;

/// A waiting item, and why it waits.
pub(crate) struct Entry<I, S> {
    pub(crate) item: I,
    pub(crate) source: S,
    id: Hash256,
    lacks: Hash256,
}

/// The waiting items, oldest first, with at most `capacity` of them.
pub(crate) struct WaitingList<I, S> {
    capacity: usize,
    next: u64,
    by_age: BTreeMap<u64, Entry<I, S>>,
    by_lack: HashMap<Hash256, Vec<u64>>,
    by_id: HashMap<Hash256, u64>,
}

impl<I, S> WaitingList<I, S> {
    pub(crate) fn new(capacity: usize) -> Self {
        WaitingList {
            capacity: capacity.max(1),
            next: 0,
            by_age: BTreeMap::new(),
            by_lack: HashMap::new(),
            by_id: HashMap::new(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.by_age.len()
    }

    pub(crate) fn contains(&self, id: &Hash256) -> bool {
        self.by_id.contains_key(id)
    }

    /// Keeps `item`, whose ID is `id`, until `lacks` is added. An item that
    /// waits already is kept once, for what it lacks now. Returns whether the
    /// oldest item was dropped to make room.
    pub(crate) fn push(&mut self, id: Hash256, lacks: Hash256, item: I, source: S) -> bool {
        self.take(&id);
        let mut dropped = false;
        if self.by_age.len() >= self.capacity
            && let Some((&age, _)) = self.by_age.first_key_value()
        {
            self.remove(age);
            dropped = true;
        }
        let age = self.next;
        self.next += 1;
        self.by_lack.entry(lacks).or_default().push(age);
        self.by_id.insert(id, age);
        self.by_age.insert(
            age,
            Entry {
                item,
                source,
                id,
                lacks,
            },
        );
        dropped
    }

    /// Takes out the items that wait for `lacks`, oldest first.
    pub(crate) fn take_lacking(&mut self, lacks: &Hash256) -> Vec<Entry<I, S>> {
        let Some(mut ages) = self.by_lack.remove(lacks) else {
            return Vec::new();
        };
        ages.sort_unstable();
        ages.into_iter()
            .filter_map(|age| {
                let entry = self.by_age.remove(&age)?;
                self.by_id.remove(&entry.id);
                Some(entry)
            })
            .collect()
    }

    /// Takes out the item with this ID.
    pub(crate) fn take(&mut self, id: &Hash256) -> Option<Entry<I, S>> {
        let age = *self.by_id.get(id)?;
        self.remove(age)
    }

    /// Takes out every item, oldest first.
    pub(crate) fn take_all(&mut self) -> Vec<Entry<I, S>> {
        self.by_lack.clear();
        self.by_id.clear();
        std::mem::take(&mut self.by_age).into_values().collect()
    }

    /// The items, oldest first.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Entry<I, S>> {
        self.by_age.values()
    }

    fn remove(&mut self, age: u64) -> Option<Entry<I, S>> {
        let entry = self.by_age.remove(&age)?;
        self.by_id.remove(&entry.id);
        if let Some(ages) = self.by_lack.get_mut(&entry.lacks) {
            ages.retain(|&other| other != age);
            if ages.is_empty() {
                self.by_lack.remove(&entry.lacks);
            }
        }
        Some(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(byte: u8) -> Hash256 {
        Hash256([byte; 32])
    }

    #[test]
    fn an_addition_frees_only_what_waited_for_it() {
        let mut list = WaitingList::new(10);
        list.push(h(2), h(1), "two", ());
        list.push(h(3), h(2), "three", ());
        list.push(h(9), h(8), "nine", ());
        assert_eq!(list.take_lacking(&h(5)).len(), 0);
        let freed: Vec<_> = list
            .take_lacking(&h(1))
            .into_iter()
            .map(|e| e.item)
            .collect();
        assert_eq!(freed, ["two"]);
        assert!(!list.contains(&h(2)) && list.contains(&h(3)) && list.contains(&h(9)));
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn the_oldest_is_dropped_when_full_and_an_item_is_kept_once() {
        let mut list = WaitingList::new(2);
        assert!(!list.push(h(2), h(1), "a", ()));
        assert!(!list.push(h(2), h(7), "a again", ()));
        assert_eq!(list.len(), 1);
        assert!(list.take_lacking(&h(1)).is_empty());
        assert!(!list.push(h(3), h(1), "b", ()));
        assert!(list.push(h(4), h(1), "c", ()));
        let left: Vec<_> = list.take_all().into_iter().map(|e| e.item).collect();
        assert_eq!(left, ["b", "c"]);
        assert_eq!(list.len(), 0);
        assert!(list.take_lacking(&h(1)).is_empty());
    }
}
