//! The state root: what it commits to, and that it does not depend on
//! history.

mod common;

use std::collections::BTreeMap;

use common::{
    FUNDED, FUNDING_HEIGHT, alice, bob, funded_state, hex, minimum_fee, sign, transfer_body,
};
use jmt::mock::MockTreeStore;
use jmt::{JellyfishMerkleTree, KeyHash};
use proptest::prelude::*;
use sc_chain::state_root::{
    Sha3ForTree, auth_record_key, balance_key, lock_ledger_key, state_entries, state_root,
    tree_root,
};
use sc_chain::{NativeRuntime, State, apply_transaction, credit_rewards, host_settings};
use sc_primitives::constants::BLOCKS_PER_DAY;
use sc_primitives::{Address, Hash256, Network, Wisps, encode};

#[test]
fn the_empty_state_has_the_root_of_an_empty_tree() {
    // The `jmt` crate gives an empty tree this fixed root: the bytes of the
    // text "SPARSE_MERKLE_PLACEHOLDER_HASH__".
    assert_eq!(
        state_root(&State::new()),
        Hash256(*b"SPARSE_MERKLE_PLACEHOLDER_HASH__")
    );
}

/// A state with one balance and one bucket: Alice is funded, and a later
/// block's miner pool is locked for the given payouts.
fn state_with_buckets(height: u64, payouts: &[(Address, Wisps)]) -> State {
    let mut state = funded_state(alice().address);
    credit_rewards(&mut state, height, 0, payouts).unwrap();
    state
}

/// Alice pays Bob `amount` in one transfer with the given fee.
fn pay(state: &mut State, amount: Wisps, fee: Wisps) {
    let mut body = transfer_body(state, alice(), bob().address, amount);
    body.fee = fee;
    apply_transaction(
        state,
        &NativeRuntime,
        &host_settings(),
        Network::Testnet,
        &sign(alice(), body),
    )
    .unwrap();
}

/// The root of a tree that holds the given entries, computed here with the
/// `jmt` crate's own store instead of the code under test.
fn root_of(entries: &[(Vec<u8>, Vec<u8>)]) -> Hash256 {
    let store = MockTreeStore::default();
    let tree = JellyfishMerkleTree::<_, Sha3ForTree>::new(&store);
    let (root, _) = tree
        .put_value_set(
            entries
                .iter()
                .map(|(key, value)| (KeyHash::with::<Sha3ForTree>(key), Some(value.clone()))),
            0,
        )
        .unwrap();
    Hash256(root.0)
}

#[test]
fn the_three_namespaces_have_different_keys() {
    let address = alice().address;
    let keys = [
        balance_key(&address),
        auth_record_key(&address),
        lock_ledger_key(0, &address),
    ];
    assert_eq!(keys[0][0], 0x01);
    assert_eq!(keys[1][0], 0x02);
    assert_eq!(keys[2][0], 0x03);
    assert_eq!(keys[0][1..], encode(&address));
    assert_eq!(keys[1][1..], encode(&address));
    assert_eq!(keys[2][9..], encode(&address));
    // The day is eight little-endian bytes after the namespace byte.
    assert_eq!(
        lock_ledger_key(258, &address)[1..9],
        [2, 1, 0, 0, 0, 0, 0, 0]
    );
}

#[test]
fn the_entries_are_every_balance_record_and_bucket() {
    let mut state = state_with_buckets(FUNDING_HEIGHT, &[(bob().address, FUNDED)]);
    pay(&mut state, 1_000, minimum_fee(true));
    let entries = state_entries(&state);

    // Balances of Alice, Bob and the treasury, Alice's record, Bob's bucket.
    assert_eq!(entries.len(), 5);
    let value_of = |key: Vec<u8>| {
        entries
            .iter()
            .find(|(entry_key, _)| *entry_key == key)
            .map(|(_, value)| value.clone())
            .expect("the entry exists")
    };
    assert_eq!(
        value_of(balance_key(&alice().address)),
        encode(&(FUNDED - 1_000 - minimum_fee(true)))
    );
    assert_eq!(value_of(balance_key(&bob().address)), encode(&1_000u64));
    assert_eq!(
        value_of(balance_key(&sc_crypto::treasury_address())),
        encode(&200_000_000u64)
    );
    let record = value_of(auth_record_key(&alice().address));
    // Nonce 1, then the stored key as an optional byte vector.
    assert_eq!(record[..8], encode(&1u64));
    assert_eq!(record.len(), 8 + 1 + 4 + 2_592);
    assert_eq!(
        value_of(lock_ledger_key(
            FUNDING_HEIGHT / BLOCKS_PER_DAY,
            &bob().address
        )),
        encode(&FUNDED)
    );
}

#[test]
fn the_root_is_the_tree_root_of_the_entries() {
    let mut state = state_with_buckets(FUNDING_HEIGHT, &[(bob().address, FUNDED)]);
    pay(&mut state, 1_000, minimum_fee(true));
    assert_eq!(state_root(&state), root_of(&state_entries(&state)));
}

#[test]
fn the_root_commits_to_balances() {
    // Two states that differ only in who holds the balance.
    assert_ne!(
        state_root(&funded_state(alice().address)),
        state_root(&funded_state(bob().address))
    );
}

#[test]
fn the_root_commits_to_authentication_records() {
    // Alice pays Bob 2,000 wisps and the same total fee, in two transfers or
    // in one. The balances are equal, and only her nonce differs.
    let mut two = funded_state(alice().address);
    pay(&mut two, 1_000, minimum_fee(true));
    pay(&mut two, 1_000, minimum_fee(false));
    let mut one = funded_state(alice().address);
    pay(&mut one, 2_000, minimum_fee(true) + minimum_fee(false));

    assert!(two.balances().eq(one.balances()));
    assert_eq!(two.nonce(&alice().address), 2);
    assert_eq!(one.nonce(&alice().address), 1);
    assert_ne!(state_root(&two), state_root(&one));
}

#[test]
fn the_root_commits_to_the_lock_ledger() {
    let base = state_with_buckets(FUNDING_HEIGHT, &[(bob().address, FUNDED)]);
    // The same wisps locked for another address, on another day, or split.
    let owner = state_with_buckets(FUNDING_HEIGHT, &[(alice().address, FUNDED)]);
    let day = state_with_buckets(FUNDING_HEIGHT + BLOCKS_PER_DAY, &[(bob().address, FUNDED)]);
    let split = state_with_buckets(
        FUNDING_HEIGHT,
        &[(bob().address, FUNDED - 1), (alice().address, 1)],
    );
    let roots = [
        state_root(&base),
        state_root(&owner),
        state_root(&day),
        state_root(&split),
    ];
    for (i, a) in roots.iter().enumerate() {
        for b in &roots[i + 1..] {
            assert_ne!(a, b);
        }
    }
    assert!(base.balances().eq(owner.balances()));
    assert!(base.balances().eq(day.balances()));
}

/// One line of the independent tree vectors.
struct TreeVector {
    name: String,
    root: String,
    /// (key bytes, value bytes) of each entry.
    entries: Vec<(Vec<u8>, Vec<u8>)>,
}

fn tree_vectors() -> Vec<TreeVector> {
    include_str!("vectors/state_tree_vectors.txt")
        .lines()
        .map(|line| {
            let fields: Vec<&str> = line.split(' ').collect();
            assert_eq!(fields.len(), 3);
            let entries = match fields[2] {
                "-" => Vec::new(),
                text => text
                    .split(',')
                    .map(|pair| {
                        let (key, value) = pair.split_once(':').unwrap();
                        (hex(key), hex(value))
                    })
                    .collect(),
            };
            TreeVector {
                name: fields[0].to_owned(),
                root: fields[1].to_owned(),
                entries,
            }
        })
        .collect()
}

#[test]
fn the_tree_root_matches_the_independent_vectors() {
    let vectors = tree_vectors();
    assert_eq!(vectors.len(), 14);
    for vector in vectors {
        let name = &vector.name;
        assert_eq!(
            tree_root(vector.entries.clone()).to_string(),
            vector.root,
            "{name}"
        );
        // The order in which the entries are given does not matter.
        let mut reversed = vector.entries;
        reversed.reverse();
        assert_eq!(
            tree_root(reversed).to_string(),
            vector.root,
            "{name}, reversed"
        );
    }
}

/// One write to the tree: a key picked from a small set, and a value or a
/// removal.
fn write() -> impl Strategy<Value = (u8, Option<u8>)> {
    (0u8..24, prop::option::weighted(0.7, 1u8..5))
}

proptest! {
    /// The root depends only on the entries the tree holds. A tree kept up to
    /// date through any history of writes and removals has the root of a tree
    /// built from nothing with the entries that remain.
    #[test]
    fn the_root_does_not_depend_on_history(
        batches in prop::collection::vec(prop::collection::vec(write(), 0..8), 1..12),
    ) {
        let store = MockTreeStore::default();
        let mut entries: BTreeMap<u8, u8> = BTreeMap::new();
        let mut kept_root = None;
        for (version, batch) in batches.iter().enumerate() {
            // One write per key in a batch, as one block makes.
            let mut last: BTreeMap<u8, Option<u8>> = BTreeMap::new();
            for (key, value) in batch {
                last.insert(*key, *value);
            }
            let tree = JellyfishMerkleTree::<_, Sha3ForTree>::new(&store);
            let (root, update) = tree
                .put_value_set(
                    last.iter().map(|(key, value)| {
                        (KeyHash::with::<Sha3ForTree>([*key]), value.map(|byte| vec![byte]))
                    }),
                    version as u64,
                )
                .unwrap();
            store.write_tree_update_batch(update).unwrap();
            for (key, value) in last {
                match value {
                    Some(byte) => entries.insert(key, byte),
                    None => entries.remove(&key),
                };
            }
            kept_root = Some(root);
        }

        // The same entries, written once into an empty tree.
        let fresh = MockTreeStore::default();
        let tree = JellyfishMerkleTree::<_, Sha3ForTree>::new(&fresh);
        let (from_nothing, _) = tree
            .put_value_set(
                entries
                    .iter()
                    .map(|(key, byte)| (KeyHash::with::<Sha3ForTree>([*key]), Some(vec![*byte]))),
                0,
            )
            .unwrap();
        prop_assert_eq!(kept_root.unwrap(), from_nothing);
    }
}
