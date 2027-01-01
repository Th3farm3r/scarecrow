//! How often a store asks the disk for old shares (DECISIONS.md, Q183).

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{World, genesis, miner};
use sc_primitives::constants::PAYOUT_WINDOW_SHARES;
use sc_primitives::{Hash256, Hashes, RuleHeights};
use sc_sharechain::store::OLD_SHARES_REMEMBERED;
use sc_sharechain::{ShareStore, SharesOnDisk, StorageError, StoredShare, miner_weights};

/// A disk that counts the shares read from it.
struct Counted {
    shares: BTreeMap<Hash256, StoredShare>,
    heights: BTreeMap<u64, Hashes>,
    reads: Arc<AtomicUsize>,
}

impl SharesOnDisk for Counted {
    fn share(&self, id: &Hash256) -> Result<Option<StoredShare>, StorageError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        Ok(self.shares.get(id).cloned())
    }

    fn holds(&self, id: &Hash256) -> Result<bool, StorageError> {
        Ok(self.shares.contains_key(id))
    }

    fn ids_at_height(&self, height: u64) -> Result<Hashes, StorageError> {
        Ok(self.heights.get(&height).cloned().unwrap_or_default())
    }
}

/// A payout window and two uncles for every five of its shares fit in what the
/// store remembers. So the window of the next block reads only what is new in
/// it, and not all of it again.
#[test]
fn the_next_payout_window_is_not_read_again() {
    let window = usize::try_from(PAYOUT_WINDOW_SHARES).unwrap();
    assert!(window + window * 2 / 5 < OLD_SHARES_REMEMBERED);

    let mut world = World::new();
    let chain = world.extend_chain(&world.genesis_id(), window + 400, miner(1));
    let reads = Arc::new(AtomicUsize::new(0));
    let mut disk = Counted {
        shares: BTreeMap::new(),
        heights: BTreeMap::new(),
        reads: reads.clone(),
    };
    for share in world.store.iter() {
        disk.heights
            .entry(share.height())
            .or_default()
            .push(*share.id());
        disk.shares.insert(*share.id(), (*share).clone());
    }
    let stored = disk.shares.len();
    let heights = RuleHeights::default();
    let disk = Arc::new(disk);
    let store = ShareStore::on_disk(genesis(), heights, disk, u64::MAX, stored, 1).unwrap();
    assert_eq!(store.in_memory(), 0);
    let weigh = |tip: &Hash256| miner_weights(&store, tip, PAYOUT_WINDOW_SHARES).unwrap();
    for (number, tip) in chain[window..].iter().step_by(10).enumerate() {
        assert_eq!(
            weigh(tip),
            miner_weights(&world.store, tip, PAYOUT_WINDOW_SHARES).unwrap()
        );
        // The first window, and ten shares more for each after it.
        assert_eq!(reads.load(Ordering::Relaxed), window + 10 * number);
    }
}
