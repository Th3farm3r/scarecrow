//! What a chain decides, as one number, to hold two versions against each
//! other (to-designer/0185, test 1). By hand, with the same settings on both:
//!
//! `DIGEST_DIR=<new folder> DIGEST_DAYS=90 cargo test --release -p sc-chain
//! --test digest -- --ignored --nocapture`
//!
//! The chain is made up, with forks, lost blocks, uncles and pruning. With
//! `LIVE=<a copy of a data directory>` it is that one, added again share by
//! share in the order it came, with the hashes that are stored.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use common::sim::Sim;
use common::{alice, bob, carol};
use sc_chain::chain::OLD_AFTER_SECS;
use sc_chain::{Chain, NativeRuntime, Storage};
use sc_pow::ProofOfWork;
use sc_pow::randomx::RandomxError;
use sc_primitives::{Hash256, RuleHeights, Share, ShareHeader};
use sc_sharechain::{ShareRecord, payout_window_weights};

/// A number that depends on everything put in, in order.
struct Digest(Hash256);

impl Digest {
    fn add(&mut self, bytes: &[u8]) {
        let mut all = self.0.0.to_vec();
        all.extend_from_slice(bytes);
        self.0 = sc_crypto::sha3_256(&all);
    }
}

fn state(digest: &mut Digest, chain: &Chain, is_block: bool) {
    digest.add(&chain.best_share().id().0);
    digest.add(&chain.best_block().id().0);
    digest.add(&(chain.shares().len() as u64).to_be_bytes());
    if is_block {
        let header = &chain.best_block().block().share_header;
        if header.share_height > 0 {
            let weights = payout_window_weights(chain.shares(), header).unwrap();
            digest.add(format!("{weights:?}").as_bytes());
        }
        digest.add(&(chain.blocks().len() as u64).to_be_bytes());
    }
}

/// Every share that is left, whatever order it is given in.
fn everything(digest: &mut Digest, chain: &Chain) {
    let mut all: Vec<(u64, Vec<u8>, Hash256)> = chain
        .shares()
        .iter()
        .map(|share| {
            let record = borsh::to_vec(&share.record().unwrap()).unwrap();
            (share.arrival(), record, *share.newest_block())
        })
        .collect();
    all.sort();
    for (_, record, newest) in all {
        digest.add(&record);
        digest.add(&newest.0);
    }
    for block in chain.blocks().iter() {
        digest.add(&block.id().0);
    }
}

/// The hashes that are stored.
struct Stored(BTreeMap<Hash256, Hash256>);

impl ProofOfWork for Stored {
    fn pow_hash(&mut self, _: &Hash256, header: &ShareHeader) -> Result<Hash256, RandomxError> {
        Ok(self.0[&sc_crypto::share_id(header)])
    }
}

fn again(dir: PathBuf, live: PathBuf) {
    let real = Chain::open(Box::new(NativeRuntime), &live).unwrap();
    let mut records: Vec<ShareRecord> = real
        .shares()
        .iter()
        .map(|share| share.record().unwrap())
        .collect();
    records.sort_by_key(|record| record.arrival);
    let mut pow = Stored(
        real.shares()
            .iter()
            .map(|share| (*share.id(), *share.pow_hash().expect("it was hashed")))
            .collect(),
    );
    let mut chain = Chain::open(Box::new(NativeRuntime), &dir).unwrap();
    let mut digest = Digest(Hash256::ZERO);
    let (mut shares, mut blocks) = (0u64, 0u64);
    let started = Instant::now();
    for record in records {
        let id = sc_crypto::share_id(&record.share.header);
        let now = record.share.header.timestamp + 2 * OLD_AFTER_SECS;
        let block = real.blocks().get(&id);
        match block {
            Some(block) => chain.add_block(block.block(), now, &mut pow).unwrap(),
            None => chain.add_share(&record.share, now, &mut pow).unwrap(),
        };
        shares += 1;
        blocks += u64::from(block.is_some());
        state(&mut digest, &chain, block.is_some());
    }
    chain.storage().write_out().unwrap();
    everything(&mut digest, &chain);
    println!(
        "live: {shares} shares, {blocks} blocks, {} shares left, {:.1} s: {}",
        chain.shares().len() - 1,
        started.elapsed().as_secs_f64(),
        digest.0
    );
}

/// Numbers that are the same in every run.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % limit
    }
}

fn made_up(dir: PathBuf, days: u64) {
    let heights = RuleHeights {
        deep_uncles: Some(40_000),
    };
    let storage = Storage::open(&dir).unwrap();
    let chain = Chain::with_rule_heights(Box::new(NativeRuntime), storage, heights).unwrap();
    let mut sim = Sim::with_chain(chain);
    sim.age = 2 * OLD_AFTER_SECS;
    let mut digest = Digest(Hash256::ZERO);
    let mut numbers = Numbers(7);
    let began = sim.now();
    let started = Instant::now();
    let (mut shares, mut lost) = (0u64, 0u64);
    let mut next = 1;
    let miners = [alice().address, bob().address, carol().address];
    while sim.now() < began + days * 86_400 {
        let miner = miners[usize::try_from(numbers.below(3)).unwrap()];
        let tip = sim.best_share();
        let add = |sim: &mut Sim, share: &Share| sim.add_share(share).unwrap();
        let mut is_block = false;
        match numbers.below(40) {
            // A share on one a few below the tip: an uncle, or nobody's.
            0..=9 => {
                let back = usize::try_from(numbers.below(5)).unwrap();
                let on = sim.chain.shares().chain_from(&tip).nth(back);
                let parent = on.map_or(tip, |share| *share.id());
                let block = *sim.chain.shares().get(&parent).unwrap().newest_block();
                if sim.chain.blocks().get(&block).is_some() {
                    let share = sim.make_share(&parent, &block, miner);
                    add(&mut sim, &share);
                }
            }
            // A block that beats a branch of a few shares.
            10 => {
                let back = usize::try_from(1 + numbers.below(12)).unwrap();
                let on = sim.chain.shares().chain_from(&tip).nth(back);
                let parent = on.map_or(tip, |share| *share.id());
                let block = *sim.chain.shares().get(&parent).unwrap().newest_block();
                if block == sim.best_block() {
                    let block = sim.make_block(&parent, &block, miner, Vec::new());
                    sim.add_block(&block).unwrap();
                    sim.work_since_block = 0;
                    (is_block, lost) = (true, lost + 1);
                }
            }
            _ => is_block = sim.mine(miner, Vec::new()).is_block,
        }
        shares += 1;
        state(&mut digest, &sim.chain, is_block);
        if sim.now() >= began + next * 10 * 86_400 {
            println!(
                "day {}: {} steps, {} blocks, {lost} beat a branch, {} shares left, {:.0} s: {}",
                next * 10,
                shares,
                sim.best_height(),
                sim.chain.shares().len() - 1,
                started.elapsed().as_secs_f64(),
                digest.0
            );
            next += 1;
        }
    }
    sim.chain.storage().write_out().unwrap();
    everything(&mut digest, &sim.chain);
    println!(
        "made up: {shares} steps, {} blocks, {lost} beat a branch, {} shares left, {:.0} s: {}",
        sim.best_height(),
        sim.chain.shares().len() - 1,
        started.elapsed().as_secs_f64(),
        digest.0
    );
}

#[test]
#[ignore = "by hand: takes minutes, and says something only beside another version"]
fn digest() {
    let env = |name: &str| std::env::var(name).ok();
    let dir = PathBuf::from(env("DIGEST_DIR").expect("DIGEST_DIR names a new folder"));
    assert!(!dir.exists(), "DIGEST_DIR must be new");
    match env("LIVE") {
        Some(live) => again(dir, PathBuf::from(live)),
        None => made_up(
            dir,
            env("DIGEST_DAYS").map_or(10, |days| days.parse().unwrap()),
        ),
    }
}
