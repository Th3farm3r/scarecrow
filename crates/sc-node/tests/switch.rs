//! How soon a miner leaves work that is out of date (DECISIONS.md, Q180).
//! Its machines are stand-ins as slow as a slow processor's threads.

#[path = "../../sc-net/tests/common/mod.rs"]
mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{ALICE, BOB, Net, address, make_share, wait_until};
use sc_node::miner::{Machine, Miner};
use sc_node::mining::{self, MiningStats};
use sc_primitives::{Hash256, ShareHeader};

/// What the machines of a miner were given.
type Tried = Arc<Mutex<Vec<ShareHeader>>>;

/// Takes a while for each hash, notes the header, and never finds anything,
/// but with the nonce `finds`.
struct Slow {
    takes: Duration,
    tried: Tried,
    finds: Option<u64>,
}

impl Machine for Slow {
    fn hash(&mut self, input: &[u8]) -> [u8; 32] {
        std::thread::sleep(self.takes);
        let header: ShareHeader = sc_primitives::decode(input).unwrap();
        let hash = if self.finds == Some(header.nonce) {
            [0; 32]
        } else {
            [0xff; 32]
        };
        self.tried.lock().unwrap().push(header);
        hash
    }
}

/// Stops a miner when dropped, so that a test that fails ends.
struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn slow_miner(threads: usize, takes: u64, finds: Option<u64>) -> (Miner, Tried) {
    let tried = Tried::default();
    let seen = Arc::clone(&tried);
    let make = move |_: &Hash256, threads| {
        let machine = |_| {
            Box::new(Slow {
                takes: Duration::from_millis(takes),
                tried: Arc::clone(&seen),
                finds,
            }) as Box<dyn Machine>
        };
        Ok((0..threads).map(machine).collect())
    };
    let mut miner = Miner::with_machines(threads, Box::new(make)).unwrap();
    miner.prepare(&Hash256([0; 32])).unwrap();
    (miner, tried)
}

fn header() -> ShareHeader {
    let net = Net::start(1);
    let now = common::TestClock::new();
    let now = sc_net::Clock::now(now.as_ref()) + 10;
    net.call(0, move |node| make_share(node, address(1), now))
        .header
}

/// Each thread needs 20 ms for a hash, so 256 of them took it 5 seconds.
#[test]
fn a_slow_miner_leaves_an_old_parent_in_time() {
    let net = Net::start(1);
    net.mine_blocks(0, *ALICE, 1, &[0]);
    let (miner, tried) = slow_miner(2, 20, None);
    let (node, stop, stats) = (
        net.node(0).client(),
        AtomicBool::new(false),
        MiningStats::default(),
    );
    std::thread::scope(|scope| {
        let on = Stop(&stop);
        let clock = net.clock.clone();
        let mining = scope
            .spawn(|| mining::run_with(&node, *ALICE, miner, clock, true, &stop, &stats).unwrap());
        for _ in 0..5 {
            let parent = net.best_share(0);
            let works_on = |parent| {
                let tried = tried.lock().unwrap();
                tried.last().is_some_and(|last| last.prev_share == parent)
            };
            wait_until(5, "it works on the newest share", || works_on(parent));
            let new = net.mine(0, *BOB).id;
            let came = Instant::now();
            wait_until(5, "it works on the new one", || works_on(new));
            let took = came.elapsed();
            assert!(took < Duration::from_millis(700), "{took:?}");
        }
        let stopped = Instant::now();
        drop(on);
        mining.join().unwrap();
        assert!(stopped.elapsed() < Duration::from_millis(700));
    });
    let tried = tried.lock().unwrap().len() as u64;
    assert_eq!(stats.hashes.load(Ordering::Relaxed), tried);
}

/// The threads share the nonces out without a gap, and count every hash.
#[test]
fn a_search_tries_each_nonce_once_until_it_is_told_to_stop() {
    let (mut miner, tried) = slow_miner(3, 2, None);
    let (mut looks, mut counted) = (0, 0);
    let ended = miner
        .search_while(&header(), Duration::from_millis(50), |hashes| {
            looks += 1;
            counted += hashes;
            Ok::<_, ()>(looks < 4)
        })
        .unwrap();
    assert_eq!((looks, ended.found), (4, None));
    let mut nonces: Vec<u64> = tried.lock().unwrap().iter().map(|h| h.nonce).collect();
    assert_eq!(counted + ended.hashes, nonces.len() as u64);
    for thread in 0..3 {
        let own: Vec<u64> = nonces.iter().copied().filter(|n| n % 3 == thread).collect();
        let expected: Vec<u64> = (0..own.len() as u64).map(|n| thread + 3 * n).collect();
        assert_eq!(own, expected, "thread {thread}");
    }
    nonces.dedup();
    assert!(nonces.len() > 30, "{}", nonces.len());
}

#[test]
fn a_search_ends_with_what_it_finds_or_with_an_error_of_the_look() {
    let (mut miner, _) = slow_miner(3, 2, Some(20));
    let started = Instant::now();
    let ended = miner
        .search_while(&header(), Duration::from_secs(30), |_| Ok::<_, ()>(true))
        .unwrap();
    assert_eq!(ended.found, Some((20, Hash256([0; 32]))));
    // It doesn't wait for the next look.
    assert!(started.elapsed() < Duration::from_secs(10));

    let (mut miner, _) = slow_miner(3, 2, None);
    let ended = miner.search_while(&header(), Duration::from_millis(10), |_| Err("gone"));
    assert_eq!(ended, Err("gone"));
}
