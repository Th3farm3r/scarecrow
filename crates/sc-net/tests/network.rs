//! The network tests of the specification, on local nodes.

mod common;

use common::{ALICE, BOB, CAROL, Net};
use sc_chain::state_root::state_root;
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
    let mut payouts = divide_miner_pool(rewards.miner_pool, &weights, header.miner).unwrap();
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
        let deep = *chain
            .shares()
            .ancestor_at_height(tip.id(), tip.height() - 5)
            .unwrap()
            .id();
        (deep, *chain.best_block().id())
    });
    let now = sc_net::Clock::now(net.clock.as_ref());
    let orphan_id = net.call(0, move |node| {
        use sc_chain::template::share_header_on;
        let chain = node.chain();
        let (deep, block) = orphan;
        let parent_block = chain.blocks().get(&block).unwrap();
        let mut header =
            share_header_on(chain, chain.shares().get(&deep).unwrap(), *BOB, now).unwrap();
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
