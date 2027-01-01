//! The shares a node stores on disk.
//!
//! The node keeps one database, which `sc-chain` opens. This module owns the
//! tables of shares in it, so that the shares a block brings are written in
//! the same transaction as the block.
//!
//! [`SHARES`] holds them. The other two tables only help to find them, and
//! [`index_shares`] makes both again from it (DECISIONS.md, Q183).
//!
//! [`StorageError`] is defined here because this is the lowest crate that
//! stores anything. `sc-chain` uses the same type.

use std::collections::BTreeMap;
use std::fmt;

use borsh::BorshDeserialize;
use redb::{
    ReadTransaction, ReadableTable, ReadableTableMetadata, Table, TableDefinition, WriteTransaction,
};
use sc_primitives::{Hash256, Hashes};

use crate::store::{ShareRecord, StoredShare, is_block_by_work};

/// Every share the node knows but the genesis share, by ID, as the Borsh
/// bytes of a [`ShareRecord`].
pub const SHARES: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("shares");

/// The ID of each of these shares by its height and arrival, with the ID of
/// the newest block on its chain.
pub const SHARE_HEIGHTS: TableDefinition<(u64, u64), ([u8; 32], [u8; 32])> =
    TableDefinition::new("share_heights");

/// The timestamp and ID of each share that pruning has not decided on.
pub const UNDECIDED_SHARES: TableDefinition<(u64, [u8; 32]), ()> =
    TableDefinition::new("undecided_shares");

/// Something went wrong reading or writing the node's data. None of these
/// says anything about the validity of a share or a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    /// The database reported an error.
    Database(String),
    /// Stored data could not be read back, or does not agree with itself.
    Corrupt(String),
    /// The data directory holds another chain or another storage format.
    /// There are no migrations: the directory must be emptied.
    WrongData(String),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StorageError::Database(message) => write!(f, "database error: {message}"),
            StorageError::Corrupt(message) => write!(f, "stored data is corrupt: {message}"),
            StorageError::WrongData(message) => write!(f, "wrong data directory: {message}"),
        }
    }
}

impl std::error::Error for StorageError {}

macro_rules! from_database_error {
    ($($error:ty),*) => {
        $(impl From<$error> for StorageError {
            fn from(error: $error) -> StorageError {
                StorageError::Database(error.to_string())
            }
        })*
    };
}

from_database_error!(
    redb::Error,
    redb::DatabaseError,
    redb::TransactionError,
    redb::TableError,
    redb::StorageError,
    redb::CommitError,
    redb::SetDurabilityError
);

fn read_record(id: &[u8; 32], bytes: &[u8]) -> Result<ShareRecord, StorageError> {
    let record = ShareRecord::try_from_slice(bytes)
        .map_err(|error| StorageError::Corrupt(format!("share record: {error}")))?;
    if sc_crypto::share_id(&record.share.header).0 != *id {
        return Err(StorageError::Corrupt(
            "a share record is stored under another ID".to_string(),
        ));
    }
    Ok(record)
}

/// The tables of shares in one write.
pub struct ShareTables<'txn> {
    shares: Table<'txn, [u8; 32], &'static [u8]>,
    heights: Table<'txn, (u64, u64), ([u8; 32], [u8; 32])>,
    undecided: Table<'txn, (u64, [u8; 32]), ()>,
}

impl<'txn> ShareTables<'txn> {
    /// Opens the tables, and creates those that don't exist.
    pub fn open(txn: &'txn WriteTransaction) -> Result<ShareTables<'txn>, StorageError> {
        Ok(ShareTables {
            shares: txn.open_table(SHARES)?,
            heights: txn.open_table(SHARE_HEIGHTS)?,
            undecided: txn.open_table(UNDECIDED_SHARES)?,
        })
    }

    /// Writes a share. Pruning has not decided on it.
    pub fn save(&mut self, share: &StoredShare) -> Result<(), StorageError> {
        let Some(record) = share.record() else {
            return Ok(());
        };
        let bytes =
            borsh::to_vec(&record).map_err(|error| StorageError::Corrupt(error.to_string()))?;
        let id = share.id().0;
        self.shares.insert(id, bytes.as_slice())?;
        self.heights.insert(
            (share.height(), share.arrival()),
            (id, share.newest_block().0),
        )?;
        self.undecided.insert((share.header().timestamp, id), ())?;
        Ok(())
    }

    /// Removes a share.
    pub fn delete(&mut self, id: &Hash256) -> Result<(), StorageError> {
        let record = match self.shares.remove(id.0)? {
            Some(bytes) => read_record(&id.0, bytes.value())?,
            None => return Ok(()),
        };
        let header = &record.share.header;
        self.heights.remove((header.share_height, record.arrival))?;
        self.undecided.remove((header.timestamp, id.0))?;
        Ok(())
    }

    /// Notes that pruning keeps the share with this timestamp for good.
    pub fn keep(&mut self, timestamp: u64, id: &Hash256) -> Result<(), StorageError> {
        self.undecided.remove((timestamp, id.0))?;
        Ok(())
    }
}

/// Makes [`SHARE_HEIGHTS`] and [`UNDECIDED_SHARES`] again from [`SHARES`],
/// for a database that a version without them wrote to. Pruning has not
/// decided on any share then. Returns the arrival number of the next share.
pub fn index_shares(txn: &WriteTransaction) -> Result<u64, StorageError> {
    txn.delete_table(SHARE_HEIGHTS)?;
    txn.delete_table(UNDECIDED_SHARES)?;
    let ShareTables {
        shares,
        mut heights,
        mut undecided,
    } = ShareTables::open(txn)?;

    // First each share with itself, if it is a block by work, or its parent.
    let (mut top, mut next_arrival) = (0, 1);
    for entry in shares.iter()? {
        let (key, value) = entry?;
        let id = key.value();
        let record = read_record(&id, value.value())?;
        let header = &record.share.header;
        let from = if is_block_by_work(&record.share, &record.pow_hash) {
            id
        } else {
            header.prev_share.0
        };
        top = top.max(header.share_height);
        next_arrival = next_arrival.max(record.arrival.saturating_add(1));
        let place = (header.share_height, record.arrival);
        if heights.insert(place, (id, from))?.is_some() {
            return Err(StorageError::Corrupt(
                "two shares have one place".to_string(),
            ));
        }
        undecided.insert((header.timestamp, id), ())?;
    }

    // Then, from the lowest up, the block its parent has.
    let mut below: BTreeMap<[u8; 32], [u8; 32]> = BTreeMap::new();
    for height in 1..=top {
        let mut here = Vec::new();
        for entry in heights.range((height, 0)..=(height, u64::MAX))? {
            let (place, value) = entry?;
            here.push((place.value(), value.value()));
        }
        let mut blocks = BTreeMap::new();
        for (place, (id, from)) in here {
            // The parent of a share at height 1 is the genesis share, which
            // is the genesis block.
            let newest = if from == id || height == 1 {
                from
            } else {
                *below.get(&from).ok_or_else(|| {
                    StorageError::Corrupt(format!(
                        "share {} is stored without its parent",
                        Hash256(id)
                    ))
                })?
            };
            if newest != from {
                heights.insert(place, (id, newest))?;
            }
            blocks.insert(id, newest);
        }
        below = blocks;
    }
    Ok(next_arrival)
}

/// How many shares are stored, if [`SHARE_HEIGHTS`] lists as many.
pub fn stored_shares(txn: &ReadTransaction) -> Result<Option<u64>, StorageError> {
    let shares = txn.open_table(SHARES)?.len()?;
    let listed = match txn.open_table(SHARE_HEIGHTS) {
        Ok(heights) => heights.len()?,
        Err(redb::TableError::TableDoesNotExist(_)) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    Ok((shares == listed).then_some(shares))
}

/// The shares that pruning has not decided on, as (timestamp, ID).
pub fn undecided_shares(txn: &ReadTransaction) -> Result<Vec<(u64, Hash256)>, StorageError> {
    let mut undecided = Vec::new();
    for entry in txn.open_table(UNDECIDED_SHARES)?.iter()? {
        let (timestamp, id) = entry?.0.value();
        undecided.push((timestamp, Hash256(id)));
    }
    Ok(undecided)
}

/// The stored share with this ID.
pub fn stored_share(
    txn: &ReadTransaction,
    id: &Hash256,
) -> Result<Option<StoredShare>, StorageError> {
    let record = match txn.open_table(SHARES)?.get(id.0)? {
        Some(bytes) => read_record(&id.0, bytes.value())?,
        None => return Ok(None),
    };
    let place = (record.share.header.share_height, record.arrival);
    let newest = match txn.open_table(SHARE_HEIGHTS)?.get(place)? {
        Some(value) if value.value().0 == id.0 => Hash256(value.value().1),
        _ => {
            return Err(StorageError::Corrupt(format!(
                "share {id} is not listed at its height"
            )));
        }
    };
    Ok(Some(StoredShare::from_record(*id, record, newest)))
}

/// Whether the share with this ID is stored.
pub fn is_stored(txn: &ReadTransaction, id: &Hash256) -> Result<bool, StorageError> {
    Ok(txn.open_table(SHARES)?.get(id.0)?.is_some())
}

/// The IDs of the stored shares at a height, in order of arrival.
pub fn stored_at_height(txn: &ReadTransaction, height: u64) -> Result<Hashes, StorageError> {
    let mut ids = Hashes::default();
    let heights = txn.open_table(SHARE_HEIGHTS)?;
    for entry in heights.range((height, 0)..=(height, u64::MAX))? {
        ids.push(Hash256(entry?.1.value().0));
    }
    Ok(ids)
}

/// The IDs of the stored shares that `chosen` picks by their records.
pub fn stored_shares_where(
    txn: &ReadTransaction,
    chosen: impl Fn(&ShareRecord) -> bool,
) -> Result<Vec<Hash256>, StorageError> {
    let mut ids = Vec::new();
    for entry in txn.open_table(SHARES)?.iter()? {
        let (key, value) = entry?;
        let id = key.value();
        if chosen(&read_record(&id, value.value())?) {
            ids.push(Hash256(id));
        }
    }
    Ok(ids)
}
