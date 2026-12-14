//! The stored state tree: one version per block of the best chain.
//!
//! The tree is the `jmt` tree of [`crate::state_root`], kept on disk and
//! updated block by block instead of built from nothing. Its versions are
//! the heights of the best chain: version h is the state after the best
//! chain's block at height h. A new best block on the best block writes the
//! next version. A reorganization rewinds the tree to the last block both
//! chains share and writes the other branch's versions. The versions of the
//! last 720 blocks are kept; older ones are pruned, so a reorganization
//! deeper than that rebuilds the tree from genesis.
//!
//! The tables:
//!
//! | Table | Key | Value |
//! | --- | --- | --- |
//! | `tree_nodes` | version (8 bytes, big-endian), then the node key as Borsh | the node as Borsh |
//! | `tree_values` | key hash (32 bytes), then version (big-endian) | the value bytes, or none, as Borsh |
//! | `tree_values_by_version` | version (big-endian), then key hash | nothing |
//! | `tree_stale_nodes` | the version a node stopped being used at (big-endian), then its `tree_nodes` key | nothing |
//! | `tree_key_preimages` | key hash | the key bytes |
//!
//! Big-endian versions sort in order, so each table can be read or cleared
//! from a version on.

use std::collections::BTreeMap;

use borsh::BorshDeserialize;
use jmt::storage::{LeafNode, Node, NodeKey, TreeReader};
use jmt::{JellyfishMerkleTree, KeyHash, OwnedValue, Version};
use redb::{ReadableTable, Table, TableDefinition, WriteTransaction};
use sc_primitives::Hash256;
use sc_sharechain::StorageError;

use crate::state::State;
use crate::state_root::Sha3ForTree;

pub(crate) const TREE_NODES: TableDefinition<&[u8], &[u8]> = TableDefinition::new("tree_nodes");
pub(crate) const TREE_VALUES: TableDefinition<&[u8], &[u8]> = TableDefinition::new("tree_values");
pub(crate) const TREE_VALUES_BY_VERSION: TableDefinition<&[u8], ()> =
    TableDefinition::new("tree_values_by_version");
pub(crate) const TREE_STALE_NODES: TableDefinition<&[u8], ()> =
    TableDefinition::new("tree_stale_nodes");
pub(crate) const TREE_KEY_PREIMAGES: TableDefinition<[u8; 32], &[u8]> =
    TableDefinition::new("tree_key_preimages");

fn corrupt(what: impl std::fmt::Display) -> StorageError {
    StorageError::Corrupt(what.to_string())
}

/// The `tree_nodes` key of a node.
fn node_table_key(node_key: &NodeKey) -> Vec<u8> {
    let mut key = node_key.version().to_be_bytes().to_vec();
    key.extend(borsh::to_vec(node_key).expect("Borsh encoding to memory does not fail"));
    key
}

/// The `tree_values` key of a value.
fn value_table_key(key_hash: &KeyHash, version: Version) -> Vec<u8> {
    let mut key = key_hash.0.to_vec();
    key.extend(version.to_be_bytes());
    key
}

/// The `tree_values_by_version` key of a value.
fn by_version_key(version: Version, key_hash: &KeyHash) -> Vec<u8> {
    let mut key = version.to_be_bytes().to_vec();
    key.extend(key_hash.0);
    key
}

fn version_from(bytes: &[u8]) -> Result<Version, StorageError> {
    let bytes: [u8; 8] = bytes
        .try_into()
        .map_err(|_| corrupt("a stored version is not 8 bytes"))?;
    Ok(Version::from_be_bytes(bytes))
}

/// The key hash of state tree key bytes.
pub(crate) fn key_hash(key: &[u8]) -> KeyHash {
    KeyHash::with::<Sha3ForTree>(key)
}

/// A view of the stored tree for `jmt`, over tables opened in one
/// transaction.
pub(crate) struct TreeView<'a, N, V> {
    pub(crate) nodes: &'a N,
    pub(crate) values: &'a V,
}

impl<N, V> TreeReader for TreeView<'_, N, V>
where
    N: ReadableTable<&'static [u8], &'static [u8]>,
    V: ReadableTable<&'static [u8], &'static [u8]>,
{
    fn get_node_option(&self, node_key: &NodeKey) -> Result<Option<Node>, anyhow::Error> {
        let Some(bytes) = self.nodes.get(node_table_key(node_key).as_slice())? else {
            return Ok(None);
        };
        Ok(Some(Node::try_from_slice(bytes.value())?))
    }

    fn get_value_option(
        &self,
        max_version: Version,
        key_hash: KeyHash,
    ) -> Result<Option<OwnedValue>, anyhow::Error> {
        let from = value_table_key(&key_hash, 0);
        let to = value_table_key(&key_hash, max_version);
        let Some(entry) = self
            .values
            .range(from.as_slice()..=to.as_slice())?
            .next_back()
        else {
            return Ok(None);
        };
        let (_, value) = entry?;
        Ok(Option::<Vec<u8>>::try_from_slice(value.value())?)
    }

    fn get_rightmost_leaf(&self) -> Result<Option<(NodeKey, LeafNode)>, anyhow::Error> {
        anyhow::bail!("the stored tree is never restored from a snapshot")
    }
}

/// The root of the stored tree at a version, if the version is stored.
pub(crate) fn root_at<N, V>(
    view: &TreeView<'_, N, V>,
    version: Version,
) -> Result<Option<Hash256>, StorageError>
where
    N: ReadableTable<&'static [u8], &'static [u8]>,
    V: ReadableTable<&'static [u8], &'static [u8]>,
{
    let tree = JellyfishMerkleTree::<_, Sha3ForTree>::new(view);
    let root = tree.get_root_hash_option(version).map_err(corrupt)?;
    Ok(root.map(|root| Hash256(root.0)))
}

/// The state at a stored version, read back from the tree's values.
pub(crate) fn state_at<N, V, P>(
    view: &TreeView<'_, N, V>,
    preimages: &P,
    version: Version,
) -> Result<State, StorageError>
where
    N: ReadableTable<&'static [u8], &'static [u8]>,
    V: ReadableTable<&'static [u8], &'static [u8]>,
    P: ReadableTable<[u8; 32], &'static [u8]>,
{
    let mut state = State::new();
    for entry in preimages.iter()? {
        let (hash, key) = entry?;
        let value = view
            .get_value_option(version, KeyHash(hash.value()))
            .map_err(corrupt)?;
        if let Some(value) = value {
            state
                .set_entry(key.value(), Some(&value))
                .map_err(corrupt)?;
        }
    }
    Ok(state)
}

/// The tree's tables, open in a write transaction.
pub(crate) struct TreeTables<'txn> {
    nodes: Table<'txn, &'static [u8], &'static [u8]>,
    values: Table<'txn, &'static [u8], &'static [u8]>,
    by_version: Table<'txn, &'static [u8], ()>,
    stale: Table<'txn, &'static [u8], ()>,
    preimages: Table<'txn, [u8; 32], &'static [u8]>,
}

impl<'txn> TreeTables<'txn> {
    pub(crate) fn open(txn: &'txn WriteTransaction) -> Result<TreeTables<'txn>, StorageError> {
        Ok(TreeTables {
            nodes: txn.open_table(TREE_NODES)?,
            values: txn.open_table(TREE_VALUES)?,
            by_version: txn.open_table(TREE_VALUES_BY_VERSION)?,
            stale: txn.open_table(TREE_STALE_NODES)?,
            preimages: txn.open_table(TREE_KEY_PREIMAGES)?,
        })
    }

    /// Writes one version: the entries `changes` sets, as (key bytes, new
    /// value bytes or `None` for removed), on top of the version before.
    /// Version 0 starts from the empty tree. Returns the new root.
    pub(crate) fn write_version(
        &mut self,
        version: Version,
        changes: &[(Vec<u8>, Option<Vec<u8>>)],
    ) -> Result<Hash256, StorageError> {
        let (root, batch) = {
            let view = TreeView {
                nodes: &self.nodes,
                values: &self.values,
            };
            let tree = JellyfishMerkleTree::<_, Sha3ForTree>::new(&view);
            tree.put_value_set(
                changes
                    .iter()
                    .map(|(key, value)| (key_hash(key), value.clone())),
                version,
            )
            .map_err(corrupt)?
        };

        for (node_key, node) in batch.node_batch.nodes() {
            let bytes = borsh::to_vec(node).expect("Borsh encoding to memory does not fail");
            self.nodes
                .insert(node_table_key(node_key).as_slice(), bytes.as_slice())?;
        }
        for ((value_version, hash), value) in batch.node_batch.values() {
            let bytes = borsh::to_vec(value).expect("Borsh encoding to memory does not fail");
            self.values.insert(
                value_table_key(hash, *value_version).as_slice(),
                bytes.as_slice(),
            )?;
            self.by_version
                .insert(by_version_key(*value_version, hash).as_slice(), ())?;
        }
        for stale in &batch.stale_node_index_batch {
            let mut key = stale.stale_since_version.to_be_bytes().to_vec();
            key.extend(node_table_key(&stale.node_key));
            self.stale.insert(key.as_slice(), ())?;
        }
        for (key, value) in changes {
            if value.is_some() {
                self.preimages.insert(key_hash(key).0, key.as_slice())?;
            }
        }
        Ok(Hash256(root.0))
    }

    /// Removes every version after `version`, so that `version` is the
    /// newest again.
    pub(crate) fn rewind_to(&mut self, version: Version) -> Result<(), StorageError> {
        let Some(after) = version.checked_add(1) else {
            return Ok(());
        };
        let from = after.to_be_bytes();
        self.nodes.retain_in(from.as_slice().., |_, _| false)?;
        self.stale.retain_in(from.as_slice().., |_, _| false)?;
        let mut written: Vec<Vec<u8>> = Vec::new();
        for entry in self.by_version.range(from.as_slice()..)? {
            let (key, _) = entry?;
            written.push(key.value().to_vec());
        }
        for key in written {
            let (version_bytes, hash) = key.split_at(8);
            let hash: [u8; 32] = hash
                .try_into()
                .map_err(|_| corrupt("a value index key has the wrong length"))?;
            let value_key = value_table_key(&KeyHash(hash), version_from(version_bytes)?);
            self.values.remove(value_key.as_slice())?;
            self.by_version.remove(key.as_slice())?;
        }
        Ok(())
    }

    /// Prunes what only versions before `oldest` use. `previous_oldest` is
    /// the bound the last pruning used, so only the values written since
    /// then are looked at.
    pub(crate) fn prune_before(
        &mut self,
        previous_oldest: Version,
        oldest: Version,
    ) -> Result<(), StorageError> {
        if oldest <= previous_oldest {
            return Ok(());
        }
        // A node that stopped being used at version s is still part of
        // version s - 1. It can go once s - 1 is older than `oldest`.
        let mut stale_nodes: Vec<Vec<u8>> = Vec::new();
        let below = oldest.saturating_add(1).to_be_bytes();
        for entry in self.stale.range(..below.as_slice())? {
            let (key, _) = entry?;
            stale_nodes.push(key.value().to_vec());
        }
        for key in stale_nodes {
            self.nodes.remove(&key[8..])?;
            self.stale.remove(key.as_slice())?;
        }

        // A value is needed until a later value of the same key is at or
        // below `oldest`. For each key written at a version up to `oldest`,
        // every older value of that key can go.
        let from = previous_oldest.saturating_add(1).to_be_bytes();
        let mut written: BTreeMap<[u8; 32], Version> = BTreeMap::new();
        for entry in self
            .by_version
            .range(from.as_slice()..=by_version_key(oldest, &KeyHash([u8::MAX; 32])).as_slice())?
        {
            let (key, _) = entry?;
            let (version_bytes, hash) = key.value().split_at(8);
            let hash: [u8; 32] = hash
                .try_into()
                .map_err(|_| corrupt("a value index key has the wrong length"))?;
            let version = version_from(version_bytes)?;
            let newest = written.entry(hash).or_insert(version);
            *newest = (*newest).max(version);
        }
        for (hash, newest) in written {
            let mut older: Vec<Version> = Vec::new();
            let from = value_table_key(&KeyHash(hash), 0);
            let to = value_table_key(&KeyHash(hash), newest);
            for entry in self.values.range(from.as_slice()..to.as_slice())? {
                let (key, _) = entry?;
                older.push(version_from(&key.value()[32..])?);
            }
            for version in older {
                self.values
                    .remove(value_table_key(&KeyHash(hash), version).as_slice())?;
                self.by_version
                    .remove(by_version_key(version, &KeyHash(hash)).as_slice())?;
            }
        }
        Ok(())
    }

    /// Removes every version, for a rebuild from genesis.
    pub(crate) fn clear(&mut self) -> Result<(), StorageError> {
        self.nodes.retain(|_, _| false)?;
        self.values.retain(|_, _| false)?;
        self.by_version.retain(|_, _| false)?;
        self.stale.retain(|_, _| false)?;
        Ok(())
    }
}
