//! Helpers for the network tests: a simulated clock, local nodes that mine
//! with the stand-in for RandomX, and waiting until nodes agree.
//!
//! Every node listens on a loopback address of its own, 127.A.B.1, with a
//! port the system picks: each node stands for a machine of its own, in a
//! /24 of its own, as the limits on inbound connections expect. All nodes
//! of a test share one clock, which moves on with the work mined, at 500
//! hashes a second, as in the chain tests: a share costs its difficulty in
//! hashes, so shares and blocks come at the pace the difficulty rules aim
//! for.

#![allow(dead_code)]

#[path = "../../../../testing/fake_pow.rs"]
pub mod fake_pow;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use fake_pow::FakePow;
use sc_chain::template::{candidate_on, share_header_on};
use sc_crypto::ml_dsa_87::SigningKey;
use sc_crypto::{address_from_public_key, block_candidate_id, tx_root};
use sc_net::{Clock, Config, Multiaddr, Node, NodeHandle, PowFactory, start};
use sc_pow::ProofOfWork;
use sc_primitives::constants::{GENESIS_TIMESTAMP, MAX_BLOCK_SIZE, SCHEME_ID_ML_DSA_87};
use sc_primitives::{Address, Block, BlockCandidate, Hash256, Network, Share};

/// Simulated hashes a second.
pub const HASH_RATE: u128 = 500;

/// A clock the test moves.
pub struct TestClock(AtomicU64);

impl TestClock {
    pub fn new() -> Arc<TestClock> {
        TestClock::at(GENESIS_TIMESTAMP)
    }

    /// A clock that starts at `now`.
    pub fn at(now: u64) -> Arc<TestClock> {
        Arc::new(TestClock(AtomicU64::new(now)))
    }

    pub fn advance(&self, seconds: u64) {
        self.0.fetch_add(seconds, Ordering::SeqCst);
    }
}

impl Clock for TestClock {
    fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// A test address, derived from a key made from 32 copies of `fill`.
pub fn address(fill: u8) -> Address {
    let key = SigningKey::from_seed(&[fill; 32]).expect("a seed makes a key");
    address_from_public_key(SCHEME_ID_ML_DSA_87, &key.public_key())
}

pub static ALICE: LazyLock<Address> = LazyLock::new(|| address(1));
pub static BOB: LazyLock<Address> = LazyLock::new(|| address(2));
pub static CAROL: LazyLock<Address> = LazyLock::new(|| address(3));

/// A loopback address that no other node of this test program has, each
/// in a /24 of its own.
pub fn fresh_ip() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let next = NEXT.fetch_add(1, Ordering::SeqCst);
    format!("127.{}.{}.1", 1 + next / 256, next % 256)
}

/// The config of a local test node.
pub fn local_config(seeds: Vec<Multiaddr>) -> Config {
    config_at(&fresh_ip(), seeds)
}

/// The config of a local test node that listens on `ip`, and dials from it.
pub fn config_at(ip: &str, seeds: Vec<Multiaddr>) -> Config {
    let mut config = Config::testnet(None, seeds);
    config.listen = vec![format!("/ip4/{ip}/tcp/0").parse().unwrap()];
    config.tick = Duration::from_millis(100);
    config.pow_workers = 2;
    // A release's own is for the real network.
    config.checkpoint = None;
    config
}

/// Starts a node with the stand-in for RandomX.
pub fn start_node(config: Config, clock: &Arc<TestClock>) -> NodeHandle {
    start_node_with_pow(
        config,
        clock,
        Arc::new(|| Box::new(FakePow::new()) as Box<dyn ProofOfWork>),
    )
}

/// Starts a node with its own proof-of-work checkers.
pub fn start_node_with_pow(config: Config, clock: &Arc<TestClock>, pow: PowFactory) -> NodeHandle {
    start(config, pow, clock.clone()).expect("a local node starts")
}

/// Waits until `done` holds, or panics after `seconds`.
pub fn wait_until(seconds: u64, what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// What one mining step made.
#[derive(Clone, Debug)]
pub struct Mined {
    pub id: Hash256,
    pub is_block: bool,
}

/// A local network of nodes that share a clock.
pub struct Net {
    pub clock: Arc<TestClock>,
    pub nodes: Vec<NodeHandle>,
    /// Hashes mined since the last block, across the network.
    work_since_block: Arc<Mutex<u128>>,
}

impl Net {
    /// Starts `count` nodes. The first is the seed of all the others.
    pub fn start(count: usize) -> Net {
        Net::start_at(count, TestClock::new())
    }

    /// Starts `count` nodes on a clock of the test's own.
    pub fn start_at(count: usize, clock: Arc<TestClock>) -> Net {
        let mut net = Net {
            clock,
            nodes: Vec::new(),
            work_since_block: Arc::new(Mutex::new(0)),
        };
        for _ in 0..count {
            net.add_node();
        }
        net
    }

    /// The address to dial node `index` on.
    pub fn address_of(&self, index: usize) -> Multiaddr {
        self.nodes[index].listen_address().clone()
    }

    /// Starts one more node, seeded with the first.
    pub fn add_node(&mut self) -> usize {
        let seeds = if self.nodes.is_empty() {
            Vec::new()
        } else {
            vec![self.address_of(0)]
        };
        self.add_node_with(local_config(seeds))
    }

    /// Starts one more node with its own config.
    pub fn add_node_with(&mut self, config: Config) -> usize {
        let handle = start_node(config, &self.clock);
        self.nodes.push(handle);
        self.nodes.len() - 1
    }

    /// Starts one more node with its own config and proof-of-work checkers.
    pub fn add_node_with_pow(&mut self, config: Config, pow: PowFactory) -> usize {
        let handle = start_node_with_pow(config, &self.clock, pow);
        self.nodes.push(handle);
        self.nodes.len() - 1
    }

    /// Mines a block on node `index`, on its best share and best block, with
    /// the transactions in its pool, and waits until the node holds it. The
    /// clock moves on by `seconds`.
    pub fn mine_block_now(&self, index: usize, miner: Address, seconds: u64) -> Hash256 {
        self.clock.advance(seconds);
        let now = self.clock.now();
        let id = self.call(index, move |node| {
            let block = make_block(node, miner, now);
            node.submit_block(block).expect("a mined block is taken")
        });
        self.wait_for_share(&[index], id);
        id
    }

    pub fn node(&self, index: usize) -> &NodeHandle {
        &self.nodes[index]
    }

    /// Runs `f` on node `index`.
    pub fn call<R: Send + 'static>(
        &self,
        index: usize,
        f: impl FnOnce(&mut Node) -> R + Send + 'static,
    ) -> R {
        self.nodes[index].call(f).expect("the node is running")
    }

    /// Waits until every node in `indices` is connected to all the others.
    pub fn wait_fully_connected(&self, indices: &[usize]) {
        for &index in indices {
            let want: Vec<_> = indices
                .iter()
                .filter(|other| **other != index)
                .map(|other| self.nodes[*other].peer_id())
                .collect();
            wait_until(30, "nodes connect", || {
                let peers = self.call(index, |node| node.connected_peers());
                want.iter().all(|peer| peers.contains(peer))
            });
        }
        // A node ignores what a peer sends by gossip before its handshake, and
        // reaches only the peers it knows to listen.
        for &index in indices {
            wait_until(30, "each has the others' handshake, and is heard", || {
                let ready = |node: &mut Node| node.network_peers().min(node.listening_peers());
                self.call(index, ready) >= indices.len() - 1
            });
        }
        // Let the gossip mesh settle.
        std::thread::sleep(Duration::from_millis(600));
    }

    /// Mines one share on node `index` for `miner`, on its best share and
    /// best block, as a miner would find it: a block if the work since the
    /// last block reaches the block difficulty, and a plain share otherwise.
    /// The clock moves on by the work it cost.
    pub fn mine(&self, index: usize, miner: Address) -> Mined {
        let (share_difficulty, block_difficulty) = self.call(index, move |node| {
            let chain = node.chain();
            let header = share_header_on(chain, chain.best_share(), miner, 0).unwrap();
            (
                header.share_difficulty,
                chain.best_block().next_block_difficulty().unwrap(),
            )
        });
        let as_block = {
            let mut work = self.work_since_block.lock().unwrap();
            let as_block = *work + share_difficulty >= block_difficulty;
            *work = if as_block {
                0
            } else {
                *work + share_difficulty
            };
            as_block
        };
        self.clock
            .advance(u64::try_from(share_difficulty / HASH_RATE).unwrap().max(1));
        let now = self.clock.now();
        let mined = self.call(index, move |node| {
            if as_block {
                let block = make_block(node, miner, now);
                let id = node.submit_block(block).expect("a mined block is taken");
                Mined { id, is_block: true }
            } else {
                let share = make_share(node, miner, now);
                let id = node.submit_share(share).expect("a mined share is taken");
                Mined {
                    id,
                    is_block: false,
                }
            }
        });
        // The node adds it once its proof of work is checked.
        self.wait_for_share(&[index], mined.id);
        mined
    }

    /// Mines on node `index` until it holds `count` more blocks.
    pub fn mine_blocks(&self, index: usize, miner: Address, count: u64, wait_for: &[usize]) {
        let target = self.best_height(index) + count;
        while self.best_height(index) < target {
            let mined = self.mine(index, miner);
            self.wait_for_share(wait_for, mined.id);
        }
    }

    /// Waits until every node in `indices` holds the share `id`.
    pub fn wait_for_share(&self, indices: &[usize], id: Hash256) {
        for &index in indices {
            wait_until(30, "a share reaches every node", || {
                self.call(index, move |node| node.chain().shares().contains(&id))
            });
        }
    }

    pub fn best_height(&self, index: usize) -> u64 {
        self.call(index, |node| node.chain().best_block().height())
    }

    pub fn best_block(&self, index: usize) -> Hash256 {
        self.call(index, |node| *node.chain().best_block().id())
    }

    pub fn best_share(&self, index: usize) -> Hash256 {
        self.call(index, |node| *node.chain().best_share().id())
    }

    /// `count` headers of a higher share version, as after a change of the
    /// rules, on the block at `height` of node `index`'s best chain. The
    /// clock moves on to the newest.
    pub fn newer_headers(&self, index: usize, height: u64, count: usize) -> Vec<Share> {
        use sc_pow::difficulty::{WindowEntry, next_block_difficulty};
        let (mut window, mut header, mut parent, newer) = self.call(index, move |node| {
            let chain = node.chain();
            let base = chain
                .blocks()
                .ancestor_at_height(chain.best_block().id(), height)
                .unwrap();
            (
                chain.blocks().difficulty_window(base),
                base.block().share_header.clone(),
                *base.id(),
                // One above every version whose rules this node knows.
                chain.rule_heights().newest_share_version() + 1,
            )
        });
        let mut headers = Vec::new();
        for at in 1..=count as u64 {
            let candidate = BlockCandidate {
                height: height + at,
                prev_block: parent,
                tx_root: Hash256::ZERO,
                state_root: Hash256::ZERO,
                block_difficulty: next_block_difficulty(&window).unwrap(),
            };
            header.version = newer;
            header.share_height += 1;
            header.prev_share = parent;
            header.timestamp += 120;
            header.block_commitment = block_candidate_id(&candidate);
            header.nonce = u64::try_from(candidate.block_difficulty).unwrap();
            parent = sc_crypto::share_id(&header);
            window.push(WindowEntry {
                timestamp: header.timestamp,
                difficulty: candidate.block_difficulty,
            });
            if window.len() > sc_primitives::constants::BLOCK_DIFFICULTY_WINDOW as usize + 1 {
                window.remove(0);
            }
            headers.push(Share {
                header: header.clone(),
                candidate,
            });
        }
        self.clock
            .advance(header.timestamp.saturating_sub(self.clock.now()));
        headers
    }

    /// Lets `minutes` pass, with a tick of node `index` in each.
    pub fn pass_minutes(&self, index: usize, minutes: u64) {
        for _ in 0..minutes {
            self.clock.advance(60);
            self.call(index, |node| node.tick_now()).unwrap();
        }
    }

    /// Makes node `index` answer as one that holds `headers`, blocks of
    /// newer rules, on top of the blocks it shares with the others.
    pub fn serve_newer(&self, index: usize, headers: Vec<Share>) {
        self.serve_newer_claiming(index, headers, |node, block, share, _| {
            node.claim_heights(block, share);
        });
    }

    /// [`Net::serve_newer`] that claims just the work those blocks have.
    pub fn serve_newer_honestly(&self, index: usize, headers: Vec<Share>) {
        self.serve_newer_claiming(index, headers, Node::claim);
    }

    fn serve_newer_claiming(
        &self,
        index: usize,
        headers: Vec<Share>,
        claim: impl FnOnce(&mut Node, u64, u64, u128) + Send + 'static,
    ) {
        let last = headers.last().unwrap();
        let (block, share) = (last.candidate.height, last.header.share_height + 1_000);
        let base = headers[0].candidate.prev_block;
        self.call(index, move |node| {
            let work = node.chain().blocks().get(&base).unwrap();
            let work = headers
                .iter()
                .fold(work.cumulative_difficulty(), |work, share| {
                    work + share.candidate.block_difficulty
                });
            claim(node, block, share, work);
            // Its chain, oldest first: the blocks it shares, then `headers`.
            let blocks = node.chain().blocks();
            let mut chain: Vec<Share> = blocks
                .chain_from(&base)
                .map(|stored| Share {
                    header: stored.block().share_header.clone(),
                    candidate: stored.block().candidate.clone(),
                })
                .collect();
            chain.reverse();
            chain.extend(headers);
            let ids: Vec<Hash256> = chain
                .iter()
                .map(|share| sc_crypto::share_id(&share.header))
                .collect();
            node.answer_headers_with(Box::new(move |locator| {
                let from = locator
                    .iter()
                    .find_map(|id| ids.iter().position(|held| held == id))
                    .map_or(1, |at| at + 1);
                chain[from..].iter().take(64).cloned().collect()
            }));
        });
    }

    /// Waits until every node in `indices` has the same best block and best
    /// share as the first.
    pub fn wait_agree(&self, indices: &[usize], seconds: u64) {
        wait_until(seconds, "nodes agree on the best block and share", || {
            let block = self.best_block(indices[0]);
            let share = self.best_share(indices[0]);
            indices
                .iter()
                .all(|index| self.best_block(*index) == block && self.best_share(*index) == share)
        });
    }
}

/// A share that is not a block, on the node's best share and best block,
/// with a nonce that meets its difficulty under the stand-in.
pub fn make_share(node: &Node, miner: Address, now: u64) -> Share {
    let chain = node.chain();
    let parent = chain.best_block();
    let mut header = share_header_on(chain, chain.best_share(), miner, now).unwrap();
    let candidate = BlockCandidate {
        height: parent.height() + 1,
        prev_block: *parent.id(),
        tx_root: tx_root(&[]),
        state_root: Hash256::ZERO,
        block_difficulty: parent.next_block_difficulty().unwrap(),
    };
    header.block_commitment = block_candidate_id(&candidate);
    header.nonce = u64::try_from(header.share_difficulty).unwrap();
    Share { header, candidate }
}

/// A block on the node's best share and best block, with the transactions a
/// miner would take from its pool, and a nonce that meets the block
/// difficulty under the stand-in.
pub fn make_block(node: &Node, miner: Address, now: u64) -> Block {
    let chain = node.chain();
    let parent = chain.best_block();
    let transactions = node.pool().select(
        chain.best_state(),
        chain.runtime(),
        NETWORK,
        MAX_BLOCK_SIZE / 2,
    );
    let mut share_header = share_header_on(chain, chain.best_share(), miner, now).unwrap();
    let candidate = candidate_on(chain, parent, &share_header, &transactions).unwrap();
    share_header.block_commitment = block_candidate_id(&candidate);
    share_header.nonce = u64::try_from(
        candidate
            .block_difficulty
            .max(share_header.share_difficulty),
    )
    .unwrap();
    Block {
        share_header,
        candidate,
        transactions,
    }
}

/// The network the tests run on.
pub const NETWORK: Network = Network::Testnet;

/// The stand-in for RandomX, slowed to about the time a RandomX hash takes
/// in light mode, so that a test can see what a node does while it checks.
pub struct SlowPow {
    inner: FakePow,
    delay: Duration,
}

impl SlowPow {
    pub fn factory(delay: Duration) -> PowFactory {
        Arc::new(move || {
            Box::new(SlowPow {
                inner: FakePow::new(),
                delay,
            }) as Box<dyn ProofOfWork>
        })
    }
}

impl ProofOfWork for SlowPow {
    fn pow_hash(
        &mut self,
        key: &Hash256,
        header: &sc_primitives::ShareHeader,
    ) -> Result<Hash256, sc_pow::randomx::RandomxError> {
        std::thread::sleep(self.delay);
        self.inner.pow_hash(key, header)
    }
}

/// The seconds the clock moves on before each block when only blocks are
/// mined. With the 10 seconds a share's work takes, blocks come every two
/// minutes, so the block difficulty stays put.
pub const BLOCK_GAP: u64 = 110;

/// Builds, in `dir`, a chain of `blocks` blocks mined by `miner`, one every
/// two minutes, with no plain shares, and returns the time of the last.
/// Rewards unlock at height 5,760, so a chain of 5,762 blocks gives the
/// miner coins to spend.
pub fn build_chain_in(dir: &std::path::Path, miner: Address, blocks: u64) -> u64 {
    build_chain_spaced(dir, miner, blocks, None)
}

/// Builds, in `dir`, a chain as an honest network makes it: before each of
/// `blocks` blocks, `shares` plain shares ten seconds apart, and the block
/// ten seconds after the last. Returns the time of the last block.
pub fn build_chain_with_shares(
    dir: &std::path::Path,
    miner: Address,
    blocks: u64,
    shares: u64,
) -> u64 {
    use sc_chain::{Chain, NativeRuntime};
    let mut chain = Chain::open(Box::new(NativeRuntime), dir).expect("a data dir opens");
    let mut pow = FakePow::new();
    let mut now = GENESIS_TIMESTAMP;
    for _ in 0..blocks {
        for _ in 0..shares {
            now += 10;
            let parent = chain.best_block();
            let mut header = share_header_on(&chain, chain.best_share(), miner, now).unwrap();
            let candidate = BlockCandidate {
                height: parent.height() + 1,
                prev_block: *parent.id(),
                tx_root: tx_root(&[]),
                state_root: Hash256::ZERO,
                block_difficulty: parent.next_block_difficulty().unwrap(),
            };
            header.block_commitment = block_candidate_id(&candidate);
            header.nonce = u64::try_from(header.share_difficulty).unwrap();
            chain
                .add_share(&Share { header, candidate }, now, &mut pow)
                .expect("a plain share on the best share is taken");
        }
        now += 10;
        let parent = chain.best_block();
        let mut share_header = share_header_on(&chain, chain.best_share(), miner, now).unwrap();
        let candidate = candidate_on(&chain, parent, &share_header, &[]).unwrap();
        share_header.block_commitment = block_candidate_id(&candidate);
        share_header.nonce = u64::try_from(
            candidate
                .block_difficulty
                .max(share_header.share_difficulty),
        )
        .unwrap();
        let block = Block {
            share_header,
            candidate,
            transactions: Vec::new(),
        };
        chain
            .add_block(&block, now, &mut pow)
            .expect("a block on the best block is taken");
    }
    now
}

/// Builds a chain as [`build_chain_in`] does, with the blocks `gap` seconds
/// apart if it is given: 120 keeps the block difficulty where it starts.
pub fn build_chain_spaced(
    dir: &std::path::Path,
    miner: Address,
    blocks: u64,
    gap: Option<u64>,
) -> u64 {
    build_chain_timed(dir, miner, blocks, |_, _, natural| gap.unwrap_or(natural))
}

/// [`build_chain_spaced`], with the seconds before each block from `gap`,
/// given the block's index, its block difficulty and the gap the helper
/// would take by itself. Returns the last block's time.
pub fn build_chain_timed(
    dir: &std::path::Path,
    miner: Address,
    blocks: u64,
    mut gap: impl FnMut(u64, u128, u64) -> u64,
) -> u64 {
    use sc_chain::{Chain, NativeRuntime};
    let mut chain = Chain::open(Box::new(NativeRuntime), dir).expect("a data dir opens");
    let mut pow = FakePow::new();
    let mut now = GENESIS_TIMESTAMP;
    for index in 0..blocks {
        let parent_share = chain.best_share();
        let probe = share_header_on(&chain, parent_share, miner, 0).unwrap();
        let natural = BLOCK_GAP + u64::try_from(probe.share_difficulty / HASH_RATE).unwrap();
        let difficulty = chain
            .best_block()
            .next_block_difficulty()
            .expect("the next block has a difficulty");
        now += gap(index, difficulty, natural);
        let parent = chain.best_block();
        let mut share_header = share_header_on(&chain, chain.best_share(), miner, now).unwrap();
        let candidate = candidate_on(&chain, parent, &share_header, &[]).unwrap();
        share_header.block_commitment = block_candidate_id(&candidate);
        share_header.nonce = u64::try_from(
            candidate
                .block_difficulty
                .max(share_header.share_difficulty),
        )
        .unwrap();
        let block = Block {
            share_header,
            candidate,
            transactions: Vec::new(),
        };
        chain
            .add_block(&block, now, &mut pow)
            .expect("a block on the best block is taken");
    }
    now
}

/// The heights of rules under which uncles across a lost block count from
/// `share_height` on.
pub fn deep_uncles_from(share_height: u64) -> sc_primitives::RuleHeights {
    sc_primitives::RuleHeights {
        deep_uncles: Some(share_height),
    }
}

/// A chain on disk that a test builds share by share, on any share it likes.
pub struct Builder {
    pub chain: sc_chain::Chain,
    pow: FakePow,
    pub now: u64,
}

impl Builder {
    /// A chain in `dir` whose rules change at `heights`. It goes on with what
    /// is there.
    pub fn open(dir: &std::path::Path, heights: sc_primitives::RuleHeights) -> Builder {
        use sc_chain::{Chain, NativeRuntime, Storage};
        let storage = Storage::open(dir).expect("a data dir opens");
        let chain = Chain::with_rule_heights(Box::new(NativeRuntime), storage, heights)
            .expect("the chain loads");
        let now = chain.best_share().header().timestamp;
        let pow = FakePow::new();
        Builder { chain, pow, now }
    }

    pub fn best_share(&self) -> Hash256 {
        *self.chain.best_share().id()
    }

    /// Adds a share on `parent`, ten seconds later: a block if asked. It
    /// lists the uncles a miner would.
    pub fn add(&mut self, parent: &Hash256, miner: Address, is_block: bool) -> Hash256 {
        self.now += 10;
        let chain = &self.chain;
        let share = chain.shares().get(parent).expect("the parent is here");
        let on = chain.blocks().get(share.newest_block());
        let on = on.expect("its block is here");
        let mut header = share_header_on(chain, &share, miner, self.now).unwrap();
        let candidate = candidate_on(chain, on, &header, &[]).unwrap();
        header.block_commitment = block_candidate_id(&candidate);
        let needs = if is_block {
            candidate.block_difficulty.max(header.share_difficulty)
        } else {
            header.share_difficulty
        };
        header.nonce = u64::try_from(needs).unwrap();
        if is_block {
            let block = Block {
                share_header: header,
                candidate,
                transactions: Vec::new(),
            };
            let added = self.chain.add_block(&block, self.now, &mut self.pow);
            added.expect("a valid block is taken")
        } else {
            let share = Share { header, candidate };
            let added = self.chain.add_share(&share, self.now, &mut self.pow);
            added.expect("a valid share is taken")
        }
    }

    /// Adds `blocks` blocks on the best share, each after `shares` plain
    /// shares. With none, they are two minutes apart, so that the difficulty
    /// stays where it is.
    pub fn extend(&mut self, miner: Address, blocks: u64, shares: u64) {
        for _ in 0..blocks {
            for _ in 0..shares {
                self.add(&self.best_share(), miner, false);
            }
            if shares == 0 {
                self.now += BLOCK_GAP;
            }
            self.add(&self.best_share(), miner, true);
        }
    }

    /// `loser` finds a block and two shares on it, and `winner` two blocks
    /// beside them, so that the first branch loses. The next shares can list
    /// it. Returns the lost block and the last share on it.
    pub fn lose_a_block(&mut self, winner: Address, loser: Address) -> (Hash256, Hash256) {
        let fork = self.best_share();
        let block = self.add(&fork, loser, true);
        let second = self.add(&block, loser, false);
        let last = self.add(&second, loser, false);
        let won = self.add(&fork, winner, true);
        let won = self.add(&won, winner, true);
        assert_eq!(*self.chain.best_block().id(), won);
        (block, last)
    }
}

/// Copies a data directory, which holds files only.
pub fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    let _ = std::fs::remove_dir_all(to);
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
}

/// A key for a test address made by [`address`].
pub fn signing_key(fill: u8) -> SigningKey {
    SigningKey::from_seed(&[fill; 32]).expect("a seed makes a key")
}

/// A signed transfer from the address made from `fill`, carrying its key
/// if the state stores none.
pub fn transfer(
    state: &sc_chain::State,
    fill: u8,
    nonce: u64,
    recipient: Address,
    amount: sc_primitives::Wisps,
    fee: sc_primitives::Wisps,
) -> sc_primitives::Transaction {
    use sc_primitives::constants::{
        CHAIN_ID_TESTNET, TRANSACTION_SIGNATURE_CONTEXT, TRANSACTION_VERSION,
    };
    let key = signing_key(fill);
    let sender = address(fill);
    let body = sc_primitives::TransactionBody {
        version: TRANSACTION_VERSION,
        chain_id: CHAIN_ID_TESTNET,
        scheme_id: SCHEME_ID_ML_DSA_87,
        sender,
        nonce,
        recipient,
        amount,
        fee,
        public_key: state
            .stored_key(&sender)
            .is_none()
            .then(|| key.public_key()),
    };
    let mut transaction = sc_primitives::Transaction {
        body,
        signature: Vec::new(),
    };
    transaction.signature = key
        .sign(&transaction.signing_bytes(), TRANSACTION_SIGNATURE_CONTEXT)
        .unwrap();
    transaction
}
