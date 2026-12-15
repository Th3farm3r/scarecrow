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
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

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
        let (tasks, queue) = std_mpsc::channel::<Task>();
        let queue = Arc::new(Mutex::new(queue));
        let cancelled = Arc::new(Mutex::new(BTreeSet::new()));
        let mut handles = Vec::new();
        for index in 0..workers.max(1) {
            let queue = Arc::clone(&queue);
            let cancelled = Arc::clone(&cancelled);
            let factory = Arc::clone(&factory);
            let done = done.clone();
            let handle = std::thread::Builder::new()
                .name(format!("scarecrow-pow-{index}"))
                .spawn(move || {
                    let mut pow = factory();
                    loop {
                        // The lock is held only while taking a task, not
                        // while hashing.
                        let task = lock(&queue).recv();
                        let Ok(task) = task else {
                            // The pool was dropped.
                            return;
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
        })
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
        // Closing the queue ends each worker after its current hash.
        self.tasks = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
