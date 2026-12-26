//! What uncles across a lost block cost a node: memory, disk, pruning and the
//! first sync, on a chain built again under the rules asked for. By hand:
//!
//! `REPLAY=<a data directory> DEEP_FROM=<height> cargo test -p sc-net --test
//! replay -- --ignored --nocapture`
//!
//! The chain is built share by share as it is in that directory: the same
//! miners, times, forks and blocks. Its hashes come from the stand-in for
//! RandomX, because every share of another version needs another one. Each
//! check of the first sync takes the time of a real hash. Without `REPLAY`,
//! the chain is made up: every fourth block beats a branch of three shares.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use common::fake_pow::FakePow;
use common::{ALICE, BOB, Builder, CAROL, Net, TestClock, deep_uncles_from, local_config};
use sc_chain::{Chain, NativeRuntime};
use sc_pow::ProofOfWork;
use sc_pow::randomx::RandomxError;
use sc_pow::verifier::{SharedCaches, Verifier};
use sc_primitives::constants::PAYOUT_WINDOW_SHARES;
use sc_primitives::{Hash256, RuleHeights, ShareHeader};
use sc_sharechain::{Retention, StoredShare, miner_weights};

/// Takes the time of a real hash, and gives the stand-in's.
struct RealTime {
    real: Box<dyn ProofOfWork>,
    stand_in: FakePow,
}

impl ProofOfWork for RealTime {
    fn pow_hash(&mut self, key: &Hash256, header: &ShareHeader) -> Result<Hash256, RandomxError> {
        self.real.pow_hash(key, header)?;
        self.stand_in.pow_hash(key, header)
    }
}

/// The memory this process holds, in kilobytes, on Linux.
fn memory() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|line| line.starts_with("VmRSS"));
    line.and_then(|line| line.split_whitespace().nth(1)?.parse().ok())
        .unwrap_or(0)
}

fn rebuild(from: &Path, builder: &mut Builder) {
    let real = Chain::open(Box::new(NativeRuntime), from).expect("the chain to replay opens");
    let mut shares: Vec<&StoredShare> = real.shares().iter().collect();
    shares.sort_by_key(|share| share.arrival());
    let genesis = *real.shares().genesis_id();
    let mut ids = BTreeMap::from([(genesis, genesis)]);
    for share in shares {
        let header = share.header();
        // Ten seconds are added to it.
        builder.now = header.timestamp - 10;
        let parent = ids[&header.prev_share];
        let id = builder.add(&parent, header.miner, share.is_block_by_work());
        ids.insert(*share.id(), id);
    }
}

fn make_up(builder: &mut Builder, blocks: u64) {
    for _ in 0..blocks / 4 {
        builder.extend(*ALICE, 2, 11);
        builder.lose_a_block(*CAROL, *BOB);
    }
}

#[test]
#[ignore = "run by hand"]
fn what_the_rule_costs() {
    let env = |name: &str| std::env::var(name).ok();
    let heights = env("DEEP_FROM").map_or(RuleHeights::default(), |from| {
        deep_uncles_from(from.parse().unwrap())
    });
    let dir = std::env::temp_dir().join(format!("scarecrow-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut builder = Builder::open(&dir, heights);
    let started = Instant::now();
    match env("REPLAY") {
        Some(from) => rebuild(&PathBuf::from(from), &mut builder),
        None => make_up(&mut builder, 1_200),
    }
    println!("built in {:.1} s", started.elapsed().as_secs_f64());
    let now = builder.now;
    drop(builder);
    let disk = std::fs::metadata(dir.join("chain.redb")).unwrap().len();

    let before = memory();
    let builder = Builder::open(&dir, heights);
    let held = memory() - before;
    let shares = builder.chain.shares();
    let best = builder.best_share();
    let (mut on_chain, mut uncles) = (0u64, 0);
    for share in shares.chain_from(&best) {
        on_chain += 1;
        uncles += share.header().uncles.ids().len();
    }
    println!(
        "{} shares, {on_chain} on the best chain with {uncles} uncles, {} blocks",
        shares.len(),
        builder.chain.blocks().len()
    );
    println!("memory to load it {held} KB, on disk {} KB", disk / 1024);
    let started = Instant::now();
    let weights = miner_weights(shares, &best, PAYOUT_WINDOW_SHARES).unwrap();
    println!(
        "weights in {:.2} ms, {:.3}% burned",
        started.elapsed().as_secs_f64() * 1e3,
        100.0 * weights.burned as f64 / weights.total().unwrap() as f64
    );

    // Pruning, as if a day were 7: everything older than a day before the end
    // is decided on at once, and then what two more minutes make old.
    let mut store = shares.clone();
    let mut retention = Retention::new(&store);
    let mut cutoff = now - 86_400;
    let plan = retention.plan(&store, &best, cutoff);
    let kept = plan.keep.len();
    retention.apply(&mut store, &plan);
    let (mut longest, mut all, mut removed) = (0.0f64, 0.0, plan.remove.len());
    for _ in 0..600 {
        cutoff += 120;
        let started = Instant::now();
        let plan = retention.plan(&store, &best, cutoff);
        let took = started.elapsed().as_secs_f64() * 1e6;
        (longest, all) = (longest.max(took), all + took);
        removed += plan.remove.len();
        retention.apply(&mut store, &plan);
    }
    println!(
        "a pass of pruning: {:.0} µs, at most {longest:.0}; {kept} kept by the first, {removed} removed in all",
        all / 600.0
    );
    drop(builder);

    let mut net = Net::start_at(0, TestClock::at(now));
    let config = |net: &Net, seeds: &[usize], data_dir| {
        let mut config = local_config(seeds.iter().map(|seed| net.address_of(*seed)).collect());
        config.tick = std::time::Duration::from_secs(1);
        config.catch_up_workers = 4;
        config.rule_heights = heights;
        config.data_dir = data_dir;
        config
    };
    let seed = net.add_node_with(config(&net, &[], Some(dir.clone())));
    let caches = SharedCaches::new();
    let v2 = env("RX2").is_some();
    let pow = Arc::new(move || {
        let verifier = Verifier::sharing(caches.clone());
        Box::new(RealTime {
            real: Box::new(if v2 {
                verifier.with_version_2()
            } else {
                verifier
            }),
            stand_in: FakePow::new(),
        }) as Box<dyn ProofOfWork>
    });
    let fresh = config(&net, &[seed], Some(dir.join("fresh")));
    let started = Instant::now();
    let fresh = net.add_node_with_pow(fresh, pow);
    net.wait_agree(&[seed, fresh], 1_800);
    let stats = net.call(fresh, |node| node.stats());
    println!(
        "first sync {:.1} s, {} hashes, {} requests, {} items",
        started.elapsed().as_secs_f64(),
        stats.pow_checks,
        stats.requests_sent,
        stats.items_received
    );
    drop(net);
    std::fs::remove_dir_all(&dir).unwrap();
}
