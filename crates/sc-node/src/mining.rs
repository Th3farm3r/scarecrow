//! Mining on a running node.
//!
//! [`run`] takes a template from the node, searches nonces with RandomX in
//! fast mode on threads of its own, and hands what it finds to the node,
//! which checks it like anything else and sends it to peers. It builds a new
//! template whenever the node's best share, best block or pool changes. It
//! looks for a change every [`LOOK_FOR_WORK_EVERY`] while the threads hash.
//!
//! The transactions in a template are the pool's, highest fee per byte
//! first, each sender's in nonce order.
//!
//! The node refuses to mine to an address whose scheme the wallet cannot
//! sign for ([`wallet_can_sign_for`]): rewards sent there could never be
//! spent.
//!
//! Before the network starts, a miner that is switched on waits: no share
//! could count yet ([`first_share_counts_at`]). It builds its dataset
//! [`PREPARE_AHEAD_SECS`] before, and begins by itself.
//!
//! After the start it works only with the network: [`crate::mining_gate`].
//! Every [`REPORT_EVERY`] it says in the log what it does, or why it waits.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sc_chain::{Template, build_template};
use sc_net::{Clock, NodeClient};
use sc_pow::meets_difficulty;
use sc_primitives::constants::{
    GENESIS_TIMESTAMP, MAX_BLOCK_SIZE, SCHEME_ID_ML_DSA_87, TIMESTAMP_FUTURE_LIMIT_SECS,
};
use sc_primitives::{Address, Hash256, Share};

use crate::miner::{Miner, MinerError};
use crate::mining_gate::{Change, Gate, Look, Waits};

/// How often a miner looks for a new best share, best block or pool. What it
/// finds after one of them changed is an uncle at best (DECISIONS.md, Q180).
pub const LOOK_FOR_WORK_EVERY: Duration = Duration::from_millis(100);

/// The span over which the hash rate is measured.
pub const HASH_RATE_SPAN: Duration = Duration::from_secs(60);

/// How long before the start a waiting miner builds its dataset, which takes
/// about 2 GB of memory and up to a minute on a slow machine.
pub const PREPARE_AHEAD_SECS: u64 = 180;

/// How often a waiting miner looks at the clock and at its switch.
const LOOK_EVERY: Duration = Duration::from_millis(100);

/// How often a miner says in the log what it does.
pub const REPORT_EVERY: Duration = Duration::from_secs(60);

/// How often a miner held back by its gate looks again.
const GATE_LOOK_EVERY: Duration = Duration::from_secs(1);

/// The first moment, by the node's clock, at which a share can count.
///
/// The first share's time is one second after the genesis's, because a
/// share's time follows its chain's. A node accepts a share at most
/// [`TIMESTAMP_FUTURE_LIMIT_SECS`] ahead of its own clock.
pub fn first_share_counts_at() -> u64 {
    (GENESIS_TIMESTAMP + 1).saturating_sub(TIMESTAMP_FUTURE_LIMIT_SECS)
}

/// What a miner that is switched on does at the time `now`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    /// It waits, and holds no dataset.
    Wait {
        /// When it begins.
        begins: u64,
    },
    /// It waits, with its dataset built.
    Prepare {
        /// When it begins.
        begins: u64,
    },
    /// It mines.
    Mine,
}

/// What a miner does at `now`, when shares count from `begins` on.
pub fn moment(now: u64, begins: u64) -> Moment {
    if now >= begins {
        Moment::Mine
    } else if now.saturating_add(PREPARE_AHEAD_SECS) >= begins {
        Moment::Prepare { begins }
    } else {
        Moment::Wait { begins }
    }
}

/// Whether the wallet can sign for an address: only ML-DSA-87 addresses.
/// The treasury's scheme, 0x00, and unknown schemes cannot sign.
pub fn wallet_can_sign_for(address: &Address) -> bool {
    address.scheme_id == SCHEME_ID_ML_DSA_87
}

/// What the mining loop has done, for the RPC, logs and measurements.
#[derive(Debug, Default)]
pub struct MiningStats {
    /// Hashes computed.
    pub hashes: AtomicU64,
    /// Shares found that are not blocks.
    pub shares: AtomicU64,
    /// Blocks found.
    pub blocks: AtomicU64,
    /// While the miner waits for the network to start: when it begins, as
    /// a Unix time. Zero while it does not wait.
    pub begins_at: AtomicU64,
    /// Why the miner waits after the start: 0 while it works, 1 for a peer,
    /// 2 while the node catches up.
    waits: AtomicU8,
    /// The hash count at moments over the last [`HASH_RATE_SPAN`].
    samples: Mutex<VecDeque<(Instant, u64)>>,
}

impl MiningStats {
    /// When a miner that waits for the network's start begins.
    pub fn begins(&self) -> Option<u64> {
        Some(self.begins_at.load(Ordering::Relaxed)).filter(|at| *at != 0)
    }

    /// Why the miner waits after the start, if it does.
    pub fn waits_for(&self) -> Option<Waits> {
        match self.waits.load(Ordering::Relaxed) {
            1 => Some(Waits::Peers),
            2 => Some(Waits::CatchingUp),
            3 => Some(Waits::Outdated),
            _ => None,
        }
    }

    /// Says why the miner waits after the start. The miner sets it; a
    /// stand-in miner in tests may too.
    pub fn set_waits(&self, waits: Option<Waits>) {
        let value = match waits {
            None => 0,
            Some(Waits::Peers) => 1,
            Some(Waits::CatchingUp) => 2,
            Some(Waits::Outdated) => 3,
        };
        self.waits.store(value, Ordering::Relaxed);
    }

    /// Counts hashes computed, and keeps the moment for the hashrate. A
    /// miner of a test counts through this too, since adding to `hashes`
    /// alone leaves the hashrate at zero.
    pub fn add_hashes(&self, count: u64) {
        let total = self.hashes.fetch_add(count, Ordering::Relaxed) + count;
        let now = Instant::now();
        let mut samples = self
            .samples
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        samples.push_back((now, total));
        while samples
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) > HASH_RATE_SPAN)
        {
            samples.pop_front();
        }
    }

    /// Hashes a second over the last minute, rounded down.
    pub fn hash_rate(&self) -> u64 {
        let samples = self
            .samples
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match (samples.front(), samples.back()) {
            (Some((first_at, first)), Some((last_at, last))) => {
                let millis = last_at.duration_since(*first_at).as_millis();
                let millis = u64::try_from(millis).unwrap_or(u64::MAX);
                ((last - first) * 1000).checked_div(millis).unwrap_or(0)
            }
            _ => 0,
        }
    }
}

/// What a template was built on. A change in any of them makes it out of
/// date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Basis {
    best_share: Hash256,
    best_block: Hash256,
    pool: u64,
}

/// What the miner sees of the node between batches.
struct Seen {
    basis: Basis,
    look: Look,
    height: u64,
}

fn see(node: &NodeClient) -> Result<Seen, MiningError> {
    node.call(|node| {
        let chain = node.chain();
        Seen {
            basis: Basis {
                best_share: *chain.best_share().id(),
                best_block: *chain.best_block().id(),
                pool: node.pool().generation(),
            },
            look: Look {
                peers: node.network_peers(),
                syncing: node.is_syncing(),
                best_block: chain.best_block().height(),
                left_behind: node.is_left_behind(),
            },
            height: chain.best_block().height(),
        }
    })
    .ok_or(MiningError::NodeStopped)
}

/// `count` of `thing`, as "1 peer" or "2 peers".
fn count(count: u64, thing: &str) -> String {
    if count == 1 {
        format!("1 {thing}")
    } else {
        format!("{count} {thing}s")
    }
}

/// Asks the gate, and writes what changed and, every [`REPORT_EVERY`], what
/// the miner does into the log.
struct Watch {
    gate: Gate,
    reported: Option<Instant>,
}

impl Watch {
    fn look(&mut self, clock: &dyn Clock, seen: &Seen, stats: &MiningStats) -> Result<(), Waits> {
        let (answer, change) = self.gate.look(clock.now(), seen.look);
        stats.set_waits(answer.err());
        match change {
            Change::None => {}
            Change::Begins => tracing::info!(
                "mining begins: {}, height {}",
                count(seen.look.peers as u64, "peer"),
                seen.height
            ),
            Change::BeginsStuck => tracing::warn!(
                "mining begins although a peer claims a higher block: no new block arrived for {} minutes",
                crate::mining_gate::STUCK_AFTER_SECS / 60
            ),
            Change::Pauses => tracing::warn!(
                "mining pauses: no peer on this network for {} minutes. It goes on by itself once one is back",
                crate::mining_gate::PAUSE_AFTER_SECS / 60
            ),
            Change::PausesOutdated => tracing::warn!("mining pauses. {}", sc_net::OUTDATED),
        }
        if self.reported.is_none_or(|at| at.elapsed() >= REPORT_EVERY) {
            self.reported = Some(Instant::now());
            let ordering = Ordering::Relaxed;
            match answer {
                Ok(()) => tracing::info!(
                    "mining: {}, height {}, {} found, {} H/s",
                    count(seen.look.peers as u64, "peer"),
                    seen.height,
                    count(
                        stats.shares.load(ordering) + stats.blocks.load(ordering),
                        "share"
                    ),
                    stats.hash_rate()
                ),
                Err(waits) => tracing::info!(
                    "mining waits: {}. Height {}, {}",
                    waits.words(),
                    seen.height,
                    count(seen.look.peers as u64, "peer")
                ),
            }
        }
        answer
    }
}

/// Why mining stopped.
#[derive(Debug)]
pub enum MiningError {
    /// The node stopped.
    NodeStopped,
    /// The wallet cannot sign for the reward address.
    AddressCannotSign,
    /// The miner failed.
    Miner(MinerError),
}

impl std::fmt::Display for MiningError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MiningError::NodeStopped => write!(f, "the node stopped"),
            MiningError::AddressCannotSign => write!(
                f,
                "the wallet cannot sign for that address's scheme, so its rewards could never be spent"
            ),
            MiningError::Miner(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for MiningError {}

/// Mines on `node` for `address` with `threads` threads until `stop` is set
/// or the node stops. Only with the network, unless `alone`: see
/// [`crate::mining_gate`].
pub fn run(
    node: &NodeClient,
    address: Address,
    threads: usize,
    clock: Arc<dyn Clock>,
    alone: bool,
    stop: &AtomicBool,
    stats: &MiningStats,
) -> Result<(), MiningError> {
    let miner = Miner::new(threads).map_err(MiningError::Miner)?;
    run_with(node, address, miner, clock, alone, stop, stats)
}

/// [`run`] with a miner made before. Tests give it one with machines of their
/// own.
pub fn run_with(
    node: &NodeClient,
    address: Address,
    mut miner: Miner,
    clock: Arc<dyn Clock>,
    alone: bool,
    stop: &AtomicBool,
    stats: &MiningStats,
) -> Result<(), MiningError> {
    if !wallet_can_sign_for(&address) {
        return Err(MiningError::AddressCannotSign);
    }
    // The cores the node checks with while it catches up come back to the
    // miner while it builds its dataset or hashes, and go back while the gate
    // holds it and when it ends.
    let running = Running::new(node);
    if !wait_for_start(clock.as_ref(), first_share_counts_at(), stop, stats, |_| {
        // The dataset for the genesis's key, which the first shares use.
        let template = node
            .call(move |node| {
                build_template(node.chain(), address, GENESIS_TIMESTAMP + 1, Vec::new())
            })
            .ok_or(MiningError::NodeStopped)?;
        let key = template
            .map_err(|error| MiningError::Miner(MinerError::Template(error)))?
            .randomx_key;
        running.set(true);
        let built = miner
            .prepare(&key)
            .map_err(|error| MiningError::Miner(MinerError::Randomx(error)));
        running.set(false);
        built
    })? {
        return Ok(());
    }
    let mut watch = Watch {
        gate: Gate::new(alone),
        reported: None,
    };
    while !stop.load(Ordering::Relaxed) {
        let held = watch.look(clock.as_ref(), &see(node)?, stats).is_err();
        running.set(!held);
        if held {
            std::thread::sleep(GATE_LOOK_EVERY);
            continue;
        }
        let now = clock.now();
        let (template, basis) = node
            .call(move |node| {
                let chain = node.chain();
                let transactions = node.pool().select(
                    chain.best_state(),
                    chain.runtime(),
                    node.network(),
                    MAX_BLOCK_SIZE / 2,
                );
                let template = build_template(chain, address, now, transactions);
                let basis = Basis {
                    best_share: *chain.best_share().id(),
                    best_block: *chain.best_block().id(),
                    pool: node.pool().generation(),
                };
                (template, basis)
            })
            .ok_or(MiningError::NodeStopped)?;
        let Template {
            mut block,
            randomx_key,
        } = match template {
            Ok(template) => template,
            Err(error) => {
                tracing::warn!("no mining template: {error}");
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
        };

        // Search this template until a share is found or it is out of date.
        miner
            .prepare(&randomx_key)
            .map_err(|error| MiningError::Miner(MinerError::Randomx(error)))?;
        let searched = miner.search_while(&block.share_header, LOOK_FOR_WORK_EVERY, |hashes| {
            stats.add_hashes(hashes);
            if stop.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let seen = see(node)?;
            Ok(seen.basis == basis && watch.look(clock.as_ref(), &seen, stats).is_ok())
        })?;
        stats.add_hashes(searched.hashes);
        if let Some((nonce, pow_hash)) = searched.found {
            block.share_header.nonce = nonce;
            let is_block = meets_difficulty(&pow_hash, block.candidate.block_difficulty);
            let result = if is_block {
                let block = block.clone();
                node.call(move |node| node.submit_block(block))
            } else {
                let share = Share {
                    header: block.share_header.clone(),
                    candidate: block.candidate.clone(),
                };
                node.call(move |node| node.submit_share(share))
            }
            .ok_or(MiningError::NodeStopped)?;
            match result {
                Ok(id) if is_block => {
                    stats.blocks.fetch_add(1, Ordering::Relaxed);
                    tracing::info!(%id, height = block.candidate.height, "mined a block");
                }
                Ok(_) => {
                    stats.shares.fetch_add(1, Ordering::Relaxed);
                }
                // The node moved on while the search ran.
                Err(error) => tracing::warn!("a mined share was not taken: {error}"),
            }
            // Wait until the node has taken it, so the next template
            // builds on it.
            let id = sc_crypto::share_id(&block.share_header);
            for _ in 0..200 {
                let held = node
                    .call(move |node| node.chain().shares().contains(&id))
                    .ok_or(MiningError::NodeStopped)?;
                if held {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }
    Ok(())
}

/// Tells the node whether its miner works, and that it doesn't once dropped.
struct Running {
    node: NodeClient,
    on: std::cell::Cell<bool>,
}

impl Running {
    fn new(node: &NodeClient) -> Running {
        Running {
            node: node.clone(),
            on: std::cell::Cell::new(false),
        }
    }

    fn set(&self, on: bool) {
        if self.on.replace(on) != on {
            let _ = self.node.call(move |node| node.set_miner_running(on));
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.set(false);
    }
}

/// Waits until shares count from `begins` on, while `stop` is not set. Calls
/// `prepare` once, [`PREPARE_AHEAD_SECS`] before. Returns whether to mine:
/// false if the miner was switched off meanwhile.
pub fn wait_for_start(
    clock: &dyn Clock,
    begins: u64,
    stop: &AtomicBool,
    stats: &MiningStats,
    mut prepare: impl FnMut(u64) -> Result<(), MiningError>,
) -> Result<bool, MiningError> {
    let mut prepared = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            stats.begins_at.store(0, Ordering::Relaxed);
            return Ok(false);
        }
        match moment(clock.now(), begins) {
            Moment::Mine => {
                if stats.begins().is_some() {
                    tracing::info!("the network has started: mining begins");
                }
                stats.begins_at.store(0, Ordering::Relaxed);
                return Ok(true);
            }
            Moment::Prepare { .. } if !prepared => {
                stats.begins_at.store(begins, Ordering::Relaxed);
                tracing::info!("the network starts soon: building the dataset");
                prepare(begins)?;
                prepared = true;
            }
            Moment::Wait { .. } | Moment::Prepare { .. } => {
                if stats.begins().is_none() {
                    tracing::info!(begins, "mining waits for the network to start");
                }
                stats.begins_at.store(begins, Ordering::Relaxed);
                std::thread::sleep(LOOK_EVERY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_ml_dsa_87_address_can_receive_mining_rewards() {
        let mut address = Address {
            scheme_id: SCHEME_ID_ML_DSA_87,
            key_hash: [7; 32],
        };
        assert!(wallet_can_sign_for(&address));
        address.scheme_id = 0x00;
        assert!(!wallet_can_sign_for(&address));
        assert!(!wallet_can_sign_for(&sc_crypto::treasury_address()));
        for other in [0x01, 0x02] {
            address.scheme_id = other;
            assert!(!wallet_can_sign_for(&address));
        }
    }

    struct At(AtomicU64);

    impl Clock for At {
        fn now(&self) -> u64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    #[test]
    fn the_first_share_counts_59_seconds_before_the_genesis() {
        assert_eq!(first_share_counts_at(), GENESIS_TIMESTAMP - 59);
        let begins = 10_000;
        assert_eq!(moment(begins - 181, begins), Moment::Wait { begins });
        assert_eq!(moment(begins - 180, begins), Moment::Prepare { begins });
        assert_eq!(moment(begins - 1, begins), Moment::Prepare { begins });
        assert_eq!(moment(begins, begins), Moment::Mine);
        assert_eq!(moment(begins + 86_400, begins), Moment::Mine);
    }

    #[test]
    fn a_miner_that_waits_prepares_once_and_begins_at_the_second() {
        let begins = 10_000;
        let clock = Arc::new(At(AtomicU64::new(begins - 3_600)));
        let (stop, stats) = (AtomicBool::new(false), Arc::new(MiningStats::default()));
        let prepared = Arc::new(Mutex::new(Vec::new()));
        let result = std::thread::scope(|scope| {
            let waiting = scope.spawn(|| {
                wait_for_start(clock.as_ref(), begins, &stop, &stats, |at| {
                    prepared.lock().unwrap().push(clock.now().min(at));
                    Ok(())
                })
            });
            let until = |what: &str, done: &dyn Fn() -> bool| {
                let start = Instant::now();
                while !done() {
                    assert!(start.elapsed() < Duration::from_secs(10), "{what}");
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            until("it says when it begins", &|| stats.begins() == Some(begins));
            std::thread::sleep(Duration::from_millis(300));
            assert!(
                prepared.lock().unwrap().is_empty(),
                "no dataset an hour before"
            );
            clock.0.store(begins - 180, Ordering::SeqCst);
            until("the dataset", &|| prepared.lock().unwrap().len() == 1);
            clock.0.store(begins - 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(300));
            assert!(!waiting.is_finished(), "one second early");
            assert_eq!(stats.begins(), Some(begins));
            clock.0.store(begins, Ordering::SeqCst);
            waiting.join().unwrap()
        });
        assert!(result.unwrap());
        assert_eq!(*prepared.lock().unwrap(), vec![begins - 180]);
        assert_eq!(stats.begins(), None);
        assert_eq!(stats.hashes.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn after_the_start_a_miner_does_not_wait_at_all() {
        let clock = At(AtomicU64::new(GENESIS_TIMESTAMP + 1));
        let (stop, stats) = (AtomicBool::new(false), MiningStats::default());
        let started = Instant::now();
        let go = wait_for_start(&clock, first_share_counts_at(), &stop, &stats, |_| {
            panic!("nothing to prepare ahead")
        });
        assert!(go.unwrap());
        assert!(started.elapsed() < Duration::from_millis(50));
        assert_eq!(stats.begins(), None);
    }

    #[test]
    fn a_miner_switched_off_while_it_waits_ends_at_once() {
        let begins = 10_000;
        let clock = At(AtomicU64::new(begins - 60));
        let (stop, stats) = (AtomicBool::new(false), MiningStats::default());
        let ended = std::thread::scope(|scope| {
            let waiting = scope.spawn(|| wait_for_start(&clock, begins, &stop, &stats, |_| Ok(())));
            std::thread::sleep(Duration::from_millis(250));
            assert_eq!(stats.begins(), Some(begins));
            let switched = Instant::now();
            stop.store(true, Ordering::Relaxed);
            let result = waiting.join().unwrap();
            (result, switched.elapsed())
        });
        assert!(!ended.0.unwrap());
        assert!(ended.1 < Duration::from_millis(500), "{:?}", ended.1);
        assert_eq!(stats.begins(), None);
    }

    #[test]
    fn the_hash_rate_is_measured_over_the_recent_samples() {
        let stats = MiningStats::default();
        assert_eq!(stats.hash_rate(), 0);
        stats.add_hashes(100);
        std::thread::sleep(Duration::from_millis(200));
        stats.add_hashes(100);
        let rate = stats.hash_rate();
        // 100 hashes in about 0.2 s.
        assert!((300..=520).contains(&rate), "{rate}");
    }
}
