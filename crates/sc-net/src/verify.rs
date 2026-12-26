//! Proof-of-work checks on a small pool of worker threads.
//!
//! A RandomX hash in light mode takes about 12 ms. A node that computed them
//! on its networking thread would stop answering peers while it checks a
//! long run of shares during sync, and peers would drop it. The node instead
//! sends each [`PowJob`] here and goes on with its networking. Each worker
//! computes hashes with a checker of its own, and the results come back to
//! the node's event loop as [`PowDone`] messages, in any order.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use sc_pow::ProofOfWork;
use sc_pow::randomx::RandomxError;
use sc_sharechain::{ComputedPow, PowJob};
use tokio::sync::mpsc;

/// Builds a proof-of-work checker on a worker thread: in `scarecrowd`, a
/// RandomX verifier that shares its caches with the other workers, and in
/// tests a stand-in.
pub type PowFactory = Arc<dyn Fn() -> Box<dyn ProofOfWork> + Send + Sync>;

/// The most worker threads a node uses by default.
pub const MAX_DEFAULT_WORKERS: usize = 4;

/// How many workers to use when none is configured: half the cores, at
/// least one and at most [`MAX_DEFAULT_WORKERS`], so that a miner on the
/// same machine keeps the rest.
pub fn default_workers() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    (cores / 2).clamp(1, MAX_DEFAULT_WORKERS)
}

/// The most worker threads a node uses while it catches up.
pub const MAX_CATCH_UP_WORKERS: usize = 16;

/// How many workers to use, in all, while the node catches up and does not
/// mine: every core but one, at least one and at most
/// [`MAX_CATCH_UP_WORKERS`].
pub fn catch_up_workers() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    cores.saturating_sub(1).clamp(1, MAX_CATCH_UP_WORKERS)
}

/// How long an extra worker may hold a hash before a normal worker that has
/// nothing to do computes it as well. A hash takes about 15 ms.
const TAKE_OVER_AFTER: Duration = Duration::from_millis(50);

/// A finished check.
#[derive(Debug)]
pub struct PowDone {
    /// The number the node gave the job.
    pub ticket: u64,
    /// The hash, or why this machine could not compute it. `None` if the
    /// job was cancelled before a worker reached it.
    pub result: Option<Result<ComputedPow, RandomxError>>,
}

struct Task {
    ticket: u64,
    job: PowJob,
    cancelled: bool,
}

/// A hash that an extra worker computes.
struct Held {
    job: PowJob,
    since: Instant,
    /// Whether a normal worker computes it as well.
    taken_over: bool,
}

/// What the workers share.
#[derive(Default)]
struct State {
    /// The tasks no worker has begun, the most urgent first.
    queue: VecDeque<Task>,
    /// What the extra workers compute, by ticket.
    held: BTreeMap<u64, Held>,
    /// How many normal workers wait for a task.
    idle: usize,
    /// Whether the extra workers may take tasks.
    open: bool,
    /// The pool is being dropped.
    closed: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Wakes the normal workers.
    normal: Condvar,
    /// Wakes the extra workers.
    extra: Condvar,
}

impl Shared {
    /// The next task for a normal worker, and whether an extra worker
    /// computes it too. `None` once the pool closes.
    ///
    /// On a computer whose cores are all busy, an extra worker hardly gets
    /// a turn, and what comes after the hash it holds waits for it. So a
    /// normal worker with nothing else to do takes over the hash that was
    /// held longest. Whoever is first answers (DECISIONS.md, Q173).
    fn next_normal(&self) -> Option<(Task, bool)> {
        let mut state = lock(&self.state);
        loop {
            if state.closed {
                return None;
            }
            if let Some(task) = state.queue.pop_front() {
                return Some((task, false));
            }
            let oldest = state
                .held
                .iter_mut()
                .filter(|(_, held)| !held.taken_over)
                .min_by_key(|(_, held)| held.since);
            let mut rest = None;
            if let Some((ticket, held)) = oldest {
                let age = held.since.elapsed();
                if age >= TAKE_OVER_AFTER {
                    held.taken_over = true;
                    let task = Task {
                        ticket: *ticket,
                        job: held.job.clone(),
                        cancelled: false,
                    };
                    return Some((task, true));
                }
                rest = Some(TAKE_OVER_AFTER - age);
            }
            state.idle += 1;
            state = match rest {
                Some(rest) => {
                    let waited = self.normal.wait_timeout(state, rest);
                    waited.unwrap_or_else(PoisonError::into_inner).0
                }
                None => {
                    let waited = self.normal.wait(state);
                    waited.unwrap_or_else(PoisonError::into_inner)
                }
            };
            state.idle -= 1;
        }
    }

    /// The next task for an extra worker: only one that no waiting normal
    /// worker is about to take, and the least urgent one. `None` once the
    /// pool closes.
    fn next_extra(&self) -> Option<Task> {
        let mut state = lock(&self.state);
        loop {
            if state.closed {
                return None;
            }
            if state.open
                && state.queue.len() > state.idle
                && let Some(task) = state.queue.pop_back()
            {
                let held = Held {
                    job: task.job.clone(),
                    since: Instant::now(),
                    taken_over: false,
                };
                state.held.insert(task.ticket, held);
                // A waiting normal worker counts the time from now on.
                self.normal.notify_all();
                return Some(task);
            }
            state = self
                .extra
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Whether this is the first result of a hash that an extra worker held:
    /// two workers may have computed it.
    fn is_first(&self, ticket: u64) -> bool {
        lock(&self.state).held.remove(&ticket).is_some()
    }
}

/// The worker threads.
pub struct PowPool {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
    /// How many of the workers are extra: they work only while they may, at
    /// a lower priority.
    extra: usize,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // A worker that panicked left the data whole: each lock guards one
    // step.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PowPool {
    /// Starts `workers` threads, each with a checker from `factory`. Results
    /// go to `done`.
    pub fn start(
        workers: usize,
        factory: PowFactory,
        done: mpsc::UnboundedSender<PowDone>,
    ) -> std::io::Result<PowPool> {
        PowPool::start_with_extra(workers, 0, factory, done)
    }

    /// Starts `workers` threads, and `extra` more that take tasks only while
    /// [`PowPool::open_extra`] says so, at a lower priority than normal.
    pub fn start_with_extra(
        workers: usize,
        extra: usize,
        factory: PowFactory,
        done: mpsc::UnboundedSender<PowDone>,
    ) -> std::io::Result<PowPool> {
        let shared = Arc::new(Shared::default());
        let mut handles = Vec::new();
        let base = workers.max(1);
        for index in 0..base + extra {
            let is_extra = index >= base;
            let shared = Arc::clone(&shared);
            let factory = Arc::clone(&factory);
            let done = done.clone();
            let handle = std::thread::Builder::new()
                .name(format!("scarecrow-pow-{index}"))
                .spawn(move || {
                    if is_extra {
                        // So that a computer that catches up stays usable.
                        sc_private_file::lower_thread_priority();
                    }
                    let mut pow = factory();
                    loop {
                        let next = if is_extra {
                            shared.next_extra().map(|task| (task, true))
                        } else {
                            shared.next_normal()
                        };
                        let Some((task, shares_it)) = next else {
                            // The pool was dropped.
                            return;
                        };
                        let result = if task.cancelled {
                            None
                        } else {
                            Some(task.job.run(pow.as_mut()))
                        };
                        if shares_it && !shared.is_first(task.ticket) {
                            continue;
                        }
                        let ticket = task.ticket;
                        if done.send(PowDone { ticket, result }).is_err() {
                            // The node has stopped.
                            return;
                        }
                    }
                })?;
            handles.push(handle);
        }
        Ok(PowPool {
            shared,
            workers: handles,
            extra,
        })
    }

    /// Lets the extra workers take tasks, or stops them: each finishes the
    /// hash it has begun and takes no other.
    pub fn open_extra(&self, open: bool) {
        let mut state = lock(&self.shared.state);
        if state.open != open {
            state.open = open;
            self.shared.extra.notify_all();
        }
    }

    /// How many workers check now: the extra ones only while they may.
    pub fn working(&self) -> usize {
        let open = lock(&self.shared.state).open;
        self.workers.len() - if open { 0 } else { self.extra }
    }

    /// Queues a job. Its result comes back with the same ticket.
    pub fn submit(&self, ticket: u64, job: PowJob) {
        let mut state = lock(&self.shared.state);
        state.queue.push_back(Task {
            ticket,
            job,
            cancelled: false,
        });
        self.shared.normal.notify_one();
        if state.open && state.queue.len() > state.idle {
            self.shared.extra.notify_one();
        }
    }

    /// Cancels queued jobs, such as those of a peer just banned. A job a
    /// worker has started finishes; the others come back with no result.
    pub fn cancel(&self, tickets: impl IntoIterator<Item = u64>) {
        let tickets: BTreeSet<u64> = tickets.into_iter().collect();
        for task in &mut lock(&self.shared.state).queue {
            task.cancelled |= tickets.contains(&task.ticket);
        }
    }

    /// How many worker threads there are.
    pub fn workers(&self) -> usize {
        self.workers.len()
    }
}

impl Drop for PowPool {
    fn drop(&mut self) {
        // Each worker ends after its current hash.
        lock(&self.shared.state).closed = true;
        self.shared.normal.notify_all();
        self.shared.extra.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
