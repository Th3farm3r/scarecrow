//! The proof-of-work workers: every job comes back with its ticket, and a
//! cancelled job comes back with no result.

mod common;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use common::fake_pow::hash_of_quality;
use common::{ALICE, SlowPow, TestClock, local_config, make_block, start_node, wait_until};
use sc_net::CATCHING_UP_AFTER_SECS;
use sc_net::verify::{
    MAX_CATCH_UP_WORKERS, MAX_DEFAULT_WORKERS, PowPool, catch_up_workers, default_workers,
};
use sc_primitives::constants::GENESIS_TIMESTAMP;
use sc_primitives::{Hash256, ShareHeader};
use sc_sharechain::PowJob;
use tokio::sync::mpsc;

fn header(nonce: u64) -> ShareHeader {
    let mut header = sc_chain::genesis::genesis_share().header;
    header.nonce = nonce;
    header
}

fn workers(
    count: usize,
    delay: Duration,
) -> (PowPool, mpsc::UnboundedReceiver<sc_net::verify::PowDone>) {
    let (done, results) = mpsc::unbounded_channel();
    (
        PowPool::start(count, SlowPow::factory(delay), done).unwrap(),
        results,
    )
}

#[test]
fn every_job_comes_back_with_its_ticket_and_its_hash() {
    let (pool, mut results) = workers(3, Duration::ZERO);
    assert_eq!(pool.workers(), 3);
    for ticket in 1..=20u64 {
        pool.submit(ticket, PowJob::for_header(&header(ticket), Hash256::ZERO));
    }
    let mut seen = BTreeSet::new();
    for _ in 0..20 {
        let done = results.blocking_recv().unwrap();
        let computed = done.result.unwrap().unwrap();
        // The stand-in's hash has the quality of the nonce, which is the
        // ticket here.
        assert_eq!(*computed.hash(), hash_of_quality(done.ticket));
        seen.insert(done.ticket);
    }
    assert_eq!(seen, (1..=20).collect());
}

#[test]
fn a_cancelled_job_comes_back_with_no_result() {
    // The first job holds the one worker while two others are cancelled.
    let (pool, mut results) = workers(1, Duration::from_millis(200));
    for ticket in 1..=5u64 {
        pool.submit(ticket, PowJob::for_header(&header(ticket), Hash256::ZERO));
    }
    pool.cancel([3, 4]);
    let mut cancelled = Vec::new();
    for _ in 0..5 {
        let done = results.blocking_recv().unwrap();
        if done.result.is_none() {
            cancelled.push(done.ticket);
        }
    }
    cancelled.sort();
    assert_eq!(cancelled, vec![3, 4]);
}

#[test]
fn the_default_is_half_the_cores_from_one_to_four() {
    assert!((1..=MAX_DEFAULT_WORKERS).contains(&default_workers()));
}

#[test]
fn catching_up_uses_every_core_but_one_from_one_to_sixteen() {
    assert!((1..=MAX_CATCH_UP_WORKERS).contains(&catch_up_workers()));
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    assert!(catch_up_workers() < cores.max(2));
}

/// How long `count` jobs of 200 ms take on the pool.
fn time_jobs(
    pool: &PowPool,
    results: &mut mpsc::UnboundedReceiver<sc_net::verify::PowDone>,
    first: u64,
    count: u64,
) -> Duration {
    let began = Instant::now();
    for ticket in first..first + count {
        pool.submit(ticket, PowJob::for_header(&header(ticket), Hash256::ZERO));
    }
    for _ in 0..count {
        assert!(results.blocking_recv().unwrap().result.is_some());
    }
    began.elapsed()
}

#[test]
fn the_extra_workers_check_only_while_they_may() {
    let (done, mut results) = mpsc::unbounded_channel();
    let pool = PowPool::start_with_extra(1, 2, SlowPow::factory(Duration::from_millis(200)), done)
        .unwrap();
    assert_eq!(pool.workers(), 3);
    assert_eq!(pool.working(), 1);
    // Shut: three jobs one after another.
    let shut = time_jobs(&pool, &mut results, 1, 3);
    assert!(shut >= Duration::from_millis(590), "{shut:?}");
    // Open: three at once.
    pool.open_extra(true);
    assert_eq!(pool.working(), 3);
    let open = time_jobs(&pool, &mut results, 10, 3);
    assert!(open < Duration::from_millis(450), "{open:?}");
    // Shut again: the extra ones take nothing more.
    pool.open_extra(false);
    assert_eq!(pool.working(), 1);
    let again = time_jobs(&pool, &mut results, 20, 3);
    assert!(again >= Duration::from_millis(590), "{again:?}");
}

/// On a busy computer the extra workers hardly get a turn. Here they need 3
/// seconds for a hash, and the normal worker 10 ms.
#[test]
fn a_normal_worker_takes_over_what_an_extra_one_holds_too_long() {
    let (slow, quick) = (
        SlowPow::factory(Duration::from_secs(3)),
        SlowPow::factory(Duration::from_millis(10)),
    );
    let by_thread: sc_net::PowFactory = std::sync::Arc::new(move || {
        let normal = std::thread::current().name() == Some("scarecrow-pow-0");
        if normal { quick() } else { slow() }
    });
    let (done, mut results) = mpsc::unbounded_channel();
    let pool = PowPool::start_with_extra(1, 4, by_thread, done).unwrap();
    pool.open_extra(true);
    let took = time_jobs(&pool, &mut results, 1, 20);
    assert!(took < Duration::from_millis(1_500), "{took:?}");
    // The extra workers finish the same hashes later. Nobody hears of them
    // twice.
    std::thread::sleep(Duration::from_millis(3_500));
    assert!(results.try_recv().is_err());
    // And they work on.
    let took = time_jobs(&pool, &mut results, 100, 5);
    assert!(took < Duration::from_millis(1_500), "{took:?}");
}

/// A single job goes to a normal worker that waits, never to an extra one.
#[test]
fn a_single_job_goes_to_a_normal_worker() {
    let (done, mut results) = mpsc::unbounded_channel();
    let names = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = std::sync::Arc::clone(&names);
    let quick = SlowPow::factory(Duration::ZERO);
    struct Named(
        Box<dyn sc_pow::ProofOfWork>,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    );
    impl sc_pow::ProofOfWork for Named {
        fn pow_hash(
            &mut self,
            key: &Hash256,
            header: &ShareHeader,
        ) -> Result<Hash256, sc_pow::randomx::RandomxError> {
            let name = std::thread::current().name().unwrap_or_default().to_owned();
            self.1.lock().unwrap().push(name);
            self.0.pow_hash(key, header)
        }
    }
    let factory: sc_net::PowFactory =
        std::sync::Arc::new(move || Box::new(Named(quick(), std::sync::Arc::clone(&seen))));
    let pool = PowPool::start_with_extra(1, 3, factory, done).unwrap();
    pool.open_extra(true);
    std::thread::sleep(Duration::from_millis(200));
    for ticket in 1..=30 {
        time_jobs(&pool, &mut results, ticket, 1);
        // Until the normal worker waits again.
        std::thread::sleep(Duration::from_millis(5));
    }
    let names = names.lock().unwrap();
    assert!(
        names.iter().all(|name| name == "scarecrow-pow-0"),
        "{names:?}"
    );
}

#[test]
fn a_node_catches_up_by_its_own_newest_block_and_a_miner_takes_the_cores_back() {
    // The genesis block is two hours old: the node catches up.
    let clock = TestClock::at(GENESIS_TIMESTAMP + 2 * CATCHING_UP_AFTER_SECS);
    let mut config = local_config(Vec::new());
    config.pow_workers = 1;
    config.catch_up_workers = 3;
    let node = start_node(config, &clock);
    let workers = || node.call(|node| node.pow_workers()).unwrap();
    assert!(node.call(|node| node.catches_up()).unwrap());
    wait_until(10, "three check while it catches up", || workers() == 3);
    // A miner that starts takes them back at once.
    node.call(|node| node.set_miner_running(true)).unwrap();
    assert_eq!(workers(), 1);
    node.call(|node| node.set_miner_running(false)).unwrap();
    assert_eq!(workers(), 3);
    // A block of now: the node no longer catches up, whatever peers say.
    let now = GENESIS_TIMESTAMP + 2 * CATCHING_UP_AFTER_SECS;
    node.call(move |node| {
        let block = make_block(node, *ALICE, now);
        node.submit_block(block).expect("a block of now is taken");
    })
    .unwrap();
    wait_until(10, "it is caught up once the block is taken", || {
        !node.call(|node| node.catches_up()).unwrap()
    });
    wait_until(10, "one checks once it is caught up", || workers() == 1);
}
