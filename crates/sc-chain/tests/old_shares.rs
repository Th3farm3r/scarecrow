//! Old shares are read from the disk, and a node that does so answers and
//! decides as one that has them all in memory (DECISIONS.md, Q183).

mod common;

use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use common::scratch::ScratchDir;
use common::sim::Sim;
use common::{alice, bob, carol};
use proptest::prelude::*;
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use sc_chain::chain::WHOLE_SHARES_BELOW_A_FORK;
use sc_chain::storage::{DATABASE_FILE, REACHABLE_BLOCKS, Storage};
use sc_chain::{Chain, NativeRuntime, StorageError};
use sc_primitives::constants::{PAYOUT_WINDOW_SHARES, SHARE_PRUNE_AFTER_SECS};
use sc_primitives::{Hash256, RuleHeights};
use sc_sharechain::uncles::choose_uncles;
use sc_sharechain::{StoredShare, miner_weights};

const SHARES: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("shares");
const HEIGHTS: TableDefinition<(u64, u64), ([u8; 32], [u8; 32])> =
    TableDefinition::new("share_heights");
const UNDECIDED: TableDefinition<(u64, [u8; 32]), ()> = TableDefinition::new("undecided_shares");
const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");

fn in_memory(heights: RuleHeights) -> Chain {
    let storage = Storage::in_memory().unwrap();
    Chain::with_rule_heights(Box::new(NativeRuntime), storage, heights).unwrap()
}

fn on_disk(dir: &Path, heights: RuleHeights) -> Chain {
    let storage = Storage::open(dir).unwrap();
    Chain::with_rule_heights(Box::new(NativeRuntime), storage, heights).unwrap()
}

/// Everything the two chains say about their shares is the same.
fn assert_same(whole: &Chain, other: &Chain) {
    let (a, b) = (whole.shares(), other.shares());
    assert_eq!(whole.best_block().id(), other.best_block().id());
    assert_eq!(whole.best_share(), other.best_share());
    assert_eq!(whole.best_state(), other.best_state());
    assert_eq!(a.len(), b.len());
    assert_eq!(a.next_arrival(), b.next_arrival());
    let all: Vec<_> = a.iter().collect();
    assert_eq!(all, b.iter().collect::<Vec<_>>());
    assert_eq!(all.len() + 1, a.len());
    let tip = *whole.best_share().id();
    let heights = whole.best_share().height();
    for height in 0..=heights + 2 {
        assert_eq!(a.ids_at_height(height), b.ids_at_height(height));
        assert_eq!(
            a.ancestor_at_height(&tip, height),
            b.ancestor_at_height(&tip, height)
        );
    }
    for share in all.iter().chain(&a.get(a.genesis_id())) {
        let id = share.id();
        assert!(b.contains(id));
        assert_eq!(a.children_of(id), b.children_of(id));
        assert_eq!(a.is_on_chain_of(id, &tip), b.is_on_chain_of(id, &tip));
        assert_eq!(a.heaviest_chain_through(id), b.heaviest_chain_through(id));
        assert_eq!(choose_uncles(a, share), choose_uncles(b, share));
        assert_eq!(
            miner_weights(a, id, PAYOUT_WINDOW_SHARES),
            miner_weights(b, id, PAYOUT_WINDOW_SHARES)
        );
    }
}

fn blocks(chain: &Chain) -> BTreeSet<Hash256> {
    chain.blocks().iter().map(|block| *block.id()).collect()
}

/// One step: on which of the newest shares, whether it is a block, and how
/// many half weeks pass before it, if it is not one of the many without.
type Step = (usize, u8, u8);

/// Takes the same steps on a chain that holds every share, as this one does
/// while it has fewer than 720 blocks, and on two that hold next to none. One
/// of those is stopped and started again now and then.
fn take(steps: Vec<Step>, heights: RuleHeights) -> usize {
    let dir = ScratchDir::new("old-shares");
    let mut sim = Sim::with_chain(in_memory(heights));
    let mut none = in_memory(heights);
    none.hold_shares_from(u64::MAX);
    let mut restarted = on_disk(dir.path(), heights);
    restarted.hold_shares_from(u64::MAX);
    let mut added = vec![sim.best_share()];
    let mut pruned = 0;
    for (number, (back, luck, pass)) in steps.into_iter().enumerate() {
        let parent = added[added.len() - 1 - back.min(added.len() - 1)];
        // Pruning removed it, or the body of the newest block below it.
        let Some(on) = sim.chain.shares().get(&parent) else {
            continue;
        };
        let block = *on.newest_block();
        if [&sim.chain, &restarted].map(|chain| chain.blocks().get(&block).is_none()) != [false; 2]
        {
            continue;
        }
        if pass == 0 {
            sim.wait(SHARE_PRUNE_AFTER_SECS / 2);
        }
        let miner = [alice(), bob(), carol()][number % 3].address;
        let before = sim.chain.shares().len();
        let id = if luck == 0 {
            let block = sim.make_block(&parent, &block, miner, Vec::new());
            let id = sim.add_block(&block).unwrap();
            let now = sim.now();
            for chain in [&mut none, &mut restarted] {
                assert_eq!(chain.add_block(&block, now, &mut sim.pow).unwrap(), id);
            }
            id
        } else {
            let share = sim.make_share(&parent, &block, miner);
            let id = sim.add_share(&share).unwrap();
            let now = sim.now();
            for chain in [&mut none, &mut restarted] {
                assert_eq!(chain.add_share(&share, now, &mut sim.pow).unwrap(), id);
            }
            id
        };
        added.push(id);
        pruned += before + 1 - sim.chain.shares().len();
        assert_eq!(none.best_share(), sim.chain.best_share());
        assert_eq!(restarted.best_share(), sim.chain.best_share());
        if sim.chain.shares().len() <= before {
            // What was removed is gone everywhere.
            for id in &added {
                let held = sim.chain.shares().contains(id);
                for chain in [&none, &restarted] {
                    assert_eq!(chain.shares().contains(id), held);
                    assert_eq!(chain.shares().get(id).is_some(), held);
                }
            }
        }
        if number % 20 == 19 {
            assert_same(&sim.chain, &none);
            assert_eq!(blocks(&sim.chain), blocks(&none));
            // A start decides on every block anew, so this one may have let
            // go of a side block that the others keep.
            assert_same(&sim.chain, &restarted);
            drop(restarted);
            restarted = on_disk(dir.path(), heights);
            // Every second time it holds what a node of its age does.
            if number % 40 == 39 {
                restarted.hold_shares_from(u64::MAX);
            }
            assert_same(&sim.chain, &restarted);
        }
    }
    assert_same(&sim.chain, &none);
    assert_same(&sim.chain, &restarted);
    assert_eq!(none.shares().in_memory(), 0);
    pruned
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(60))]

    /// The designer's test for this design (to-designer/0185): with the floor
    /// put far too high, nearly every share is read from the disk, and nothing
    /// may change.
    #[test]
    fn where_the_floor_is_changes_nothing(
        deep_uncles in prop::option::of(1u64..60),
        steps in prop::collection::vec((0usize..7, 0u8..6, 0u8..25), 1..150),
    ) {
        take(steps, RuleHeights { deep_uncles });
    }
}

/// The steps above do prune, or they would say nothing about it.
#[test]
fn and_the_steps_prune() {
    let steps = (0..400u32)
        .map(|n| {
            let mixed = n.wrapping_mul(2_654_435_761) >> 8;
            (
                (mixed % 7) as usize,
                (mixed / 7 % 6) as u8,
                (mixed / 42 % 25) as u8,
            )
        })
        .collect();
    let pruned = take(
        steps,
        RuleHeights {
            deep_uncles: Some(40),
        },
    );
    assert!(pruned > 20, "only {pruned} shares were pruned");
}

/// A chain long enough for a floor of its own. Every share of it is a block.
fn long_chain(dir: &Path) -> Sim {
    let mut sim = Sim::with_chain(on_disk(dir, RuleHeights::default()));
    sim.age = 1_000_000;
    for _ in 0..REACHABLE_BLOCKS + WHOLE_SHARES_BELOW_A_FORK + 200 {
        sim.wait(120);
        sim.mine_block(alice().address, Vec::new());
    }
    sim
}

/// What is in memory stays the same as the chain grows, after a restart too.
#[test]
fn only_the_newest_shares_stay_in_memory() {
    let dir = ScratchDir::new("old-shares-long");
    let sim = long_chain(dir.path());
    let whole = usize::try_from(REACHABLE_BLOCKS + WHOLE_SHARES_BELOW_A_FORK + 1).unwrap();
    assert_eq!(sim.chain.shares().len(), whole + 200);
    assert_eq!(sim.chain.shares().in_memory(), whole);
    let first = sim.chain.blocks().ids_at_height(1)[0];
    let stored = sim.chain.shares().get(&first).unwrap();
    assert_eq!(stored.height(), 1);
    let best = sim.best_share();
    drop(sim);
    let chain = on_disk(dir.path(), RuleHeights::default());
    assert_eq!(chain.best_share().id(), &best);
    assert_eq!(chain.shares().in_memory(), whole);
    assert_eq!(chain.shares().len(), whole + 200);
    assert_eq!(chain.shares().get(&first).unwrap(), stored);

    // A share that can't be read is no unknown share: the thread ends with
    // the reason.
    drop(chain);
    let file = dir.path().join(DATABASE_FILE);
    let db = Database::open(&file).unwrap();
    let txn = db.begin_write().unwrap();
    txn.open_table(SHARES)
        .unwrap()
        .insert(first.0, [1u8, 2, 3].as_slice())
        .unwrap();
    txn.commit().unwrap();
    drop(db);
    let chain = on_disk(dir.path(), RuleHeights::default());
    let read = |asked: &dyn Fn() -> Option<std::sync::Arc<StoredShare>>| {
        *catch_unwind(AssertUnwindSafe(asked))
            .expect_err("the read fails")
            .downcast::<StorageError>()
            .expect("and says why")
    };
    let error = read(&|| chain.shares().get(&first));
    assert!(matches!(error, StorageError::Corrupt(_)), "{error}");
    // A walk that comes to it ends the same way, and not as at genesis.
    let error = read(&|| chain.shares().chain_from(&best).last());
    assert!(matches!(error, StorageError::Corrupt(_)), "{error}");
}

/// A share's height and arrival, with its ID and the newest block's.
type Listed = ((u64, u64), ([u8; 32], [u8; 32]));

/// The tables and the notes that only this version writes.
#[derive(Clone, Debug, PartialEq)]
struct Index {
    heights: Vec<Listed>,
    undecided: Vec<(u64, [u8; 32])>,
    notes: Vec<(String, Vec<u8>)>,
}

const NOTES: [&str; 3] = [
    "shares_indexed_at",
    "shares_follow_rules",
    "next_share_arrival",
];

fn read_index(dir: &Path) -> Index {
    let db = Database::open(dir.join(DATABASE_FILE)).unwrap();
    let txn = db.begin_read().unwrap();
    let heights = txn.open_table(HEIGHTS).unwrap();
    let undecided = txn.open_table(UNDECIDED).unwrap();
    let meta = txn.open_table(META).unwrap();
    Index {
        heights: heights
            .iter()
            .unwrap()
            .map(|entry| entry.map(|(key, value)| (key.value(), value.value())))
            .collect::<Result<_, _>>()
            .unwrap(),
        undecided: undecided
            .iter()
            .unwrap()
            .map(|entry| entry.map(|(key, _)| key.value()))
            .collect::<Result<_, _>>()
            .unwrap(),
        notes: NOTES
            .iter()
            .map(|key| {
                let value = meta.get(*key).unwrap().unwrap().value().to_vec();
                (key.to_string(), value)
            })
            .collect(),
    }
}

/// Puts the database back to where a version that doesn't know the index left
/// it: with the index from before, or with none.
fn leave_index(dir: &Path, index: Option<&Index>) {
    let db = Database::open(dir.join(DATABASE_FILE)).unwrap();
    let txn = db.begin_write().unwrap();
    txn.delete_table(HEIGHTS).unwrap();
    txn.delete_table(UNDECIDED).unwrap();
    {
        let mut meta = txn.open_table(META).unwrap();
        for key in NOTES {
            meta.remove(key).unwrap();
        }
        if let Some(index) = index {
            let mut heights = txn.open_table(HEIGHTS).unwrap();
            for (key, value) in &index.heights {
                heights.insert(key, value).unwrap();
            }
            let mut undecided = txn.open_table(UNDECIDED).unwrap();
            for key in &index.undecided {
                undecided.insert(key, ()).unwrap();
            }
            for (key, value) in &index.notes {
                meta.insert(key.as_str(), value.as_slice()).unwrap();
            }
        }
    }
    txn.commit().unwrap();
}

/// A database of 0.2.0 opens, goes back to 0.2.0, and opens again. Each time
/// the index is made from what is there.
#[test]
fn a_version_without_the_index_may_write_in_between() {
    let dir = ScratchDir::new("old-shares-index");
    let rules = RuleHeights::default();
    let mut sim = Sim::with_chain(on_disk(dir.path(), rules));
    sim.mine_blocks(4, alice().address);
    let side = sim.make_share(&sim.best_share(), &sim.best_block(), bob().address);
    sim.mine_share(alice().address);
    let side = sim.add_share(&side).unwrap();
    for _ in 0..4 {
        // Nobody lists it.
        let mut share = sim.make_share(&sim.best_share(), &sim.best_block(), alice().address);
        share.header.uncles = Default::default();
        sim.add_share(&share).unwrap();
    }
    let chain = std::mem::replace(&mut sim.chain, in_memory(rules));
    drop(chain);
    let before = read_index(dir.path());

    // No index at all: the same one is made.
    leave_index(dir.path(), None);
    let chain = on_disk(dir.path(), rules);
    assert!(!chain.storage().index_shares().unwrap(), "it is made once");
    drop(chain);
    assert_eq!(read_index(dir.path()), before);

    // The other version adds shares: there are more than the index lists.
    sim.chain = on_disk(dir.path(), rules);
    let added = sim.mine_share(bob().address).id;
    sim.chain = in_memory(rules);
    let after = read_index(dir.path());
    leave_index(dir.path(), Some(&before));
    let chain = on_disk(dir.path(), rules);
    assert!(chain.shares().contains(&added));
    assert_eq!(chain.best_share().id(), &added);
    drop(chain);
    assert_eq!(read_index(dir.path()), after);

    // It adds a block and prunes as many shares as it adds: only the best
    // block tells.
    sim.chain = on_disk(dir.path(), rules);
    sim.wait(SHARE_PRUNE_AFTER_SECS + 3_600);
    let block = sim.mine_block(carol().address, Vec::new()).id;
    assert!(!sim.chain.shares().contains(&side), "it is pruned");
    sim.chain = in_memory(rules);
    assert_eq!(read_index(dir.path()).heights.len(), after.heights.len());
    leave_index(dir.path(), Some(&after));
    let chain = on_disk(dir.path(), rules);
    assert_eq!(chain.best_share().id(), &block);
    assert!(!chain.shares().contains(&side));
    assert!(
        chain
            .shares()
            .ids_at_height(chain.best_share().height())
            .as_slice()
            == [block]
    );
    chain.storage().write_out().unwrap();
}
