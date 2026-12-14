//! The state root: one commitment to the three namespaces of state.
//!
//! The root is the root hash of a Jellyfish Merkle Tree, from the `jmt`
//! crate, with SHA3-256 as its hash. The tree holds one entry for each
//! balance, each authentication record and each lock ledger bucket:
//!
//! | Namespace | Key bytes | Value bytes |
//! | --- | --- | --- |
//! | Balances | 0x01, then the address | The balance, as Borsh |
//! | Authentication records | 0x02, then the address | The record, as Borsh |
//! | Lock ledger | 0x03, then the day as Borsh, then the address | The wisps, as Borsh |
//!
//! The tree is addressed by the SHA3-256 hash of the key bytes. Its root is
//! that of a binary sparse Merkle tree in which a subtree with one entry is
//! replaced by that entry's leaf. `tests/vectors/state_tree_vectors.py` states
//! the tree in full, without the `jmt` crate, and the tests require this code
//! to match it.
//!
//! The root depends only on the entries, not on the order or the history of
//! the writes that produced them. This function builds the tree from nothing
//! each time, which is the definition. Storage, at milestone 5, may keep the
//! tree up to date instead, and must arrive at the same root.

use jmt::storage::{LeafNode, Node, NodeKey, TreeReader};
use jmt::{JellyfishMerkleTree, KeyHash, OwnedValue, SimpleHasher, Version};
use sc_crypto::Sha3Stream;
use sc_primitives::constants::{
    STATE_NAMESPACE_AUTH_RECORDS, STATE_NAMESPACE_BALANCES, STATE_NAMESPACE_LOCK_LEDGER,
};
use sc_primitives::{Address, Hash256, encode};

use crate::state::State;

/// SHA3-256, in the form the tree asks for.
pub struct Sha3ForTree(Sha3Stream);

impl SimpleHasher for Sha3ForTree {
    fn new() -> Self {
        Sha3ForTree(Sha3Stream::new())
    }

    fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    fn finalize(self) -> [u8; 32] {
        self.0.finalize().0
    }
}

/// A tree store that holds nothing. A tree built from nothing reads nothing.
struct NothingStored;

impl TreeReader for NothingStored {
    fn get_node_option(&self, _node_key: &NodeKey) -> Result<Option<Node>, anyhow::Error> {
        Ok(None)
    }

    fn get_value_option(
        &self,
        _max_version: Version,
        _key_hash: KeyHash,
    ) -> Result<Option<OwnedValue>, anyhow::Error> {
        Ok(None)
    }

    fn get_rightmost_leaf(&self) -> Result<Option<(NodeKey, LeafNode)>, anyhow::Error> {
        Ok(None)
    }
}

/// The key bytes of a balance.
pub fn balance_key(address: &Address) -> Vec<u8> {
    let mut key = vec![STATE_NAMESPACE_BALANCES];
    key.extend(encode(address));
    key
}

/// The key bytes of an authentication record.
pub fn auth_record_key(address: &Address) -> Vec<u8> {
    let mut key = vec![STATE_NAMESPACE_AUTH_RECORDS];
    key.extend(encode(address));
    key
}

/// The key bytes of a lock ledger bucket.
pub fn lock_ledger_key(day: u64, address: &Address) -> Vec<u8> {
    let mut key = vec![STATE_NAMESPACE_LOCK_LEDGER];
    key.extend(encode(&day));
    key.extend(encode(address));
    key
}

/// Every entry of the state as (key bytes, value bytes), balances first, then
/// authentication records, then the lock ledger, each in its own order.
pub fn state_entries(state: &State) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut entries = Vec::new();
    for (address, wisps) in state.balances() {
        entries.push((balance_key(address), encode(&wisps)));
    }
    for (address, record) in state.auth_records() {
        entries.push((auth_record_key(address), encode(record)));
    }
    for (day, address, wisps) in state.lock_ledger() {
        entries.push((lock_ledger_key(day, address), encode(&wisps)));
    }
    entries
}

/// The root hash of the tree that holds exactly the given entries, each as
/// (key bytes, value bytes). The order of the entries does not matter.
pub fn tree_root(entries: impl IntoIterator<Item = (Vec<u8>, Vec<u8>)>) -> Hash256 {
    let entries = entries
        .into_iter()
        .map(|(key, value)| (KeyHash::with::<Sha3ForTree>(key), Some(value)));
    let store = NothingStored;
    let tree = JellyfishMerkleTree::<_, Sha3ForTree>::new(&store);
    let (root, _nodes) = tree
        .put_value_set(entries, 0)
        .expect("building a tree from nothing reads no stored node, so it cannot fail");
    Hash256(root.0)
}

/// The state root: the root hash of the tree that holds exactly the entries
/// of `state`.
pub fn state_root(state: &State) -> Hash256 {
    tree_root(state_entries(state))
}
