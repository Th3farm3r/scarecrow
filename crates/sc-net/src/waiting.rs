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
//!
//! The list is limited in bytes as well as in items, and what came unasked,
//! by gossip, is limited per peer. Unasked items go first when room is
//! needed, and never push out items that were asked for (Q153).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use libp2p::PeerId;
use sc_primitives::Hash256;

/// How much the list holds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// Items in all.
    pub(crate) items: usize,
    /// Bytes in all.
    pub(crate) bytes: usize,
    /// Unasked items from one peer.
    pub(crate) items_per_peer: usize,
    /// Bytes of unasked items from one peer.
    pub(crate) bytes_per_peer: usize,
    /// Bytes of unasked blocks, from every peer.
    pub(crate) unasked_block_bytes: usize,
}

impl Limits {
    /// Only a limit in items, for tests of the rest.
    #[cfg(test)]
    fn items(items: usize) -> Limits {
        Limits {
            items,
            bytes: usize::MAX,
            items_per_peer: usize::MAX,
            bytes_per_peer: usize::MAX,
            unasked_block_bytes: usize::MAX,
        }
    }
}

/// A waiting item, and why it waits.
pub(crate) struct Entry<I, S> {
    pub(crate) item: I,
    pub(crate) source: S,
    id: Hash256,
    lacks: Hash256,
    rank: u8,
    /// The list's clock when the item began to wait.
    since: u64,
    /// Its size in bytes, measured once when it came.
    size: usize,
    /// The peer it came from unasked, if it did.
    unasked_from: Option<PeerId>,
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
    /// There is no room for it: it came unasked, and only what was asked
    /// for waits, or it is larger than its sender's share.
    NoRoom,
}

/// The waiting items, oldest first, within their [`Limits`].
pub(crate) struct WaitingList<I, S> {
    limits: Limits,
    next: u64,
    /// The time, in the caller's units, that new items are stamped with.
    clock: u64,
    /// When the items taken out since the clock was last set began to
    /// wait, so that one tried again and put back keeps its age.
    taken: HashMap<Hash256, u64>,
    by_age: BTreeMap<u64, Entry<I, S>>,
    by_lack: HashMap<Hash256, Vec<u64>>,
    by_id: HashMap<Hash256, u64>,
    /// The bytes of every item.
    bytes: usize,
    /// The items that came unasked, oldest first.
    unasked: BTreeSet<u64>,
    /// Of those, the blocks, and their bytes.
    unasked_blocks: BTreeSet<u64>,
    unasked_block_bytes: usize,
    /// Each peer's unasked items, oldest first, and their bytes.
    per_peer: HashMap<PeerId, (BTreeSet<u64>, usize)>,
}

impl<I, S> WaitingList<I, S> {
    /// A list that holds at most `capacity` items, with no other limit.
    #[cfg(test)]
    pub(crate) fn new(capacity: usize) -> Self {
        WaitingList::with_limits(Limits::items(capacity))
    }

    pub(crate) fn with_limits(limits: Limits) -> Self {
        WaitingList {
            limits: Limits {
                items: limits.items.max(1),
                ..limits
            },
            next: 0,
            clock: 0,
            taken: HashMap::new(),
            by_age: BTreeMap::new(),
            by_lack: HashMap::new(),
            by_id: HashMap::new(),
            bytes: 0,
            unasked: BTreeSet::new(),
            unasked_blocks: BTreeSet::new(),
            unasked_block_bytes: 0,
            per_peer: HashMap::new(),
        }
    }

    /// The bytes of every waiting item.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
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

    /// The item waiting under `id`, if one does.
    pub(crate) fn get(&self, id: &Hash256) -> Option<&Entry<I, S>> {
        self.by_age.get(self.by_id.get(id)?)
    }

    /// Keeps `item` as an item that was asked for, of no size. See
    /// [`WaitingList::push_sized`].
    #[cfg(test)]
    pub(crate) fn push(
        &mut self,
        id: Hash256,
        lacks: Hash256,
        rank: u8,
        item: I,
        source: S,
    ) -> Kept {
        self.push_sized(id, lacks, rank, item, source, 0, None)
    }

    /// Keeps `item`, whose ID is `id`, until `lacks` is added. An item
    /// waiting under the same ID with the same or a lower rank is replaced,
    /// so each ID waits once, for what it lacks now. One of a higher rank
    /// stays, and `item` is not kept.
    ///
    /// `size` is its size in bytes, and `unasked_from` the peer it came
    /// from unasked, if it did. To make room, in turn:
    /// - an unasked item first drops its sender's oldest unasked items,
    ///   and an unasked block the oldest unasked blocks;
    /// - then the oldest unasked items go, and only then, for an item that
    ///   was asked for, the oldest of the rest. An unasked item never
    ///   pushes out one that was asked for: it is not kept.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_sized(
        &mut self,
        id: Hash256,
        lacks: Hash256,
        rank: u8,
        item: I,
        source: S,
        size: usize,
        unasked_from: Option<PeerId>,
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
        if size > self.limits.bytes || (unasked_from.is_some() && size > self.limits.bytes_per_peer)
        {
            return Kept::NoRoom;
        }
        let mut dropped = false;
        if let Some(peer) = unasked_from {
            loop {
                let (ages, bytes) = self.per_peer.get(&peer).cloned().unwrap_or_default();
                if ages.len() < self.limits.items_per_peer
                    && bytes + size <= self.limits.bytes_per_peer
                {
                    break;
                }
                let Some(&oldest) = ages.first() else {
                    return Kept::NoRoom;
                };
                self.remove(oldest);
                dropped = true;
            }
            if rank > 0 {
                while self.unasked_block_bytes + size > self.limits.unasked_block_bytes {
                    let Some(&oldest) = self.unasked_blocks.first() else {
                        return Kept::NoRoom;
                    };
                    self.remove(oldest);
                    dropped = true;
                }
            }
        }
        while self.by_age.len() >= self.limits.items || self.bytes + size > self.limits.bytes {
            let oldest = match self.unasked.first() {
                Some(&age) => age,
                None if unasked_from.is_some() => return Kept::NoRoom,
                None => match self.by_age.first_key_value() {
                    Some((&age, _)) => age,
                    None => return Kept::NoRoom,
                },
            };
            self.remove(oldest);
            dropped = true;
        }
        let age = self.next;
        self.next += 1;
        self.by_lack.entry(lacks).or_default().push(age);
        self.by_id.insert(id, age);
        self.bytes += size;
        if let Some(peer) = unasked_from {
            self.unasked.insert(age);
            if rank > 0 {
                self.unasked_blocks.insert(age);
                self.unasked_block_bytes += size;
            }
            let (ages, bytes) = self.per_peer.entry(peer).or_default();
            ages.insert(age);
            *bytes += size;
        }
        self.by_age.insert(
            age,
            Entry {
                item,
                source,
                id,
                lacks,
                rank,
                since,
                size,
                unasked_from,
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
                let entry = self.remove(age)?;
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
    #[cfg(test)]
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
        self.bytes -= entry.size;
        if let Some(peer) = entry.unasked_from {
            self.unasked.remove(&age);
            if self.unasked_blocks.remove(&age) {
                self.unasked_block_bytes -= entry.size;
            }
            if let Some((ages, bytes)) = self.per_peer.get_mut(&peer) {
                ages.remove(&age);
                *bytes -= entry.size;
                if ages.is_empty() {
                    self.per_peer.remove(&peer);
                }
            }
        }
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

    fn limits() -> Limits {
        Limits {
            items: 10,
            bytes: 100,
            items_per_peer: 3,
            bytes_per_peer: 40,
            unasked_block_bytes: 30,
        }
    }

    #[test]
    fn a_peer_s_unasked_items_are_limited_in_number_and_bytes() {
        let mut list = WaitingList::with_limits(limits());
        let (a, b) = (PeerId::random(), PeerId::random());
        for byte in 1..=3 {
            assert_eq!(
                list.push_sized(h(byte), h(0), 0, byte, (), 5, Some(a)),
                Kept::Yes
            );
        }
        // A fourth from a drops a's oldest, not b's.
        list.push_sized(h(10), h(0), 0, 10, (), 5, Some(b));
        assert_eq!(
            list.push_sized(h(4), h(0), 0, 4, (), 5, Some(a)),
            Kept::DroppingTheOldest
        );
        assert_eq!(list.ids(), [h(2), h(3), h(10), h(4)]);
        // 40 bytes from one peer at most.
        list.push_sized(h(5), h(0), 0, 5, (), 30, Some(a));
        assert_eq!(list.ids(), [h(3), h(10), h(4), h(5)]);
        assert_eq!(list.bytes(), 45);
        assert_eq!(
            list.push_sized(h(6), h(0), 0, 6, (), 41, Some(a)),
            Kept::NoRoom
        );
        assert_eq!(list.ids(), [h(3), h(10), h(4), h(5)]);
    }

    #[test]
    fn unasked_blocks_share_a_small_part() {
        let mut list = WaitingList::with_limits(limits());
        let (a, b) = (PeerId::random(), PeerId::random());
        list.push_sized(h(1), h(0), 1, 1, (), 20, Some(a));
        list.push_sized(h(2), h(0), 0, 2, (), 20, Some(a));
        // Blocks from every peer share 30 bytes: b's drops a's.
        list.push_sized(h(3), h(0), 1, 3, (), 20, Some(b));
        assert_eq!(list.ids(), [h(2), h(3)]);
        // A block that was asked for is not counted.
        list.push_sized(h(4), h(0), 1, 4, (), 20, None);
        assert_eq!(list.ids(), [h(2), h(3), h(4)]);
    }

    #[test]
    fn unasked_items_never_push_out_asked_ones() {
        let mut list = WaitingList::with_limits(limits());
        let a = PeerId::random();
        for byte in 1..=4 {
            list.push_sized(h(byte), h(0), 0, byte, (), 25, None);
        }
        assert_eq!(list.bytes(), 100);
        assert_eq!(
            list.push_sized(h(9), h(0), 0, 9, (), 1, Some(a)),
            Kept::NoRoom
        );
        // An asked item pushes out the oldest unasked one first.
        let mut list = WaitingList::with_limits(limits());
        list.push_sized(h(1), h(0), 0, 1, (), 30, None);
        list.push_sized(h(2), h(0), 0, 2, (), 30, Some(a));
        list.push_sized(h(3), h(0), 0, 3, (), 30, None);
        list.push_sized(h(4), h(0), 0, 4, (), 30, None);
        assert_eq!(list.ids(), [h(1), h(3), h(4)]);
        // And then the oldest asked one.
        list.push_sized(h(5), h(0), 0, 5, (), 30, None);
        assert_eq!(list.ids(), [h(3), h(4), h(5)]);
        assert_eq!(list.bytes(), 90);
        // Bytes are given back as items leave.
        assert_eq!(list.take_lacking(&h(0)).len(), 3);
        assert_eq!(list.bytes(), 0);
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
