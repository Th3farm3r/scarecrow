//! The node's database.
//!
//! One file, `chain.redb` in the data directory, holds everything the node
//! knows. It is a redb database:
//!
//! | Table | Holds |
//! | --- | --- |
//! | `meta` | The storage format, the genesis ID, the best block, the oldest stored tree version and what the tables of shares were made for |
//! | `shares` | Every share but the genesis share (owned by `sc-sharechain`) |
//! | `share_heights` | The same shares by height, each with the newest block on its chain (made from `shares`) |
//! | `undecided_shares` | Those that pruning has not decided on (made from `shares`) |
//! | `blocks` | Every valid block but the genesis block, with its cumulative difficulty and arrival |
//! | `state_diffs` | The change each recent block made to the state |
//! | `checkpoints` | Empty. Room for a finality checkpoint record per block, which phase 1 never writes |
//! | `peers` | The peer list: each address with a record the network layer encodes |
//! | `bans` | Banned peers: each peer ID with a record the network layer encodes |
//! | `tree_*` | The stored state tree (see [`tree`]) |
//!
//! Every write that follows from one share or one block is one transaction,
//! so a crash leaves either all of it or none of it. A commit waits until
//! the data is on disk.
//!
//! There are no migrations. A data directory written by another storage
//! format, or for another genesis block, is refused. The two tables made from
//! `shares` are no part of the format: versions up to 0.2.0 don't know them,
//! and they are made again after one of those wrote to the database
//! (DECISIONS.md, Q183).

pub(crate) mod tree;

use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use borsh::{BorshDeserialize, BorshSerialize};
use redb::backends::InMemoryBackend;
use redb::{
    Database, Durability, ReadableDatabase, ReadableTable, ReadableTableMetadata, StorageBackend,
    TableDefinition, WriteTransaction,
};
use sc_primitives::{Block, Hash256, Hashes, RuleHeights};
use sc_sharechain::persist::{
    ShareTables, index_shares, is_stored, stored_at_height, stored_share, stored_shares,
    stored_shares_where, undecided_shares,
};
use sc_sharechain::{PrunePlan, ShareRecord, SharesOnDisk, StoredShare};

pub use sc_sharechain::StorageError;

use crate::state::State;
use crate::state_diff::StateDiff;
use tree::{
    TREE_KEY_PREIMAGES, TREE_NODES, TREE_STALE_NODES, TREE_VALUES, TREE_VALUES_BY_VERSION,
    TreeTables, TreeView,
};

/// A stored ban: the banned peer's ID and its record, both as the network
/// layer encodes them.
pub type StoredBan = (Vec<u8>, Vec<u8>);

/// The name of the database file in the data directory.
pub const DATABASE_FILE: &str = "chain.redb";

/// The storage format this code writes. A database in another format is
/// refused. Format 3 stores bans by peer ID and by address.
pub const STORAGE_FORMAT: u32 = 3;

/// How many of the newest blocks of the best chain keep their state
/// reachable without a replay from genesis.
pub const REACHABLE_BLOCKS: u64 = 720;

const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");
const BLOCKS: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("blocks");
const STATE_DIFFS: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("state_diffs");
const CHECKPOINTS: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("checkpoints");
const PEERS: TableDefinition<&str, &[u8]> = TableDefinition::new("peers");
const BANS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("bans");

const META_FORMAT: &str = "format";
const META_GENESIS: &str = "genesis";
const META_BEST_BLOCK: &str = "best_block";
const META_TREE_OLDEST: &str = "tree_oldest";
/// The best block when the tables made from `shares` were last written to. A
/// version that doesn't know them leaves it as it is.
const META_INDEXED_AT: &str = "shares_indexed_at";
/// The heights of the rules that every stored share is known to follow.
const META_RULES: &str = "shares_follow_rules";
/// The arrival number of the next share.
const META_NEXT_ARRIVAL: &str = "next_share_arrival";

fn corrupt(what: impl std::fmt::Display) -> StorageError {
    StorageError::Corrupt(what.to_string())
}

fn encode<T: BorshSerialize>(value: &T) -> Vec<u8> {
    borsh::to_vec(value).expect("Borsh encoding to memory does not fail")
}

fn decode<T: BorshDeserialize>(what: &str, bytes: &[u8]) -> Result<T, StorageError> {
    T::try_from_slice(bytes).map_err(|error| corrupt(format!("{what}: {error}")))
}

fn hash_from(what: &str, bytes: &[u8]) -> Result<Hash256, StorageError> {
    let bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|_| corrupt(format!("{what} is not 32 bytes")))?;
    Ok(Hash256(bytes))
}

/// A block as this node stores it.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct BlockRecord {
    /// The block.
    pub block: Block,
    /// The block difficulty of the block and its ancestors, added up.
    pub cumulative_difficulty: u128,
    /// Its position in the order this node received blocks.
    pub arrival: u64,
}

/// Everything a node reads back when it starts.
#[derive(Clone, Debug)]
pub struct Loaded {
    /// How many shares are stored.
    pub shares: usize,
    /// The arrival number of the next share.
    pub next_share_arrival: u64,
    /// The stored shares that pruning has not decided on, as (timestamp, ID).
    pub undecided_shares: Vec<(u64, Hash256)>,
    /// Every stored block, in order of height and then arrival, so that a
    /// block's parent comes before it.
    pub blocks: Vec<BlockRecord>,
    /// The best block when the node last wrote.
    pub best_block: Hash256,
}

/// A commit of old data need not wait for the disk, but everything is written
/// out at every so many commits.
pub const WRITE_OUT_COMMITS: u32 = 60;

/// No commit stays unwritten for longer than this.
pub const WRITE_OUT_TIME: Duration = Duration::from_secs(5);

/// The room redb may take for its cache of the file. Its own default is
/// 1 GiB, which a node slowly fills with old data it seldom reads again. Older
/// pages come from the disk, through the system's file cache. See Q143.
pub const CACHE_BYTES: usize = 64 * 1024 * 1024;

/// The node's database.
pub struct Storage {
    db: Arc<Database>,
    /// The commits since the last one that waited for the disk.
    unwritten: Cell<u32>,
    /// When the oldest of them was made.
    oldest_unwritten: Cell<Option<Instant>>,
}

impl Storage {
    /// Opens the database in `data_dir`, creating the directory and the
    /// file if they do not exist.
    pub fn open(data_dir: &Path) -> Result<Storage, StorageError> {
        std::fs::create_dir_all(data_dir).map_err(|error| {
            StorageError::Database(format!("cannot create the data directory: {error}"))
        })?;
        Ok(Storage::of(
            Database::builder()
                .set_cache_size(CACHE_BYTES)
                .create(data_dir.join(DATABASE_FILE))?,
        ))
    }

    /// A database held in memory, which ends with the process. Tests use it.
    pub fn in_memory() -> Result<Storage, StorageError> {
        Storage::with_backend(InMemoryBackend::new())
    }

    /// A database on the given disk. Tests use it to cut the power.
    pub fn with_backend(disk: impl StorageBackend) -> Result<Storage, StorageError> {
        Ok(Storage::of(Database::builder().create_with_backend(disk)?))
    }

    fn of(db: Database) -> Storage {
        Storage {
            db: Arc::new(db),
            unwritten: Cell::new(0),
            oldest_unwritten: Cell::new(None),
        }
    }

    /// Writes everything out that [`Batch::commit_old`] left in memory, and
    /// returns when it is on disk.
    pub fn write_out(&self) -> Result<(), StorageError> {
        if self.unwritten.get() > 0 {
            self.begin()?.commit()?;
        }
        Ok(())
    }

    /// When [`Storage::write_out`] must be called at the latest, if anything
    /// waits: [`WRITE_OUT_TIME`] after the oldest unwritten commit.
    pub fn write_out_at(&self) -> Option<Instant> {
        self.oldest_unwritten
            .get()
            .map(|oldest| oldest + WRITE_OUT_TIME)
    }

    /// How many commits a crash would lose now.
    pub fn unwritten_commits(&self) -> u32 {
        self.unwritten.get()
    }

    /// Makes a new database ready for the chain that starts at `genesis_id`,
    /// or checks that an existing one belongs to it and uses this format.
    pub fn prepare(&self, genesis_id: &Hash256) -> Result<(), StorageError> {
        let batch = self.begin()?;
        {
            let mut meta = batch.txn.open_table(META)?;
            let format = meta.get(META_FORMAT)?.map(|bytes| bytes.value().to_vec());
            match format {
                None => {
                    meta.insert(META_FORMAT, STORAGE_FORMAT.to_be_bytes().as_slice())?;
                    meta.insert(META_GENESIS, genesis_id.0.as_slice())?;
                    meta.insert(META_BEST_BLOCK, genesis_id.0.as_slice())?;
                    meta.insert(META_TREE_OLDEST, 0u64.to_be_bytes().as_slice())?;
                }
                Some(format) => {
                    if format != STORAGE_FORMAT.to_be_bytes() {
                        return Err(StorageError::WrongData(format!(
                            "the database uses another storage format than {STORAGE_FORMAT}"
                        )));
                    }
                    let stored_genesis = meta
                        .get(META_GENESIS)?
                        .ok_or_else(|| corrupt("no genesis ID is stored"))?;
                    if hash_from("the genesis ID", stored_genesis.value())? != *genesis_id {
                        return Err(StorageError::WrongData(
                            "the database belongs to a chain with another genesis block"
                                .to_string(),
                        ));
                    }
                    return Ok(());
                }
            }
        }
        // A new database: create every table, and the tree's version 0,
        // the empty state of the genesis block.
        ShareTables::open(&batch.txn)?;
        batch.txn.open_table(BLOCKS)?;
        batch.txn.open_table(STATE_DIFFS)?;
        batch.txn.open_table(CHECKPOINTS)?;
        batch.txn.open_table(PEERS)?;
        batch.txn.open_table(BANS)?;
        batch.tree()?.write_version(0, &[])?;
        batch.commit()
    }

    /// The stored shares, for reading them one by one.
    pub fn shares_on_disk(&self) -> Arc<dyn SharesOnDisk> {
        Arc::new(OnDisk(Arc::clone(&self.db)))
    }

    /// Makes the tables that help to find shares, unless they are true to
    /// the stored shares already. Returns whether it had to.
    ///
    /// A version that doesn't know them may have written to this database
    /// since. It adds a share, and then there are more shares than the tables
    /// list; or it removes some too, which it does only with a new best block.
    pub fn index_shares(&self) -> Result<bool, StorageError> {
        {
            let txn = self.db.begin_read()?;
            let meta = txn.open_table(META)?;
            let value = |key| -> Result<Option<Vec<u8>>, StorageError> {
                Ok(meta.get(key)?.map(|bytes| bytes.value().to_vec()))
            };
            let indexed_at = value(META_INDEXED_AT)?;
            if indexed_at.is_some()
                && indexed_at == value(META_BEST_BLOCK)?
                && stored_shares(&txn)?.is_some()
            {
                return Ok(false);
            }
        }
        let batch = self.begin()?;
        let next_arrival = index_shares(&batch.txn)?;
        {
            let mut meta = batch.txn.open_table(META)?;
            let best = meta
                .get(META_BEST_BLOCK)?
                .ok_or_else(|| corrupt("no best block is stored"))?
                .value()
                .to_vec();
            meta.insert(META_INDEXED_AT, best.as_slice())?;
            meta.insert(META_NEXT_ARRIVAL, next_arrival.to_be_bytes().as_slice())?;
            meta.remove(META_RULES)?;
        }
        batch.commit()?;
        Ok(true)
    }

    /// Whether every stored share is known to follow the rules that change at
    /// these heights.
    pub fn follows_rules(&self, heights: RuleHeights) -> Result<bool, StorageError> {
        let txn = self.db.begin_read()?;
        let meta = txn.open_table(META)?;
        let known = meta.get(META_RULES)?;
        Ok(known.is_some_and(|known| known.value() == encode_heights(heights)))
    }

    /// The IDs of the stored shares that `chosen` picks by their records.
    pub fn shares_where(
        &self,
        chosen: impl Fn(&ShareRecord) -> bool,
    ) -> Result<Vec<Hash256>, StorageError> {
        stored_shares_where(&self.db.begin_read()?, chosen)
    }

    /// Reads back the blocks, the best block and what is known of the shares.
    /// [`Storage::index_shares`] comes first.
    pub fn load(&self) -> Result<Loaded, StorageError> {
        let txn = self.db.begin_read()?;
        let shares =
            stored_shares(&txn)?.ok_or_else(|| corrupt("the tables of shares do not agree"))?;
        let mut blocks = Vec::new();
        for entry in txn.open_table(BLOCKS)?.iter()? {
            let (_, value) = entry?;
            blocks.push(decode::<BlockRecord>("a block record", value.value())?);
        }
        blocks.sort_by_key(|record| (record.block.candidate.height, record.arrival));
        let meta = txn.open_table(META)?;
        let best_block = meta
            .get(META_BEST_BLOCK)?
            .ok_or_else(|| corrupt("no best block is stored"))?;
        let next_arrival = meta
            .get(META_NEXT_ARRIVAL)?
            .ok_or_else(|| corrupt("no next arrival number is stored"))?;
        Ok(Loaded {
            shares: usize::try_from(shares).map_err(corrupt)?,
            next_share_arrival: u64_from("the next arrival number", next_arrival.value())?,
            undecided_shares: undecided_shares(&txn)?,
            blocks,
            best_block: hash_from("the best block", best_block.value())?,
        })
    }

    /// The oldest version of the stored tree.
    pub fn tree_oldest(&self) -> Result<u64, StorageError> {
        let txn = self.db.begin_read()?;
        read_tree_oldest(&txn.open_table(META)?)
    }

    /// The state at a version of the stored tree: the state after the best
    /// chain's block at that height.
    pub fn state_at(&self, version: u64) -> Result<State, StorageError> {
        let txn = self.db.begin_read()?;
        let nodes = txn.open_table(TREE_NODES)?;
        let values = txn.open_table(TREE_VALUES)?;
        let preimages = txn.open_table(TREE_KEY_PREIMAGES)?;
        tree::state_at(
            &TreeView {
                nodes: &nodes,
                values: &values,
            },
            &preimages,
            version,
        )
    }

    /// The root of the stored tree at a version, if that version is stored.
    pub fn root_at(&self, version: u64) -> Result<Option<Hash256>, StorageError> {
        let txn = self.db.begin_read()?;
        let nodes = txn.open_table(TREE_NODES)?;
        let values = txn.open_table(TREE_VALUES)?;
        tree::root_at(
            &TreeView {
                nodes: &nodes,
                values: &values,
            },
            version,
        )
    }

    /// The change a block made to the state, if it is still stored.
    pub fn diff(&self, id: &Hash256) -> Result<Option<StateDiff>, StorageError> {
        let txn = self.db.begin_read()?;
        let table = txn.open_table(STATE_DIFFS)?;
        let Some(bytes) = table.get(id.0)? else {
            return Ok(None);
        };
        Ok(Some(decode("a state diff", bytes.value())?))
    }

    /// How many rows the tree's tables hold: nodes, values, value index
    /// entries, stale node entries and key preimages. Tests use it to see
    /// that pruning keeps the tree from growing without bound.
    pub fn tree_rows(&self) -> Result<[u64; 5], StorageError> {
        let txn = self.db.begin_read()?;
        Ok([
            txn.open_table(TREE_NODES)?.len()?,
            txn.open_table(TREE_VALUES)?.len()?,
            txn.open_table(TREE_VALUES_BY_VERSION)?.len()?,
            txn.open_table(TREE_STALE_NODES)?.len()?,
            txn.open_table(TREE_KEY_PREIMAGES)?.len()?,
        ])
    }

    /// How many state diffs are stored.
    pub fn diff_count(&self) -> Result<u64, StorageError> {
        let txn = self.db.begin_read()?;
        Ok(txn.open_table(STATE_DIFFS)?.len()?)
    }

    /// The stored peer list: each address with its record, in address
    /// order. The network layer decides what a record holds.
    pub fn peers(&self) -> Result<Vec<(String, Vec<u8>)>, StorageError> {
        let txn = self.db.begin_read()?;
        let mut peers = Vec::new();
        for entry in txn.open_table(PEERS)?.iter()? {
            let (address, record) = entry?;
            peers.push((address.value().to_string(), record.value().to_vec()));
        }
        Ok(peers)
    }

    /// Replaces the stored peer list, in one write.
    pub fn save_peers(&self, peers: &[(String, Vec<u8>)]) -> Result<(), StorageError> {
        let batch = self.begin()?;
        {
            let mut table = batch.txn.open_table(PEERS)?;
            table.retain(|_, _| false)?;
            for (address, record) in peers {
                table.insert(address.as_str(), record.as_slice())?;
            }
        }
        batch.commit()
    }

    /// The stored bans: each peer ID, as bytes, with its record.
    pub fn bans(&self) -> Result<Vec<StoredBan>, StorageError> {
        let txn = self.db.begin_read()?;
        let mut bans = Vec::new();
        for entry in txn.open_table(BANS)?.iter()? {
            let (peer, record) = entry?;
            bans.push((peer.value().to_vec(), record.value().to_vec()));
        }
        Ok(bans)
    }

    /// Replaces the stored bans, in one write.
    pub fn save_bans(&self, bans: &[StoredBan]) -> Result<(), StorageError> {
        let batch = self.begin()?;
        {
            let mut table = batch.txn.open_table(BANS)?;
            table.retain(|_, _| false)?;
            for (peer, record) in bans {
                table.insert(peer.as_slice(), record.as_slice())?;
            }
        }
        batch.commit()
    }

    /// Starts a write. Nothing is written until [`Batch::commit`].
    pub fn begin(&self) -> Result<Batch<'_>, StorageError> {
        let txn = self.db.begin_write()?;
        Ok(Batch { storage: self, txn })
    }
}

fn read_tree_oldest(
    meta: &impl ReadableTable<&'static str, &'static [u8]>,
) -> Result<u64, StorageError> {
    let bytes = meta
        .get(META_TREE_OLDEST)?
        .ok_or_else(|| corrupt("no oldest tree version is stored"))?;
    u64_from("the oldest tree version", bytes.value())
}

fn u64_from(what: &str, bytes: &[u8]) -> Result<u64, StorageError> {
    let bytes: [u8; 8] = bytes
        .try_into()
        .map_err(|_| corrupt(format!("{what} is not 8 bytes")))?;
    Ok(u64::from_be_bytes(bytes))
}

fn encode_heights(heights: RuleHeights) -> Vec<u8> {
    // Every height is named here, so that none is left out.
    let RuleHeights { deep_uncles } = heights;
    encode(&deep_uncles)
}

/// Reads the shares of a [`Storage`], each in a read of its own.
struct OnDisk(Arc<Database>);

impl SharesOnDisk for OnDisk {
    fn share(&self, id: &Hash256) -> Result<Option<StoredShare>, StorageError> {
        stored_share(&self.0.begin_read()?, id)
    }

    fn holds(&self, id: &Hash256) -> Result<bool, StorageError> {
        is_stored(&self.0.begin_read()?, id)
    }

    fn ids_at_height(&self, height: u64) -> Result<Hashes, StorageError> {
        stored_at_height(&self.0.begin_read()?, height)
    }
}

/// One write transaction: everything that follows from one share or one
/// block.
pub struct Batch<'a> {
    storage: &'a Storage,
    txn: WriteTransaction,
}

impl Batch<'_> {
    /// Stores a share.
    pub fn save_share(&self, share: &StoredShare) -> Result<(), StorageError> {
        ShareTables::open(&self.txn)?.save(share)?;
        let next = share.arrival().saturating_add(1);
        self.txn
            .open_table(META)?
            .insert(META_NEXT_ARRIVAL, next.to_be_bytes().as_slice())?;
        Ok(())
    }

    /// Removes the shares that pruning removes, and notes those it keeps.
    pub fn settle_shares(&self, plan: &PrunePlan) -> Result<(), StorageError> {
        let mut shares = ShareTables::open(&self.txn)?;
        for id in &plan.remove {
            shares.delete(id)?;
        }
        // For those just removed this changes nothing.
        for (timestamp, _, id) in &plan.settled {
            shares.keep(*timestamp, id)?;
        }
        Ok(())
    }

    /// Removes shares that do not follow the rules of their height.
    pub fn delete_shares(&self, ids: &[Hash256]) -> Result<(), StorageError> {
        let mut shares = ShareTables::open(&self.txn)?;
        for id in ids {
            shares.delete(id)?;
        }
        Ok(())
    }

    /// Notes that every stored share follows the rules that change at these
    /// heights.
    pub fn set_follows_rules(&self, heights: RuleHeights) -> Result<(), StorageError> {
        self.txn
            .open_table(META)?
            .insert(META_RULES, encode_heights(heights).as_slice())?;
        Ok(())
    }

    /// Stores a block.
    pub fn save_block(&self, id: &Hash256, record: &BlockRecord) -> Result<(), StorageError> {
        self.txn
            .open_table(BLOCKS)?
            .insert(id.0, encode(record).as_slice())?;
        Ok(())
    }

    /// Removes a pruned side block (Q159).
    pub fn delete_block(&self, id: &Hash256) -> Result<(), StorageError> {
        self.txn.open_table(BLOCKS)?.remove(id.0)?;
        Ok(())
    }

    /// Stores the change a block made to the state.
    pub fn save_diff(&self, id: &Hash256, diff: &StateDiff) -> Result<(), StorageError> {
        self.txn
            .open_table(STATE_DIFFS)?
            .insert(id.0, encode(diff).as_slice())?;
        Ok(())
    }

    /// Removes the change a block made, once its state is out of reach.
    pub fn delete_diff(&self, id: &Hash256) -> Result<(), StorageError> {
        self.txn.open_table(STATE_DIFFS)?.remove(id.0)?;
        Ok(())
    }

    /// The change a block made to the state, as this transaction sees it.
    pub fn diff(&self, id: &Hash256) -> Result<Option<StateDiff>, StorageError> {
        let table = self.txn.open_table(STATE_DIFFS)?;
        let Some(bytes) = table.get(id.0)? else {
            return Ok(None);
        };
        Ok(Some(decode("a state diff", bytes.value())?))
    }

    /// Records the best block.
    pub fn set_best_block(&self, id: &Hash256) -> Result<(), StorageError> {
        let mut meta = self.txn.open_table(META)?;
        meta.insert(META_BEST_BLOCK, id.0.as_slice())?;
        meta.insert(META_INDEXED_AT, id.0.as_slice())?;
        Ok(())
    }

    /// The oldest version of the stored tree, as this transaction sees it.
    pub fn tree_oldest(&self) -> Result<u64, StorageError> {
        read_tree_oldest(&self.txn.open_table(META)?)
    }

    /// Records the oldest version of the stored tree.
    pub fn set_tree_oldest(&self, version: u64) -> Result<(), StorageError> {
        self.txn
            .open_table(META)?
            .insert(META_TREE_OLDEST, version.to_be_bytes().as_slice())?;
        Ok(())
    }

    /// The tree's tables, for writing versions.
    pub(crate) fn tree(&self) -> Result<TreeTables<'_>, StorageError> {
        TreeTables::open(&self.txn)
    }

    /// Writes everything in this batch to disk, at once, with all that waited.
    pub fn commit(mut self) -> Result<(), StorageError> {
        // The commit returns once the data is on disk.
        self.txn.set_durability(Durability::Immediate)?;
        // Two-phase commit: a crash in the middle of a commit cannot leave
        // the database pointing at a half-written transaction.
        self.txn.set_two_phase_commit(true);
        self.txn.commit()?;
        self.storage.unwritten.set(0);
        self.storage.oldest_unwritten.set(None);
        Ok(())
    }

    /// Commits everything in this batch, at once, without waiting for the
    /// disk, unless it is time to write out. For data that the network can
    /// give back: a crash loses the commits since the last one written out,
    /// each of them whole.
    pub fn commit_old(mut self) -> Result<(), StorageError> {
        let storage = self.storage;
        let count = storage.unwritten.get() + 1;
        let oldest = storage.oldest_unwritten.get().unwrap_or_else(Instant::now);
        if count >= WRITE_OUT_COMMITS || oldest.elapsed() >= WRITE_OUT_TIME {
            return self.commit();
        }
        self.txn.set_durability(Durability::None)?;
        self.txn.commit()?;
        storage.unwritten.set(count);
        storage.oldest_unwritten.set(Some(oldest));
        Ok(())
    }
}
