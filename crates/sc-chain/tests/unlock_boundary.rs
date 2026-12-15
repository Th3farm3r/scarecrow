//! The first height at which a reward unlocks: what a block may spend just
//! before it and in it, and a reorganization across it. The heights come from
//! the lock constants, so these tests hold for any lock period.

mod common;

use common::sim::Sim;
use common::{alice, bob, carol, minimum_fee, transfer};
use sc_chain::{BlockError, State, TransactionError, release_matured_buckets};
use sc_primitives::constants::{LOCK_BUCKET_BLOCKS, LOCK_RELEASE_AFTER_BUCKETS};
use sc_primitives::{Address, Block, Transaction, Wisps};
use sc_runtime::Rejection;

/// The block that releases the first day's rewards.
const UNLOCK: u64 = LOCK_BUCKET_BLOCKS * LOCK_RELEASE_AFTER_BUCKETS;

/// The clock's extra step before each block, so that blocks come every two
/// minutes and the block difficulty stays put.
const BLOCK_GAP: u64 = 110;

/// Mines one block on the best block, and returns it.
fn mine(sim: &mut Sim, miner: Address, transactions: Vec<Transaction>) -> Block {
    sim.wait(BLOCK_GAP);
    let block = sim.make_block(&sim.best_share(), &sim.best_block(), miner, transactions);
    sim.add_block(&block).unwrap();
    block
}

/// A node whose best block is at `height`, every block mined by Alice. Two
/// such nodes hold the same chain.
fn mined_by_alice(height: u64) -> Sim {
    let mut sim = Sim::new();
    for _ in 0..height {
        mine(&mut sim, alice().address, Vec::new());
    }
    sim
}

/// A transfer of Alice's that only her unlocked rewards can pay for.
fn spend(locked: &State, to: Address, amount: Wisps) -> Transaction {
    let mut unlocked = locked.clone();
    release_matured_buckets(&mut unlocked, UNLOCK).unwrap();
    transfer(&unlocked, alice(), to, amount)
}

#[test]
fn a_reward_is_refused_one_block_before_its_unlock_and_accepted_in_it() {
    let mut sim = mined_by_alice(UNLOCK - 2);
    let before = sim.chain.best_state().clone();
    let reward = before.locked(&alice().address, 0);
    assert!(reward > 0);
    assert_eq!(before.balance(&alice().address), 0);
    let pay = spend(&before, bob().address, 1_000);

    // The block just before the unlock, with the transfer in it.
    sim.wait(BLOCK_GAP);
    let (share, block) = (sim.best_share(), sim.best_block());
    let mut early = sim.make_block(&share, &block, carol().address, Vec::new());
    early.transactions = vec![pay.clone()];
    early.candidate.tx_root = sc_crypto::tx_root(&early.transactions);
    early.share_header.block_commitment = sc_crypto::block_candidate_id(&early.candidate);
    let refused = sim.add_block(&early);
    assert!(
        matches!(
            refused,
            Err(BlockError::Transaction {
                index: 0,
                error: TransactionError::Rejected(Rejection::InsufficientBalance { .. }),
            })
        ),
        "{refused:?}"
    );
    assert_eq!(sim.best_height(), UNLOCK - 2);
    assert_eq!(sim.chain.best_state(), &before);

    // The same height without it, and then the unlock with it.
    mine(&mut sim, carol().address, Vec::new());
    assert_eq!(sim.chain.best_state().balance(&alice().address), 0);
    mine(&mut sim, carol().address, vec![pay]);
    let after = sim.chain.best_state();
    assert_eq!(sim.best_height(), UNLOCK);
    assert_eq!(after.locked(&alice().address, 0), 0);
    assert_eq!(
        after.balance(&alice().address),
        reward - 1_000 - minimum_fee(true)
    );
    assert_eq!(after.balance(&bob().address), 1_000);
}

#[test]
fn a_reorganization_across_an_unlock_leaves_every_balance_right() {
    // Two nodes share a chain that ends three blocks before the unlock, and
    // then mine apart. Alice spends the same reward differently on each side.
    let mut first = mined_by_alice(UNLOCK - 3);
    let mut second = mined_by_alice(UNLOCK - 3);
    assert_eq!(first.best_block(), second.best_block());
    let fork = first.chain.best_state().clone();
    let reward = fork.locked(&alice().address, 0);
    let fee = minimum_fee(true);

    let mut first_blocks = Vec::new();
    for height in UNLOCK - 2..=UNLOCK + 1 {
        let pay = (height == UNLOCK).then(|| spend(&fork, bob().address, 1_000));
        first_blocks.push(mine(&mut first, bob().address, pay.into_iter().collect()));
    }
    let mut second_blocks = Vec::new();
    for height in UNLOCK - 2..=UNLOCK + 2 {
        let pay = (height == UNLOCK).then(|| spend(&fork, carol().address, 7_000));
        second_blocks.push(mine(
            &mut second,
            carol().address,
            pay.into_iter().collect(),
        ));
    }
    let balance = |sim: &Sim, who: Address| sim.chain.best_state().balance(&who);
    assert_eq!(balance(&first, alice().address), reward - 1_000 - fee);
    assert_eq!(balance(&first, bob().address), 1_000);

    // The first node moves to the longer side: its own unlock and transfer
    // are undone, and the other side's are applied.
    first.wait(1_000);
    for block in &second_blocks {
        first.add_block(block).unwrap();
    }
    assert_eq!(first.best_block(), second.best_block());
    assert_eq!(first.chain.best_state(), second.chain.best_state());
    assert_eq!(balance(&first, alice().address), reward - 7_000 - fee);
    assert_eq!(balance(&first, bob().address), 0);
    assert_eq!(balance(&first, carol().address), 7_000);
    assert_eq!(first.chain.best_state().locked(&alice().address, 0), 0);
    assert_eq!(first.chain.best_state().nonce(&alice().address), 1);

    // And back: the second node takes the first side once it is longer.
    let mut third = mined_by_alice(UNLOCK - 3);
    for block in &first_blocks {
        third.wait(BLOCK_GAP + 10);
        third.add_block(block).unwrap();
    }
    for _ in 0..3 {
        first_blocks.push(mine(&mut third, bob().address, Vec::new()));
    }
    second.wait(2_000);
    for block in &first_blocks {
        second.add_block(block).unwrap();
    }
    assert_eq!(second.best_block(), third.best_block());
    assert_eq!(second.chain.best_state(), third.chain.best_state());
    assert_eq!(balance(&second, alice().address), reward - 1_000 - fee);
    assert_eq!(balance(&second, bob().address), 1_000);
    assert_eq!(balance(&second, carol().address), 0);
}
