//! The shares a node knows.
//!
//! Every share in the store has passed the share rules, and so have all its
//! ancestors and uncles. There are two ways in: [`ShareStore::insert`] takes a
//! share that [`crate::check::check_share`] has checked, and
//! [`ShareStore::on_disk`] reads the shares this node stored itself.
//!
//! A node has every share on disk. In memory it holds those from a height on,
//! the floor, which rises with the chain. What is below is read from the disk
//! when asked for. **A read below the floor is slower, and never different:**
//! no function here says where the floor is, and no walk ends at it
//! (DECISIONS.md, Q183).
//!
//! Pruning removes shares, but only whole branches that leave the best share
//! chain (see [`crate::prune`]), so every share in the store still has its
//! ancestors.
//!
//! The maps are ordered, so every walk over the store is in one fixed order.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Read, Write};
use std::sync::Arc;

use borsh::{BorshDeserialize, BorshSerialize};
use sc_crypto::share_id;
use sc_pow::meets_difficulty;
use sc_primitives::{Hash256, Hashes, RuleHeights, Share, ShareHeader};

use crate::check::CheckedShare;
use crate::persist::StorageError;

/// What a node knows of the work in a share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    /// Its proof-of-work hash, which meets its difficulty.
    Hashed(Hash256),
    /// A release vouches for it, and the hash was not computed: there is none
    /// to read, and nothing that could be taken for one (DECISIONS.md, Q184).
    Vouched {
        /// Whether the share is a block by work.
        is_block: bool,
    },
}

impl Work {
    /// Whether a share with this work is a block by work: its hash meets its
    /// candidate's block difficulty, or the release says so.
    pub fn is_block(&self, share: &Share) -> bool {
        match self {
            Work::Hashed(hash) => meets_difficulty(hash, share.candidate.block_difficulty),
            Work::Vouched { is_block } => *is_block,
        }
    }
}

/// A share in the store, with what the node worked out when it checked it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredShare {
    id: Hash256,
    share: Share,
    work: Option<Work>,
    cumulative_difficulty: u128,
    arrival: u64,
    /// The newest block on this share's chain, by work: this share if its
    /// hash meets its candidate's block difficulty, otherwise its parent's
    /// newest block (DECISIONS.md, Q149).
    newest_block: Hash256,
}

impl StoredShare {
    /// The share's ID.
    pub fn id(&self) -> &Hash256 {
        &self.id
    }

    /// The share: its header and its block candidate.
    pub fn share(&self) -> &Share {
        &self.share
    }

    /// The share's header.
    pub fn header(&self) -> &ShareHeader {
        &self.share.header
    }

    /// The share's height.
    pub fn height(&self) -> u64 {
        self.share.header.share_height
    }

    /// What is known of its work. The genesis share has none.
    pub fn work(&self) -> Option<Work> {
        self.work
    }

    /// The proof-of-work hash. The genesis share has none, and for a share
    /// that a release vouches for it was not computed.
    pub fn pow_hash(&self) -> Option<&Hash256> {
        match &self.work {
            Some(Work::Hashed(hash)) => Some(hash),
            Some(Work::Vouched { .. }) | None => None,
        }
    }

    /// The difficulty of this share, its ancestors and all their uncles,
    /// added up. The genesis share counts for nothing.
    pub fn cumulative_difficulty(&self) -> u128 {
        self.cumulative_difficulty
    }

    /// The position of this share in the order this node received shares.
    /// It breaks ties in fork choice and is not part of consensus.
    pub fn arrival(&self) -> u64 {
        self.arrival
    }

    /// The newest block on this share's chain, by work: the ID of this share
    /// or of its nearest ancestor whose hash meets its candidate's block
    /// difficulty. Whether that block's body is known or valid does not
    /// matter, so every node gets the same answer. The candidate of a child
    /// of this share must name it (Q149).
    pub fn newest_block(&self) -> &Hash256 {
        &self.newest_block
    }

    /// Whether this share is a block by work: its hash meets its
    /// candidate's block difficulty. The genesis share is the genesis
    /// block.
    pub fn is_block_by_work(&self) -> bool {
        self.newest_block == self.id
    }

    /// A share as it was stored, with the newest block on its chain.
    pub fn from_record(id: Hash256, record: ShareRecord, newest_block: Hash256) -> StoredShare {
        StoredShare {
            id,
            share: record.share,
            work: Some(record.work),
            cumulative_difficulty: record.cumulative_difficulty,
            arrival: record.arrival,
            newest_block,
        }
    }

    /// What this node stores of the share, to load it again after a
    /// restart. The genesis share is a constant and has no record.
    pub fn record(&self) -> Option<ShareRecord> {
        Some(ShareRecord {
            share: self.share.clone(),
            work: self.work?,
            cumulative_difficulty: self.cumulative_difficulty,
            arrival: self.arrival,
        })
    }
}

/// A share as this node stores it on disk: the share, and what the node
/// worked out when it checked it.
///
/// A record with a hash is written as it was before releases vouched for
/// shares: the share, which begins with its version, the hash and the rest. One
/// without begins with [`VOUCHED`], which is no version, and says in the next
/// byte whether the share is a block. An older release that meets one stops and
/// says that its data is corrupt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareRecord {
    /// The share: its header and its block candidate.
    pub share: Share,
    /// What is known of its work.
    pub work: Work,
    /// The cumulative difficulty of its chain, up to and including it.
    pub cumulative_difficulty: u128,
    /// Its position in the order this node received shares.
    pub arrival: u64,
}

/// The first byte of the record of a share without a hash.
pub const VOUCHED: u8 = 0xFF;

impl BorshSerialize for ShareRecord {
    fn serialize<W: Write>(&self, writer: &mut W) -> io::Result<()> {
        match &self.work {
            Work::Hashed(hash) => {
                if self.share.header.version == VOUCHED {
                    return Err(io::Error::other("a share version that marks no hash"));
                }
                self.share.serialize(writer)?;
                hash.serialize(writer)?;
            }
            Work::Vouched { is_block } => {
                VOUCHED.serialize(writer)?;
                is_block.serialize(writer)?;
                self.share.serialize(writer)?;
            }
        }
        self.cumulative_difficulty.serialize(writer)?;
        self.arrival.serialize(writer)
    }
}

impl BorshDeserialize for ShareRecord {
    fn deserialize_reader<R: Read>(reader: &mut R) -> io::Result<ShareRecord> {
        let first = u8::deserialize_reader(reader)?;
        let (share, work) = if first == VOUCHED {
            let is_block = bool::deserialize_reader(reader)?;
            (
                Share::deserialize_reader(reader)?,
                Work::Vouched { is_block },
            )
        } else {
            let share = Share::deserialize_reader(&mut [first].chain(&mut *reader))?;
            (share, Work::Hashed(Hash256::deserialize_reader(reader)?))
        };
        Ok(ShareRecord {
            share,
            work,
            cumulative_difficulty: u128::deserialize_reader(reader)?,
            arrival: u64::deserialize_reader(reader)?,
        })
    }
}

/// The stored shares, as the store reads those it does not hold in memory.
/// `sc-chain` reads them from the node's database.
pub trait SharesOnDisk: Send + Sync {
    /// The share with this ID, if it is stored.
    fn share(&self, id: &Hash256) -> Result<Option<StoredShare>, StorageError>;
    /// Whether the share with this ID is stored.
    fn holds(&self, id: &Hash256) -> Result<bool, StorageError>;
    /// The IDs of the stored shares at a height, in order of arrival.
    fn ids_at_height(&self, height: u64) -> Result<Hashes, StorageError>;
}

/// How many old shares, and how many heights, the store remembers at least of
/// those it read last. It may be twice as many. The payouts of neighbouring
/// blocks count nearly the same shares, and a payout window with its uncles has
/// to fit, or every block would read part of its window again.
pub const OLD_SHARES_REMEMBERED: usize = 4_096;

/// What was read last. When the newer half is full, the older half goes.
#[derive(Clone, Debug)]
struct Recent<K, V> {
    newer: BTreeMap<K, V>,
    older: BTreeMap<K, V>,
}

impl<K: Ord + Copy, V: Clone> Recent<K, V> {
    fn new() -> Recent<K, V> {
        Recent {
            newer: BTreeMap::new(),
            older: BTreeMap::new(),
        }
    }

    fn get(&mut self, key: &K) -> Option<V> {
        if let Some(value) = self.newer.get(key) {
            return Some(value.clone());
        }
        let value = self.older.remove(key)?;
        self.put(*key, value.clone());
        Some(value)
    }

    fn put(&mut self, key: K, value: V) {
        if self.newer.len() >= OLD_SHARES_REMEMBERED {
            self.older = std::mem::take(&mut self.newer);
        }
        self.newer.insert(key, value);
    }

    fn forget(&mut self, key: &K) {
        self.newer.remove(key);
        self.older.remove(key);
    }
}

/// The shares below the floor.
#[derive(Clone)]
struct OldShares {
    disk: Arc<dyn SharesOnDisk>,
    shares: RefCell<Recent<Hash256, Arc<StoredShare>>>,
    heights: RefCell<Recent<u64, Hashes>>,
}

impl fmt::Debug for OldShares {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OldShares").finish_non_exhaustive()
    }
}

impl OldShares {
    fn share(&self, id: &Hash256) -> Option<Arc<StoredShare>> {
        if let Some(share) = self.shares.borrow_mut().get(id) {
            return Some(share);
        }
        let share = Arc::new(or_stop(self.disk.share(id))?);
        self.shares.borrow_mut().put(*id, Arc::clone(&share));
        Some(share)
    }

    fn holds(&self, id: &Hash256) -> bool {
        self.shares.borrow_mut().get(id).is_some() || or_stop(self.disk.holds(id))
    }

    fn ids_at_height(&self, height: u64) -> Hashes {
        if let Some(ids) = self.heights.borrow_mut().get(&height) {
            return ids;
        }
        let ids = or_stop(self.disk.ids_at_height(height));
        self.heights.borrow_mut().put(height, ids.clone());
        ids
    }
}

/// What was read, or the end of this thread with the error as its reason.
///
/// A share that cannot be read is not an unknown share: a node that took it
/// for one would refuse what others accept. So nothing may go on after such
/// an error, and nobody who asks for a share has to handle it. Whoever waits
/// for the node's thread gets the [`StorageError`] itself.
fn or_stop<T>(read: Result<T, StorageError>) -> T {
    read.unwrap_or_else(|error| std::panic::resume_unwind(Box::new(error)))
}

/// The shares a node knows.
#[derive(Clone, Debug)]
pub struct ShareStore {
    genesis: Arc<StoredShare>,
    /// The shares in memory: every one from the floor on.
    shares: BTreeMap<Hash256, Arc<StoredShare>>,
    /// The IDs of the shares that name each share in memory as their parent.
    children: BTreeMap<Hash256, Hashes>,
    /// The IDs of the shares at each height from the floor on, in order of
    /// arrival.
    by_height: BTreeMap<u64, Hashes>,
    /// The lowest height whose shares are in memory. It only rises, and only
    /// where there is a disk.
    floor: u64,
    /// Where the shares below the floor are. A store without one holds
    /// everything in memory. Tests use it.
    old: Option<OldShares>,
    /// How many shares there are, the genesis share included.
    count: usize,
    /// The heights from which the share rules change.
    heights: RuleHeights,
    /// The arrival number the next share gets. It only grows, so pruning
    /// never makes two shares share a number.
    next_arrival: u64,
}

impl ShareStore {
    /// A store that holds only the genesis share. The genesis share is not
    /// checked: it has no parent and no proof of work, and it is a constant.
    pub fn new(genesis: Share, heights: RuleHeights) -> ShareStore {
        let genesis_id = share_id(&genesis.header);
        let genesis = Arc::new(StoredShare {
            id: genesis_id,
            share: genesis,
            work: None,
            cumulative_difficulty: 0,
            arrival: 0,
            newest_block: genesis_id,
        });
        let mut store = ShareStore {
            genesis: Arc::clone(&genesis),
            shares: BTreeMap::new(),
            children: BTreeMap::new(),
            by_height: BTreeMap::new(),
            floor: 0,
            old: None,
            count: 1,
            heights,
            next_arrival: 1,
        };
        store.place(genesis);
        store
    }

    /// The genesis share and the `stored` shares that are on `disk`, those
    /// from the height `floor` on in memory. They were checked when they
    /// arrived and are not checked again.
    pub fn on_disk(
        genesis: Share,
        heights: RuleHeights,
        disk: Arc<dyn SharesOnDisk>,
        floor: u64,
        stored: usize,
        next_arrival: u64,
    ) -> Result<ShareStore, StorageError> {
        let mut store = ShareStore::new(genesis, heights);
        store.next_arrival = next_arrival;
        store.count += stored;
        store.raise_floor_to(floor);
        for height in floor.max(1)..=u64::MAX {
            let ids = disk.ids_at_height(height)?;
            if ids.is_empty() {
                break;
            }
            for id in ids.as_slice() {
                let share = disk.share(id)?.ok_or_else(|| {
                    StorageError::Corrupt(format!("share {id} is listed and not stored"))
                })?;
                store.place(Arc::new(share));
            }
        }
        store.old = Some(OldShares {
            disk,
            shares: RefCell::new(Recent::new()),
            heights: RefCell::new(Recent::new()),
        });
        Ok(store)
    }

    /// Adds a share that has passed every rule, and returns it as stored.
    /// Adding a share that is already in the store changes nothing.
    ///
    /// Where there is a disk, the caller stores the share there before it
    /// asks the store for anything else.
    pub fn insert(&mut self, checked: CheckedShare) -> Arc<StoredShare> {
        let (id, share, work, cumulative_difficulty) = checked.into_parts();
        if let Some(held) = self.get(&id) {
            return held;
        }
        let arrival = self.next_arrival;
        self.next_arrival += 1;
        let newest_block = self.newest_block_of(&id, &share, &work);
        let stored = Arc::new(StoredShare {
            id,
            share,
            work: Some(work),
            cumulative_difficulty,
            arrival,
            newest_block,
        });
        self.count += 1;
        if stored.height() >= self.floor {
            self.place(Arc::clone(&stored));
        } else if let Some(old) = &self.old {
            old.heights.borrow_mut().forget(&stored.height());
        }
        stored
    }

    /// The newest block on the chain of a share that is about to be placed:
    /// the share itself if it is a block by work, otherwise its parent's newest
    /// block.
    fn newest_block_of(&self, id: &Hash256, share: &Share, work: &Work) -> Hash256 {
        if work.is_block(share) {
            return *id;
        }
        let parent = self.get(&share.header.prev_share);
        // The fallback to genesis is right only because pruning never
        // removes the parent of a kept share (Q150): a share is placed after
        // its parent.
        debug_assert!(
            parent.is_some(),
            "a share is placed before its parent {}",
            share.header.prev_share
        );
        parent.map_or(self.genesis.id, |parent| parent.newest_block)
    }

    /// Removes a share at `height` that pruning chose, from memory. From the
    /// disk, the caller has removed it. The genesis share is never removed,
    /// and neither is a share that still has children.
    pub(crate) fn remove(&mut self, id: &Hash256, height: u64) {
        if *id == self.genesis.id {
            return;
        }
        if height < self.floor {
            if let Some(old) = &self.old {
                old.shares.borrow_mut().forget(id);
                old.heights.borrow_mut().forget(&height);
                self.count -= 1;
            }
            return;
        }
        if self.children.get(id).is_some_and(|c| !c.is_empty()) {
            return;
        }
        let Some(stored) = self.shares.remove(id) else {
            return;
        };
        self.count -= 1;
        if let Some(siblings) = self.children.get_mut(&stored.header().prev_share) {
            siblings.retain(|child| child != id);
            if siblings.is_empty() {
                self.children.remove(&stored.header().prev_share);
            }
        }
        if let Some(at_height) = self.by_height.get_mut(&height) {
            at_height.retain(|other| other != id);
            if at_height.is_empty() {
                self.by_height.remove(&height);
            }
        }
        self.children.remove(id);
    }

    /// Lets go of the shares in memory below `floor`. They are read from the
    /// disk from now on. Without a disk it does nothing.
    pub fn raise_floor(&mut self, floor: u64) {
        if self.old.is_some() {
            self.raise_floor_to(floor);
        }
    }

    fn raise_floor_to(&mut self, floor: u64) {
        while let Some(lowest) = self.by_height.first_entry() {
            if *lowest.key() >= floor {
                break;
            }
            for id in lowest.remove().as_slice() {
                self.shares.remove(id);
                self.children.remove(id);
            }
        }
        self.floor = self.floor.max(floor);
    }

    /// How many shares are in memory. What the store answers does not depend
    /// on it.
    pub fn in_memory(&self) -> usize {
        self.shares.len()
    }

    /// The IDs of the children of a share, in order of arrival.
    pub fn children_of(&self, id: &Hash256) -> Hashes {
        if self.shares.contains_key(id) {
            return self.children.get(id).cloned().unwrap_or_default();
        }
        let mut children = Hashes::default();
        let Some(above) = self.get(id).and_then(|share| share.height().checked_add(1)) else {
            return children;
        };
        for child in self.ids_at_height(above).as_slice() {
            if self
                .get(child)
                .is_some_and(|child| child.header().prev_share == *id)
            {
                children.push(*child);
            }
        }
        children
    }

    /// Every share in the store but the genesis share, the lowest first, and
    /// at each height in order of arrival.
    pub fn iter(&self) -> impl Iterator<Item = Arc<StoredShare>> {
        (1..)
            .map(|height| self.ids_at_height(height))
            .take_while(|ids| !ids.is_empty())
            .flat_map(|ids| ids.as_slice().to_vec())
            .filter_map(|id| self.get(&id))
    }

    /// Adds a share at or above the floor to what is in memory.
    fn place(&mut self, stored: Arc<StoredShare>) {
        let parent = stored.header().prev_share;
        // Below the floor, the children are found by their height.
        if self.shares.contains_key(&parent) {
            self.children.entry(parent).or_default().push(stored.id);
        }
        self.by_height
            .entry(stored.height())
            .or_default()
            .push(stored.id);
        self.shares.insert(stored.id, stored);
    }

    /// The heights from which the share rules change.
    pub fn rule_heights(&self) -> RuleHeights {
        self.heights
    }

    /// The ID of the genesis share.
    pub fn genesis_id(&self) -> &Hash256 {
        &self.genesis.id
    }

    /// The arrival number the next share gets.
    pub fn next_arrival(&self) -> u64 {
        self.next_arrival
    }

    /// How many shares the store holds, the genesis share included.
    pub fn len(&self) -> usize {
        self.count
    }

    /// Whether the store holds no share. It always holds the genesis share.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The share with this ID, if the store holds it.
    pub fn get(&self, id: &Hash256) -> Option<Arc<StoredShare>> {
        if let Some(share) = self.shares.get(id) {
            return Some(Arc::clone(share));
        }
        if *id == self.genesis.id {
            return Some(Arc::clone(&self.genesis));
        }
        self.old.as_ref()?.share(id)
    }

    /// Whether the store holds the share with this ID.
    pub fn contains(&self, id: &Hash256) -> bool {
        self.shares.contains_key(id)
            || *id == self.genesis.id
            || self.old.as_ref().is_some_and(|old| old.holds(id))
    }

    /// The parent of a share. The genesis share has none.
    pub fn parent(&self, share: &StoredShare) -> Option<Arc<StoredShare>> {
        if share.id == self.genesis.id {
            return None;
        }
        self.get(&share.header().prev_share)
    }

    /// A share and then its ancestors, newest first, ending with the genesis
    /// share. Uncles are not ancestors.
    pub fn chain_from(&self, id: &Hash256) -> impl Iterator<Item = Arc<StoredShare>> {
        let mut next = self.get(id);
        let mut last: Option<Arc<StoredShare>> = None;
        std::iter::from_fn(move || {
            // The parent is looked up when it is asked for: it may be on disk.
            let current = match last.take() {
                Some(child) => self.parent(&child)?,
                None => next.take()?,
            };
            last = Some(Arc::clone(&current));
            Some(current)
        })
    }

    /// The share at `height` on the chain that ends at the share `id`: the
    /// share itself or one of its ancestors.
    ///
    /// The store holds every ancestor of its shares. So where it holds one
    /// share at a height, that share is on every chain that reaches higher,
    /// and the walk back starts there instead of at `id`.
    pub fn ancestor_at_height(&self, id: &Hash256, height: u64) -> Option<Arc<StoredShare>> {
        let tip = self.get(id)?;
        let start = (height..tip.height())
            .find_map(|above| match self.ids_at_height(above).as_slice() {
                [only] => Some(*only),
                _ => None,
            })
            .unwrap_or(*id);
        self.chain_from(&start)
            .take_while(|share| share.height() >= height)
            .find(|share| share.height() == height)
    }

    /// Whether `ancestor` is the share `id` or one of its ancestors.
    pub fn is_on_chain_of(&self, ancestor: &Hash256, id: &Hash256) -> bool {
        let Some(ancestor) = self.get(ancestor) else {
            return false;
        };
        self.ancestor_at_height(id, ancestor.height())
            .is_some_and(|share| share.id == ancestor.id)
    }

    /// The IDs of the shares at a height, in order of arrival.
    pub fn ids_at_height(&self, height: u64) -> Hashes {
        if let Some(ids) = self.by_height.get(&height) {
            return ids.clone();
        }
        if height >= self.floor {
            return Hashes::default();
        }
        if height == 0 {
            let mut genesis = Hashes::default();
            genesis.push(self.genesis.id);
            return genesis;
        }
        self.old
            .as_ref()
            .map_or_else(Hashes::default, |old| old.ids_at_height(height))
    }

    /// The end of the heaviest share chain that contains the share `id` and
    /// can be mined on: the share with the most cumulative difficulty among
    /// `id` and its descendants whose newest block is the one `id` has.
    /// Between equals, the one this node received first wins.
    ///
    /// `id` is the share of the best block. A descendant that is a block by
    /// work, and not the best block, is a block whose body this node lacks
    /// or refused. A child of it would have to name that block (Q149), so
    /// the walk stops there.
    pub fn heaviest_chain_through(&self, id: &Hash256) -> Option<Arc<StoredShare>> {
        let mut best = self.get(id)?;
        let mut to_visit = vec![best.id];
        while let Some(current) = to_visit.pop() {
            let share = self.get(&current).expect("a child is in the store");
            if current != *id && share.is_block_by_work() {
                continue;
            }
            let heavier = share.cumulative_difficulty > best.cumulative_difficulty;
            let equal_and_earlier = share.cumulative_difficulty == best.cumulative_difficulty
                && share.arrival < best.arrival;
            if heavier || equal_and_earlier {
                best = share;
            }
            to_visit.extend(self.children_of(&current).as_slice());
        }
        Some(best)
    }
}
