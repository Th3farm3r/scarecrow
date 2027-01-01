//! Each block rule, with a test that breaks only that rule.

mod common;

use common::sim::{Sim, id_of};
use common::{alice, bob, carol, sign, transfer_body};
use sc_chain::block_rules::{
    block_difficulty_is_correct, block_is_within_the_size_limit, cumulative_difficulty_after,
    proof_of_work_meets_block_difficulty, share_descends_from_parent_block_share,
    state_root_matches, tx_root_matches,
};
use sc_chain::emission::block_rewards;
use sc_chain::genesis::genesis_id;
use sc_chain::state_root::state_root;
use sc_chain::transaction_rules::AuthError;
use sc_chain::{BlockError, State, TransactionError, apply_block, credit_rewards};
use sc_crypto::{block_candidate_id, tx_root};
use sc_primitives::constants::MAX_BLOCK_SIZE;
use sc_primitives::{Block, Hash256, Share, Transaction, Uncles, encode};
use sc_sharechain::ShareError;
use sc_sharechain::rules::candidate_names_the_newest_block;

/// A simulation in which Alice and Bob have mined shares and Alice has found
/// `blocks` blocks.
fn id_of_block(block: &Block) -> Hash256 {
    sc_crypto::share_id(&block.share_header)
}

fn sim_with_blocks(blocks: u64) -> Sim {
    let mut sim = Sim::new();
    let mut position = 0u64;
    while sim.best_height() < blocks {
        let miner = if position.is_multiple_of(3) {
            bob()
        } else {
            alice()
        };
        sim.mine(miner.address, Vec::new());
        position += 1;
    }
    sim
}

/// A valid block on the best share and the best block, not yet added.
fn next_block(sim: &mut Sim, transactions: Vec<Transaction>) -> Block {
    let (share, block) = (sim.best_share(), sim.best_block());
    sim.make_block(&share, &block, carol().address, transactions)
}

/// Commits the header to the candidate again, after a test changed it.
fn seal(block: &mut Block) {
    block.share_header.block_commitment = block_candidate_id(&block.candidate);
}

/// A transaction that is not valid, of a given signature length. The rules
/// that fail in these tests run before any transaction is looked at.
fn filler(signature_len: usize) -> Transaction {
    Transaction {
        body: transfer_body(&State::new(), alice(), bob().address, 1),
        signature: vec![0; signature_len],
    }
}

#[test]
fn a_block_that_follows_every_rule_is_accepted() {
    let mut sim = sim_with_blocks(2);
    let block = next_block(&mut sim, Vec::new());
    let id = sim.add_block(&block).unwrap();
    assert_eq!(sim.best_block(), id);
    assert_eq!(sim.best_share(), id);
    assert_eq!(sim.best_height(), 3);
    let stored = sim.chain.blocks().get(&id).unwrap();
    assert_eq!(stored.block(), &block);
    assert_eq!(stored.cumulative_difficulty(), 180_000);
    assert_eq!(
        state_root(sim.chain.best_state()),
        block.candidate.state_root
    );
}

// --- Rule 1: the share, and the block difficulty ---------------------------------

#[test]
fn a_block_whose_share_breaks_a_share_rule_is_rejected() {
    let mut sim = sim_with_blocks(1);
    let mut block = next_block(&mut sim, Vec::new());
    block.share_header.version = 2;
    assert_eq!(
        sim.add_block(&block),
        Err(BlockError::Share(ShareError::UnknownVersion(2)))
    );

    let mut block = next_block(&mut sim, Vec::new());
    block.share_header.nonce = 1;
    assert_eq!(
        sim.add_block(&block),
        Err(BlockError::Share(ShareError::ProofOfWorkTooWeak))
    );
}

#[test]
fn the_precheck_runs_every_rule_but_the_hash_and_computes_no_hash() {
    let mut sim = sim_with_blocks(1);
    let now = sim.now();
    let hashes = sim.pow.hashes;

    // A failed proof of work passes the precheck: it is the one rule left
    // out.
    let mut block = next_block(&mut sim, Vec::new());
    block.share_header.nonce = 1;
    let job = sim.chain.precheck_block(&block, now).unwrap().unwrap();
    assert_eq!(job.share_id(), &id_of_block(&block));
    let share = Share {
        header: block.share_header.clone(),
        candidate: block.candidate.clone(),
    };
    assert!(sim.chain.precheck_share(&share, now).unwrap().is_some());

    // Every cheap rule still applies.
    let mut wrong_version = block.clone();
    wrong_version.share_header.version = 2;
    assert_eq!(
        sim.chain.precheck_block(&wrong_version, now).map(|_| ()),
        Err(BlockError::Share(ShareError::UnknownVersion(2)))
    );
    let mut unknown_parent = share.clone();
    unknown_parent.header.prev_share = Hash256([9; 32]);
    assert!(matches!(
        sim.chain.precheck_share(&unknown_parent, now),
        Err(ShareError::ParentUnknown(_))
    ));
    assert_eq!(sim.pow.hashes, hashes);
}

#[test]
fn a_hash_that_meets_only_the_share_difficulty_is_a_share_and_not_a_block() {
    let mut sim = sim_with_blocks(1);
    let mut block = next_block(&mut sim, Vec::new());
    let block_difficulty = u64::try_from(block.candidate.block_difficulty).unwrap();

    // One below the block difficulty: a share, not a block.
    block.share_header.nonce = block_difficulty - 1;
    let blocks_before = sim.chain.blocks().len();
    assert_eq!(sim.add_block(&block), Err(BlockError::ProofOfWorkTooWeak));
    assert_eq!(sim.chain.blocks().len(), blocks_before);
    // Its share passed the share rules and joined the share chain.
    let share_id = id_of(&Share {
        header: block.share_header.clone(),
        candidate: block.candidate.clone(),
    });
    assert!(sim.chain.shares().contains(&share_id));
    assert_eq!(sim.best_share(), share_id);

    // At the block difficulty exactly, the same block is accepted. The state
    // root does not depend on the nonce.
    block.share_header.nonce = block_difficulty;
    assert!(sim.add_block(&block).is_ok());
}

#[test]
fn the_block_difficulty_rule_compares_the_hash_with_the_candidate() {
    use common::fake_pow::hash_of_quality;
    let mut sim = sim_with_blocks(1);
    let block = next_block(&mut sim, Vec::new());
    assert_eq!(block.candidate.block_difficulty, 60_000);
    assert_eq!(
        proof_of_work_meets_block_difficulty(&hash_of_quality(59_999), &block.candidate),
        Err(BlockError::ProofOfWorkTooWeak)
    );
    assert_eq!(
        proof_of_work_meets_block_difficulty(&hash_of_quality(60_000), &block.candidate),
        Ok(())
    );
}

// --- Rule 2: the difficulty ---------------------------------------------------------

#[test]
fn a_wrong_block_difficulty_is_rejected() {
    let mut sim = sim_with_blocks(1);
    // An easier block difficulty, with a hash that would meet it.
    let mut block = next_block(&mut sim, Vec::new());
    block.candidate.block_difficulty = 59_999;
    seal(&mut block);
    assert_eq!(
        sim.add_block(&block),
        Err(BlockError::Share(ShareError::WrongBlockDifficulty {
            expected: 60_000,
            actual: 59_999,
        }))
    );
    // The rule itself.
    assert_eq!(
        block_difficulty_is_correct(&block.candidate, 60_000),
        Err(BlockError::WrongBlockDifficulty {
            expected: 60_000,
            actual: 59_999,
        })
    );
    assert_eq!(
        block_difficulty_is_correct(&block.candidate, 59_999),
        Ok(())
    );
}

#[test]
fn the_starting_difficulty_applies_to_blocks_1_to_60() {
    let mut sim = Sim::new();
    sim.mine_blocks(62, alice().address);
    let best = sim.best_block();
    for block in sim.chain.blocks().chain_from(&best) {
        let difficulty = block.block().candidate.block_difficulty;
        match block.height() {
            0 => assert_eq!(difficulty, 0),
            1..=60 => assert_eq!(difficulty, 60_000, "block {}", block.height()),
            // Block 61 is the first with a computed difficulty.
            _ => assert_ne!(difficulty, 60_000, "block {}", block.height()),
        }
    }
    // The window of the best block is its last 61 blocks.
    let window = sim.chain.blocks().difficulty_window(sim.chain.best_block());
    assert_eq!(window.len(), 61);
    assert_eq!(
        sim.chain.best_block().next_block_difficulty(),
        sc_pow::difficulty::next_block_difficulty(&window)
    );
}

// --- Rule 3: size and transactions ----------------------------------------------------

#[test]
fn a_block_over_the_size_limit_is_rejected() {
    let mut sim = sim_with_blocks(1);
    let mut block = next_block(&mut sim, Vec::new());
    while encode(&block).len() + 20_000 < MAX_BLOCK_SIZE {
        block.transactions.push(filler(8_000));
    }
    // Pad the last transaction so that the block is exactly at the limit.
    block.transactions.push(filler(0));
    let size = encode(&block).len();
    let last = block.transactions.len() - 1;
    block.transactions[last] = filler(MAX_BLOCK_SIZE - size);
    assert_eq!(encode(&block).len(), MAX_BLOCK_SIZE);
    assert_eq!(block_is_within_the_size_limit(&block), Ok(()));

    // One byte more is too large.
    block.transactions[last] = filler(MAX_BLOCK_SIZE - size + 1);
    assert_eq!(
        block_is_within_the_size_limit(&block),
        Err(BlockError::TooLarge {
            size: MAX_BLOCK_SIZE + 1
        })
    );
    let shares_before = sim.chain.shares().len();
    assert_eq!(
        sim.add_block(&block),
        Err(BlockError::TooLarge {
            size: MAX_BLOCK_SIZE + 1
        })
    );
    // Nothing of an oversized block is kept.
    assert_eq!(sim.chain.shares().len(), shares_before);
}

#[test]
fn a_block_with_an_invalid_transaction_is_rejected() {
    let mut sim = sim_with_blocks(1);
    let mut block = next_block(&mut sim, Vec::new());
    // Alice has no coins to spend yet, and this transfer has a wrong nonce
    // besides. The host's rules run first.
    let mut body = transfer_body(&State::new(), alice(), bob().address, 1);
    body.nonce = 5;
    block.transactions = vec![sign(alice(), body)];
    block.candidate.tx_root = tx_root(&block.transactions);
    seal(&mut block);
    assert_eq!(
        sim.add_block(&block),
        Err(BlockError::Transaction {
            index: 0,
            error: TransactionError::Auth(AuthError::WrongNonce {
                expected: 0,
                actual: 5,
            }),
        })
    );
}

// --- Rule 4: tx_root -------------------------------------------------------------------

#[test]
fn a_tx_root_that_does_not_match_the_transactions_is_rejected() {
    let mut sim = sim_with_blocks(1);
    // A changed root.
    let mut block = next_block(&mut sim, Vec::new());
    block.candidate.tx_root = Hash256([1; 32]);
    seal(&mut block);
    assert_eq!(sim.add_block(&block), Err(BlockError::WrongTxRoot));

    // A transaction the root does not cover.
    let mut block = next_block(&mut sim, Vec::new());
    block.transactions.push(filler(4_627));
    assert_eq!(sim.add_block(&block), Err(BlockError::WrongTxRoot));
    assert_eq!(
        tx_root_matches(&block.candidate, &block.transactions),
        Err(BlockError::WrongTxRoot)
    );
    assert_eq!(tx_root_matches(&block.candidate, &[]), Ok(()));
}

// --- Rule 5: state_root -----------------------------------------------------------------

#[test]
fn a_state_root_that_is_not_the_result_of_the_block_is_rejected() {
    let mut sim = sim_with_blocks(1);
    let mut block = next_block(&mut sim, Vec::new());
    let right = block.candidate.state_root;
    block.candidate.state_root = Hash256([2; 32]);
    seal(&mut block);
    assert_eq!(
        sim.add_block(&block),
        Err(BlockError::WrongStateRoot {
            expected: right,
            actual: Hash256([2; 32]),
        })
    );
    // The parent's state root is not the block's either: the rewards change
    // the state.
    let parent_root = state_root(sim.chain.best_state());
    assert_ne!(parent_root, right);
    block.candidate.state_root = parent_root;
    seal(&mut block);
    assert!(matches!(
        sim.add_block(&block),
        Err(BlockError::WrongStateRoot { .. })
    ));
}

#[test]
fn a_block_with_one_wrong_payout_is_rejected() {
    let mut sim = sim_with_blocks(3);
    let mut block = next_block(&mut sim, Vec::new());
    let height = block.candidate.height;
    let parent_state = sim.chain.best_state().clone();

    // What the block should pay.
    let honest = apply_block(
        &parent_state,
        sim.chain.runtime(),
        sim.chain.network(),
        sim.chain.shares(),
        &block.share_header,
        height,
        &[],
    )
    .unwrap();
    assert_eq!(state_root(&honest), block.candidate.state_root);
    let day = height / 720;
    let to_alice =
        honest.locked(&alice().address, day) - parent_state.locked(&alice().address, day);
    let to_bob = honest.locked(&bob().address, day) - parent_state.locked(&bob().address, day);
    let to_carol =
        honest.locked(&carol().address, day) - parent_state.locked(&carol().address, day);
    assert_eq!(
        to_alice + to_bob + to_carol,
        block_rewards(height, 0).miner_pool
    );
    assert!(to_alice > 0 && to_bob > 0);

    // The same block, paying one wisp of Alice's to Bob. The total is right,
    // so only the state root can show it.
    let mut wrong = parent_state.clone();
    credit_rewards(
        &mut wrong,
        height,
        0,
        &[
            (alice().address, to_alice - 1),
            (bob().address, to_bob + 1),
            (carol().address, to_carol),
        ],
    )
    .unwrap();
    block.candidate.state_root = state_root(&wrong);
    seal(&mut block);
    assert_eq!(
        sim.add_block(&block),
        Err(BlockError::WrongStateRoot {
            expected: state_root(&honest),
            actual: state_root(&wrong),
        })
    );
    assert_eq!(
        state_root_matches(&block.candidate, &honest),
        Err(BlockError::WrongStateRoot {
            expected: state_root(&honest),
            actual: state_root(&wrong),
        })
    );
}

// --- Rule 6: one share chain ---------------------------------------------------------------

#[test]
fn a_block_on_a_private_share_chain_is_rejected() {
    // The public chain: Alice and Bob mine shares, and one block is found.
    let mut sim = sim_with_blocks(1);
    let public_block = sim.best_block();
    let public_shares = sim.chain.best_share().height();
    assert!(public_shares >= 12);

    // Carol keeps her own share chain from the genesis share, and tells
    // nobody. Her shares name the genesis block, which is on her chain, so
    // each is valid.
    let genesis = genesis_id();
    let private_1 = sim.make_share(&genesis, &genesis, carol().address);
    let private_1 = sim.add_share(&private_1).unwrap();
    // She includes no public share as an uncle, which would give its miner
    // weight in her window.
    let mut private_2 = sim.make_share(&private_1, &genesis, carol().address);
    assert!(!private_2.header.uncles.ids().is_empty());
    private_2.header.uncles = Uncles::default();
    let private_2 = sim.add_share(&private_2).unwrap();

    // A share of hers that names the public block is refused as a share:
    // the newest block on her chain is the genesis block (Q149). Under the
    // earliest rule it was a valid share, and only the block rules stopped
    // it.
    let named_public = sim.make_share(&private_2, &public_block, carol().address);
    let not_newest = ShareError::PrevBlockNotNewest {
        expected: genesis,
        actual: public_block,
    };
    assert_eq!(sim.add_share(&named_public), Err(not_newest.clone()));

    // So is a block on the public block. Its payout window would hold only
    // her shares, and it would pay her the whole miner pool.
    let block = sim.make_block(&private_2, &public_block, carol().address, Vec::new());
    let height = block.candidate.height;
    let claimed = apply_block(
        &sim.chain.state_after(&public_block).unwrap(),
        sim.chain.runtime(),
        sim.chain.network(),
        sim.chain.shares(),
        &block.share_header,
        height,
        &[],
    )
    .unwrap();
    assert_eq!(
        claimed.locked(&carol().address, 0),
        block_rewards(height, 0).miner_pool
    );
    assert_eq!(state_root(&claimed), block.candidate.state_root);
    assert_eq!(sim.add_block(&block), Err(BlockError::Share(not_newest)));
    assert_eq!(sim.best_block(), public_block);

    // Block rule 6 stays as a safeguard behind the share rule, and refuses
    // the same block on its own.
    assert_eq!(
        share_descends_from_parent_block_share(
            sim.chain.shares(),
            &block.share_header,
            &public_block
        ),
        Err(BlockError::ShareNotOnParentBlockShareChain)
    );

    // On the public share chain her block is valid, and it pays everyone in
    // the window.
    let honest = next_block(&mut sim, Vec::new());
    let id = sim.add_block(&honest).unwrap();
    let state = &sim.chain.state_after(&id).unwrap();
    assert!(state.locked(&alice().address, 0) > 0);
    assert!(state.locked(&bob().address, 0) > 0);
    assert!(state.locked(&carol().address, 0) < block_rewards(height, 0).miner_pool / 100);
}

#[test]
fn a_block_whose_share_forks_just_before_the_parent_blocks_share_is_rejected() {
    let mut sim = sim_with_blocks(1);
    let parent_block = sim.best_block();
    // The parent block's share is the best share. Its parent share is one
    // step before it.
    let before = sim
        .chain
        .shares()
        .get(&parent_block)
        .unwrap()
        .header()
        .prev_share;

    // A share beside the parent block's share, and a block on it. The share
    // rule refuses it first, and block rule 6 would refuse it too.
    let beside = sim.make_share(&before, &genesis_id(), carol().address);
    let beside = sim.add_share(&beside).unwrap();
    let block = sim.make_block(&beside, &parent_block, carol().address, Vec::new());
    assert_eq!(
        sim.add_block(&block),
        Err(BlockError::Share(ShareError::PrevBlockNotNewest {
            expected: genesis_id(),
            actual: parent_block,
        }))
    );
    assert_eq!(
        share_descends_from_parent_block_share(
            sim.chain.shares(),
            &block.share_header,
            &parent_block
        ),
        Err(BlockError::ShareNotOnParentBlockShareChain)
    );

    // A block whose share is a child of the parent block's share is valid.
    let block = sim.make_block(&parent_block, &parent_block, carol().address, Vec::new());
    assert!(sim.add_block(&block).is_ok());
}

#[test]
fn a_share_may_not_name_an_older_block_on_its_own_chain() {
    // The named block must be the newest one among the share's ancestors
    // (Q149). Before, a share on the public chain could name an old block.
    let mut sim = sim_with_blocks(3);
    let best = sim.best_block();
    let old_block = *sim
        .chain
        .blocks()
        .ancestor_at_height(&best, 1)
        .unwrap()
        .id();
    let share = sim.make_share(&sim.best_share(), &old_block, carol().address);
    assert_eq!(share.candidate.height, 2);
    assert_eq!(
        sim.add_share(&share),
        Err(ShareError::PrevBlockNotNewest {
            expected: best,
            actual: old_block,
        })
    );
    let share = sim.make_share(&sim.best_share(), &best, carol().address);
    assert!(sim.add_share(&share).is_ok());
}

#[test]
fn a_share_whose_candidate_names_a_block_not_on_its_own_share_chain_is_rejected() {
    // Two blocks at height 1 on two share chains. A share on the chain of
    // the first may not name the second, though the second is valid.
    let mut sim = sim_with_blocks(1);
    let first = sim.best_block();
    let first_share = sim.chain.shares().get(&first).unwrap().header().prev_share;
    let second = sim.make_block(&first_share, &genesis_id(), carol().address, Vec::new());
    let second = sim.add_block(&second).unwrap();
    assert_ne!(first, second);

    let not_newest = ShareError::PrevBlockNotNewest {
        expected: first,
        actual: second,
    };
    let on_first = sim.make_share(&first, &second, carol().address);
    assert_eq!(sim.add_share(&on_first), Err(not_newest.clone()));
    let on_first = sim.make_share(&first, &first, carol().address);
    assert!(sim.add_share(&on_first).is_ok());
    let refused = sim.make_share(&first, &second, carol().address);
    assert_eq!(
        candidate_names_the_newest_block(
            &sim.chain.shares().get(&first).unwrap(),
            &refused.candidate
        ),
        Err(not_newest)
    );
}

// --- Around the rules -------------------------------------------------------------------------

#[test]
fn a_block_on_an_unknown_block_is_rejected() {
    // The share of a block whose body this node has not seen. A block on it
    // must name that block (Q149), which is unknown.
    let mut sim = sim_with_blocks(1);
    let unseen = next_block(&mut sim, Vec::new());
    let unseen = sim
        .add_share(&Share {
            header: unseen.share_header,
            candidate: unseen.candidate,
        })
        .unwrap();
    let mut block = next_block(&mut sim, Vec::new());
    block.share_header.prev_share = unseen;
    block.share_header.share_height += 1;
    block.candidate.prev_block = unseen;
    block.candidate.height += 1;
    seal(&mut block);
    assert_eq!(
        sim.add_block(&block),
        Err(BlockError::Share(ShareError::PrevBlockUnknown(unseen)))
    );
}

#[test]
fn a_candidate_that_does_not_match_the_commitment_is_rejected() {
    let mut sim = sim_with_blocks(1);
    let mut block = next_block(&mut sim, Vec::new());
    block.candidate.state_root = Hash256([2; 32]);
    assert_eq!(
        sim.add_block(&block),
        Err(BlockError::Share(
            ShareError::CommitmentDoesNotMatchCandidate
        ))
    );
}

#[test]
fn a_block_that_arrives_twice_is_checked_once() {
    let mut sim = sim_with_blocks(1);
    let block = next_block(&mut sim, Vec::new());
    let id = sim.add_block(&block).unwrap();
    let hashes = sim.pow.hashes;
    let blocks = sim.chain.blocks().len();
    assert_eq!(sim.add_block(&block), Ok(id));
    assert_eq!(sim.pow.hashes, hashes);
    assert_eq!(sim.chain.blocks().len(), blocks);
}

#[test]
fn a_block_whose_share_arrived_first_costs_one_hash() {
    let mut sim = sim_with_blocks(1);
    let block = next_block(&mut sim, Vec::new());
    let share = Share {
        header: block.share_header.clone(),
        candidate: block.candidate.clone(),
    };
    let hashes = sim.pow.hashes;
    // The share is gossiped first. It is a share like any other.
    let id = sim.add_share(&share).unwrap();
    assert_eq!(sim.pow.hashes, hashes + 1);
    assert!(sim.chain.blocks().get(&id).is_none());
    // The block follows. Its hash is not computed again.
    assert_eq!(sim.add_block(&block), Ok(id));
    assert_eq!(sim.pow.hashes, hashes + 1);
    assert!(sim.chain.blocks().get(&id).is_some());
}

#[test]
fn a_block_may_have_an_earlier_timestamp_than_its_parent_block() {
    let mut sim = sim_with_blocks(1);
    let parent_timestamp = sim.chain.best_block().timestamp();
    // Several shares later, a block is stamped one second after the median of
    // the last 11 shares, which is before the parent block's timestamp.
    for _ in 0..3 {
        sim.mine_share(alice().address);
    }
    let mut block = next_block(&mut sim, Vec::new());
    let median =
        sc_sharechain::window::median_timestamp_after(sim.chain.shares(), sim.chain.best_share());
    assert!(median + 1 < parent_timestamp);
    // Neither the state root nor either difficulty depends on the block's own
    // timestamp.
    block.share_header.timestamp = median + 1;
    let id = sim.add_block(&block).unwrap();
    assert!(sim.chain.blocks().get(&id).unwrap().timestamp() < parent_timestamp);
}

#[test]
fn applying_a_block_does_not_change_the_parent_state() {
    let mut sim = sim_with_blocks(2);
    let parent = sim.chain.best_state().clone();
    let block = next_block(&mut sim, Vec::new());
    sim.add_block(&block).unwrap();
    let parent_id = block.candidate.prev_block;
    assert_eq!(&sim.chain.state_after(&parent_id).unwrap(), &parent);
    assert_ne!(sim.chain.best_state(), &parent);
}

#[test]
fn cumulative_difficulty_adds_each_block_and_never_wraps() {
    let mut sim = sim_with_blocks(1);
    let block = next_block(&mut sim, Vec::new());
    assert_eq!(
        cumulative_difficulty_after(60_000, &block.candidate),
        Ok(120_000)
    );
    assert_eq!(
        cumulative_difficulty_after(u128::MAX - 60_000, &block.candidate),
        Ok(u128::MAX)
    );
    assert_eq!(
        cumulative_difficulty_after(u128::MAX - 59_999, &block.candidate),
        Err(BlockError::CumulativeDifficultyOverflows)
    );
    // The chain uses it: two blocks of 60,000 each.
    let id = sim.add_block(&block).unwrap();
    assert_eq!(
        sim.chain.blocks().get(&id).unwrap().cumulative_difficulty(),
        120_000
    );
}
