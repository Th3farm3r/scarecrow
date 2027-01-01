//! Storage: what a node writes to its data directory, what it reads back
//! after a restart, the stored state tree, and share pruning.

mod common;
#[path = "../../../testing/disk.rs"]
mod disk;

use std::process::{Command, Stdio};
use std::time::Duration;

use common::scratch::ScratchDir;
use common::sim::Sim;
use common::{alice, bob, carol};
use disk::Disk;
use proptest::prelude::*;
use redb::{Database, TableDefinition};
use sc_chain::State;
use sc_chain::chain::OLD_AFTER_SECS;
use sc_chain::genesis::genesis_id;
use sc_chain::state_root::state_root;
use sc_chain::storage::{
    DATABASE_FILE, REACHABLE_BLOCKS, STORAGE_FORMAT, Storage, WRITE_OUT_COMMITS, WRITE_OUT_TIME,
};
use sc_chain::{Chain, NativeRuntime, StorageError};
use sc_crypto::block_id;
use sc_primitives::constants::SHARE_PRUNE_AFTER_SECS;
use sc_primitives::{Block, Hash256, Share, Uncles};

fn open(dir: &ScratchDir) -> Result<Chain, StorageError> {
    Chain::open(Box::new(NativeRuntime), dir.path())
}

/// The stored tree at the best block's height has the root of a tree built
/// from nothing, which is the best block's state root, and holds the best
/// state.
fn assert_stored_tree_matches(chain: &Chain) {
    let best = chain.best_block();
    let from_nothing = state_root(chain.best_state());
    assert_eq!(from_nothing, best.block().candidate.state_root);
    assert_eq!(
        chain.storage().root_at(best.height()).unwrap(),
        Some(from_nothing)
    );
    assert_eq!(
        &chain.storage().state_at(best.height()).unwrap(),
        chain.best_state()
    );
}

/// Every stored version of the tree is the state root of the best chain's
/// block at that height, and no older version is left.
fn assert_every_stored_version_matches(chain: &Chain) {
    let best = chain.best_block();
    let oldest = chain.storage().tree_oldest().unwrap();
    assert!(best.height() < oldest + REACHABLE_BLOCKS);
    for height in oldest..=best.height() {
        let block = chain
            .blocks()
            .ancestor_at_height(best.id(), height)
            .unwrap();
        assert_eq!(
            chain.storage().root_at(height).unwrap(),
            Some(block.block().candidate.state_root),
            "version {height}"
        );
    }
    if oldest > 0 {
        assert_eq!(chain.storage().root_at(oldest - 1).unwrap(), None);
    }
    // Pruning left every value the oldest version needs.
    let oldest_block = chain
        .blocks()
        .ancestor_at_height(best.id(), oldest)
        .unwrap();
    assert_eq!(
        state_root(&chain.storage().state_at(oldest).unwrap()),
        oldest_block.block().candidate.state_root
    );
}

/// Everything a chain holds that a restart must keep.
#[derive(Debug, PartialEq)]
struct Snapshot {
    best_block: Hash256,
    best_share: Hash256,
    best_state: State,
    blocks: Vec<(Hash256, Block, u128, u64, Option<u128>, Hash256)>,
    shares: Vec<(Hash256, Share, u128, u64, Option<Hash256>)>,
}

impl Snapshot {
    fn of(chain: &Chain) -> Snapshot {
        Snapshot {
            best_block: *chain.best_block().id(),
            best_share: *chain.best_share().id(),
            best_state: chain.best_state().clone(),
            blocks: chain
                .blocks()
                .iter()
                .map(|block| {
                    (
                        *block.id(),
                        block.block().clone(),
                        block.cumulative_difficulty(),
                        block.arrival(),
                        block.next_block_difficulty().ok(),
                        *block.randomx_key_for_children(),
                    )
                })
                .collect(),
            shares: chain
                .shares()
                .iter()
                .map(|share| {
                    (
                        *share.id(),
                        share.share().clone(),
                        share.cumulative_difficulty(),
                        share.arrival(),
                        share.pow_hash().copied(),
                    )
                })
                .collect(),
        }
    }
}

#[test]
fn a_new_data_directory_holds_only_the_genesis_block() {
    let dir = ScratchDir::new("new");
    let chain = open(&dir).unwrap();
    assert!(dir.path().join(DATABASE_FILE).exists());
    assert_eq!(chain.best_block().id(), &genesis_id());
    assert_eq!(chain.best_share().id(), &genesis_id());
    assert_eq!(chain.blocks().len(), 1);
    assert_eq!(chain.shares().len(), 1);
    assert_stored_tree_matches(&chain);
    drop(chain);
    // Opening it again finds the same.
    let chain = open(&dir).unwrap();
    assert_eq!(chain.blocks().len(), 1);
    assert_stored_tree_matches(&chain);
}

#[test]
fn a_reopened_chain_is_the_chain_that_was_closed() {
    let dir = ScratchDir::new("reopen");
    let mut sim = Sim::with_chain(open(&dir).unwrap());
    sim.mine_blocks(6, alice().address);
    // A block race, so that a side block and an uncle are stored too.
    let parent = sim.best_block();
    let first = sim.make_block(&parent, &parent, alice().address, Vec::new());
    let second = sim.make_block(&parent, &parent, bob().address, Vec::new());
    sim.add_block(&first).unwrap();
    sim.add_block(&second).unwrap();
    sim.mine_blocks(4, bob().address);
    sim.mine_share(alice().address);
    assert!(sim.chain.blocks().len() >= 12);
    let before = Snapshot::of(&sim.chain);
    let best = sim.best_block();
    drop(sim);

    let reopened = open(&dir).unwrap();
    assert_eq!(Snapshot::of(&reopened), before);
    assert_stored_tree_matches(&reopened);
    assert_every_stored_version_matches(&reopened);
    // The side block's state is still reachable.
    let (first, second) = (block_id(&first), block_id(&second));
    let side = if reopened.blocks().ancestor_at_height(&best, 7).unwrap().id() == &first {
        second
    } else {
        first
    };
    assert_eq!(
        state_root(&reopened.state_after(&side).unwrap()),
        reopened
            .blocks()
            .get(&side)
            .unwrap()
            .block()
            .candidate
            .state_root
    );

    // The reopened chain goes on where the first one stopped.
    let mut sim = Sim::with_chain(reopened);
    let height = sim.best_height();
    sim.mine_blocks(3, alice().address);
    assert_eq!(sim.best_height(), height + 3);
    assert_stored_tree_matches(&sim.chain);
}

#[test]
fn a_data_directory_of_another_storage_format_is_refused() {
    const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");
    let dir = ScratchDir::new("format");
    drop(open(&dir).unwrap());
    {
        let db = Database::create(dir.path().join(DATABASE_FILE)).unwrap();
        let txn = db.begin_write().unwrap();
        txn.open_table(META)
            .unwrap()
            .insert("format", (STORAGE_FORMAT + 1).to_be_bytes().as_slice())
            .unwrap();
        txn.commit().unwrap();
    }
    assert!(matches!(open(&dir), Err(StorageError::WrongData(_))));
}

#[test]
fn a_data_directory_of_another_chain_is_refused() {
    const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");
    let dir = ScratchDir::new("genesis");
    drop(open(&dir).unwrap());
    {
        let db = Database::create(dir.path().join(DATABASE_FILE)).unwrap();
        let txn = db.begin_write().unwrap();
        txn.open_table(META)
            .unwrap()
            .insert("genesis", Hash256([7; 32]).0.as_slice())
            .unwrap();
        txn.commit().unwrap();
    }
    assert!(matches!(open(&dir), Err(StorageError::WrongData(_))));
}

/// What happens next in a run of the property test below.
#[derive(Clone, Debug)]
enum Step {
    /// A share on the best share.
    Share,
    /// A block on the best block.
    Block,
    /// A block that starts a branch this many blocks below the best block.
    Branch(u64),
    /// A block on the last branch started.
    ExtendBranch,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        2 => Just(Step::Share),
        4 => Just(Step::Block),
        1 => (1u64..5).prop_map(Step::Branch),
        3 => Just(Step::ExtendBranch),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// After every block, on any mix of forks and reorganizations, the
    /// stored state tree gives the same root as a tree built from nothing,
    /// every stored version is the state root of the best chain's block at
    /// its height, and the state of every known block is reachable.
    #[test]
    fn the_stored_tree_gives_the_root_of_a_tree_built_from_nothing_after_every_block(
        steps in prop::collection::vec(step(), 1..40),
    ) {
        let mut sim = Sim::new();
        let mut branch: Option<Hash256> = None;
        for step in steps {
            match step {
                Step::Share => {
                    sim.mine_share(alice().address);
                    continue;
                }
                Step::Block => {
                    sim.mine_block(alice().address, Vec::new());
                }
                Step::Branch(depth) => {
                    let best = sim.best_block();
                    let height = sim.best_height().saturating_sub(depth);
                    let base = *sim.chain.blocks().ancestor_at_height(&best, height).unwrap().id();
                    let block = sim.make_block(&base, &base, bob().address, Vec::new());
                    branch = Some(sim.add_block(&block).unwrap());
                }
                Step::ExtendBranch => {
                    let Some(tip) = branch else { continue };
                    let block = sim.make_block(&tip, &tip, bob().address, Vec::new());
                    branch = Some(sim.add_block(&block).unwrap());
                }
            }
            assert_stored_tree_matches(&sim.chain);
            assert_every_stored_version_matches(&sim.chain);
            for block in sim.chain.blocks().iter() {
                prop_assert_eq!(
                    state_root(&sim.chain.state_after(block.id()).unwrap()),
                    block.block().candidate.state_root
                );
            }
        }
    }
}

/// The seconds the clock moves on before each block when a test mines
/// blocks and no plain shares. With the 10 seconds a share's work takes,
/// blocks come every 2 minutes, so the block difficulty stays put.
const BLOCK_GAP: u64 = 110;

/// Mines one block on the best block, on time.
fn mine_block_on_time(sim: &mut Sim) {
    sim.wait(BLOCK_GAP);
    sim.mine_block(alice().address, Vec::new());
}

#[test]
fn a_reorganization_deeper_than_720_blocks_replays_stored_blocks_from_genesis() {
    const LENGTH: u64 = REACHABLE_BLOCKS + 10;
    // Two nodes mine apart from genesis on. The second mines a little
    // longer, so its chain is the heavier.
    let mut first = Sim::new();
    let mut second = Sim::new();
    let mut second_blocks = Vec::new();
    for _ in 0..LENGTH {
        mine_block_on_time(&mut first);
    }
    for _ in 0..LENGTH + 2 {
        second.wait(BLOCK_GAP);
        let block = second.make_block(
            &second.best_block(),
            &second.best_block(),
            bob().address,
            Vec::new(),
        );
        second.add_block(&block).unwrap();
        second_blocks.push(block);
    }
    let first_tip = first.best_block();
    let first_state = first.chain.best_state().clone();
    assert_every_stored_version_matches(&first.chain);
    assert_eq!(
        first.chain.storage().tree_oldest().unwrap(),
        LENGTH + 1 - REACHABLE_BLOCKS
    );

    // The first node receives the second chain. Its blocks are checked on
    // the state of the block before, found without a replay per block.
    let now = first.now().max(second.now());
    let mut pow = common::fake_pow::FakePow::new();
    let rows_before = first.chain.storage().tree_rows().unwrap();
    for block in &second_blocks {
        first.chain.add_block(block, now, &mut pow).unwrap();
    }
    assert_eq!(first.best_block(), second.best_block());
    assert_eq!(first.chain.best_state(), second.chain.best_state());
    assert_stored_tree_matches(&first.chain);
    assert_every_stored_version_matches(&first.chain);
    assert_eq!(
        first.chain.storage().tree_oldest().unwrap(),
        LENGTH + 3 - REACHABLE_BLOCKS
    );
    // The losing chain's state is found by a replay from genesis.
    assert_eq!(first.chain.state_after(&first_tip).unwrap(), first_state);
    // The tree has not grown past what 720 versions need.
    let rows_after = first.chain.storage().tree_rows().unwrap();
    assert!(
        rows_after[0] < rows_before[0] * 2,
        "tree nodes {rows_before:?} then {rows_after:?}"
    );
}

#[test]
fn the_stored_tree_and_the_stored_changes_are_pruned_to_the_last_720_blocks() {
    let mut sim = Sim::new();
    // Bob mines one block early on, so some entries keep their value for
    // longer than 720 blocks and pruning must keep it.
    sim.wait(BLOCK_GAP);
    sim.mine_block(bob().address, Vec::new());
    for _ in 0..REACHABLE_BLOCKS + 30 {
        mine_block_on_time(&mut sim);
    }
    let rows_at_720 = sim.chain.storage().tree_rows().unwrap();
    for _ in 0..REACHABLE_BLOCKS {
        mine_block_on_time(&mut sim);
    }
    let rows_at_1440 = sim.chain.storage().tree_rows().unwrap();
    assert_every_stored_version_matches(&sim.chain);
    // One change per reachable block, on a chain with no side blocks.
    assert_eq!(sim.chain.storage().diff_count().unwrap(), REACHABLE_BLOCKS);
    // Twice the blocks, but the same number of versions: the tree stays
    // about the same size.
    for (before, after) in rows_at_720.iter().zip(rows_at_1440.iter()) {
        assert!(
            after * 10 <= before * 13 + 100,
            "{rows_at_720:?} then {rows_at_1440:?}"
        );
    }
}

#[test]
fn shares_off_the_best_share_chain_are_pruned_after_7_days() {
    let dir = ScratchDir::new("prune");
    let mut sim = Sim::with_chain(open(&dir).unwrap());
    sim.mine_blocks(2, alice().address);
    for _ in 0..4 {
        sim.mine_share(alice().address);
    }
    let best = sim.best_share();
    let tip_height = sim.chain.shares().get(&best).unwrap().height();

    // A share five below the tip, too deep to be an uncle, and a child of
    // it: neither joins the best share chain. They take no uncles, so they
    // stay lighter than the best share chain.
    let deep = *sim
        .chain
        .shares()
        .ancestor_at_height(&best, tip_height - 5)
        .unwrap()
        .id();
    // Each names a block on its own share chain: the block its parent's
    // candidate names.
    let block_under = |sim: &Sim, share: &Hash256| {
        sim.chain
            .shares()
            .get(share)
            .unwrap()
            .share()
            .candidate
            .prev_block
    };
    let deep_block = block_under(&sim, &deep);
    let mut orphan = sim.make_share(&deep, &deep_block, bob().address);
    orphan.header.uncles = Default::default();
    let orphan = sim.add_share(&orphan).unwrap();
    let mut orphan_child = sim.make_share(&orphan, &deep_block, bob().address);
    orphan_child.header.uncles = Default::default();
    let orphan_child = sim.add_share(&orphan_child).unwrap();

    // A share at the tip's height, which the next share takes as an uncle.
    let parent = *sim
        .chain
        .shares()
        .parent(&sim.chain.shares().get(&best).unwrap())
        .unwrap()
        .id();
    let parent_block = block_under(&sim, &parent);
    let mut uncle = sim.make_share(&parent, &parent_block, bob().address);
    uncle.header.uncles = Default::default();
    let uncle = sim.add_share(&uncle).unwrap();
    assert_eq!(sim.best_share(), best);
    let next = sim.mine_share(alice().address);
    assert!(next.share.header.uncles.ids().contains(&uncle));

    // A block race: the losing block's share is not an uncle.
    let parent_block = sim.best_block();
    let parent_share = sim.best_share();
    let won = sim.make_block(&parent_share, &parent_block, alice().address, Vec::new());
    let lost = sim.make_block(&parent_share, &parent_block, bob().address, Vec::new());
    let won = sim.add_block(&won).unwrap();
    let lost = sim.add_block(&lost).unwrap();
    assert_eq!(sim.best_block(), won);
    // The next three shares leave the lost block's share out of their
    // uncles, and after them it is too deep to be one.
    for _ in 0..3 {
        let mut share = sim.make_share(&sim.best_share(), &sim.best_block(), alice().address);
        share.header.uncles = Default::default();
        sim.add_share(&share).unwrap();
    }
    sim.mine_share(alice().address);
    let kept: Vec<Hash256> = sim
        .chain
        .shares()
        .chain_from(&sim.best_share())
        .map(|share| *share.id())
        .collect();

    // A week passes. The next blocks prune what is older than 7 days by
    // their timestamps.
    sim.wait(SHARE_PRUNE_AFTER_SECS);
    sim.mine_blocks(2, alice().address);

    for pruned in [orphan, orphan_child, lost] {
        assert!(!sim.chain.shares().contains(&pruned), "{pruned} is kept");
    }
    for id in kept.iter().chain([&uncle]) {
        assert!(sim.chain.shares().contains(id), "{id} is pruned");
    }
    // The lost block, off the best chain, is pruned with its share
    // (DECISIONS.md, Q159).
    assert!(sim.chain.blocks().get(&lost).is_none());

    // The pruning was written: a reopened chain holds the same.
    let before = Snapshot::of(&sim.chain);
    drop(sim);
    let reopened = open(&dir).unwrap();
    assert_eq!(Snapshot::of(&reopened), before);
    for pruned in [orphan, orphan_child, lost] {
        assert!(!reopened.shares().contains(&pruned));
    }
}

#[test]
fn shares_younger_than_7_days_are_not_pruned() {
    let mut sim = Sim::new();
    sim.mine_blocks(1, alice().address);
    let genesis = genesis_id();
    let orphan = sim.make_share(&genesis, &genesis, bob().address);
    let orphan = sim.add_share(&orphan).unwrap();
    sim.wait(SHARE_PRUNE_AFTER_SECS - 3600);
    sim.mine_blocks(2, alice().address);
    assert!(sim.chain.shares().contains(&orphan));
    sim.wait(3600);
    sim.mine_blocks(2, alice().address);
    assert!(!sim.chain.shares().contains(&orphan));
}

/// The audit's case (consensus F4): a share off the best share chain stays
/// while it has a child that stays, and an uncle it lists must stay with it.
/// Otherwise a block whose payout window holds that share can no longer be
/// checked by this node, while a node that never pruned accepts it.
#[test]
fn an_uncle_listed_by_a_side_share_that_stays_is_not_pruned() {
    let mut sim = Sim::new();
    sim.mine_blocks(2, alice().address);
    let fork = sim.best_share();
    let block = sim.best_block();
    let plain = |sim: &mut Sim, parent: &Hash256, miner| {
        let mut share = sim.make_share(parent, &block, miner);
        share.header.uncles = Default::default();
        sim.add_share(&share).unwrap()
    };

    // A side branch: `side` and `uncle` on the fork, and `lister` on `side`
    // with `uncle` as its uncle.
    let side = plain(&mut sim, &fork, bob().address);
    let uncle = plain(&mut sim, &fork, carol().address);
    let mut lister = sim.make_share(&side, &block, bob().address);
    lister.header.uncles = Uncles::new(vec![uncle]).unwrap();
    let lister = sim.add_share(&lister).unwrap();

    // The best share chain goes another way, and takes neither as an uncle
    // while it could.
    let mut tip = fork;
    for _ in 0..6 {
        tip = plain(&mut sim, &tip, alice().address);
    }
    assert_eq!(sim.best_share(), tip);

    // A week later the side branch goes on, and a block is made on it. Its
    // payout window holds `lister`, and so `uncle`.
    sim.wait(SHARE_PRUNE_AFTER_SECS);
    let child = plain(&mut sim, &lister, bob().address);
    let side_block = sim.make_block(&child, &block, bob().address, Vec::new());

    // The best chain moves on, and prunes what is older than 7 days.
    sim.mine_blocks(2, alice().address);
    for id in [side, lister, child] {
        assert!(sim.chain.shares().contains(&id), "{id} is pruned");
    }

    // The side block can still be checked, as on a node that never pruned.
    assert_eq!(sim.add_block(&side_block), Ok(id_of_block(&side_block)));
    assert!(sim.chain.shares().contains(&uncle));
}

fn id_of_block(block: &Block) -> Hash256 {
    sc_crypto::share_id(&block.share_header)
}

/// The environment variable that tells [`crash_child`] where to mine.
const CRASH_DIR: &str = "SCARECROW_CRASH_TEST_DIR";
/// The environment variable that names the file [`crash_child`] creates once
/// it has mined a block.
const CRASH_MINED: &str = "SCARECROW_CRASH_TEST_MINED";
/// The environment variable that makes everything [`crash_child`] adds old, as
/// for a node that catches up.
const CRASH_OLD: &str = "SCARECROW_CRASH_TEST_OLD";

/// Mines forever into the data directory that [`CRASH_DIR`] names, with
/// block races now and then. Run only by the test below, which kills it.
#[test]
#[ignore = "run by a_node_killed_during_a_write_restarts_cleanly"]
fn crash_child() {
    let Some(dir) = std::env::var_os(CRASH_DIR) else {
        return;
    };
    let chain = Chain::open(Box::new(NativeRuntime), std::path::Path::new(&dir)).unwrap();
    let mut sim = Sim::with_chain(chain);
    if std::env::var_os(CRASH_OLD).is_some() {
        sim.age = 2 * OLD_AFTER_SECS;
    }
    let mut count: u64 = 0;
    let mut said = false;
    loop {
        count += 1;
        let mined = sim.mine(alice().address, Vec::new());
        if mined.is_block && !said {
            said = true;
            std::fs::write(std::env::var_os(CRASH_MINED).unwrap(), "").unwrap();
        }
        if mined.is_block && count.is_multiple_of(3) {
            // A competing block on the same parent, which loses or wins
            // depending on what comes after.
            let parent_share = mined.share.header.prev_share;
            let parent_block = mined.share.candidate.prev_block;
            let rival = sim.make_block(&parent_share, &parent_block, bob().address, Vec::new());
            let _ = sim.add_block(&rival);
        }
    }
}

/// A process mining into its data directory is killed at many points,
/// almost all of them in the middle of a write. Each time, the data
/// directory opens again, the stored tree matches the best block, and no
/// committed work is lost.
#[test]
fn a_node_killed_during_a_write_restarts_cleanly() {
    kill_and_restart("crash", false);
}

/// The same while the node catches up, when most commits wait in memory.
#[test]
fn a_node_killed_while_it_catches_up_restarts_cleanly() {
    kill_and_restart("crash-catching-up", true);
}

fn kill_and_restart(name: &str, catching_up: bool) {
    const ROUNDS: u32 = 20;
    let dir = ScratchDir::new(name);
    let signs = ScratchDir::new(&format!("{name}-signs"));
    std::fs::create_dir_all(signs.path()).unwrap();
    let exe = std::env::current_exe().unwrap();
    // A fixed sequence of delays, so a failure can be repeated.
    let mut seed: u64 = 0x5eed;
    let mut last_difficulty = 0;
    let mut first_height = None;
    for round in 0..ROUNDS {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let delay = 150 + (seed >> 33) % 450;
        let mined = signs.path().join(round.to_string());
        let mut command = Command::new(&exe);
        if catching_up {
            command.env(CRASH_OLD, "1");
        }
        let mut child = command
            .args(["crash_child", "--exact", "--ignored", "--test-threads=1"])
            .env(CRASH_DIR, dir.path())
            .env(CRASH_MINED, &mined)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // The delay counts from the first block, however slow the disk is:
        // each process starts counting its work from zero.
        let started = std::time::Instant::now();
        while !mined.exists() && started.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(delay));
        assert!(
            child.try_wait().unwrap().is_none(),
            "the mining process stopped by itself in round {round}"
        );
        child.kill().unwrap();
        child.wait().unwrap();

        let chain = open(&dir).unwrap_or_else(|error| {
            panic!("round {round}: the data directory does not open: {error}")
        });
        assert_stored_tree_matches(&chain);
        assert_every_stored_version_matches(&chain);
        for share in chain.shares().iter() {
            assert!(chain.shares().contains(&share.header().prev_share));
        }
        let best = chain.best_block();
        assert!(chain.shares().contains(best.id()));
        assert!(best.cumulative_difficulty() >= last_difficulty);
        last_difficulty = best.cumulative_difficulty();
        first_height.get_or_insert(best.height());
    }
    let chain = open(&dir).unwrap();
    assert!(
        chain.best_block().height() > first_height.unwrap(),
        "no progress across {ROUNDS} restarts"
    );
}

fn chain_on(disk: &Disk) -> Chain {
    let storage = Storage::with_backend(disk.clone()).unwrap();
    Chain::with_storage(Box::new(NativeRuntime), storage).unwrap()
}

/// The next number of a fixed sequence, so a failure can be repeated.
fn next(random: &mut u64) -> u64 {
    *random = random
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *random >> 33
}

/// The power is cut after every share of a growing chain, with any part of
/// the unflushed writes on the disk. Each time the chain opens, whole, and
/// lost no more than the commits that waited: none when what it adds is new.
fn cut_the_power(age: u64) {
    let disk = Disk::default();
    let mut sim = Sim::with_chain(chain_on(&disk));
    sim.age = age;
    let old = age > OLD_AFTER_SECS;
    let mut random: u64 = 0x5eed;
    let mut lost_most = 0;
    for _ in 0..3 * WRITE_OUT_COMMITS {
        sim.mine(alice().address, Vec::new());
        let waiting = sim.chain.storage().unwritten_commits() as usize;
        assert!(waiting < WRITE_OUT_COMMITS as usize);
        assert!(old || waiting == 0);
        // Nothing kept, everything kept, and two mixtures.
        for cut in 0..4 {
            let left = disk.after_a_power_cut(|| match cut {
                0 => false,
                1 => true,
                _ => next(&mut random) & 1 == 1,
            });
            let chain = chain_on(&left);
            assert_stored_tree_matches(&chain);
            assert_every_stored_version_matches(&chain);
            let lost = sim.chain.shares().len() - chain.shares().len();
            assert!(lost <= waiting, "{lost} shares lost, {waiting} waited");
            lost_most = lost_most.max(lost);
        }
    }
    assert_eq!(lost_most > 0, old);

    sim.chain.storage().write_out().unwrap();
    let chain = chain_on(&disk.after_a_power_cut(|| false));
    assert_eq!(chain.shares().len(), sim.chain.shares().len());
    assert_eq!(chain.best_block().id(), sim.chain.best_block().id());
}

#[test]
fn a_power_cut_loses_nothing_new() {
    cut_the_power(0);
    // Exactly an hour behind the clock is not old yet. Mining a share takes
    // the miners' clock on, so the share is as old as `age` says.
    cut_the_power(OLD_AFTER_SECS);
}

#[test]
fn a_power_cut_loses_only_the_newest_commits_of_old_data() {
    cut_the_power(2 * OLD_AFTER_SECS);
}

/// The first new share writes out every old one before it, and so does a write
/// of the peer list.
#[test]
fn whatever_waits_for_the_disk_takes_the_rest_along() {
    let disk = Disk::default();
    let mut sim = Sim::with_chain(chain_on(&disk));
    let still_there = |sim: &Sim| {
        let chain = chain_on(&disk.after_a_power_cut(|| false));
        sim.chain.storage().unwritten_commits() == 0
            && chain.shares().len() == sim.chain.shares().len()
    };
    for _ in 0..2 {
        sim.age = 2 * OLD_AFTER_SECS;
        for _ in 0..5 {
            sim.mine_share(alice().address);
        }
        assert!(sim.chain.storage().write_out_at().is_some());
        assert!(!still_there(&sim));
        sim.age = 0;
        sim.mine_share(alice().address);
        assert!(sim.chain.storage().write_out_at().is_none());
        assert!(still_there(&sim));
    }
    sim.age = 2 * OLD_AFTER_SECS;
    sim.mine_share(alice().address);
    assert!(!still_there(&sim));
    sim.chain.storage().save_peers(&[]).unwrap();
    assert!(still_there(&sim));
}

/// No commit waits longer than the limit, counted from the oldest.
#[test]
fn the_time_counts_from_the_oldest_commit_that_waits() {
    let disk = Disk::default();
    let mut sim = Sim::with_chain(chain_on(&disk));
    sim.age = 2 * OLD_AFTER_SECS;
    sim.mine_share(alice().address);
    let at = sim.chain.storage().write_out_at().unwrap();
    assert!(at <= std::time::Instant::now() + WRITE_OUT_TIME);
    sim.mine_share(alice().address);
    assert_eq!(sim.chain.storage().write_out_at(), Some(at));
    std::thread::sleep(WRITE_OUT_TIME);
    // Late, the next commit writes everything out itself.
    sim.mine_share(alice().address);
    assert_eq!(sim.chain.storage().unwritten_commits(), 0);
}

/// Old data flushes the disk far less often.
#[test]
fn old_data_spares_the_disk() {
    let flushes = |age| {
        let disk = Disk::default();
        let mut sim = Sim::with_chain(chain_on(&disk));
        sim.age = age;
        let before = disk.flushes();
        for _ in 0..2 * WRITE_OUT_COMMITS {
            sim.mine(alice().address, Vec::new());
        }
        disk.flushes() - before
    };
    assert!(flushes(2 * OLD_AFTER_SECS) * 10 < flushes(0));
}
