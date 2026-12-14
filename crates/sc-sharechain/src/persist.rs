//! The shares a node stores on disk.
//!
//! The node keeps one database, which `sc-chain` opens. This module owns the
//! table of shares in it, so that the shares a block brings are written in
//! the same transaction as the block.
//!
//! [`StorageError`] is defined here because this is the lowest crate that
//! stores anything. `sc-chain` uses the same type.

use std::fmt;

use borsh::BorshDeserialize;
use redb::{ReadableTable, Table, TableDefinition};
use sc_primitives::Hash256;

use crate::store::ShareRecord;

/// Every share the node knows but the genesis share, by ID, as the Borsh
/// bytes of a [`ShareRecord`].
pub const SHARES: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("shares");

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

/// Writes a share's record.
pub fn save_share(
    table: &mut Table<'_, [u8; 32], &[u8]>,
    record: &ShareRecord,
) -> Result<(), StorageError> {
    let id = sc_crypto::share_id(&record.share.header);
    let bytes = borsh::to_vec(record).map_err(|error| StorageError::Corrupt(error.to_string()))?;
    table.insert(id.0, bytes.as_slice())?;
    Ok(())
}

/// Removes a share's record.
pub fn delete_share(
    table: &mut Table<'_, [u8; 32], &[u8]>,
    id: &Hash256,
) -> Result<(), StorageError> {
    table.remove(id.0)?;
    Ok(())
}

/// Every stored share record, in order of arrival.
pub fn load_shares(
    table: &impl ReadableTable<[u8; 32], &'static [u8]>,
) -> Result<Vec<ShareRecord>, StorageError> {
    let mut records = Vec::new();
    for entry in table.iter()? {
        let (key, value) = entry?;
        let record = ShareRecord::try_from_slice(value.value())
            .map_err(|error| StorageError::Corrupt(format!("share record: {error}")))?;
        if sc_crypto::share_id(&record.share.header).0 != key.value() {
            return Err(StorageError::Corrupt(
                "a share record is stored under another ID".to_string(),
            ));
        }
        records.push(record);
    }
    records.sort_by_key(|record| record.arrival);
    Ok(records)
}
