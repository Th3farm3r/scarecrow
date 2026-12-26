//! The shares a node knows, held in memory.
//!
//! Every share in the store has passed the share rules, and so have all its
//! ancestors and uncles. There are two ways in: [`ShareStore::insert`] takes a
//! share that [`crate::check::check_share`] has checked, and
//! [`ShareStore::load`] takes back the shares this node stored itself.
//!
//! Pruning removes shares, but only whole branches that leave the best share
//! chain (see [`crate::prune`]), so every share in the store still has its
//! ancestors.
//!
//! The maps are ordered, so every walk over the store is in one fixed order.

use std::collections::BTreeMap;

use borsh::{BorshDeserialize, BorshSerialize};
use sc_crypto::share_id;
use sc_pow::meets_difficulty;
use sc_primitives::{Hash256, Hashes, RuleHeights, Share, ShareHeader};

use crate::check::CheckedShare;

/// A share in the store, with what the node worked out when it checked it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredShare {
    id: Hash256,
    share: Share,
    pow_hash: Option<Hash256>,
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

    /// The proof-of-work hash. The genesis share has none.
    pub fn pow_hash(&self) -> Option<&Hash256> {
        self.pow_hash.as_ref()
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

    /// What this node stores of the share, to load it again after a
    /// restart. The genesis share is a constant and has no record.
    pub fn record(&self) -> Option<ShareRecord> {
        Some(ShareRecord {
            share: self.share.clone(),
            pow_hash: self.pow_hash?,
            cumulative_difficulty: self.cumulative_difficulty,
            arrival: self.arrival,
        })
    }
}

/// A share as this node stores it on disk: the share, and what the node
/// worked out when it checked it.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ShareRecord {
    /// The share: its header and its block candidate.
    pub share: Share,
    /// Its proof-of-work hash.
    pub pow_hash: Hash256,
    /// The cumulative difficulty of its chain, up to and including it.
    pub cumulative_difficulty: u128,
    /// Its position in the order this node received shares.
    pub arrival: u64,
}

/// The shares a node knows.
#[derive(Clone, Debug)]
pub struct ShareStore {
    shares: BTreeMap<Hash256, StoredShare>,
    /// The IDs of the shares that name each share as their parent.
    children: BTreeMap<Hash256, Hashes>,
    /// The IDs of the shares at each height, in order of arrival.
    by_height: BTreeMap<u64, Hashes>,
    genesis_id: Hash256,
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
        let mut store = ShareStore {
            shares: BTreeMap::new(),
            children: BTreeMap::new(),
            by_height: BTreeMap::new(),
            genesis_id,
            heights,
            next_arrival: 1,
        };
        store.place(StoredShare {
            id: genesis_id,
            share: genesis,
            pow_hash: None,
            cumulative_difficulty: 0,
            arrival: 0,
            newest_block: genesis_id,
        });
        store
    }

    /// Adds a share that has passed every rule, and returns it as stored.
    /// Adding a share that is already in the store changes nothing.
    pub fn insert(&mut self, checked: CheckedShare) -> &StoredShare {
        let (id, share, pow_hash, cumulative_difficulty) = checked.into_parts();
        if !self.shares.contains_key(&id) {
            let arrival = self.next_arrival;
            self.next_arrival += 1;
            let newest_block = self.newest_block_of(&id, &share, &pow_hash);
            self.place(StoredShare {
                id,
                share,
                pow_hash: Some(pow_hash),
                cumulative_difficulty,
                arrival,
                newest_block,
            });
        }
        &self.shares[&id]
    }

    /// A store that holds the genesis share and the shares this node stored
    /// earlier, as [`StoredShare::record`] gave them. They were checked when
    /// they arrived and are not checked again.
    pub fn load(genesis: Share, heights: RuleHeights, mut records: Vec<ShareRecord>) -> ShareStore {
        let mut store = ShareStore::new(genesis, heights);
        // Parents first, so that each share finds its parent's newest block.
        records.sort_by_key(|record| record.share.header.share_height);
        for record in records {
            let id = share_id(&record.share.header);
            store.next_arrival = store.next_arrival.max(record.arrival.saturating_add(1));
            let newest_block = store.newest_block_of(&id, &record.share, &record.pow_hash);
            store.place(StoredShare {
                id,
                share: record.share,
                pow_hash: Some(record.pow_hash),
                cumulative_difficulty: record.cumulative_difficulty,
                arrival: record.arrival,
                newest_block,
            });
        }
        store
    }

    /// The newest block on the chain of a share that is about to be placed:
    /// the share itself if its hash meets its candidate's block difficulty,
    /// otherwise its parent's newest block.
    fn newest_block_of(&self, id: &Hash256, share: &Share, pow_hash: &Hash256) -> Hash256 {
        if meets_difficulty(pow_hash, share.candidate.block_difficulty) {
            return *id;
        }
        let parent = self.shares.get(&share.header.prev_share);
        // The fallback to genesis is right only because pruning never
        // removes the parent of a kept share (Q150): a share is placed after
        // its parent, when added and when loaded.
        debug_assert!(
            parent.is_some(),
            "a share is placed before its parent {}",
            share.header.prev_share
        );
        parent.map_or(self.genesis_id, |parent| parent.newest_block)
    }

    /// Removes a share that pruning chose. The genesis share is never
    /// removed, and neither is a share that still has children.
    pub(crate) fn remove(&mut self, id: &Hash256) {
        if *id == self.genesis_id || self.children.get(id).is_some_and(|c| !c.is_empty()) {
            return;
        }
        let Some(stored) = self.shares.remove(id) else {
            return;
        };
        if let Some(siblings) = self.children.get_mut(&stored.header().prev_share) {
            siblings.retain(|child| child != id);
            if siblings.is_empty() {
                self.children.remove(&stored.header().prev_share);
            }
        }
        if let Some(at_height) = self.by_height.get_mut(&stored.height()) {
            at_height.retain(|other| other != id);
            if at_height.is_empty() {
                self.by_height.remove(&stored.height());
            }
        }
        self.children.remove(id);
    }

    /// The IDs of the children of a share, in order of arrival.
    pub fn children_of(&self, id: &Hash256) -> &[Hash256] {
        self.children.get(id).map_or(&[], Hashes::as_slice)
    }

    /// Every share in the store but the genesis share, in no fixed order of
    /// meaning: ordered by ID.
    pub fn iter(&self) -> impl Iterator<Item = &StoredShare> {
        self.shares
            .values()
            .filter(move |share| share.id != self.genesis_id)
    }

    fn place(&mut self, stored: StoredShare) {
        if stored.id != self.genesis_id {
            self.children
                .entry(stored.header().prev_share)
                .or_default()
                .push(stored.id);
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
        &self.genesis_id
    }

    /// How many shares the store holds, the genesis share included.
    pub fn len(&self) -> usize {
        self.shares.len()
    }

    /// Whether the store holds no share. It always holds the genesis share.
    pub fn is_empty(&self) -> bool {
        self.shares.is_empty()
    }

    /// The share with this ID, if the store holds it.
    pub fn get(&self, id: &Hash256) -> Option<&StoredShare> {
        self.shares.get(id)
    }

    /// Whether the store holds the share with this ID.
    pub fn contains(&self, id: &Hash256) -> bool {
        self.shares.contains_key(id)
    }

    /// The parent of a share. The genesis share has none.
    pub fn parent(&self, share: &StoredShare) -> Option<&StoredShare> {
        if share.id == self.genesis_id {
            return None;
        }
        self.shares.get(&share.header().prev_share)
    }

    /// A share and then its ancestors, newest first, ending with the genesis
    /// share. Uncles are not ancestors.
    pub fn chain_from<'a>(&'a self, id: &Hash256) -> impl Iterator<Item = &'a StoredShare> {
        let mut next = self.shares.get(id);
        std::iter::from_fn(move || {
            let current = next?;
            next = self.parent(current);
            Some(current)
        })
    }

    /// The share at `height` on the chain that ends at the share `id`: the
    /// share itself or one of its ancestors.
    pub fn ancestor_at_height(&self, id: &Hash256, height: u64) -> Option<&StoredShare> {
        self.chain_from(id)
            .take_while(|share| share.height() >= height)
            .find(|share| share.height() == height)
    }

    /// Whether `ancestor` is the share `id` or one of its ancestors.
    pub fn is_on_chain_of(&self, ancestor: &Hash256, id: &Hash256) -> bool {
        let Some(ancestor) = self.shares.get(ancestor) else {
            return false;
        };
        self.ancestor_at_height(id, ancestor.height())
            .is_some_and(|share| share.id == ancestor.id)
    }

    /// The IDs of the shares at a height, in order of arrival.
    pub fn ids_at_height(&self, height: u64) -> &[Hash256] {
        self.by_height.get(&height).map_or(&[], Hashes::as_slice)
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
    pub fn heaviest_chain_through(&self, id: &Hash256) -> Option<&StoredShare> {
        let mut best = self.shares.get(id)?;
        let mut to_visit = vec![best.id];
        while let Some(current) = to_visit.pop() {
            let share = &self.shares[&current];
            if current != *id && share.is_block_by_work() {
                continue;
            }
            let heavier = share.cumulative_difficulty > best.cumulative_difficulty;
            let equal_and_earlier = share.cumulative_difficulty == best.cumulative_difficulty
                && share.arrival < best.arrival;
            if heavier || equal_and_earlier {
                best = share;
            }
            if let Some(children) = self.children.get(&current) {
                to_visit.extend(children.as_slice());
            }
        }
        Some(best)
    }
}
