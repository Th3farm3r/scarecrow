//! The genesis block and the division of a miner pool, against vectors
//! written by an independent script.

mod common;

use std::collections::BTreeMap;

use common::hex;
use proptest::prelude::*;
use sc_chain::genesis::{NETWORK, genesis_block, genesis_candidate, genesis_id, genesis_share};
use sc_chain::state_root::state_root;
use sc_chain::{Chain, NativeRuntime, PayoutError, State, divide_miner_pool};
use sc_crypto::{block_candidate_id, block_id, sha3_256, treasury_address};
use sc_primitives::constants::{GENESIS_NOTE, GENESIS_TIMESTAMP};
use sc_primitives::{Address, Hash256, Network, Wisps, encode};

fn vector(name: &str) -> &'static str {
    include_str!("vectors/chain_vectors.txt")
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(' ')?;
            (key == name).then_some(value)
        })
        .unwrap_or_else(|| panic!("no vector named {name}"))
}

// --- Genesis ---------------------------------------------------------------------

#[test]
fn the_genesis_block_matches_the_independent_vectors() {
    assert_eq!(
        encode(&genesis_candidate()),
        hex(vector("GENESIS_CANDIDATE"))
    );
    assert_eq!(
        encode(&genesis_share().header),
        hex(vector("GENESIS_HEADER"))
    );
    assert_eq!(genesis_id().to_string(), vector("GENESIS_ID"));
}

#[test]
fn the_genesis_block_is_what_the_specification_describes() {
    let block = genesis_block();
    // Height 0, no transactions, no reward and no funded accounts.
    assert_eq!(block.candidate.height, 0);
    assert!(block.transactions.is_empty());
    assert_eq!(block.candidate.state_root, state_root(&State::new()));
    // Its timestamp is a constant, and `prev_block` is the hash of the note.
    assert_eq!(block.share_header.timestamp, GENESIS_TIMESTAMP);
    assert_eq!(GENESIS_TIMESTAMP, 1_797_206_400);
    assert_eq!(block.candidate.prev_block, sha3_256(GENESIS_NOTE));
    // The genesis share has share height 0, no proof of work and the
    // treasury address as its miner.
    assert_eq!(block.share_header.share_height, 0);
    assert_eq!(block.share_header.miner, treasury_address());
    assert_eq!(block.share_header.share_difficulty, 0);
    assert_eq!(block.candidate.block_difficulty, 0);
    assert!(block.share_header.uncles.ids().is_empty());
    assert_eq!(block.share_header.prev_share, Hash256::ZERO);
    assert_eq!(block.share_header.chain_id, 2);
    assert_eq!(NETWORK, Network::Testnet);
    // The header commits to the candidate, and the block's ID is its share's.
    assert_eq!(
        block.share_header.block_commitment,
        block_candidate_id(&block.candidate)
    );
    assert_eq!(block_id(&block), genesis_id());
}

#[test]
fn a_new_chain_holds_only_the_genesis_block() {
    let chain = Chain::new(Box::new(NativeRuntime));
    assert_eq!(chain.best_block().id(), &genesis_id());
    assert_eq!(chain.best_share().id(), &genesis_id());
    assert_eq!(chain.blocks().len(), 1);
    assert_eq!(chain.shares().len(), 1);
    let genesis = chain.best_block();
    assert_eq!(genesis.height(), 0);
    assert_eq!(genesis.cumulative_difficulty(), 0);
    assert_eq!(chain.best_state(), &State::new());
    // Its children are mined at the starting difficulty under its own ID.
    assert_eq!(genesis.next_block_difficulty(), Ok(60_000));
    assert_eq!(genesis.randomx_key_for_children(), &genesis_id());
    assert_eq!(chain.network(), Network::Testnet);
}

// --- Payouts -----------------------------------------------------------------------

fn miner(index: usize) -> Address {
    Address {
        scheme_id: 1,
        key_hash: [index as u8; 32],
    }
}

fn numbers(list: &str) -> Vec<u128> {
    if list == "-" {
        return Vec::new();
    }
    list.split(',').map(|text| text.parse().unwrap()).collect()
}

#[test]
fn payouts_match_the_independent_vectors() {
    let mut cases = 0;
    for line in include_str!("vectors/chain_vectors.txt").lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        if fields[0] != "PAYOUT" {
            continue;
        }
        let name = fields[1];
        let pool: Wisps = fields[2].parse().unwrap();
        let block_miner: usize = fields[3].parse().unwrap();
        // A weight of zero means the miner is not in the window.
        let weights: BTreeMap<Address, u128> = numbers(fields[4])
            .into_iter()
            .enumerate()
            .filter(|(_, weight)| *weight > 0)
            .map(|(index, weight)| (miner(index), weight))
            .collect();
        let expected: Vec<(Address, Wisps)> = numbers(fields[5])
            .into_iter()
            .enumerate()
            .filter(|(_, wisps)| *wisps > 0)
            .map(|(index, wisps)| (miner(index), Wisps::try_from(wisps).unwrap()))
            .collect();
        assert_eq!(
            divide_miner_pool(pool, &weights, miner(block_miner)),
            Ok(expected),
            "{name}"
        );
        cases += 1;
    }
    assert_eq!(cases, 216);
}

#[test]
fn an_empty_window_pays_the_whole_pool_to_the_blocks_miner() {
    assert_eq!(
        divide_miner_pool(41_667, &BTreeMap::new(), miner(3)),
        Ok(vec![(miner(3), 41_667)])
    );
    // A pool of nothing pays nobody.
    assert_eq!(divide_miner_pool(0, &BTreeMap::new(), miner(3)), Ok(vec![]));
}

#[test]
fn rounding_dust_goes_to_the_blocks_miner() {
    let weights: BTreeMap<Address, u128> = [(miner(0), 1), (miner(1), 1), (miner(2), 1)].into();
    // 1,000 in thirds is 333 each, and 1 is left.
    assert_eq!(
        divide_miner_pool(1_000, &weights, miner(1)),
        Ok(vec![(miner(0), 333), (miner(1), 334), (miner(2), 333)])
    );
    // The block's miner need not be in the window.
    assert_eq!(
        divide_miner_pool(1_000, &weights, miner(9)),
        Ok(vec![
            (miner(0), 333),
            (miner(1), 333),
            (miner(2), 333),
            (miner(9), 1)
        ])
    );
}

#[test]
fn weights_past_the_128_bit_limit_are_refused() {
    // The total overflows.
    let weights: BTreeMap<Address, u128> = [(miner(0), u128::MAX), (miner(1), 1)].into();
    assert_eq!(
        divide_miner_pool(1_000, &weights, miner(0)),
        Err(PayoutError::Overflow)
    );
    // The total fits, and the pool times a weight does not.
    let weights: BTreeMap<Address, u128> = [(miner(0), u128::MAX / 2)].into();
    assert_eq!(
        divide_miner_pool(1_000, &weights, miner(0)),
        Err(PayoutError::Overflow)
    );
    // With every weight below 2^64 and a pool below 2^64, nothing can.
    let weights: BTreeMap<Address, u128> = [
        (miner(0), u128::from(u64::MAX)),
        (miner(1), u128::from(u64::MAX)),
    ]
    .into();
    assert!(divide_miner_pool(u64::MAX, &weights, miner(0)).is_ok());
}

proptest! {
    /// The payouts add up to the pool exactly, nobody outside the window but
    /// the block's miner is paid, and no miner is paid more than their
    /// weight earns plus the dust.
    #[test]
    fn payouts_add_up_to_the_pool(
        pool in any::<u64>(),
        weights in prop::collection::btree_map(0usize..20, 1u128..1_000_000_000_000, 0..12),
        block_miner in 0usize..25,
    ) {
        let weights: BTreeMap<Address, u128> =
            weights.into_iter().map(|(index, weight)| (miner(index), weight)).collect();
        let payouts = divide_miner_pool(pool, &weights, miner(block_miner)).unwrap();
        let total: u128 = payouts.iter().map(|(_, wisps)| u128::from(*wisps)).sum();
        prop_assert_eq!(total, u128::from(pool));

        let total_weight: u128 = weights.values().sum();
        for (address, wisps) in &payouts {
            prop_assert!(*wisps > 0);
            let in_window = weights.contains_key(address);
            prop_assert!(in_window || *address == miner(block_miner));
            if *address != miner(block_miner) {
                // Rounded down: wisps * total <= pool * weight.
                prop_assert!(u128::from(*wisps) * total_weight <= u128::from(pool) * weights[address]);
            }
        }
        // Dust is less than one wisp for each miner in the window.
        if total_weight > 0 {
            let exact: u128 = weights
                .values()
                .map(|weight| u128::from(pool) * weight / total_weight)
                .sum();
            prop_assert!(u128::from(pool) - exact < weights.len() as u128);
        }
    }
}
