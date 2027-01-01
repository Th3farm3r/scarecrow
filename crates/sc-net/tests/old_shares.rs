//! A node whose disk fails while it reads an old share stops, and says why
//! (DECISIONS.md, Q183).

mod common;

use common::{ALICE, TestClock, build_chain_in, local_config, start_node};
use redb::{Database, TableDefinition};
use sc_chain::chain::WHOLE_SHARES_BELOW_A_FORK;
use sc_chain::storage::{DATABASE_FILE, REACHABLE_BLOCKS};
use sc_chain::{Chain, NativeRuntime, StorageError};
use sc_net::NetError;

const SHARES: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("shares");

/// Were the error taken for an unknown share, the node would go on, refuse
/// what rests on it and leave the network's chain without a word.
#[test]
fn a_node_that_cannot_read_an_old_share_stops_and_says_why() {
    let dir = std::env::temp_dir().join(format!("scarecrow-old-shares-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Long enough that the first block's share is not in memory.
    let end = build_chain_in(
        &dir,
        *ALICE,
        REACHABLE_BLOCKS + WHOLE_SHARES_BELOW_A_FORK + 10,
    );
    let chain = Chain::open(Box::new(NativeRuntime), &dir).unwrap();
    let first = chain.blocks().ids_at_height(1)[0];
    drop(chain);
    let db = Database::open(dir.join(DATABASE_FILE)).unwrap();
    let txn = db.begin_write().unwrap();
    let broken = [0u8; 40];
    txn.open_table(SHARES)
        .unwrap()
        .insert(first.0, broken.as_slice())
        .unwrap();
    txn.commit().unwrap();
    drop(db);

    let mut config = local_config(Vec::new());
    config.data_dir = Some(dir.clone());
    let node = start_node(config, &TestClock::at(end));
    // It runs: what it needs is there.
    assert!(
        node.call(|node| node.chain().best_block().height())
            .is_some()
    );
    let answer = node.call(move |node| node.chain().shares().get(&first).is_some());
    assert_eq!(answer, None, "nobody is told that the share is unknown");
    let error = node.wait().expect_err("the node has stopped");
    assert!(
        matches!(error, NetError::Storage(StorageError::Corrupt(_))),
        "{error}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
