//! Shares whose work a release vouches for (DECISIONS.md, Q184).

mod common;

use borsh::BorshDeserialize;
use common::{START, World, known_block, miner, seal};
use sc_crypto::share_id;
use sc_primitives::{Checkpoint, Hash256, Network, Share};
use sc_sharechain::{
    CheckedShare, ShareError, ShareRecord, Vouch, VouchedChain, Work, check_vouched_share,
};

fn check(world: &World, share: &Share, vouch: Vouch) -> Result<CheckedShare, ShareError> {
    let (store, blocks) = (&world.store, &world.blocks);
    check_vouched_share(store, blocks, Network::Testnet, share, world.now, vouch)
}

/// A vouch for a share, as if the release named a child of it.
fn vouch_for(share: &Share, is_block: bool) -> Vouch {
    let mut child = share.clone();
    child.header.prev_share = share_id(&share.header);
    child.header.share_height += 1;
    let checkpoint = Checkpoint {
        block: share_id(&child.header),
        height: 9,
    };
    let below = if is_block {
        share_id(&share.header)
    } else {
        known_block()
    };
    let mut chain = VouchedChain::new(checkpoint, &[below, checkpoint.block]).unwrap();
    chain.note(&child.header);
    chain.vouch_for(&share_id(&share.header)).unwrap()
}

/// It spreads from the checkpoint down, by the IDs that each share names, and
/// to nothing else.
#[test]
fn only_ancestors_of_the_checkpoint_are_vouched_for() {
    let mut world = World::new();
    let genesis = world.genesis_id();
    let mut chain = Vec::new();
    let mut parent = genesis;
    for number in 1..=5 {
        let share = world.child_of(&parent, miner(1), START + number * 10);
        parent = world.add(&share);
        chain.push(share);
    }
    let beside = world.child_of(&share_id(&chain[2].header), miner(2), START + 41);
    let id = |share: &Share| share_id(&share.header);
    let checkpoint = Checkpoint {
        block: id(&chain[4]),
        height: 2,
    };
    // The first and the last of them are blocks.
    let blocks = [id(&chain[0]), checkpoint.block];
    assert!(VouchedChain::new(checkpoint, &[id(&chain[0])]).is_none());
    assert!(VouchedChain::new(checkpoint, &[]).is_none());
    let mut vouched = VouchedChain::new(checkpoint, &blocks).unwrap();

    // The checkpoint's own work is checked, and nothing but the block is
    // known yet.
    assert_eq!(vouched.vouch_for(&checkpoint.block), None);
    assert!(vouched.vouch_for(&id(&chain[0])).unwrap().is_block());
    for share in &chain[1..] {
        assert_eq!(vouched.vouch_for(&id(share)), None);
    }
    // A share that nobody vouches for vouches for nobody.
    vouched.note(&beside.header);
    vouched.note(&chain[2].header);
    assert_eq!(vouched.remembered(), 0);
    for share in chain.iter().rev() {
        vouched.note(&share.header);
    }
    for share in &chain[1..4] {
        let vouch = vouched.vouch_for(&id(share)).unwrap();
        assert!(!vouch.is_block());
        assert_eq!(vouch.share_id(), &id(share));
    }
    assert_eq!(vouched.vouch_for(&id(&beside)), None);
    assert_eq!(vouched.vouch_for(&checkpoint.block), None);
    vouched.added(&id(&chain[1]));
    assert_eq!(vouched.vouch_for(&id(&chain[1])), None);
}

/// The work aside, a share that a release vouches for is checked like any
/// other, and a vouch serves for one share only.
#[test]
fn every_other_rule_is_checked() {
    let mut world = World::new();
    let first = world.child_of(&world.genesis_id(), miner(1), START + 10);
    let first = world.add(&first);
    let good = world.child_of(&first, miner(1), START + 20);
    assert!(check(&world, &good, vouch_for(&good, false)).is_ok());

    let mut easy = good.clone();
    easy.header.share_difficulty -= 1;
    let error = check(&world, &easy, vouch_for(&easy, false)).unwrap_err();
    assert!(
        matches!(error, ShareError::WrongShareDifficulty { .. }),
        "{error}"
    );
    let mut early = good.clone();
    early.header.timestamp = START;
    assert!(check(&world, &early, vouch_for(&early, false)).is_err());
    let mut orphan = good.clone();
    orphan.header.prev_share = Hash256([7; 32]);
    let error = check(&world, &orphan, vouch_for(&orphan, false)).unwrap_err();
    assert!(matches!(error, ShareError::ParentUnknown(_)), "{error}");
    let mut other = good.clone();
    other.candidate.prev_block = first;
    seal(&mut other);
    assert!(check(&world, &other, vouch_for(&other, false)).is_err());

    assert_eq!(
        check(&world, &good, vouch_for(&easy, false)),
        Err(ShareError::ProofOfWorkForAnotherShare)
    );
}

/// No hash is there to read, in memory or on disk, and the share is a block
/// only if the release says so.
#[test]
fn a_vouched_share_has_no_hash() {
    for is_block in [false, true] {
        let mut world = World::new();
        let share = world.child_of(&world.genesis_id(), miner(1), START + 10);
        let checked = check(&world, &share, vouch_for(&share, is_block)).unwrap();
        assert_eq!(checked.work(), Work::Vouched { is_block });
        let stored = world.store.insert(checked);
        assert_eq!(stored.pow_hash(), None);
        assert_eq!(stored.is_block_by_work(), is_block);
        let bytes = borsh::to_vec(&stored.record().unwrap()).unwrap();
        assert_eq!(bytes[..2], [0xFF, u8::from(is_block)]);
        let record = ShareRecord::try_from_slice(&bytes).unwrap();
        assert_eq!(Some(&record), stored.record().as_ref());
        assert_eq!(record.work.is_block(&record.share), is_block);
    }
}

/// The record of a share with a hash is what older releases wrote.
#[test]
fn a_record_with_a_hash_is_written_as_before() {
    let mut world = World::new();
    let share = world.child_of(&world.genesis_id(), miner(1), START + 10);
    let id = world.add(&share);
    let stored = world.store.get(&id).unwrap();
    let bytes = borsh::to_vec(&stored.record().unwrap()).unwrap();
    let before = borsh::to_vec(&(
        share,
        *stored.pow_hash().unwrap(),
        stored.cumulative_difficulty(),
        stored.arrival(),
    ))
    .unwrap();
    assert_eq!(bytes, before);
    let record = ShareRecord::try_from_slice(&bytes).unwrap();
    assert_eq!(Some(record), stored.record());
}
