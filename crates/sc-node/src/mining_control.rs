//! Turns the miner on and off while the node runs.
//!
//! [`MiningControl`] holds at most one miner. The `--mine` option and the
//! RPC's `start_mining` and `stop_mining` all go through it.
//!
//! A miner notices that it must stop between two batches of hashes, or once
//! a dataset it is building is complete. Nobody waits for that: it finishes
//! on its own thread, and a miner started meanwhile waits there until the old
//! one has released its memory. So two miners never hold 2 GB each.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use sc_net::{Clock, NodeClient};
use sc_primitives::Address;

use crate::mining::{self, MiningError, MiningStats};

/// Mines until the flag is set: [`mining::run`], or a stand-in in tests.
type Mine =
    dyn Fn(Address, usize, &AtomicBool, &MiningStats) -> Result<(), MiningError> + Send + Sync;

/// A miner that runs.
#[derive(Clone)]
pub struct MiningInfo {
    /// The address that receives the rewards.
    pub address: Address,
    /// The miner's threads.
    pub threads: usize,
    /// What the miner has done since it started.
    pub stats: Arc<MiningStats>,
}

/// What the miner is doing.
#[derive(Clone, Default)]
pub struct MiningState {
    /// The miner, if one runs.
    pub running: Option<MiningInfo>,
    /// Why the last miner ended, if it did so by itself.
    pub error: Option<String>,
}

/// The last miner that was started.
struct Session {
    info: MiningInfo,
    stop: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    thread: JoinHandle<()>,
}

impl Session {
    fn was_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// The switch of the node's miner. Clones share one miner.
#[derive(Clone)]
pub struct MiningControl {
    mine: Arc<Mine>,
    last: Arc<Mutex<Option<Session>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MiningControl {
    /// A switch for mining on `node`. The miner is off. When on, it works
    /// only with the network, unless `alone`: see [`crate::mining_gate`].
    pub fn new(node: NodeClient, clock: Arc<dyn Clock>, alone: bool) -> MiningControl {
        MiningControl::with_miner(move |address, threads, stop, stats| {
            mining::run(
                &node,
                address,
                threads,
                Arc::clone(&clock),
                alone,
                stop,
                stats,
            )
        })
    }

    /// A switch for a miner of the caller's own, which must return soon after
    /// the flag is set.
    pub fn with_miner(
        mine: impl Fn(Address, usize, &AtomicBool, &MiningStats) -> Result<(), MiningError>
        + Send
        + Sync
        + 'static,
    ) -> MiningControl {
        MiningControl {
            mine: Arc::new(mine),
            last: Arc::new(Mutex::new(None)),
        }
    }

    /// Starts mining for `address` with `threads` threads. A miner that runs
    /// with the same settings is left alone; one with others is replaced.
    pub fn start(&self, address: Address, threads: usize) -> std::io::Result<()> {
        let mut last = lock(&self.last);
        if let Some(session) = last.as_ref() {
            let same = session.info.address == address && session.info.threads == threads;
            if same && !session.was_stopped() && !session.thread.is_finished() {
                return Ok(());
            }
            session.stop.store(true, Ordering::Relaxed);
        }

        let info = MiningInfo {
            address,
            threads,
            stats: Arc::new(MiningStats::default()),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let before = last.take();
        let thread = std::thread::Builder::new()
            .name("scarecrow-miner".to_string())
            .spawn({
                let (mine, stats) = (Arc::clone(&self.mine), Arc::clone(&info.stats));
                let (stop, error) = (Arc::clone(&stop), Arc::clone(&error));
                move || {
                    if let Some(before) = before {
                        // A miner that panicked has nothing to release.
                        let _ = before.thread.join();
                    }
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Err(reason) = mine(address, threads, &stop, &stats) {
                        tracing::error!("the miner stopped: {reason}");
                        *lock(&error) = Some(reason.to_string());
                    }
                }
            })?;
        tracing::info!(
            "mining with {threads} thread{}",
            if threads == 1 { "" } else { "s" }
        );
        *last = Some(Session {
            info,
            stop,
            error,
            thread,
        });
        Ok(())
    }

    /// Stops mining. Does nothing if the node does not mine.
    pub fn stop(&self) {
        if let Some(session) = lock(&self.last).as_ref()
            && !session.was_stopped()
        {
            session.stop.store(true, Ordering::Relaxed);
            tracing::info!("mining is off");
        }
    }

    /// What the miner is doing.
    pub fn state(&self) -> MiningState {
        match lock(&self.last).as_ref() {
            Some(session) if !session.was_stopped() => {
                if session.thread.is_finished() {
                    let reason = lock(&session.error).clone();
                    MiningState {
                        running: None,
                        error: reason.or_else(|| Some("the miner failed".to_string())),
                    }
                } else {
                    MiningState {
                        running: Some(session.info.clone()),
                        error: None,
                    }
                }
            }
            _ => MiningState::default(),
        }
    }

    /// Whether a miner may hold its memory: one that runs, or one that was
    /// stopped and has not finished.
    pub fn holds_memory(&self) -> bool {
        lock(&self.last)
            .as_ref()
            .is_some_and(|session| !session.thread.is_finished())
    }
}

/// Why a miner cannot start on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CannotMine {
    /// No threads, or more than the machine has cores.
    Threads {
        /// The threads asked for.
        threads: usize,
        /// The machine's cores.
        cores: usize,
    },
    /// Less memory free than a miner needs.
    Memory,
}

impl std::fmt::Display for CannotMine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CannotMine::Threads { threads, cores } => write!(
                f,
                "this machine can mine with 1 to {cores} threads, not {threads}"
            ),
            CannotMine::Memory => write!(
                f,
                "mining needs {} MB of free memory, and this machine has less",
                crate::memory::MINING_MEMORY / (1024 * 1024)
            ),
        }
    }
}

/// Whether a miner of `threads` threads can start on a machine with
/// `cores` cores and, by `enough_memory`, the memory for it or not; a
/// machine that does not say is given the benefit of the doubt. `--mine`
/// and `start_mining` both ask (DECISIONS.md, Q125, Q160).
pub fn why_not_mine(
    threads: usize,
    cores: usize,
    enough_memory: Option<bool>,
) -> Option<CannotMine> {
    if threads == 0 || threads > cores {
        return Some(CannotMine::Threads { threads, cores });
    }
    (enough_memory == Some(false)).then_some(CannotMine::Memory)
}

/// The machine's cores, as the miner counts them.
pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_miner_needs_threads_the_machine_has_and_its_memory() {
        assert_eq!(why_not_mine(4, 4, Some(true)), None);
        assert_eq!(why_not_mine(1, 4, None), None);
        assert_eq!(
            why_not_mine(5, 4, Some(true)),
            Some(CannotMine::Threads {
                threads: 5,
                cores: 4
            })
        );
        assert_eq!(
            why_not_mine(0, 4, Some(true)),
            Some(CannotMine::Threads {
                threads: 0,
                cores: 4
            })
        );
        assert_eq!(why_not_mine(2, 4, Some(false)), Some(CannotMine::Memory));
        assert_eq!(
            CannotMine::Memory.to_string(),
            "mining needs 2400 MB of free memory, and this machine has less"
        );
        assert_eq!(
            CannotMine::Threads {
                threads: 9,
                cores: 4
            }
            .to_string(),
            "this machine can mine with 1 to 4 threads, not 9"
        );
    }
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    const ALICE: Address = Address {
        scheme_id: 3,
        key_hash: [1; 32],
    };
    const BOB: Address = Address {
        scheme_id: 3,
        key_hash: [2; 32],
    };

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "{what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A miner that only waits, and fails the test if two run at once. The
    /// count is of the miners that were started.
    fn waiting_miner() -> (MiningControl, Arc<AtomicUsize>) {
        let started = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&started);
        let running = AtomicUsize::new(0);
        let control = MiningControl::with_miner(move |_, _, stop, _| {
            assert_eq!(running.fetch_add(1, Ordering::SeqCst), 0, "two miners");
            count.fetch_add(1, Ordering::SeqCst);
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
            // A miner takes a moment to release its memory.
            std::thread::sleep(Duration::from_millis(20));
            running.fetch_sub(1, Ordering::SeqCst);
            Ok(())
        });
        (control, started)
    }

    #[test]
    fn the_miner_starts_and_stops() {
        let (control, _) = waiting_miner();
        assert!(control.state().running.is_none());
        assert!(!control.holds_memory());
        control.stop();

        control.start(ALICE, 3).unwrap();
        let running = control.state().running.unwrap();
        assert_eq!((running.address, running.threads), (ALICE, 3));
        assert!(control.holds_memory());

        control.stop();
        let state = control.state();
        assert!(state.running.is_none());
        assert_eq!(state.error, None);
        wait_until("the memory is released", || !control.holds_memory());
        assert_eq!(control.state().error, None);
    }

    #[test]
    fn only_other_settings_replace_a_running_miner() {
        let (control, started) = waiting_miner();
        control.start(ALICE, 1).unwrap();
        wait_until("the first", || started.load(Ordering::SeqCst) == 1);
        let stats = control.state().running.unwrap().stats;
        control.start(ALICE, 1).unwrap();
        assert!(Arc::ptr_eq(&stats, &control.state().running.unwrap().stats));

        control.start(BOB, 1).unwrap();
        assert_eq!(control.state().running.unwrap().address, BOB);
        wait_until("the second", || started.load(Ordering::SeqCst) == 2);
        control.start(BOB, 2).unwrap();
        assert_eq!(control.state().running.unwrap().threads, 2);
        wait_until("the third", || started.load(Ordering::SeqCst) == 3);
        control.stop();
    }

    #[test]
    fn miners_switched_quickly_never_run_at_once() {
        let (control, _) = waiting_miner();
        for threads in 1..=20 {
            control.start(ALICE, threads).unwrap();
            if threads % 3 == 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
            if threads % 2 == 0 {
                control.stop();
            }
        }
        control.start(BOB, 1).unwrap();
        // The stand-in panics, and so ends, if it ever runs twice at once.
        std::thread::sleep(Duration::from_millis(400));
        let state = control.state();
        assert_eq!(state.error, None);
        assert_eq!(state.running.unwrap().address, BOB);
        control.stop();
    }

    #[test]
    fn a_miner_that_fails_says_why_and_can_be_started_again() {
        let fail = Arc::new(AtomicBool::new(true));
        let failing = Arc::clone(&fail);
        let control = MiningControl::with_miner(move |_, _, stop, _| {
            if failing.load(Ordering::SeqCst) {
                return Err(MiningError::NodeStopped);
            }
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        });
        control.start(ALICE, 1).unwrap();
        wait_until("the failure", || control.state().error.is_some());
        let state = control.state();
        assert!(state.running.is_none());
        assert_eq!(state.error.as_deref(), Some("the node stopped"));

        fail.store(false, Ordering::SeqCst);
        control.start(ALICE, 1).unwrap();
        assert!(control.state().running.is_some());
        assert_eq!(control.state().error, None);
        control.stop();
    }
}
