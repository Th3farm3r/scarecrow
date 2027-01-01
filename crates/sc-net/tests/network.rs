//! The network tests of the specification, on local nodes.

mod common;
#[path = "../../../testing/disk.rs"]
mod disk;

use std::time::{Duration, Instant};

use common::{ALICE, BOB, CAROL, Net, local_config, wait_until};
use disk::Disk;
use sc_chain::state_root::state_root;
use sc_chain::storage::{DATABASE_FILE, Storage};
use sc_chain::{Chain, NativeRuntime};
use sc_primitives::Hash256;

/// The ID and state root of every block on a node's best chain, from the
/// genesis block up.
fn best_chain(net: &Net, index: usize) -> Vec<(Hash256, Hash256)> {
    net.call(index, |node| {
        let chain = node.chain();
        let mut blocks: Vec<(Hash256, Hash256)> = chain
            .blocks()
            .chain_from(chain.best_block().id())
            .map(|block| (*block.id(), block.block().candidate.state_root))
            .collect();
        blocks.reverse();
        blocks
    })
}

#[test]
fn three_local_nodes_mine_200_blocks_and_agree_on_every_state_root() {
    let net = Net::start(3);
    let all = [0, 1, 2];
    net.wait_fully_connected(&all);

    // Each node has its own miner, and they take turns.
    let miners = [*ALICE, *BOB, *CAROL];
    let mut turn = 0;
    while net.best_height(0) < 200 {
        let mined = net.mine(turn % 3, miners[turn % 3]);
        net.wait_for_share(&all, mined.id);
        turn += 1;
    }
    net.wait_agree(&all, 30);

    let reference = best_chain(&net, 0);
    assert_eq!(reference.len(), 201);
    for index in [1, 2] {
        assert_eq!(best_chain(&net, index), reference, "node {index}");
    }
    // Every node's state after the best block has the best block's root.
    for index in all {
        let (root, expected) = net.call(index, |node| {
            let chain = node.chain();
            (
                state_root(chain.best_state()),
                chain.best_block().block().candidate.state_root,
            )
        });
        assert_eq!(root, expected);
    }
}

/// Sums what an address holds: its balance and every locked bucket.
fn holdings(net: &Net, index: usize, address: sc_primitives::Address) -> u128 {
    net.call(index, move |node| {
        let state = node.chain().best_state();
        let locked: u128 = state
            .lock_ledger()
            .filter(|(_, owner, _)| **owner == address)
            .map(|(_, _, wisps)| u128::from(wisps))
            .sum();
        u128::from(state.balance(&address)) + locked
    })
}

#[test]
fn two_miners_with_a_3_to_1_hash_rate_receive_rewards_close_to_3_to_1() {
    let net = Net::start(2);
    let all = [0, 1];
    net.wait_fully_connected(&all);

    // Of every four shares, alice's node finds three and bob's one.
    let mut turn = 0;
    while net.best_height(0) < 60 {
        let mined = if turn % 4 == 3 {
            net.mine(1, *BOB)
        } else {
            net.mine(0, *ALICE)
        };
        net.wait_for_share(&all, mined.id);
        turn += 1;
    }
    net.wait_agree(&all, 30);

    let alice = holdings(&net, 0, *ALICE);
    let bob = holdings(&net, 0, *BOB);
    assert_eq!(alice, holdings(&net, 1, *ALICE));
    assert!(bob > 0);
    // Within 10% of 3 to 1.
    let ratio_x100 = alice * 100 / bob;
    assert!(
        (270..=330).contains(&ratio_x100),
        "alice {alice} bob {bob}: ratio {ratio_x100}/100"
    );
}

#[test]
fn a_split_network_heals_and_both_sides_converge_on_the_heavier_chain() {
    let net = Net::start(3);
    let all = [0, 1, 2];
    net.wait_fully_connected(&all);
    net.mine_blocks(0, *ALICE, 5, &all);
    net.wait_agree(&all, 30);

    // Node 2 is cut off.
    net.call(2, |node| node.pause());
    let isolated = net.node(2).peer_id();
    common::wait_until(30, "the split", || {
        net.call(2, |node| node.connected_peers().is_empty())
            && [0, 1].iter().all(|index| {
                !net.call(*index, |node| node.connected_peers())
                    .contains(&isolated)
            })
    });

    // Each side mines on its own. The side of one node mines more blocks,
    // so its chain is the heavier, and the two nodes on the other side
    // must reorganize to it.
    for _ in 0..3 {
        let height = net.best_height(0);
        while net.best_height(0) == height {
            let mined = net.mine(0, *ALICE);
            net.wait_for_share(&[0, 1], mined.id);
        }
    }
    net.mine_blocks(2, *CAROL, 6, &[2]);
    let heavier = net.best_block(2);
    let lighter = net.best_block(0);
    assert_ne!(heavier, lighter);
    let weight = |index: usize| {
        net.call(index, |node| {
            node.chain().best_block().cumulative_difficulty()
        })
    };
    assert!(weight(2) > weight(0));

    // The split heals.
    net.call(2, |node| node.resume());
    net.wait_agree(&all, 60);
    for index in all {
        assert_eq!(net.best_block(index), heavier, "node {index}");
    }
    // The lighter side's blocks are still known where they were mined.
    assert!(net.call(0, move |node| node.chain().blocks().get(&lighter).is_some()));
}

#[test]
fn a_block_with_one_wrong_payout_is_rejected_by_every_node() {
    let mut net = Net::start(3);
    // A fourth node that will send the bad block to all three.
    let rogue = net.add_node();
    let all = [0, 1, 2, rogue];
    net.wait_fully_connected(&all);
    net.mine_blocks(0, *ALICE, 3, &all);
    for _ in 0..4 {
        let mined = net.mine(1, *BOB);
        net.wait_for_share(&all, mined.id);
    }
    net.wait_agree(&all, 30);
    let best_before = net.best_block(0);

    net.clock.advance(10);
    let now = sc_net::Clock::now(net.clock.as_ref());
    let bad_id = net.call(rogue, move |node| {
        let block = wrong_payout_block(node, now);
        let id = sc_crypto::share_id(&block.share_header);
        node.broadcast_block(&block);
        id
    });

    for index in [0, 1, 2] {
        common::wait_until(30, "the bad block is judged", || {
            net.call(index, |node| node.stats().offences) >= 1
        });
        let (known, best) = net.call(index, move |node| {
            (
                node.chain().blocks().get(&bad_id).is_some(),
                *node.chain().best_block().id(),
            )
        });
        assert!(!known, "node {index} took the block");
        assert_eq!(best, best_before, "node {index}");
    }
}

/// A block on the node's best block that is right in every way but one:
/// one wisp of one miner's payout goes to another address.
fn wrong_payout_block(node: &sc_net::Node, now: u64) -> sc_primitives::Block {
    use sc_chain::emission::block_rewards;
    use sc_chain::template::{candidate_on, share_header_on};
    use sc_chain::{credit_rewards, divide_miner_pool, release_matured_buckets};
    use sc_crypto::block_candidate_id;
    use sc_sharechain::payout_window_weights;

    let chain = node.chain();
    let parent = chain.best_block();
    let height = parent.height() + 1;
    let mut header = share_header_on(chain, chain.best_share(), *ALICE, now).unwrap();
    let mut candidate = candidate_on(chain, parent, &header, &[]).unwrap();

    let mut state = chain.state_after(parent.id()).unwrap();
    release_matured_buckets(&mut state, height).unwrap();
    let weights = payout_window_weights(chain.shares(), &header).unwrap();
    let rewards = block_rewards(height, 0);
    let mut payouts = divide_miner_pool(rewards.miner_pool, &weights, header.miner)
        .unwrap()
        .miners;
    assert!(payouts.iter().any(|(miner, _)| *miner == *BOB));
    for (miner, wisps) in &mut payouts {
        if *miner == *BOB {
            *wisps -= 1;
        }
    }
    payouts.push((*CAROL, 1));
    credit_rewards(&mut state, height, 0, &payouts).unwrap();
    candidate.state_root = state_root(&state);

    header.block_commitment = block_candidate_id(&candidate);
    header.nonce = u64::try_from(candidate.block_difficulty.max(header.share_difficulty)).unwrap();
    sc_primitives::Block {
        share_header: header,
        candidate,
        transactions: Vec::new(),
    }
}

#[test]
fn a_new_node_syncs_from_genesis_past_the_pruning_limit_and_reaches_the_same_tip() {
    use sc_primitives::constants::SHARE_PRUNE_AFTER_SECS;

    let mut net = Net::start(2);
    let all = [0, 1];
    net.wait_fully_connected(&all);
    net.mine_blocks(0, *ALICE, 10, &all);

    // A share off the best share chain: a second child of a share five
    // below the tip, which can never be an uncle.
    let orphan = net.call(0, |node| {
        let chain = node.chain();
        let tip = chain.best_share();
        let deep = chain
            .shares()
            .ancestor_at_height(tip.id(), tip.height() - 5)
            .unwrap();
        // Its candidate must build on a block on its own share chain: the
        // one `deep`'s candidate named.
        (*deep.id(), deep.share().candidate.prev_block)
    });
    let now = sc_net::Clock::now(net.clock.as_ref());
    let orphan_id = net.call(0, move |node| {
        use sc_chain::template::share_header_on;
        let chain = node.chain();
        let (deep, block) = orphan;
        let parent_block = chain.blocks().get(&block).unwrap();
        let mut header =
            share_header_on(chain, &chain.shares().get(&deep).unwrap(), *BOB, now).unwrap();
        header.uncles = Default::default();
        let candidate = sc_primitives::BlockCandidate {
            height: parent_block.height() + 1,
            prev_block: block,
            tx_root: sc_crypto::tx_root(&[]),
            state_root: Hash256::ZERO,
            block_difficulty: parent_block.next_block_difficulty().unwrap(),
        };
        header.block_commitment = sc_crypto::block_candidate_id(&candidate);
        header.nonce = u64::try_from(header.share_difficulty).unwrap();
        node.submit_share(sc_primitives::Share { header, candidate })
            .unwrap()
    });
    net.wait_for_share(&[0], orphan_id);
    net.mine_blocks(1, *BOB, 3, &all);

    // A week passes, and mining goes on.
    net.clock.advance(SHARE_PRUNE_AFTER_SECS);
    net.mine_blocks(0, *ALICE, 3, &all);
    net.mine_blocks(1, *BOB, 2, &all);
    net.wait_agree(&all, 30);
    for index in all {
        assert!(
            !net.call(index, move |node| node
                .chain()
                .shares()
                .contains(&orphan_id)),
            "node {index} still holds the orphan share"
        );
    }

    // A new node joins and syncs from genesis.
    let newcomer = net.add_node();
    net.wait_agree(&[0, 1, newcomer], 120);
    assert_eq!(best_chain(&net, newcomer), best_chain(&net, 0));
    let roots = |index: usize| net.call(index, |node| state_root(node.chain().best_state()));
    assert_eq!(roots(newcomer), roots(0));
}

#[test]
fn a_node_stays_connected_to_its_peers_while_it_checks_a_long_run_of_shares_during_sync() {
    let mut net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    net.mine_blocks(0, *ALICE, 15, &[0, 1]);
    let shares = net.call(0, |node| node.chain().best_share().height());

    // A slow newcomer: each check takes 100 ms, eight times a RandomX hash
    // in light mode on a desktop, and it has two worker threads.
    let mut config = local_config(vec![net.address_of(0), net.address_of(1)]);
    config.pow_workers = 2;
    let newcomer =
        net.add_node_with_pow(config, common::SlowPow::factory(Duration::from_millis(100)));
    let peers = [net.node(0).peer_id(), net.node(1).peer_id()];
    wait_until(30, "the newcomer connects", || {
        let connected = net.call(newcomer, |node| node.connected_peers());
        peers.iter().all(|peer| connected.contains(peer))
    });

    // While it syncs, it answers at once and keeps both peers.
    let target = net.best_share(0);
    let mut slowest = Duration::ZERO;
    let mut busy_samples = 0;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let asked = Instant::now();
        let (connected, has_tip, checking) = net.call(newcomer, move |node| {
            (
                node.connected_peers(),
                node.chain().shares().contains(&target),
                node.checks_in_progress(),
            )
        });
        slowest = slowest.max(asked.elapsed());
        if checking > 0 {
            busy_samples += 1;
        }
        assert!(
            peers.iter().all(|peer| connected.contains(peer)),
            "the newcomer lost a peer during sync"
        );
        if has_tip {
            break;
        }
        if Instant::now() >= deadline {
            let report = net.call(newcomer, |node| {
                format!(
                    "share {} block {} stats {:?} checking {}",
                    node.chain().best_share().height(),
                    node.chain().best_block().height(),
                    node.stats(),
                    node.checks_in_progress()
                )
            });
            panic!("timed out waiting for sync: {report}, tip at {shares}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    net.wait_agree(&[0, 1, newcomer], 30);
    let checked = net.call(newcomer, |node| node.stats().pow_checks);
    assert!(
        checked >= shares,
        "the newcomer checked {checked} hashes for {shares} shares"
    );
    // Checking took about nine seconds, and the node was seen at it, yet it
    // answered every question within a second. A node that checked even
    // one batch of shares on its event loop would take seconds to answer.
    assert!(
        busy_samples >= 5,
        "the node was seen checking {busy_samples} times"
    );
    assert!(
        slowest < Duration::from_secs(1),
        "the node took {slowest:?} to answer while it checked shares"
    );
}

#[test]
fn a_transaction_in_a_block_undone_by_a_reorganization_returns_to_the_pool_and_is_mined_again() {
    // Rewards unlock after 5,760 blocks. Both nodes start from one chain of
    // 5,762 blocks mined by Alice, built once and copied.
    let base = std::env::temp_dir().join(format!("scarecrow-test-reorg-{}", std::process::id()));
    let built = base.join("built");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&built).unwrap();
    let last = common::build_chain_in(&built, *ALICE, 5_762);
    let mut net = Net::start_at(0, common::TestClock::at(last));
    let mut node_with = |name: &str| {
        let dir = base.join(name);
        common::copy_dir(&built, &dir);
        let mut config = local_config(Vec::new());
        config.data_dir = Some(dir);
        net.add_node_with(config)
    };
    let (a, b) = (node_with("a"), node_with("b"));
    assert_eq!(net.best_block(a), net.best_block(b));
    assert!(net.call(a, |node| node.connected_peers().is_empty()));

    // Apart, node A takes Alice's transfer and mines it into a block.
    let transfer = net.call(a, |node| {
        common::transfer(node.chain().best_state(), 1, 0, *BOB, 1_000_000, 1_000_000)
    });
    let transfer_id = sc_crypto::transaction_id(&transfer);
    net.call(a, move |node| node.submit_transaction(transfer))
        .expect("the transfer enters the pool");
    let block_a = net.mine_block_now(a, *ALICE, common::BLOCK_GAP);
    let in_block = |index: usize, block: Hash256| {
        net.call(index, move |node| {
            node.chain()
                .blocks()
                .get(&block)
                .unwrap()
                .block()
                .transactions
                .iter()
                .any(|tx| sc_crypto::transaction_id(tx) == transfer_id)
        })
    };
    assert!(in_block(a, block_a));
    assert!(!net.call(a, move |node| node.pool().contains(&transfer_id)));

    // Node B, which never saw it, mines two blocks: a heavier chain.
    net.mine_block_now(b, *CAROL, common::BLOCK_GAP);
    let tip_b = net.mine_block_now(b, *CAROL, common::BLOCK_GAP);

    // They meet. A takes B's chain, which undoes A's block, and the
    // transfer goes back into A's pool.
    let address_a = net.address_of(a);
    net.call(b, move |node| node.dial(address_a));
    wait_until(60, "node A reorganizes to node B's chain", || {
        net.best_block(a) == tip_b
    });
    wait_until(10, "the transfer returns to the pool", || {
        net.call(a, move |node| node.pool().contains(&transfer_id))
    });

    // It is mined again, on the chain both nodes now follow.
    let again = net.mine_block_now(a, *ALICE, common::BLOCK_GAP);
    assert!(in_block(a, again));
    net.wait_agree(&[a, b], 30);
    assert!(in_block(b, again));
    assert!(!net.call(a, move |node| node.pool().contains(&transfer_id)));
    drop(net);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_node_far_behind_does_not_ask_for_the_newest_shares() {
    // They build on blocks it lacks, so they could only wait, and it would
    // try all of them again after each block.
    const BLOCKS: u64 = 2_500;
    let dir = std::env::temp_dir().join(format!("scarecrow-test-behind-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let now = common::build_chain_in(&dir, *ALICE, BLOCKS);
    let mut net = Net::start_at(0, common::TestClock::at(now));
    let mut config = local_config(vec![]);
    config.data_dir = Some(dir.clone());
    net.add_node_with(config);
    let newest = net.best_share(0);

    // Housekeeping often, for many chances to ask for the wrong thing.
    let mut config = local_config(vec![net.address_of(0)]);
    config.tick = Duration::from_millis(20);
    let newcomer = net.add_node_with(config);
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let (height, early) = net.call(newcomer, move |node| {
            (node.chain().best_block().height(), node.is_waiting(&newest))
        });
        if height + u64::from(sc_net::protocol::MAX_HEADERS_PER_REQUEST) >= BLOCKS {
            break;
        }
        assert!(!early, "the newest share waits at block {height}");
        assert!(Instant::now() < deadline, "sync stands at block {height}");
        std::thread::sleep(Duration::from_millis(5));
    }
    net.wait_agree(&[0, newcomer], 60);
    drop(net);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scratch folder of this name, not there yet.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("scarecrow-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn old_blocks_wait_for_the_disk_for_a_few_seconds_at_most() {
    const BLOCKS: u64 = 1_510;
    let dir = scratch("disk");
    let newest = common::build_chain_in(&dir, *ALICE, BLOCKS);
    // The whole chain is old: the newcomer hears nothing new that would write
    // the rest out.
    let now = newest + 2 * sc_chain::chain::OLD_AFTER_SECS;
    let mut net = Net::start_at(0, common::TestClock::at(now));
    let mut config = local_config(vec![]);
    config.data_dir = Some(dir.clone());
    net.add_node_with(config);
    let newcomer = net.add_node();
    let waiting = |net: &Net| net.call(newcomer, |node| node.chain().storage().unwritten_commits());

    let mut most = 0;
    wait_until(120, "the newcomer to sync", || {
        most = most.max(waiting(&net));
        net.best_height(newcomer) == BLOCKS
    });
    assert!(most > 1, "every commit waited for the disk");
    let limit = sc_chain::storage::WRITE_OUT_TIME.as_secs() + 3;
    wait_until(limit, "the rest to be on the disk", || waiting(&net) == 0);

    // What is new is on the disk as soon as the node holds it.
    for miner in [0, newcomer] {
        for _ in 0..10 {
            let mined = net.mine(miner, *BOB);
            net.wait_for_share(&[0, newcomer], mined.id);
            assert_eq!(waiting(&net), 0);
        }
    }
    drop(net);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_node_that_lost_power_while_it_caught_up_syncs_on_to_the_same_tip() {
    const BLOCKS: u64 = 400;
    let dir = scratch("power-source");
    let now = common::build_chain_in(&dir, *ALICE, BLOCKS);
    let blocks: Vec<sc_primitives::Block> = {
        let source = Chain::open(Box::new(NativeRuntime), &dir).unwrap();
        (1..=BLOCKS)
            .map(|height| {
                let best = *source.best_block().id();
                let block = source.blocks().ancestor_at_height(&best, height).unwrap();
                block.block().clone()
            })
            .collect()
    };
    let mut net = Net::start_at(0, common::TestClock::at(now));
    let mut config = local_config(vec![]);
    config.data_dir = Some(dir.clone());
    net.add_node_with(config);

    // Where the power goes, and how many of 4 unflushed writes the disk kept.
    for (round, (last, kept)) in [(37, 0), (151, 1), (222, 2), (303, 3), (389, 4)]
        .into_iter()
        .enumerate()
    {
        let disk = Disk::default();
        let storage = Storage::with_backend(disk.clone()).unwrap();
        let mut chain = Chain::with_storage(Box::new(NativeRuntime), storage).unwrap();
        let mut pow = common::fake_pow::FakePow::new();
        for block in &blocks[..last] {
            let later = now + 2 * sc_chain::chain::OLD_AFTER_SECS;
            chain.add_block(block, later, &mut pow).unwrap();
        }
        assert!(chain.storage().unwritten_commits() > 0);
        let mut random: u64 = 0x5eed + round as u64;
        let left = disk.after_a_power_cut(|| {
            random = random
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            random >> 62 < kept
        });

        let folder = scratch(&format!("power-{round}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(DATABASE_FILE), left.contents()).unwrap();
        let mut config = local_config(vec![net.address_of(0)]);
        config.data_dir = Some(folder.clone());
        let index = net.add_node_with(config);
        net.wait_agree(&[0, index], 60);
        assert_eq!(best_chain(&net, 0), best_chain(&net, index));
        net.call(index, |node| {
            let best = node.chain().best_block();
            let from_nothing = state_root(node.chain().best_state());
            let stored = node.chain().storage().root_at(best.height()).unwrap();
            assert_eq!(stored, Some(from_nothing));
            assert_eq!(from_nothing, best.block().candidate.state_root);
        });
        let _ = std::fs::remove_dir_all(&folder);
    }
    drop(net);
    let _ = std::fs::remove_dir_all(&dir);
}
