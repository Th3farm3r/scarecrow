//! Proof-of-work checks on a small pool of worker threads.
//!
//! A RandomX hash in light mode takes about 12 ms. A node that computed them
//! on its networking thread would stop answering peers while it checks a
//! long run of shares during sync, and peers would drop it. The node instead
//! sends each [`PowJob`] here and goes on with its networking. Each worker
//! computes hashes with a checker of its own, and the results come back to
//! the node's event loop as [`PowDone`] messages, in any order.

use std::collections::BTreeSet;
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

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

/// How long an extra worker rests when it finds no task waiting.
const EXTRA_LOOKS_EVERY: Duration = Duration::from_millis(10);

/// Whether the extra workers may take tasks.
#[derive(Default)]
struct Gate {
    /// (open, closing for good)
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

impl Gate {
    /// Waits until the extra workers may work. False once the pool closes.
    fn wait_open(&self) -> bool {
        let mut state = lock(&self.state);
        loop {
            match *state {
                (_, true) => return false,
                (true, false) => return true,
                (false, false) => {
                    state = self
                        .changed
                        .wait(state)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            }
        }
    }

    fn is_open(&self) -> bool {
        lock(&self.state).0
    }

    fn set(&self, open: bool, closing: bool) {
        *lock(&self.state) = (open, closing);
        self.changed.notify_all();
    }
}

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
}

/// The worker threads.
pub struct PowPool {
    tasks: Option<std_mpsc::Sender<Task>>,
    cancelled: Arc<Mutex<BTreeSet<u64>>>,
    workers: Vec<JoinHandle<()>>,
    /// How many of the workers are extra: they work only while the gate is
    /// open, at a lower priority.
    extra: usize,
    gate: Arc<Gate>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // A worker that panicked left the data whole: each lock guards one
    // step.
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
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
        let (tasks, queue) = std_mpsc::channel::<Task>();
        let queue = Arc::new(Mutex::new(queue));
        let cancelled = Arc::new(Mutex::new(BTreeSet::new()));
        let gate = Arc::new(Gate::default());
        let mut handles = Vec::new();
        let base = workers.max(1);
        for index in 0..base + extra {
            let is_extra = index >= base;
            let queue = Arc::clone(&queue);
            let cancelled = Arc::clone(&cancelled);
            let factory = Arc::clone(&factory);
            let gate = Arc::clone(&gate);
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
                        // An extra worker takes nothing while the gate is
                        // shut, and looks again between tasks.
                        if is_extra && !gate.wait_open() {
                            return;
                        }
                        // The lock is held only while taking a task, not
                        // while hashing.
                        let task = if is_extra {
                            // An extra worker never waits on the queue: one
                            // that waited there when the gate shut would
                            // still take the next task. It takes one only if
                            // one waits now, and otherwise rests a moment.
                            let taken = match queue.try_lock() {
                                Ok(queue) => Some(queue.try_recv()),
                                Err(std::sync::TryLockError::Poisoned(queue)) => {
                                    Some(queue.into_inner().try_recv())
                                }
                                // A worker waits on the queue: it is empty.
                                Err(std::sync::TryLockError::WouldBlock) => None,
                            };
                            match taken {
                                Some(Ok(task)) => task,
                                Some(Err(std_mpsc::TryRecvError::Disconnected)) => return,
                                Some(Err(std_mpsc::TryRecvError::Empty)) | None => {
                                    std::thread::sleep(EXTRA_LOOKS_EVERY);
                                    continue;
                                }
                            }
                        } else {
                            let Ok(task) = lock(&queue).recv() else {
                                // The pool was dropped.
                                return;
                            };
                            task
                        };
                        let result = if lock(&cancelled).remove(&task.ticket) {
                            None
                        } else {
                            Some(task.job.run(pow.as_mut()))
                        };
                        if done
                            .send(PowDone {
                                ticket: task.ticket,
                                result,
                            })
                            .is_err()
                        {
                            // The node has stopped.
                            return;
                        }
                    }
                })?;
            handles.push(handle);
        }
        Ok(PowPool {
            tasks: Some(tasks),
            cancelled,
            workers: handles,
            extra,
            gate,
        })
    }

    /// Lets the extra workers take tasks, or stops them: each finishes the
    /// hash it has begun and takes no other.
    pub fn open_extra(&self, open: bool) {
        if self.gate.is_open() != open {
            self.gate.set(open, false);
        }
    }

    /// How many workers check now: the extra ones only while they may.
    pub fn working(&self) -> usize {
        self.workers.len() - if self.gate.is_open() { 0 } else { self.extra }
    }

    /// Queues a job. Its result comes back with the same ticket.
    pub fn submit(&self, ticket: u64, job: PowJob) {
        if let Some(tasks) = &self.tasks {
            // Fails only if every worker has stopped, which happens only
            // when the node stops.
            let _ = tasks.send(Task { ticket, job });
        }
    }

    /// Cancels queued jobs, such as those of a peer just banned. A job a
    /// worker has started finishes; the others come back with no result.
    pub fn cancel(&self, tickets: impl IntoIterator<Item = u64>) {
        lock(&self.cancelled).extend(tickets);
    }

    /// How many worker threads there are.
    pub fn workers(&self) -> usize {
        self.workers.len()
    }
}

impl Drop for PowPool {
    fn drop(&mut self) {
        // Closing the queue ends each worker after its current hash, and the
        // gate wakes the extra ones that wait.
        self.tasks = None;
        self.gate.set(false, true);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
