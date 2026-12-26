//! Compares the speed of RandomX v1 and v2 on this machine: light mode, in
//! which nodes check, and fast mode, in which miners search. For the
//! evaluation only.
//!
//! `speed [threads in fast mode]`

#![allow(clippy::float_arithmetic)] // Only figures to print.

use std::sync::Arc;
use std::time::Instant;

use sc_pow::randomx::{Cache, Dataset, FastVm, LightVm, Version};

const VERSIONS: [Version; 2] = [Version::V1, Version::V2];

/// Milliseconds a hash, over all threads.
fn run(threads: usize, each: u64, hash: impl Fn() -> Box<dyn FnMut(&[u8]) + Send>) -> f64 {
    let machines: Vec<_> = (0..threads).map(|_| hash()).collect();
    let started = Instant::now();
    std::thread::scope(|scope| {
        for (thread, mut machine) in machines.into_iter().enumerate() {
            scope.spawn(move || {
                for number in 0..each {
                    machine(&[number.to_le_bytes(), (thread as u64).to_le_bytes()].concat());
                }
            });
        }
    });
    started.elapsed().as_secs_f64() * 1e3 / (threads as u64 * each) as f64
}

fn main() {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = std::env::args()
        .nth(1)
        .and_then(|text| text.parse().ok())
        .unwrap_or(cores);
    let started = Instant::now();
    let cache = Arc::new(Cache::new(b"speed").unwrap());
    println!(
        "{cores} cores, cache in {:.2} s",
        started.elapsed().as_secs_f64()
    );
    for round in 1..=3 {
        for version in VERSIONS {
            for threads in [1, cores.div_ceil(2)] {
                let ms = run(threads, 300, || {
                    let mut machine = LightVm::of_version(Arc::clone(&cache), version).unwrap();
                    Box::new(move |input| {
                        machine.hash(input);
                    })
                });
                println!("light {version:?} round {round}, {threads} threads: {ms:.2} ms a hash");
            }
        }
    }
    let started = Instant::now();
    let dataset = Arc::new(Dataset::new(&cache, cores).unwrap());
    println!("dataset in {:.1} s", started.elapsed().as_secs_f64());
    for round in 1..=3 {
        for version in VERSIONS {
            let ms = run(threads, 3_000, || {
                let mut machine = FastVm::of_version(Arc::clone(&dataset), version).unwrap();
                Box::new(move |input| {
                    machine.hash(input);
                })
            });
            println!(
                "fast {version:?} round {round}, {threads} threads: {:.0} H/s",
                1e3 / ms
            );
        }
    }
}
