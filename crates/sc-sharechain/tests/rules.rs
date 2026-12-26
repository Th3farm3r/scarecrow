//! Each share rule, with a test that breaks only that rule.
//!
//! Every test starts from a share that passes all the rules, changes one
//! thing and shows which rule refuses it.

mod common;

use common::{
    BLOCK_DIFFICULTY, KEY, KNOWN_BLOCK_HEIGHT, START, World, candidate, id_of, known_block, miner,
    seal,
};
use sc_primitives::constants::{CHAIN_ID_MAINNET, CHAIN_ID_TESTNET};
use sc_primitives::{Hash256, Share, Uncles};
use sc_sharechain::ShareError;

/// A world with a main chain of `length` shares on the genesis share, ten
/// seconds apart. Returns the IDs with the genesis share first.
fn world_with_chain(length: usize) -> (World, Vec<Hash256>) {
    let mut world = World::new();
    let mut ids = vec![world.genesis_id()];
    ids.extend(world.extend_chain(&world.genesis_id(), length, miner(1)));
    (world, ids)
}

#[test]
fn a_share_that_follows_every_rule_is_accepted() {
    let (mut world, ids) = world_with_chain(3);
    let share = world.child_of(&ids[3], miner(2), START + 40);
    let checked = world.check(&share).unwrap();
    assert_eq!(*checked.id(), id_of(&share));
    world.store.insert(checked);
    assert!(world.store.contains(&id_of(&share)));
}

// --- Version and chain ID -----------------------------------------------------

#[test]
fn an_unknown_version_is_rejected() {
    let (mut world, ids) = world_with_chain(1);
    for version in [0u8, 2, 255] {
        let mut share = world.child_of(&ids[1], miner(2), START + 20);
        share.header.version = version;
        assert_eq!(
            world.check(&share),
            Err(ShareError::UnknownVersion(version))
        );
    }
}

#[test]
fn another_chain_id_is_rejected() {
    let (mut world, ids) = world_with_chain(1);
    let mut share = world.child_of(&ids[1], miner(2), START + 20);
    share.header.chain_id = CHAIN_ID_MAINNET;
    assert_eq!(
        world.check(&share),
        Err(ShareError::WrongChainId {
            expected: CHAIN_ID_TESTNET,
            actual: CHAIN_ID_MAINNET,
        })
    );
}

// --- Rule 1: the parent ---------------------------------------------------------

#[test]
fn a_share_with_an_unknown_parent_is_rejected() {
    let (mut world, ids) = world_with_chain(1);
    let mut share = world.child_of(&ids[1], miner(2), START + 20);
    share.header.prev_share = Hash256([9; 32]);
    assert_eq!(
        world.check(&share),
        Err(ShareError::ParentUnknown(Hash256([9; 32])))
    );
}

#[test]
fn a_height_that_is_not_the_parents_plus_one_is_rejected() {
    let (mut world, ids) = world_with_chain(3);
    for height in [0u64, 3, 5, u64::MAX] {
        let mut share = world.child_of(&ids[3], miner(2), START + 40);
        share.header.share_height = height;
        assert_eq!(
            world.check(&share),
            Err(ShareError::HeightDoesNotFollowParent {
                parent_height: 3,
                height,
            })
        );
    }
}

// --- Rule 5: the candidate ------------------------------------------------------

#[test]
fn a_commitment_to_another_candidate_is_rejected() {
    let (mut world, ids) = world_with_chain(1);
    // The candidate changes after the header committed to it.
    let mut share = world.child_of(&ids[1], miner(2), START + 20);
    share.candidate.tx_root = Hash256([1; 32]);
    assert_eq!(
        world.check(&share),
        Err(ShareError::CommitmentDoesNotMatchCandidate)
    );
    // Committed again, the same candidate is accepted: no share rule reads
    // its roots.
    seal(&mut share);
    assert!(world.check(&share).is_ok());
}

#[test]
fn a_candidate_on_an_unknown_block_is_rejected() {
    // Share 2 is a block by work whose block this node does not know. A
    // child must name it (Q149), and waits for it.
    let (mut world, ids) = world_with_chain(1);
    let block = world.add(&block_share(&world, &ids[1], START + 20));
    let mut share = world.child_of(&block, miner(2), START + 30);
    share.candidate.prev_block = block;
    seal(&mut share);
    assert_eq!(
        world.check(&share),
        Err(ShareError::PrevBlockUnknown(block))
    );
}

#[test]
fn a_candidate_height_that_is_not_the_blocks_plus_one_is_rejected() {
    let (mut world, ids) = world_with_chain(1);
    for height in [KNOWN_BLOCK_HEIGHT, KNOWN_BLOCK_HEIGHT + 2, 0] {
        let mut share = world.child_of(&ids[1], miner(2), START + 20);
        share.candidate.height = height;
        seal(&mut share);
        assert_eq!(
            world.check(&share),
            Err(ShareError::CandidateHeightDoesNotFollow {
                prev_height: KNOWN_BLOCK_HEIGHT,
                height,
            })
        );
    }
}

#[test]
fn a_wrong_block_difficulty_is_rejected() {
    let (mut world, ids) = world_with_chain(1);
    for difficulty in [BLOCK_DIFFICULTY - 1, BLOCK_DIFFICULTY + 1, 0, 1] {
        let mut share = world.child_of(&ids[1], miner(2), START + 20);
        share.candidate.block_difficulty = difficulty;
        seal(&mut share);
        assert_eq!(
            world.check(&share),
            Err(ShareError::WrongBlockDifficulty {
                expected: BLOCK_DIFFICULTY,
                actual: difficulty,
            })
        );
    }
}

/// A share whose hash meets the block difficulty, as a child of `parent`.
fn block_share(world: &World, parent: &Hash256, timestamp: u64) -> Share {
    let mut share = world.child_of(parent, miner(4), timestamp);
    share.header.nonce = u64::try_from(BLOCK_DIFFICULTY).unwrap();
    share
}

#[test]
fn the_candidate_must_name_the_newest_block_on_its_share_chain() {
    // Share 2 is a block by work. Its block is known, with a key of its own.
    let (mut world, ids) = world_with_chain(1);
    let block = world.add(&block_share(&world, &ids[1], START + 20));
    assert_eq!(world.store.get(&block).unwrap().newest_block(), &block);
    world.blocks.0.insert(
        block,
        sc_sharechain::PrevBlock {
            height: KNOWN_BLOCK_HEIGHT + 1,
            next_block_difficulty: 70_000,
            randomx_key: Hash256([0x4c; 32]),
        },
    );
    let on_block = |world: &World, parent: &Hash256, timestamp: u64| {
        let mut share = world.child_of(parent, miner(2), timestamp);
        share.candidate.prev_block = block;
        share.candidate.height = KNOWN_BLOCK_HEIGHT + 2;
        share.candidate.block_difficulty = 70_000;
        seal(&mut share);
        share
    };
    let plain = world.add(&on_block(&world, &block, START + 30));
    assert_eq!(world.store.get(&plain).unwrap().newest_block(), &block);

    // A child of the plain share that names the block before is refused
    // before its hash (Q149).
    let mut older = world.child_of(&plain, miner(2), START + 40);
    older.candidate = candidate();
    seal(&mut older);
    let hashes = world.pow.hashes;
    assert_eq!(
        world.check(&older).map(|_| ()),
        Err(ShareError::PrevBlockNotNewest {
            expected: block,
            actual: known_block(),
        })
    );
    assert_eq!(world.pow.hashes, hashes);

    // One that names the newest block passes, and is hashed under that
    // block's key.
    let newest = on_block(&world, &plain, START + 40);
    assert!(world.check(&newest).is_ok());
    assert_eq!(world.pow.last_key, Some(Hash256([0x4c; 32])));
}

#[test]
fn a_candidate_on_a_known_block_off_the_share_chain_is_refused_before_the_hash() {
    // A known block whose share is not an ancestor of the new share.
    let (mut world, ids) = world_with_chain(2);
    let side = world.add(&block_share(&world, &ids[1], START + 15));
    world.blocks.0.insert(
        side,
        sc_sharechain::PrevBlock {
            height: KNOWN_BLOCK_HEIGHT + 1,
            next_block_difficulty: 70_000,
            randomx_key: Hash256([0x4c; 32]),
        },
    );
    let mut share = world.child_of(&ids[2], miner(2), START + 30);
    share.candidate.prev_block = side;
    share.candidate.height = KNOWN_BLOCK_HEIGHT + 2;
    share.candidate.block_difficulty = 70_000;
    seal(&mut share);
    let hashes = world.pow.hashes;
    assert_eq!(
        world.check(&share).map(|_| ()),
        Err(ShareError::PrevBlockNotNewest {
            expected: known_block(),
            actual: side,
        })
    );
    // The rule needs no walk, so it runs before the proof of work.
    assert_eq!(world.pow.hashes, hashes);
}

#[test]
fn a_hash_computed_for_another_share_is_not_accepted() {
    let (mut world, ids) = world_with_chain(1);
    let share = world.child_of(&ids[1], miner(2), START + 20);
    let other = world.child_of(&ids[1], miner(3), START + 21);
    let job_for_other = sc_sharechain::precheck_share(
        &world.store,
        &world.blocks,
        sc_primitives::Network::Testnet,
        &other,
        world.now,
    )
    .unwrap()
    .into_job();
    let computed = job_for_other.run(&mut world.pow).unwrap();
    assert_eq!(
        sc_sharechain::check_share_with_pow(
            &world.store,
            &world.blocks,
            sc_primitives::Network::Testnet,
            &share,
            world.now,
            &computed,
        )
        .map(|_| ()),
        Err(ShareError::ProofOfWorkForAnotherShare)
    );
    // With its own hash the same share passes.
    let own = sc_sharechain::precheck_share(
        &world.store,
        &world.blocks,
        sc_primitives::Network::Testnet,
        &share,
        world.now,
    )
    .unwrap()
    .into_job()
    .run(&mut world.pow)
    .unwrap();
    assert!(
        sc_sharechain::check_share_with_pow(
            &world.store,
            &world.blocks,
            sc_primitives::Network::Testnet,
            &share,
            world.now,
            &own,
        )
        .is_ok()
    );
}

// --- Rule 2: difficulty and proof of work ------------------------------------------

#[test]
fn a_share_difficulty_that_is_not_the_lwma_result_is_rejected() {
    let (mut world, ids) = world_with_chain(1);
    for difficulty in [4_999u128, 5_001, 1, 0] {
        let mut share = world.child_of(&ids[1], miner(2), START + 20);
        share.header.share_difficulty = difficulty;
        // A nonce that would meet the claimed difficulty.
        share.header.nonce = 1_000_000;
        assert_eq!(
            world.check(&share),
            Err(ShareError::WrongShareDifficulty {
                expected: 5_000,
                actual: difficulty,
            })
        );
    }
}

#[test]
fn a_hash_that_does_not_meet_the_share_difficulty_is_rejected() {
    let (mut world, ids) = world_with_chain(1);
    let mut share = world.child_of(&ids[1], miner(2), START + 20);
    // With the stand-in, a nonce of q meets a difficulty of at most q.
    share.header.nonce = 4_999;
    assert_eq!(world.check(&share), Err(ShareError::ProofOfWorkTooWeak));
    share.header.nonce = 5_000;
    assert!(world.check(&share).is_ok());
}

#[test]
fn the_hash_is_computed_under_the_key_of_the_candidates_chain() {
    let (mut world, ids) = world_with_chain(1);
    let share = world.child_of(&ids[1], miner(2), START + 20);
    let before = world.pow.hashes;
    world.check(&share).unwrap();
    assert_eq!(world.pow.last_key, Some(KEY));
    // One hash for one share.
    assert_eq!(world.pow.hashes, before + 1);
}

#[test]
fn a_share_that_breaks_a_cheap_rule_costs_no_hash() {
    let (mut world, ids) = world_with_chain(4);
    let before = world.pow.hashes;

    let mut wrong_height = world.child_of(&ids[4], miner(2), START + 50);
    wrong_height.header.share_height = 9;
    let mut wrong_difficulty = world.child_of(&ids[4], miner(2), START + 50);
    wrong_difficulty.header.share_difficulty = 1;
    let mut old = world.child_of(&ids[4], miner(2), START + 50);
    old.header.timestamp = START;
    let mut bad_uncle = world.child_of(&ids[4], miner(2), START + 50);
    bad_uncle.header.uncles = Uncles::new(vec![ids[2]]).unwrap();

    for share in [wrong_height, wrong_difficulty, old, bad_uncle] {
        assert!(world.check(&share).is_err());
    }
    assert_eq!(world.pow.hashes, before);
}

// --- Rule 3: the timestamp ---------------------------------------------------------

#[test]
fn a_timestamp_that_is_not_after_the_median_is_rejected() {
    // Shares 0 to 11 are ten seconds apart. The last 11 are shares 1 to 11,
    // and their median is the timestamp of share 6.
    let (mut world, ids) = world_with_chain(11);
    let median = START + 60;

    let at_median = world.child_of(&ids[11], miner(2), median);
    assert_eq!(
        world.check(&at_median),
        Err(ShareError::TimestampNotAfterMedian {
            median,
            timestamp: median,
        })
    );
    let before_median = world.child_of(&ids[11], miner(2), median - 1);
    assert!(world.check(&before_median).is_err());

    // One second later is enough, although it is earlier than the parent.
    let after_median = world.child_of(&ids[11], miner(2), median + 1);
    assert!(world.check(&after_median).is_ok());
}

#[test]
fn the_median_of_a_young_chain_covers_the_shares_there_are() {
    // Only the genesis share: the median is its timestamp.
    let mut world = World::new();
    let genesis = world.genesis_id();
    let at_genesis = world.child_of(&genesis, miner(1), START);
    assert_eq!(
        world.check(&at_genesis),
        Err(ShareError::TimestampNotAfterMedian {
            median: START,
            timestamp: START,
        })
    );
    let later = world.child_of(&genesis, miner(1), START + 1);
    assert!(world.check(&later).is_ok());
}

#[test]
fn a_timestamp_more_than_60_seconds_ahead_of_the_clock_is_rejected() {
    let (mut world, ids) = world_with_chain(1);
    world.now = START + 1_000;

    let at_limit = world.child_of(&ids[1], miner(2), START + 1_060);
    assert!(world.check(&at_limit).is_ok());

    let ahead = world.child_of(&ids[1], miner(2), START + 1_061);
    assert_eq!(
        world.check(&ahead),
        Err(ShareError::TimestampTooFarAhead {
            limit: START + 1_060,
            timestamp: START + 1_061,
        })
    );

    // The same share is accepted once the clock has moved on.
    world.now = START + 1_001;
    assert!(world.check(&ahead).is_ok());
}

#[test]
fn a_clock_at_the_64_bit_limit_does_not_wrap() {
    let (mut world, ids) = world_with_chain(1);
    world.now = u64::MAX;
    let share = world.child_of(&ids[1], miner(2), u64::MAX);
    assert!(world.check(&share).is_ok());
}

// --- Rule 4: the uncles --------------------------------------------------------------

/// A main chain of six shares with one extra child on each of the first
/// five shares:
///
/// ```text
/// height   0    1    2    3    4    5    6
/// main     g -- a1 - a2 - a3 - a4 - a5 - a6
/// side          b1   b2   b3   b4   b5        (b_n is a child of a_(n-1))
/// ```
struct Forks {
    world: World,
    /// The main chain, the genesis share first.
    main: Vec<Hash256>,
    /// The side shares. `side[n]` has height n, and `side[0]` is unused.
    side: Vec<Hash256>,
}

fn forks() -> Forks {
    let (mut world, main) = world_with_chain(6);
    let mut side = vec![Hash256::ZERO];
    for height in 1..=5 {
        side.push(world.extend(&main[height - 1], miner(7)));
    }
    Forks { world, main, side }
}

#[test]
fn uncles_one_two_and_three_below_are_accepted() {
    let mut forks = forks();
    // A child of a6 has height 7. b6 does not exist, so use heights 4 to 6:
    // add a side share at height 6 too.
    let b6 = forks.world.extend(&forks.main[5], miner(7));
    let share = forks.world.child_with_uncles(
        &forks.main[6],
        miner(2),
        START + 100,
        vec![b6, forks.side[5], forks.side[4]],
    );
    assert!(forks.world.check(&share).is_ok());
}

#[test]
fn an_unknown_uncle_is_rejected() {
    let mut forks = forks();
    let share = forks.world.child_with_uncles(
        &forks.main[6],
        miner(2),
        START + 100,
        vec![Hash256([5; 32])],
    );
    assert_eq!(
        forks.world.check(&share),
        Err(ShareError::UncleUnknown(Hash256([5; 32])))
    );
}

#[test]
fn an_uncle_listed_twice_is_rejected() {
    let mut forks = forks();
    let uncle = forks.side[5];
    let share =
        forks
            .world
            .child_with_uncles(&forks.main[6], miner(2), START + 100, vec![uncle, uncle]);
    assert_eq!(
        forks.world.check(&share),
        Err(ShareError::UncleRepeated(uncle))
    );
}

#[test]
fn an_uncle_four_below_is_rejected() {
    let mut forks = forks();
    // A child of a6 has height 7, and b3 has height 3.
    let share =
        forks
            .world
            .child_with_uncles(&forks.main[6], miner(2), START + 100, vec![forks.side[3]]);
    assert_eq!(
        forks.world.check(&share),
        Err(ShareError::UncleHeightOutOfRange {
            uncle_height: 3,
            share_height: 7,
        })
    );
    // One higher is in range.
    let share =
        forks
            .world
            .child_with_uncles(&forks.main[6], miner(2), START + 100, vec![forks.side[4]]);
    assert!(forks.world.check(&share).is_ok());
}

#[test]
fn an_uncle_at_the_shares_own_height_or_above_is_rejected() {
    let mut forks = forks();
    // A child of a4 has height 5. b5 has height 5 and a6 has height 6.
    for (uncle, uncle_height) in [(forks.side[5], 5), (forks.main[6], 6)] {
        let share =
            forks
                .world
                .child_with_uncles(&forks.main[4], miner(2), START + 100, vec![uncle]);
        assert_eq!(
            forks.world.check(&share),
            Err(ShareError::UncleHeightOutOfRange {
                uncle_height,
                share_height: 5,
            })
        );
    }
}

#[test]
fn an_ancestor_as_an_uncle_is_rejected() {
    let mut forks = forks();
    // The parent, the grandparent and the one before, all in height range.
    for ancestor in [forks.main[6], forks.main[5], forks.main[4]] {
        let share =
            forks
                .world
                .child_with_uncles(&forks.main[6], miner(2), START + 100, vec![ancestor]);
        assert_eq!(
            forks.world.check(&share),
            Err(ShareError::UncleIsAnAncestor(ancestor))
        );
    }
}

#[test]
fn an_uncle_that_the_parent_already_included_is_rejected() {
    let mut forks = forks();
    let uncle = forks.side[5];
    let a7 = forks
        .world
        .extend_with_uncles(&forks.main[6], miner(1), vec![uncle]);
    let share = forks
        .world
        .child_with_uncles(&a7, miner(2), START + 200, vec![uncle]);
    assert_eq!(
        forks.world.check(&share),
        Err(ShareError::UncleAlreadyIncluded(uncle))
    );
}

#[test]
fn an_uncle_that_the_grandparent_already_included_is_rejected() {
    let mut forks = forks();
    // b5 has height 5. a6's child a7 includes it, a8 does not, and a child of
    // a8 at height 9 is out of range. So include it at a6's own level: build
    // a7 with the uncle b6 at height 6, then a8, then a child of a8.
    let b6 = forks.world.extend(&forks.main[5], miner(7));
    let a7 = forks
        .world
        .extend_with_uncles(&forks.main[6], miner(1), vec![b6]);
    let a8 = forks.world.extend(&a7, miner(1));
    let share = forks
        .world
        .child_with_uncles(&a8, miner(2), START + 200, vec![b6]);
    assert_eq!(share.header.share_height, 9);
    assert_eq!(
        forks.world.check(&share),
        Err(ShareError::UncleAlreadyIncluded(b6))
    );
}

#[test]
fn an_uncle_included_on_another_fork_can_be_included_again() {
    let mut forks = forks();
    let uncle = forks.side[5];
    // Two children of a6. The first includes the uncle.
    let _first = forks
        .world
        .extend_with_uncles(&forks.main[6], miner(1), vec![uncle]);
    // The second is not a descendant of the first, so the uncle is not yet an
    // uncle in its chain.
    let second = forks
        .world
        .child_with_uncles(&forks.main[6], miner(2), START + 100, vec![uncle]);
    assert!(forks.world.check(&second).is_ok());
}

#[test]
fn an_uncle_whose_parent_is_not_an_ancestor_is_rejected() {
    // c5 has the right height and is neither an ancestor nor an uncle yet,
    // but its parent b4 is on a side chain, not on the chain of a7.
    let mut forks = forks();
    let c5 = forks.world.extend(&forks.side[4], miner(8));
    assert_eq!(forks.world.store.get(&c5).unwrap().height(), 5);
    let share = forks
        .world
        .child_with_uncles(&forks.main[6], miner(2), START + 100, vec![c5]);
    assert_eq!(
        forks.world.check(&share),
        Err(ShareError::UncleParentNotAnAncestor(c5))
    );
}

#[test]
fn an_uncle_whose_parent_is_any_ancestor_in_range_is_accepted() {
    // b4, b5 and b6 have the parents a3, a4 and a5: the grandparent and two
    // shares above it, all ancestors of a child of a6.
    let mut forks = forks();
    let b6 = forks.world.extend(&forks.main[5], miner(7));
    for uncle in [forks.side[4], forks.side[5], b6] {
        let share =
            forks
                .world
                .child_with_uncles(&forks.main[6], miner(2), START + 100, vec![uncle]);
        assert!(forks.world.check(&share).is_ok());
    }
}

#[test]
fn an_uncle_on_a_fork_that_split_long_ago_is_rejected() {
    // A side chain that left the main chain at a1 reaches height 5. Its tip
    // is in range for a child of a6, but its parent is not an ancestor.
    let mut forks = forks();
    let mut tip = forks.side[2];
    for _ in 3..=5 {
        tip = forks.world.extend(&tip, miner(9));
    }
    assert_eq!(forks.world.store.get(&tip).unwrap().height(), 5);
    let share = forks
        .world
        .child_with_uncles(&forks.main[6], miner(2), START + 100, vec![tip]);
    assert_eq!(
        forks.world.check(&share),
        Err(ShareError::UncleParentNotAnAncestor(tip))
    );
}

#[test]
fn each_uncle_adds_its_full_difficulty_to_the_chain() {
    let mut forks = forks();
    let a6 = forks.world.store.get(&forks.main[6]).unwrap();
    assert_eq!(a6.cumulative_difficulty(), 6 * 5_000);

    let plain = forks.world.extend(&forks.main[6], miner(1));
    assert_eq!(
        forks
            .world
            .store
            .get(&plain)
            .unwrap()
            .cumulative_difficulty(),
        7 * 5_000
    );
    let with_two = forks.world.extend_with_uncles(
        &forks.main[6],
        miner(2),
        vec![forks.side[5], forks.side[4]],
    );
    assert_eq!(
        forks
            .world
            .store
            .get(&with_two)
            .unwrap()
            .cumulative_difficulty(),
        9 * 5_000
    );
}

#[test]
fn the_genesis_share_adds_nothing_to_the_chain() {
    let world = World::new();
    let genesis = world.store.get(world.store.genesis_id()).unwrap();
    assert_eq!(genesis.cumulative_difficulty(), 0);
    assert_eq!(genesis.pow_hash(), None);
    assert_eq!(genesis.header().share_difficulty, 0);
}
