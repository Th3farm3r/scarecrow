//! A new node takes the work below a block that its release names as checked,
//! and everything else as before (DECISIONS.md, Q184).

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use common::{ALICE, BOB, Builder, CAROL, Net, TestClock, deep_uncles_from, local_config};
use sc_crypto::block_candidate_id;
use sc_net::headers::{HeaderError, HeadersToCheckpoint, Towards};
use sc_primitives::{Checkpoint, Hash256, RuleHeights, Share};
use sc_sharechain::persist::{SHARE_HEIGHTS, UNDECIDED_SHARES};
use sc_sharechain::{Work, payout_window_weights};

const DEEP_FROM: u64 = 60;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "scarecrow-checkpoint-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A chain with uncles beside it, lost blocks and uncles across them. Returns
/// its last time and its blocks' IDs, by height from 0.
fn build(dir: &Path, rounds: u64) -> (u64, Vec<Hash256>) {
    let mut builder = Builder::open(dir, deep_uncles_from(DEEP_FROM));
    for _ in 0..rounds {
        builder.extend(*ALICE, 2, 5);
        // Two shares on one: the next lists the one that lost.
        let on = builder.best_share();
        builder.add(&on, *BOB, false);
        builder.add(&on, *CAROL, false);
        builder.extend(*ALICE, 1, 2);
        builder.lose_a_block(*CAROL, *BOB);
    }
    builder.extend(*ALICE, 1, 3);
    let blocks = builder.chain.blocks();
    let mut ids: Vec<Hash256> = blocks
        .chain_from(builder.chain.best_block().id())
        .map(|block| *block.id())
        .collect();
    ids.reverse();
    (builder.now, ids)
}

/// What a node holds: each share with the newest block on its chain, whether
/// it has a hash, and whether it is a block, and what each block pays.
#[derive(Debug, PartialEq)]
struct Held {
    best: (Hash256, Hash256),
    shares: BTreeSet<(Hash256, Hash256, bool)>,
    payouts: Vec<String>,
    state: String,
}

fn held(net: &Net, index: usize) -> (Held, BTreeSet<Hash256>) {
    net.call(index, |node| {
        let chain = node.chain();
        let mut vouched = BTreeSet::new();
        let shares = chain
            .shares()
            .iter()
            .map(|share| {
                match share.work().unwrap() {
                    Work::Hashed(hash) => assert_eq!(share.pow_hash(), Some(&hash)),
                    Work::Vouched { .. } => {
                        assert_eq!(share.pow_hash(), None);
                        vouched.insert(*share.id());
                    }
                }
                (*share.id(), *share.newest_block(), share.is_block_by_work())
            })
            .collect();
        let payouts = chain
            .blocks()
            .iter()
            .filter(|block| block.height() > 0)
            .map(|block| {
                let header = &block.block().share_header;
                format!(
                    "{:?}",
                    payout_window_weights(chain.shares(), header).unwrap()
                )
            })
            .collect();
        let held = Held {
            best: (*chain.best_block().id(), *chain.best_share().id()),
            shares,
            payouts,
            state: format!("{:?}", chain.best_state()),
        };
        (held, vouched)
    })
}

struct Scene {
    net: Net,
    seed: usize,
    blocks: Vec<Hash256>,
}

impl Scene {
    fn new(dir: &Path, rounds: u64) -> Scene {
        let (now, blocks) = build(dir, rounds);
        let mut net = Net::start_at(0, TestClock::at(now));
        let seed = net.add_node_with(config(&net, &[], Some(dir.to_path_buf()), None));
        Scene { net, seed, blocks }
    }

    fn checkpoint(&self, height: u64) -> Checkpoint {
        Checkpoint {
            block: self.blocks[usize::try_from(height).unwrap()],
            height,
        }
    }

    fn fresh(&mut self, checkpoint: Option<Checkpoint>, dir: Option<PathBuf>) -> usize {
        let config = config(&self.net, &[self.seed], dir, checkpoint);
        self.net.add_node_with(config)
    }

    /// Stops the node that was added last, and returns its height.
    fn stop(&mut self, index: usize) -> u64 {
        let height = self
            .net
            .call(index, |node| node.chain().best_block().height());
        assert_eq!(index + 1, self.net.nodes.len());
        self.net.nodes.pop().unwrap().shutdown().unwrap();
        height
    }

    /// The ancestors of a block's share, which are what it vouches for.
    fn ancestors(&self, block: Hash256) -> BTreeSet<Hash256> {
        self.net.call(self.seed, move |node| {
            let shares = node.chain().shares();
            shares
                .chain_from(&block)
                .skip(1)
                .filter(|share| share.height() > 0)
                .map(|share| *share.id())
                .collect()
        })
    }
}

fn config(
    net: &Net,
    seeds: &[usize],
    data_dir: Option<PathBuf>,
    checkpoint: Option<Checkpoint>,
) -> sc_net::Config {
    let mut config = local_config(seeds.iter().map(|seed| net.address_of(*seed)).collect());
    config.rule_heights = RuleHeights {
        deep_uncles: Some(DEEP_FROM),
    };
    config.data_dir = data_dir;
    config.checkpoint = checkpoint;
    config
}

/// The designer's first two tests: the same store with and without it, and as
/// many hashes as there are uncles and newer shares.
#[test]
fn a_new_node_ends_with_the_same_chain_and_hashes_the_rest_only() {
    let dir = folder("same");
    let mut scene = Scene::new(&dir, 14);
    let top = scene.blocks.len() as u64 - 1;
    let named = scene.checkpoint(top - 10);
    let with = scene.fresh(Some(named), None);
    let without = scene.fresh(None, None);
    scene.net.wait_agree(&[scene.seed, with, without], 60);

    // Against one that hashed everything: the seed also holds shares that no
    // other lists, and sync does not bring those.
    let (expected, none) = held(&scene.net, without);
    assert!(none.is_empty());
    let (got, vouched) = held(&scene.net, with);
    assert_eq!(got, expected);
    // Exactly the ancestors: not the checkpoint's own share, and no uncle.
    assert_eq!(vouched, scene.ancestors(named.block));
    let stats = scene.net.call(with, |node| node.stats());
    assert_eq!(stats.vouched_for, vouched.len() as u64);
    assert_eq!(stats.pow_checks, (got.shares.len() - vouched.len()) as u64);
    let blocks = got
        .shares
        .iter()
        .filter(|(id, _, is_block)| *is_block && vouched.contains(id));
    assert_eq!(blocks.count() as u64, named.height - 1);
    let all = scene.net.call(without, |node| node.stats());
    assert_eq!(all.vouched_for, 0);
    assert!(all.pow_checks > 2 * stats.pow_checks);
    drop(scene);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// It is no reason to refuse a chain: one without it is followed, every hash
/// checked, and who sent it is not blamed.
#[test]
fn a_chain_without_the_named_block_is_followed_all_the_same() {
    let dir = folder("without");
    let mut scene = Scene::new(&dir, 6);
    let named = Checkpoint {
        block: Hash256([9; 32]),
        height: 20,
    };
    let fresh = scene.fresh(Some(named), None);
    scene.net.wait_agree(&[scene.seed, fresh], 60);
    let stats = scene.net.call(fresh, |node| node.stats());
    assert_eq!(stats.vouched_for, 0);
    let (got, vouched) = held(&scene.net, fresh);
    assert!(vouched.is_empty());
    assert_eq!(stats.pow_checks, got.shares.len() as u64);
    assert_eq!(scene.net.call(fresh, |node| node.network_peers()), 1);

    // Nor is a network whose chain is not that long yet.
    let high = Checkpoint {
        block: Hash256([9; 32]),
        height: 10_000,
    };
    let fresh = scene.fresh(Some(high), None);
    scene.net.wait_agree(&[scene.seed, fresh], 60);
    assert_eq!(scene.net.call(fresh, |node| node.stats()).vouched_for, 0);
    drop(scene);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A peer may send what it likes on the way there. It costs no hash, and the
/// next peer is asked.
#[test]
fn the_next_peer_is_asked_when_one_does_not_show_it() {
    let dir = folder("next");
    let mut scene = Scene::new(&dir, 8);
    let top = scene.blocks.len() as u64 - 1;
    let named = scene.checkpoint(top - 5);
    // The same chain, but it answers with headers that stop early at first.
    let liar_dir = folder("next-liar");
    build(&liar_dir, 8);
    let liar = scene
        .net
        .add_node_with(config(&scene.net, &[], Some(liar_dir.clone()), None));
    let stop: Vec<Share> = scene.net.call(liar, |node| {
        let chain = node.chain();
        sc_net::headers::headers_after(chain, &[*chain.blocks().genesis_id()], 5)
    });
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let count = asked.clone();
    scene.net.call(liar, move |node| {
        node.answer_headers_with(Box::new(move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            stop.clone()
        }));
    });
    let config = config(&scene.net, &[liar], None, Some(named));
    let fresh = scene.net.add_node_with(config);
    common::wait_until(30, "the liar is asked", || {
        asked.load(std::sync::atomic::Ordering::SeqCst) > 0
    });
    assert_eq!(scene.net.call(fresh, |node| node.stats()).pow_checks, 0);
    let seed = scene.net.address_of(scene.seed);
    scene.net.call(fresh, move |node| node.dial(seed));
    scene.net.wait_agree(&[scene.seed, fresh], 60);
    drop(scene);
    for dir in [dir, liar_dir] {
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// What a peer can do with the headers it sends on the way: nothing but end
/// them. Only IDs are kept, and no more than there are blocks up to the
/// checkpoint.
#[test]
fn headers_on_the_way_are_checked_and_only_their_ids_are_kept() {
    let dir = folder("headers");
    let (_, ids) = build(&dir, 20);
    let source = Builder::open(&dir, deep_uncles_from(DEEP_FROM)).chain;
    let all: Vec<Share> = ids[1..]
        .iter()
        .map(|id| {
            let block = source.blocks().get(id).unwrap().block();
            Share {
                header: block.share_header.clone(),
                candidate: block.candidate.clone(),
            }
        })
        .collect();
    assert!(all.len() > 80);
    let named = Checkpoint {
        block: ids[70],
        height: 70,
    };
    let empty = folder("headers-empty");
    let chain = Builder::open(&empty, deep_uncles_from(DEEP_FROM)).chain;
    let start = || HeadersToCheckpoint::new(named);

    // The whole way, in two answers. What lies above is left.
    let mut headers = start();
    let first = headers.take(&chain, &all[..64], 64).unwrap();
    assert!(matches!(first, Towards::More));
    assert_eq!((headers.len(), headers.tip()), (64, Some(ids[64])));
    let Towards::Reached(vouched) = headers.take(&chain, &all[64..], 64).unwrap() else {
        panic!("the checkpoint is among them");
    };
    assert_eq!(headers.len(), 70);
    assert!(vouched.vouch_for(&ids[69]).is_some());
    assert!(vouched.vouch_for(&ids[70]).is_none());
    assert!(vouched.vouch_for(&ids[71]).is_none());

    // Another block at that height, and a chain that ends before it.
    let mut other = HeadersToCheckpoint::new(Checkpoint {
        block: ids[71],
        height: 70,
    });
    assert!(matches!(
        other.take(&chain, &all, 64),
        Ok(Towards::Elsewhere)
    ));
    assert_eq!(other.len(), 70);
    let short = start().take(&chain, &all[..63], 64);
    assert!(matches!(short, Ok(Towards::Elsewhere)));
    assert!(matches!(
        start().take(&chain, &[], 64),
        Ok(Towards::Elsewhere)
    ));

    // One header is wrong in some way, or missing.
    let refused = |change: &dyn Fn(&mut Vec<Share>)| {
        let mut headers = all[..64].to_vec();
        change(&mut headers);
        start().take(&chain, &headers, 64).unwrap_err()
    };
    let error = refused(&|headers| drop(headers.remove(0)));
    assert!(matches!(error, HeaderError::UnknownStart(_)), "{error}");
    let error = refused(&|headers| drop(headers.remove(9)));
    assert!(matches!(error, HeaderError::NotLinked(_)), "{error}");
    let error = refused(&|headers| headers[9].header.version += 1);
    assert!(matches!(error, HeaderError::WrongVersion(_)), "{error}");
    let error = refused(&|headers| headers[9].candidate.state_root = Hash256::ZERO);
    assert!(
        matches!(error, HeaderError::CommitmentDoesNotMatch(_)),
        "{error}"
    );
    let error = refused(&|headers| {
        headers[63].candidate.block_difficulty -= 1;
        headers[63].header.block_commitment = block_candidate_id(&headers[63].candidate);
    });
    assert!(matches!(error, HeaderError::WrongDifficulty(_)), "{error}");
    drop((source, chain));
    for dir in [dir, empty] {
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Takes out the tables that are made from the shares (Q183). The next start
/// makes them again, and has to tell blocks without their hashes.
fn forget_index(dir: &Path) {
    let db = redb::Database::open(dir.join(sc_chain::storage::DATABASE_FILE)).unwrap();
    let txn = db.begin_write().unwrap();
    assert!(txn.delete_table(SHARE_HEIGHTS).unwrap());
    assert!(txn.delete_table(UNDECIDED_SHARES).unwrap());
    txn.commit().unwrap();
}

/// Stopped on the way and started again, with the checkpoint or without it,
/// a node gets to the same chain.
#[test]
fn a_node_stopped_on_the_way_goes_on_with_it_or_without() {
    let dir = folder("stopped");
    let mut scene = Scene::new(&dir, 40);
    let top = scene.blocks.len() as u64 - 1;
    let named = scene.checkpoint(top - 5);
    let whole = scene.fresh(None, None);
    scene.net.wait_agree(&[scene.seed, whole], 60);
    let expected = held(&scene.net, whole).0;
    for (again, name) in [(Some(named), "stopped-with"), (None, "stopped-without")] {
        let own = folder(name);
        let fresh = scene.fresh(Some(named), Some(own.clone()));
        common::wait_until(60, "it is on the way", || {
            scene
                .net
                .call(fresh, |node| node.chain().best_block().height() >= 20)
        });
        let at = scene.stop(fresh);
        assert!(at < top, "it was stopped on the way, at {at}");
        if again.is_none() {
            forget_index(&own);
        }
        let next = scene.fresh(again, Some(own.clone()));
        scene.net.wait_agree(&[scene.seed, next], 60);
        let (got, vouched) = held(&scene.net, next);
        assert_eq!(got, expected);
        assert!(!vouched.is_empty());
        let all = scene.ancestors(named.block);
        assert!(vouched.is_subset(&all));
        assert_eq!(vouched == all, again.is_some());
        scene.stop(next);
        std::fs::remove_dir_all(&own).unwrap();
    }
    drop(scene);
    std::fs::remove_dir_all(&dir).unwrap();
}
