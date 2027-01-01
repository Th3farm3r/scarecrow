//! Uncles across a lost block, from a height on, against the rule in its own
//! words (DECISIONS.md, Q177).

mod common;

use std::collections::BTreeMap;

use common::{START, World, id_of, miner};
use proptest::prelude::*;
use sc_primitives::{Address, Hash256, RuleHeights};
use sc_sharechain::uncles::choose_uncles;
use sc_sharechain::weights::uncle_weight_split;
use sc_sharechain::{ShareError, miner_weights};

/// A world whose shares may list uncles across a lost block from `height` on.
fn world_from(height: u64) -> World {
    World::with_rule_heights(RuleHeights {
        deep_uncles: Some(height),
    })
}

/// How an uncle counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// The first rules allow it.
    AsBefore,
    /// Only the new rule does.
    AcrossALostBlock,
}

/// The rule in its own words: how a share on `parent` may list `uncle`, if at
/// all. It looks at everything there is, from genesis on.
fn in_its_own_words(world: &World, parent: &Hash256, uncle: &Hash256) -> Option<Kind> {
    let share = |id: &Hash256| world.store.get(id).unwrap();
    let chain: Vec<Hash256> = world
        .store
        .chain_from(parent)
        .map(|one| *one.id())
        .collect();
    let height = share(parent).height() + 1;
    let is_listed = chain
        .iter()
        .any(|one| share(one).header().uncles.ids().contains(uncle));
    if chain.contains(uncle) || is_listed || share(uncle).height() >= height {
        return None;
    }
    let depth = height - share(uncle).height();
    // Down the uncle's branch to where it leaves the chain.
    let mut below = share(uncle).header().prev_share;
    let is_child_of_the_chain = chain.contains(&below);
    while !chain.contains(&below) {
        below = share(&below).header().prev_share;
    }
    let left_at = share(&below).height();
    if depth <= 3 && is_child_of_the_chain {
        return Some(Kind::AsBefore);
    }
    let lost_to_a_block = chain
        .iter()
        .any(|one| share(one).is_block_by_work() && share(one).height() > left_at);
    let from = world.store.rule_heights().deep_uncles.unwrap();
    let is_new = height >= from && depth <= 36 && height - left_at <= 360 && lost_to_a_block;
    is_new.then_some(Kind::AcrossALostBlock)
}

/// The weights of the last `length` shares, by the rule in its own words: an
/// uncle's miner gets 80%, and the rest is the lister's or is burned.
fn weights_in_its_own_words(
    world: &World,
    tip: &Hash256,
    length: usize,
) -> (BTreeMap<Address, u128>, u128) {
    let (mut miners, mut burned) = (BTreeMap::new(), 0);
    for share in world.store.chain_from(tip).take(length) {
        let header = share.header();
        *miners.entry(header.miner).or_default() += header.share_difficulty;
        for id in header.uncles.ids() {
            let uncle = world.store.get(id).unwrap();
            let uncle = uncle.header();
            let (own, rest) = uncle_weight_split(uncle.share_difficulty);
            *miners.entry(uncle.miner).or_default() += own;
            match in_its_own_words(world, &header.prev_share, id).unwrap() {
                Kind::AsBefore => *miners.entry(header.miner).or_default() += rest,
                Kind::AcrossALostBlock => burned += rest,
            }
        }
    }
    miners.retain(|_, weight| *weight > 0);
    (miners, burned)
}

/// One step: which of four branches grows, whether it first starts anew from
/// another one, some shares back, whether its share is a block, and which
/// uncles it tries to list.
type Step = (usize, u8, usize, u8, Vec<usize>);

fn step() -> impl Strategy<Value = Step> {
    (
        0usize..4,
        0u8..24,
        0usize..60,
        0u8..12,
        prop::collection::vec(any::<prop::sample::Index>(), 0..=3)
            .prop_map(|picks| picks.iter().map(|pick| pick.index(1 << 20)).collect()),
    )
}

/// Four branches grow in turn around the height where the rules change.
/// Returns how many uncles across a lost block were listed, refused lists,
/// and shares the default added with one.
fn check_steps(from: u64, steps: Vec<Step>) -> (u64, u64, u64) {
    let mut world = world_from(from);
    let mut tips = [world.genesis_id(); 4];
    let mut added = Vec::new();
    let (mut across, mut refused, mut by_default) = (0, 0, 0);
    for (number, (branch, anew, back, luck, picks)) in steps.into_iter().enumerate() {
        if anew == 0 {
            let other = tips[(branch + 1) % 4];
            tips[branch] = world
                .store
                .chain_from(&other)
                .nth(back)
                .map_or(*world.store.genesis_id(), |share| *share.id());
        }
        let parent = tips[branch];
        let on = world.store.get(&parent).unwrap();
        let (height, timestamp) = (on.height() + 1, on.header().timestamp + 10);
        let lister = miner(1 + number as u8 % 7);

        // What a node lists by itself: the lowest three that are allowed.
        let near: Vec<Hash256> = (height.saturating_sub(45)..=height)
            .flat_map(|at| world.store.ids_at_height(at).as_slice().to_vec())
            .collect();
        let allowed: Vec<Hash256> = near
            .iter()
            .filter(|id| in_its_own_words(&world, &parent, id).is_some())
            .take(3)
            .copied()
            .collect();
        let chosen = choose_uncles(&world.store, &on).ids().to_vec();
        assert_eq!(chosen, allowed, "at height {height}");

        // A list picked at random, which the rules may refuse.
        let mut uncles: Vec<Hash256> = picks.iter().map(|pick| near[pick % near.len()]).collect();
        uncles.dedup();
        let kinds: Vec<_> = uncles
            .iter()
            .map(|uncle| in_its_own_words(&world, &parent, uncle))
            .collect();
        let repeats = uncles.len() == 3 && uncles[0] == uncles[2];
        let share = world.child_with_uncles(&parent, lister, timestamp, uncles);
        let is_right = !repeats && kinds.iter().all(Option::is_some);
        assert_eq!(world.check(&share).is_ok(), is_right, "at height {height}");
        refused += u64::from(!is_right);

        let mut share = if is_right && !kinds.is_empty() {
            across += kinds
                .iter()
                .filter(|kind| **kind == Some(Kind::AcrossALostBlock))
                .count() as u64;
            share
        } else {
            by_default += u64::from(!chosen.is_empty());
            world.child_with_uncles(&parent, lister, timestamp, chosen)
        };
        let id = if luck == 0 {
            World::make_block(&mut share);
            world.add_block(&share)
        } else {
            world.add(&share)
        };
        tips[branch] = id;
        added.push(id);
        let weights = miner_weights(&world.store, &id, 40).unwrap();
        let (miners, burned) = weights_in_its_own_words(&world, &id, 40);
        assert_eq!((weights.miners, weights.burned), (miners, burned));
    }
    (across, refused, by_default)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Random forks across the height: which lists are valid, what a node
    /// lists by itself, and who is paid.
    #[test]
    fn random_forks_follow_the_rule_in_its_own_words(
        from in 1u64..90,
        steps in prop::collection::vec(step(), 150..400),
    ) {
        check_steps(from, steps);
    }
}

/// The random forks do have what the test is about.
#[test]
fn random_forks_have_uncles_across_lost_blocks() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::deterministic();
    let mut sums = (0, 0, 0);
    for _ in 0..12 {
        let steps = prop::collection::vec(step(), 300)
            .new_tree(&mut runner)
            .unwrap()
            .current();
        let counts = check_steps(30, steps);
        sums = (sums.0 + counts.0, sums.1 + counts.1, sums.2 + counts.2);
    }
    assert!(sums.0 > 100 && sums.1 > 100 && sums.2 > 100, "{sums:?}");
}

/// A chain that wins with a block against a branch of `branch` shares, both
/// from the genesis share. Returns the winning chain, up to `height`, and the
/// branch.
fn a_lost_branch(world: &mut World, branch: usize, height: u64) -> (Vec<Hash256>, Vec<Hash256>) {
    let genesis = world.genesis_id();
    let lost = world.extend_chain(&genesis, branch, miner(2));
    let first = world.child_of(&genesis, miner(1), START + 11);
    let mut won = first.clone();
    World::make_block(&mut won);
    let mut chain = vec![world.add_block(&won)];
    chain.extend(world.extend_chain(&chain[0].clone(), height as usize - 1, miner(1)));
    (chain, lost)
}

/// Tries one uncle in a share on `parent`.
fn lists(world: &mut World, parent: &Hash256, uncle: Hash256) -> Result<(), ShareError> {
    let timestamp = world.store.get(parent).unwrap().header().timestamp + 10;
    let share = world.child_with_uncles(parent, miner(3), timestamp, vec![uncle]);
    world.check(&share).map(|_| ())
}

#[test]
fn an_uncle_36_below_counts_and_one_37_below_does_not() {
    let mut world = world_from(1);
    let (chain, lost) = a_lost_branch(&mut world, 5, 41);
    // The branch has heights 1 to 5, and shares on the last two of the chain
    // have heights 41 and 42.
    let (at_41, at_42) = (chain[39], chain[40]);
    assert_eq!(lists(&mut world, &at_41, lost[4]), Ok(()), "36 below");
    assert_eq!(
        lists(&mut world, &at_42, lost[4]),
        Err(ShareError::UncleHeightOutOfRange {
            uncle_height: 5,
            share_height: 42,
        }),
        "37 below"
    );
}

/// 3 below, but not a child of the chain: today's rules refuse it, the new
/// one allows it, and its fifth is burned. Its first share is a child of the
/// chain, so whoever lists that is paid as before.
#[test]
fn an_uncle_in_reach_that_only_the_new_rule_allows_burns_its_fifth() {
    let mut world = world_from(1);
    let (chain, lost) = a_lost_branch(&mut world, 2, 4);
    // On height 4: the branch's shares are 4 and 3 below.
    let tip = chain[3];
    assert_eq!(lists(&mut world, &tip, lost[1]), Ok(()));
    let id = world.extend_with_uncles(&tip, miner(3), vec![lost[1]]);
    let weights = miner_weights(&world.store, &id, 1).unwrap();
    assert_eq!(weights.burned, 1_000);
    assert_eq!(
        weights.miners,
        BTreeMap::from([(miner(2), 4_000), (miner(3), 5_000)])
    );

    let on = chain[1];
    let id = world.extend_with_uncles(&on, miner(3), vec![lost[0]]);
    let weights = miner_weights(&world.store, &id, 1).unwrap();
    assert_eq!(weights.burned, 0, "the lost block's rival itself, 2 below");
    assert_eq!(
        weights.miners,
        BTreeMap::from([(miner(2), 4_000), (miner(3), 6_000)])
    );
}

/// Without a block above the fork the branch did not lose to one, and nothing
/// changes for it.
#[test]
fn a_branch_that_lost_to_no_block_has_no_new_uncles() {
    let mut world = world_from(1);
    let genesis = world.genesis_id();
    let shared = world.extend_chain(&genesis, 2, miner(1));
    let lost = world.extend_chain(&shared[1], 2, miner(2));
    let chain = world.extend_chain(&shared[1], 3, miner(1));
    assert_eq!(
        lists(&mut world, &chain[2], lost[1]),
        Err(ShareError::UncleBranchDidNotLose(lost[1]))
    );
    // A block at the fork itself, or below, is on both chains.
    let mut world = world_from(1);
    let mut block = world.child_of(&genesis, miner(1), START + 10);
    World::make_block(&mut block);
    let block = world.add_block(&block);
    let lost = world.extend_chain(&block, 2, miner(2));
    let chain = world.extend_chain(&block, 3, miner(1));
    assert_eq!(
        lists(&mut world, &chain[2], lost[1]),
        Err(ShareError::UncleBranchDidNotLose(lost[1]))
    );
}

/// A branch that leaves the chain more than 360 shares below is out of
/// question: not every node has it, or can get it.
#[test]
fn a_branch_from_long_ago_has_no_uncles() {
    let mut world = world_from(1);
    let (chain, lost) = a_lost_branch(&mut world, 358, 361);
    // Both leave the genesis share, at height 0.
    let (at_360, at_361) = (chain[358], chain[359]);
    let last = lost[357];
    assert_eq!(lists(&mut world, &at_360, last), Ok(()));
    assert_eq!(
        lists(&mut world, &at_361, last),
        Err(ShareError::UncleBranchTooLong(last))
    );
}

/// Below the height nothing changes. At it, the version does, and the old
/// version is refused as one from before.
#[test]
fn the_rules_change_at_the_height() {
    let mut world = world_from(10);
    let (chain, lost) = a_lost_branch(&mut world, 3, 12);
    let version = |world: &World, id: &Hash256| world.store.get(id).unwrap().header().version;
    assert_eq!(version(&world, &chain[8]), 1, "at height 9");
    assert_eq!(version(&world, &chain[9]), 2, "at height 10");
    // A share at height 9 lists none, and one at height 10 does.
    assert_eq!(
        lists(&mut world, &chain[7], lost[2]),
        Err(ShareError::UncleHeightOutOfRange {
            uncle_height: 3,
            share_height: 9,
        })
    );
    assert_eq!(lists(&mut world, &chain[8], lost[2]), Ok(()));

    for (parent, version, error) in [
        (chain[7], 2, ShareError::UnknownVersion(2)),
        (chain[8], 1, ShareError::OldVersion(1)),
        (chain[8], 0, ShareError::UnknownVersion(0)),
        (chain[8], 3, ShareError::UnknownVersion(3)),
    ] {
        let timestamp = world.store.get(&parent).unwrap().header().timestamp + 10;
        let mut share = world.child_of(&parent, miner(3), timestamp);
        assert!(world.check(&share).is_ok(), "{}", id_of(&share));
        share.header.version = version;
        assert_eq!(world.check(&share).map(|_| ()), Err(error));
    }
}
