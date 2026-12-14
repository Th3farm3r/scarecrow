//! One node mines, and every reward is checked against a second statement
//! of the rules.

mod common;

use common::model::{Model, ModelShare, ModelTransfer};
use common::sim::Sim;
use common::{alice, bob, carol, minimum_fee, transfer};
use sc_chain::genesis::genesis_id;
use sc_crypto::treasury_address;
use sc_primitives::Address;
use sc_primitives::constants::{STARTING_BLOCK_DIFFICULTY, STARTING_SHARE_DIFFICULTY};

/// The miner of the share at a position in the run: Alice mines half of the
/// shares, Bob and Carol a quarter each.
fn miner_at(position: u64) -> Address {
    match position % 4 {
        0 | 1 => alice().address,
        2 => bob().address,
        _ => carol().address,
    }
}

/// Mines one share or block, tells the model, and checks the node against
/// the model after every block.
fn step(sim: &mut Sim, model: &mut Model, position: u64) {
    let mined = sim.mine(miner_at(position), Vec::new());
    assert!(mined.share.header.uncles.ids().is_empty());
    let share = ModelShare {
        miner: mined.share.header.miner,
        difficulty: mined.share.header.share_difficulty,
        uncles: Vec::new(),
    };
    if mined.is_block {
        let height = sim.best_height();
        model.block(height, share, &[]);
        model.assert_matches(sim.chain.best_block().state(), height);
    } else {
        model.share(share);
    }
}

#[test]
fn one_node_mines_200_blocks_and_every_reward_matches() {
    let mut sim = Sim::new();
    let mut model = Model::new();
    let mut position = 0;
    while sim.best_height() < 200 {
        step(&mut sim, &mut model, position);
        position += 1;
    }

    let chain = &sim.chain;
    assert_eq!(chain.best_block().height(), 200);
    assert_eq!(chain.blocks().len(), 201);
    // About twelve shares to a block.
    let shares = chain.best_share().height();
    assert!((2_300..2_500).contains(&shares), "{shares} shares");
    // The payout window was full for the last blocks.
    assert!(model.shares.len() > 2_160);

    // The difficulties stayed near their starting values.
    let block_difficulty = chain.best_block().next_block_difficulty().unwrap();
    let share_difficulty = chain.best_share().header().share_difficulty;
    assert!(
        (STARTING_BLOCK_DIFFICULTY * 9 / 10..=STARTING_BLOCK_DIFFICULTY * 11 / 10)
            .contains(&block_difficulty),
        "block difficulty {block_difficulty}"
    );
    assert!(
        (STARTING_SHARE_DIFFICULTY * 9 / 10..=STARTING_SHARE_DIFFICULTY * 11 / 10)
            .contains(&share_difficulty),
        "share difficulty {share_difficulty}"
    );

    // Every reward is still locked: the first bucket matures at height 5,760.
    let state = chain.best_block().state();
    assert_eq!(state.balance(&alice().address), 0);
    assert_eq!(
        state.total_balances(),
        u128::from(state.balance(&treasury_address()))
    );

    // The rewards of 200 blocks: the sum over h of 10^9 h / 21,600, rounded
    // down each time.
    let issued: u128 = (1..=200u128).map(|h| 1_000_000_000 * h / 21_600).sum();
    assert_eq!(model.issued, issued);
    assert_eq!(state.total_balances() + state.total_locked(), issued);

    // Alice mined half of the shares, so she holds about half of what the
    // miners were paid.
    let alice_locked = u128::from(state.locked(&alice().address, 0));
    let locked = state.total_locked();
    assert!(
        alice_locked * 100 > locked * 48 && alice_locked * 100 < locked * 52,
        "Alice holds {alice_locked} of {locked}"
    );

    // Every hash was computed under the genesis block's ID, which is the
    // RandomX key up to height 2,112.
    assert_eq!(sim.pow.keys.len(), 1);
    assert!(sim.pow.keys.contains(&genesis_id()));
    // One hash for each share, blocks included.
    assert_eq!(sim.pow.hashes, shares);
}

#[test]
fn the_first_block_pays_the_reward_vector_of_height_1() {
    let mut sim = Sim::new();
    sim.mine_blocks(1, alice().address);
    let state = sim.chain.best_block().state();
    // Height 1: reward 46,296, treasury cut 4,629, miner pool 41,667.
    assert_eq!(state.balance(&treasury_address()), 4_629);
    assert_eq!(state.locked(&alice().address, 0), 41_667);
    assert_eq!(state.total_locked(), 41_667);
}

/// A chain long enough for rewards to mature and be spent. It also crosses
/// the first two changes of the RandomX key.
#[test]
fn rewards_mature_after_eight_days_and_can_be_spent_in_that_block() {
    let mut sim = Sim::new();
    let mut model = Model::new();
    let mut position = 0;
    while sim.best_height() < 5_759 {
        step(&mut sim, &mut model, position);
        position += 1;
    }

    // Nothing has matured yet. Day 0 holds the rewards of blocks 1 to 719.
    let before = sim.chain.best_block().state().clone();
    assert_eq!(before.balance(&alice().address), 0);
    let alice_day_0 = before.locked(&alice().address, 0);
    assert!(alice_day_0 > 0);

    // Block 5,760 releases day 0. Alice spends from it in that same block.
    let mut spendable = before.clone();
    sc_chain::release_matured_buckets(&mut spendable, 5_760).unwrap();
    let pay = transfer(&spendable, alice(), bob().address, 1_000_000);
    let fee = minimum_fee(true);
    loop {
        let mined = sim.mine(miner_at(position), vec![pay.clone()]);
        position += 1;
        let share = ModelShare {
            miner: mined.share.header.miner,
            difficulty: mined.share.header.share_difficulty,
            uncles: Vec::new(),
        };
        if mined.is_block {
            let transfers = [ModelTransfer {
                sender: alice().address,
                recipient: bob().address,
                amount: 1_000_000,
                fee,
            }];
            model.block(5_760, share, &transfers);
            break;
        }
        model.share(share);
    }
    let state = sim.chain.best_block().state();
    assert_eq!(sim.best_height(), 5_760);
    model.assert_matches(state, 5_760);
    assert_eq!(state.locked(&alice().address, 0), 0);
    assert_eq!(
        state.balance(&alice().address),
        alice_day_0 - 1_000_000 - fee
    );
    assert_eq!(state.nonce(&alice().address), 1);
    // Bob's own day 0 was released too, on top of the transfer.
    assert_eq!(
        state.balance(&bob().address),
        before.locked(&bob().address, 0) + 1_000_000
    );
    // The fee was split: half to the treasury, and the miners' half is in
    // the day 8 buckets with the block reward.
    let reward = 1_000_000_000u64 * 5_760 / 21_600;
    assert_eq!(
        state.balance(&treasury_address()) - before.balance(&treasury_address()),
        reward / 10 + fee / 2
    );

    // A few more blocks, each checked.
    while sim.best_height() < 5_765 {
        step(&mut sim, &mut model, position);
        position += 1;
    }

    // The RandomX key changed at heights 2,113 and 4,161, to the IDs of
    // blocks 2,048 and 4,096.
    let best = sim.best_block();
    let block_at = |height: u64| {
        *sim.chain
            .blocks()
            .ancestor_at_height(&best, height)
            .unwrap()
            .id()
    };
    let expected_keys = [genesis_id(), block_at(2_048), block_at(4_096)];
    assert_eq!(sim.pow.keys.len(), 3);
    for key in expected_keys {
        assert!(sim.pow.keys.contains(&key));
    }
    assert_eq!(sim.pow.last_key, Some(block_at(4_096)));
    // The key each block hands its children is the one a plain walk finds.
    for block in sim.chain.blocks().chain_from(&best) {
        let key_height = sc_pow::randomx_key_height(block.height() + 1);
        assert_eq!(*block.randomx_key_for_children(), block_at(key_height));
    }
}

#[test]
fn uncles_are_paid_by_the_blocks_that_follow() {
    let mut sim = Sim::new();
    let mut model = Model::new();
    let plain = |mined: &common::sim::Mined| ModelShare {
        miner: mined.share.header.miner,
        difficulty: mined.share.header.share_difficulty,
        uncles: Vec::new(),
    };

    // Alice mines two shares. Bob mines a share beside the second one, which
    // loses the race.
    let first = sim.mine_share(alice().address);
    model.share(plain(&first));
    let second = sim.mine_share(alice().address);
    model.share(plain(&second));
    let beside = sim.make_share(&first.id, &sim.best_block(), bob().address);
    let beside_id = sim.add_share(&beside).unwrap();
    assert_eq!(sim.best_share(), second.id);

    // Carol's next share includes Bob's share as an uncle.
    let third = sim.mine_share(carol().address);
    assert_eq!(third.share.header.uncles.ids(), &[beside_id]);
    model.share(ModelShare {
        miner: carol().address,
        difficulty: third.share.header.share_difficulty,
        uncles: vec![(bob().address, beside.header.share_difficulty)],
    });

    // Alice finds a block. Its window is the three shares, with the uncle on
    // top: Alice 10,000, Carol 5,000 and 1,000, Bob 4,000.
    let block = sim.mine_block(alice().address, Vec::new());
    model.block(1, plain(&block), &[]);
    let state = sim.chain.best_block().state();
    model.assert_matches(state, 1);
    // The miner pool of block 1 is 41,667 wisps, divided by 20,000.
    assert_eq!(state.locked(&bob().address, 0), 41_667 * 4_000 / 20_000);
    assert_eq!(state.locked(&carol().address, 0), 41_667 * 6_000 / 20_000);
    assert_eq!(
        state.locked(&alice().address, 0),
        41_667 - 41_667 * 4_000 / 20_000 - 41_667 * 6_000 / 20_000
    );
}

#[test]
fn a_template_is_a_valid_block_once_its_nonce_is_found() {
    use sc_chain::build_template;
    let mut sim = Sim::new();
    sim.mine_blocks(2, alice().address);
    sim.mine_share(bob().address);

    let template = build_template(&sim.chain, carol().address, sim.now() + 10, Vec::new()).unwrap();
    let header = &template.block.share_header;
    assert_eq!(header.prev_share, sim.best_share());
    assert_eq!(header.share_height, sim.chain.best_share().height() + 1);
    assert_eq!(header.timestamp, sim.now() + 10);
    assert_eq!(header.nonce, 0);
    assert_eq!(template.block.candidate.prev_block, sim.best_block());
    assert_eq!(template.block.candidate.height, 3);
    assert_eq!(template.randomx_key, genesis_id());

    // A nonce of zero meets no difficulty above one.
    let now = sim.now() + 10;
    assert!(
        sim.chain
            .add_block(&template.block, now, &mut sim.pow)
            .is_err()
    );
    // With a hash that meets the block difficulty, it is a block.
    let mut found = template.block.clone();
    found.share_header.nonce = 60_000;
    let id = sim.chain.add_block(&found, now, &mut sim.pow).unwrap();
    assert_eq!(sim.best_block(), id);
}

#[test]
fn a_template_is_stamped_after_the_median_when_the_clock_is_behind() {
    use sc_chain::build_template;
    let mut sim = Sim::new();
    for _ in 0..12 {
        sim.mine_share(alice().address);
    }
    let median =
        sc_sharechain::window::median_timestamp_after(sim.chain.shares(), sim.chain.best_share());
    // A miner whose clock is an hour slow still builds a valid share.
    let template = build_template(&sim.chain, bob().address, median - 3_600, Vec::new()).unwrap();
    assert_eq!(template.block.share_header.timestamp, median + 1);
    let mut share = sc_primitives::Share {
        header: template.block.share_header,
        candidate: template.block.candidate,
    };
    share.header.nonce = 5_000;
    assert!(sim.add_share(&share).is_ok());
}
