//! How long a chain takes to make and to store, with the stand-in for
//! RandomX, so that systems can be compared. By hand:
//!
//! `cargo test -p sc-chain --test speed -- --ignored --nocapture --test-threads 1`

mod common;

use std::time::{Duration, Instant};

use common::scratch::ScratchDir;
use common::sim::Sim;
use common::{alice, bob, carol};
use sc_chain::chain::OLD_AFTER_SECS;
use sc_chain::{Chain, NativeRuntime};

/// About nine days of blocks: longer than rewards are locked, and the length
/// of the chains the apps' tests begin with.
const BLOCKS: usize = 6_450;
/// A line is printed after this many.
const STEP: usize = 1_075;
/// A chain that takes longer than this is given up.
const PATIENCE: Duration = Duration::from_secs(600);

/// Makes a chain whose every share is a block, two minutes apart.
fn chain_of_blocks(name: &str, chain: Chain, age: u64) {
    let mut sim = Sim::with_chain(chain);
    sim.age = age;
    let miners = [alice().address, bob().address, carol().address];
    let started = Instant::now();
    let (mut making, mut adding) = (Duration::ZERO, Duration::ZERO);
    for number in 1..=BLOCKS {
        // The block's own work moves the clock on by 10 seconds.
        sim.wait(110);
        let (share, parent) = (sim.best_share(), sim.best_block());
        let begun = Instant::now();
        let block = sim.make_block(&share, &parent, miners[number % 3], Vec::new());
        let made = Instant::now();
        sim.add_block(&block).unwrap();
        adding += made.elapsed();
        making += made - begun;
        if number % STEP == 0 {
            println!(
                "{name}: {number} blocks, the last {STEP}: {} ms to make, {} ms to add",
                making.as_millis(),
                adding.as_millis()
            );
            (making, adding) = (Duration::ZERO, Duration::ZERO);
            if started.elapsed() > PATIENCE {
                println!("{name}: given up");
                return;
            }
        }
    }
    println!("{name}: {} ms", started.elapsed().as_millis());
}

fn on_disk(name: &str, age: u64) {
    let folder = ScratchDir::new("speed");
    let chain = Chain::open(Box::new(NativeRuntime), folder.path()).unwrap();
    chain_of_blocks(name, chain, age);
}

#[test]
#[ignore = "a measurement"]
fn a_one_chain_in_memory() {
    chain_of_blocks("in memory", Chain::new(Box::new(NativeRuntime)), 0);
}

#[test]
#[ignore = "a measurement"]
fn b_one_chain_on_disk() {
    on_disk("on disk", 0);
}

#[test]
#[ignore = "a measurement"]
fn c_three_chains_on_disk_at_once() {
    std::thread::scope(|scope| {
        for name in ["first of three", "second of three", "third of three"] {
            scope.spawn(move || on_disk(name, 0));
        }
    });
}

/// As a node writes that catches up with the network: every block is old.
#[test]
#[ignore = "a measurement"]
fn d_one_chain_on_disk_catching_up() {
    on_disk("catching up", 2 * OLD_AFTER_SECS);
}

#[test]
#[ignore = "a measurement"]
fn e_three_chains_on_disk_at_once_catching_up() {
    std::thread::scope(|scope| {
        for name in [
            "first catching up",
            "second catching up",
            "third catching up",
        ] {
            scope.spawn(move || on_disk(name, 2 * OLD_AFTER_SECS));
        }
    });
}
