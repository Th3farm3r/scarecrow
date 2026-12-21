//! Shares and blocks that wait for something the node lacks.
//!
//! Each is kept by the ID of what it lacks: its parent share, an uncle, a
//! block, or its own hash being computed ahead. When that ID is added, only
//! the items that waited for it are tried again. Trying every waiting item
//! after every addition cost the node's thread about W² checks for W items
//! while catching up (DECISIONS.md, Q147).
//!
//! A block and the bare share inside it have the same ID. The block ranks
//! above its share: a share never takes the place of a waiting block, so the
//! block's transactions are not asked for again (Q147).

use std::collections::{BTreeMap, HashMap};

use sc_primitives::Hash256;

/// A waiting item, and why it waits.
pub(crate) struct Entry<I, S> {
    pub(crate) item: I,
    pub(crate) source: S,
    id: Hash256,
    lacks: Hash256,
    rank: u8,
    /// The list's clock when the item began to wait.
    since: u64,
}

impl<I, S> Entry<I, S> {
    /// The ID of what the item lacks.
    pub(crate) fn lacks(&self) -> &Hash256 {
        &self.lacks
    }
}

/// What came of [`WaitingList::push`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Kept {
    /// It waits now.
    Yes,
    /// It waits now, and the oldest item was dropped to make room.
    DroppingTheOldest,
    /// An item of a higher rank waits under the same ID, and stays.
    No,
}

/// The waiting items, oldest first, with at most `capacity` of them.
pub(crate) struct WaitingList<I, S> {
    capacity: usize,
    next: u64,
    /// The time, in the caller's units, that new items are stamped with.
    clock: u64,
    /// When the items taken out since the clock was last set began to
    /// wait, so that one tried again and put back keeps its age.
    taken: HashMap<Hash256, u64>,
    by_age: BTreeMap<u64, Entry<I, S>>,
    by_lack: HashMap<Hash256, Vec<u64>>,
    by_id: HashMap<Hash256, u64>,
}

impl<I, S> WaitingList<I, S> {
    pub(crate) fn new(capacity: usize) -> Self {
        WaitingList {
            capacity: capacity.max(1),
            next: 0,
            clock: 0,
            taken: HashMap::new(),
            by_age: BTreeMap::new(),
            by_lack: HashMap::new(),
            by_id: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.by_age.len()
    }

    /// Sets the time that items pushed from now on began to wait.
    pub(crate) fn set_clock(&mut self, now: u64) {
        self.clock = now;
        self.taken.clear();
    }

    /// Takes out every item that `matches` and has waited longer than
    /// `max_age` by the list's clock. Returns how many.
    pub(crate) fn remove_stale(
        &mut self,
        max_age: u64,
        matches: impl Fn(&Entry<I, S>) -> bool,
    ) -> usize {
        let ages: Vec<u64> = self
            .by_age
            .iter()
            .filter(|(_, entry)| self.clock.saturating_sub(entry.since) > max_age && matches(entry))
            .map(|(&age, _)| age)
            .collect();
        for &age in &ages {
            self.remove(age);
        }
        ages.len()
    }

    pub(crate) fn contains(&self, id: &Hash256) -> bool {
        self.by_id.contains_key(id)
    }

    /// The rank of the item waiting under `id`, if one does.
    pub(crate) fn rank_of(&self, id: &Hash256) -> Option<u8> {
        let age = self.by_id.get(id)?;
        self.by_age.get(age).map(|entry| entry.rank)
    }

    /// Keeps `item`, whose ID is `id`, until `lacks` is added. An item
    /// waiting under the same ID with the same or a lower rank is replaced,
    /// so each ID waits once, for what it lacks now. One of a higher rank
    /// stays, and `item` is not kept.
    pub(crate) fn push(
        &mut self,
        id: Hash256,
        lacks: Hash256,
        rank: u8,
        item: I,
        source: S,
    ) -> Kept {
        // An item tried again and put back keeps the time it began to wait.
        let mut since = self.taken.remove(&id).unwrap_or(self.clock);
        if let Some(&age) = self.by_id.get(&id) {
            if self.by_age.get(&age).is_some_and(|other| other.rank > rank) {
                return Kept::No;
            }
            if let Some(old) = self.remove(age) {
                since = old.since;
            }
        }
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
                rank,
                since,
            },
        );
        if dropped {
            Kept::DroppingTheOldest
        } else {
            Kept::Yes
        }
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
                self.taken.insert(entry.id, entry.since);
                Some(entry)
            })
            .collect()
    }

    /// Takes out the item with this ID.
    pub(crate) fn take(&mut self, id: &Hash256) -> Option<Entry<I, S>> {
        let age = *self.by_id.get(id)?;
        let entry = self.remove(age)?;
        self.taken.insert(entry.id, entry.since);
        Some(entry)
    }

    /// Takes out every item whose source matches.
    pub(crate) fn remove_where(&mut self, matches: impl Fn(&S) -> bool) {
        let ages: Vec<u64> = self
            .by_age
            .iter()
            .filter(|(_, entry)| matches(&entry.source))
            .map(|(&age, _)| age)
            .collect();
        for age in ages {
            self.remove(age);
        }
    }

    /// The IDs of the items, oldest first.
    pub(crate) fn ids(&self) -> Vec<Hash256> {
        self.by_age.values().map(|entry| entry.id).collect()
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
        list.push(h(2), h(1), 0, "two", ());
        list.push(h(3), h(2), 0, "three", ());
        list.push(h(9), h(8), 0, "nine", ());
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
        assert_eq!(list.push(h(2), h(1), 0, "a", ()), Kept::Yes);
        assert_eq!(list.push(h(2), h(7), 0, "a again", ()), Kept::Yes);
        assert_eq!(list.len(), 1);
        assert!(list.take_lacking(&h(1)).is_empty());
        assert_eq!(list.push(h(3), h(1), 0, "b", ()), Kept::Yes);
        assert_eq!(list.push(h(4), h(1), 0, "c", ()), Kept::DroppingTheOldest);
        assert_eq!(list.ids(), [h(3), h(4)]);
        let left: Vec<_> = list
            .take_lacking(&h(1))
            .into_iter()
            .map(|e| e.item)
            .collect();
        assert_eq!(left, ["b", "c"]);
        assert_eq!(list.len(), 0);
        assert!(list.take_lacking(&h(1)).is_empty());
    }

    #[test]
    fn a_block_keeps_its_place_and_takes_the_place_of_its_share() {
        let mut list = WaitingList::new(10);
        assert_eq!(list.push(h(5), h(4), 1, "block", ()), Kept::Yes);
        assert_eq!(list.push(h(5), h(4), 0, "its share", ()), Kept::No);
        assert_eq!(list.rank_of(&h(5)), Some(1));
        let freed: Vec<_> = list
            .take_lacking(&h(4))
            .into_iter()
            .map(|e| e.item)
            .collect();
        assert_eq!(freed, ["block"]);
        assert_eq!(list.push(h(6), h(5), 0, "a share", ()), Kept::Yes);
        assert_eq!(list.push(h(6), h(5), 1, "its block", ()), Kept::Yes);
        let freed: Vec<_> = list
            .take_lacking(&h(5))
            .into_iter()
            .map(|e| e.item)
            .collect();
        assert_eq!(freed, ["its block"]);
        assert_eq!(list.len(), 0);
    }

    #[test]
    fn items_that_waited_too_long_can_be_taken_out() {
        let mut list = WaitingList::new(10);
        list.set_clock(5);
        list.push(h(2), h(1), 0, "old", 'a');
        list.push(h(3), h(1), 0, "old, kept", 'b');
        list.set_clock(9);
        list.push(h(4), h(1), 0, "new", 'a');
        // Taken out to be tried again and put back, it keeps its age.
        let tried = list.take(&h(2)).unwrap();
        list.push(h(2), h(1), 0, tried.item, 'a');
        list.set_clock(16);
        assert_eq!(list.remove_stale(10, |entry| entry.source == 'a'), 1);
        assert_eq!(list.ids(), [h(3), h(4)]);
        list.set_clock(20);
        assert_eq!(list.remove_stale(10, |_| true), 2);
        assert!(list.take_lacking(&h(1)).is_empty());
    }

    #[test]
    fn items_of_one_source_can_be_taken_out() {
        let mut list = WaitingList::new(10);
        list.push(h(2), h(1), 0, "from a", 'a');
        list.push(h(3), h(1), 0, "from b", 'b');
        list.push(h(4), h(3), 0, "from a too", 'a');
        list.remove_where(|source| *source == 'a');
        assert_eq!(list.ids(), [h(3)]);
        let freed: Vec<_> = list
            .take_lacking(&h(1))
            .into_iter()
            .map(|e| e.item)
            .collect();
        assert_eq!(freed, ["from b"]);
        assert!(list.take_lacking(&h(3)).is_empty());
    }
}
