//! The miner, with real RandomX.
//!
//! The tests that hash are marked `ignore`, because they build the 2 GB
//! dataset and compute tens of thousands of hashes. `ci/check.sh` runs the
//! short ones. The 200-block run takes about two hours and is run by hand:
//!
//! ```text
//! cargo test --release -p sc-node --test miner -- --ignored --nocapture one_node_mines_200_blocks
//! ```
//!
//! No test reads the clock to decide anything. The node's clock is
//! simulated from the count of hashes, at the hash rate at which the
//! starting difficulties give the target times, so a run can be repeated
//! and gives the same blocks on any machine.

#[path = "../../sc-chain/tests/common/model.rs"]
mod model;

use model::{Model, ModelShare};
use sc_chain::genesis::genesis_id;
use sc_chain::state_root::state_root;
use sc_chain::{Chain, NativeRuntime, build_template};
use sc_node::miner::{Miner, Step, mine_step, nonce_ranges};
use sc_pow::{Verifier, meets_difficulty};
use sc_primitives::Address;
use sc_primitives::constants::GENESIS_TIMESTAMP;

/// 5,000 hashes in 10 seconds, and 60,000 in 120.
const HASH_RATE: u64 = 500;

/// Half of the logical processors. RandomX in fast mode is bound by memory,
/// and on a processor with two threads to a core the second thread of each
/// core made mining slower when it was measured.
fn threads() -> usize {
    let logical = std::thread::available_parallelism().map_or(1, usize::from);
    (logical / 2).max(1)
}

/// Three miners. Their keys do not matter here: nothing is spent.
fn miner_address(position: u64) -> Address {
    let who = match position % 4 {
        0 | 1 => 0xA1,
        2 => 0xB2,
        _ => 0xC3,
    };
    Address {
        scheme_id: 1,
        key_hash: [who; 32],
    }
}

// --- The division of nonces among threads ------------------------------------------

#[test]
fn nonce_ranges_cover_the_range_in_order_without_overlap() {
    for (first, count, threads) in [
        (0u64, 500u64, 12u64),
        (0, 500, 1),
        (7, 5, 12),
        (100, 0, 3),
        (1_000, 12, 12),
        (1_000, 13, 12),
    ] {
        let ranges = nonce_ranges(first, count, threads);
        assert_eq!(ranges.len() as u64, threads);
        let mut next = first;
        for (start, size) in &ranges {
            assert_eq!(*start, next);
            next += size;
        }
        assert_eq!(next, first + count);
        // No thread has more than one nonce above another.
        let sizes: Vec<u64> = ranges.iter().map(|(_, size)| *size).collect();
        assert!(sizes.iter().max().unwrap() - sizes.iter().min().unwrap() <= 1);
    }
}

#[test]
fn nonce_ranges_stop_at_the_largest_nonce() {
    let ranges = nonce_ranges(u64::MAX - 4, 500, 2);
    assert_eq!(ranges, vec![(u64::MAX - 4, 3), (u64::MAX - 1, 2)]);
    let total: u64 = ranges.iter().map(|(_, size)| size).sum();
    assert_eq!(total, 5);
    assert_eq!(
        nonce_ranges(u64::MAX, 10, 3),
        vec![(u64::MAX, 1), (u64::MAX, 0), (u64::MAX, 0)]
    );
}

#[test]
fn a_miner_needs_a_thread() {
    assert!(Miner::new(0).is_err());
    assert_eq!(Miner::new(3).unwrap().threads(), 3);
}

// --- Real RandomX ---------------------------------------------------------------------

/// The search returns the lowest nonce that meets the difficulty, and the
/// same one on one thread as on many. A verifier in light mode agrees with
/// the hash.
#[test]
#[ignore = "builds the 2 GB dataset and computes thousands of hashes"]
fn the_search_finds_the_lowest_nonce_on_any_number_of_threads() {
    let chain = Chain::new(Box::new(NativeRuntime));
    let template =
        build_template(&chain, miner_address(0), GENESIS_TIMESTAMP + 10, Vec::new()).unwrap();
    let mut header = template.block.share_header.clone();
    // An easier difficulty keeps the single-threaded search short.
    header.share_difficulty = 500;

    let mut many = Miner::new(threads()).unwrap();
    let found = many
        .search(&template.randomx_key, &header, 0, 100_000)
        .unwrap()
        .expect("a nonce below 100,000 meets a difficulty of 500");
    assert_eq!(found.hashes, found.nonce + 1);
    assert_eq!(many.key(), Some(&genesis_id()));

    // A range that ends just before the nonce holds nothing.
    assert_eq!(
        many.search(&template.randomx_key, &header, 0, found.nonce)
            .unwrap(),
        None
    );
    // A range that starts after it finds a later nonce.
    let later = many
        .search(&template.randomx_key, &header, found.nonce + 1, 100_000)
        .unwrap()
        .unwrap();
    assert!(later.nonce > found.nonce);
    assert_eq!(later.hashes, later.nonce - found.nonce);
    drop(many);

    let mut one = Miner::new(1).unwrap();
    assert_eq!(
        one.search(&template.randomx_key, &header, 0, 100_000)
            .unwrap(),
        Some(found)
    );

    // Light mode gives the same hash, and no lower nonce meets the difficulty.
    let mut verifier = Verifier::new();
    for nonce in 0..=found.nonce {
        header.nonce = nonce;
        let hash = verifier.pow_hash(&template.randomx_key, &header).unwrap();
        assert_eq!(
            meets_difficulty(&hash, 500),
            nonce == found.nonce,
            "nonce {nonce}"
        );
        if nonce == found.nonce {
            assert_eq!(hash, found.pow_hash);
        }
    }
}

/// Mines with real RandomX until `blocks` blocks exist, checking every
/// reward against the model, and returns the chain.
fn mine_blocks_with_randomx(blocks: u64) -> Chain {
    let started = std::time::Instant::now();
    let mut chain = Chain::new(Box::new(NativeRuntime));
    let mut verifier = Verifier::new();
    let mut miner = Miner::new(threads()).unwrap();
    let mut model = Model::new();
    let mut hashes: u64 = 0;
    let mut position: u64 = 0;

    while chain.best_block().height() < blocks {
        // One simulated second of hashing at a time, so that the timestamp
        // of a template follows the clock.
        let now = GENESIS_TIMESTAMP + hashes / HASH_RATE;
        let address = miner_address(position);
        let step = mine_step(
            &mut chain,
            &mut verifier,
            &mut miner,
            address,
            now,
            Vec::new(),
            HASH_RATE,
        )
        .unwrap();
        match step {
            Step::NothingFound { hashes: tried } => hashes += tried,
            Step::Share { id, hashes: tried } => {
                hashes += tried;
                position += 1;
                let share = chain.shares().get(&id).unwrap();
                assert_eq!(chain.best_share().id(), &id);
                assert!(share.header().uncles.ids().is_empty());
                model.share(ModelShare {
                    miner: address,
                    difficulty: share.header().share_difficulty,
                    uncles: Vec::new(),
                });
            }
            Step::Block { id, hashes: tried } => {
                hashes += tried;
                position += 1;
                let block = chain.blocks().get(&id).unwrap();
                let height = block.height();
                assert_eq!(chain.best_block().id(), &id);
                assert_eq!(chain.best_share().id(), &id);
                model.block(
                    height,
                    ModelShare {
                        miner: address,
                        difficulty: block.block().share_header.share_difficulty,
                        uncles: Vec::new(),
                    },
                    &[],
                );
                model.assert_matches(block.state(), height);
                assert_eq!(
                    state_root(block.state()),
                    block.block().candidate.state_root
                );
                println!(
                    "block {height} {id} shares {} hashes {hashes} simulated {} s real {} s",
                    chain.best_share().height(),
                    hashes / HASH_RATE,
                    started.elapsed().as_secs(),
                );
            }
        }
    }

    // Every share was verified in light mode under the genesis block's ID.
    assert_eq!(verifier.ready_keys(), vec![genesis_id()]);
    let best = chain.best_block();
    println!(
        "done: {} blocks, {} shares, {hashes} hashes, block difficulty {}, share difficulty {}, \
         best block {}, state root {}, issued {}",
        best.height(),
        chain.best_share().height(),
        best.next_block_difficulty().unwrap(),
        chain.best_share().header().share_difficulty,
        best.id(),
        best.block().candidate.state_root,
        model.issued,
    );
    chain
}

#[test]
#[ignore = "builds the 2 GB dataset and computes tens of thousands of hashes"]
fn one_node_mines_a_block_with_randomx() {
    let chain = mine_blocks_with_randomx(1);
    let state = chain.best_block().state();
    // Height 1: reward 46,296, treasury cut 4,629, miner pool 41,667.
    assert_eq!(state.total_locked(), 41_667);
    assert_eq!(state.total_balances(), 4_629);
    // The block's hash meets the block difficulty of 60,000 in light mode.
    let block = chain.best_block().block();
    let hash = Verifier::new()
        .pow_hash(&genesis_id(), &block.share_header)
        .unwrap();
    assert!(meets_difficulty(&hash, 60_000));
}

#[test]
#[ignore = "takes about two hours: twelve million RandomX hashes"]
fn one_node_mines_200_blocks_with_randomx() {
    let chain = mine_blocks_with_randomx(200);
    assert_eq!(chain.best_block().height(), 200);
    let issued: u128 = (1..=200u128).map(|h| 1_000_000_000 * h / 21_600).sum();
    let state = chain.best_block().state();
    assert_eq!(state.total_balances() + state.total_locked(), issued);
}
