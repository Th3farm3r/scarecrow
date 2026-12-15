//! The proof-of-work workers: every job comes back with its ticket, and a
//! cancelled job comes back with no result.

mod common;

use std::collections::BTreeSet;
use std::time::Duration;

use common::SlowPow;
use common::fake_pow::hash_of_quality;
use sc_net::verify::{MAX_DEFAULT_WORKERS, PowPool, default_workers};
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
