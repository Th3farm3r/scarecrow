//! Items that wait for something the node lacks (to-agent/0070, 0071).

mod common;

use std::time::Duration;

use common::{ALICE, Net, local_config, wait_until};
use sc_crypto::share_id;
use sc_net::PeerId;
use sc_primitives::{Block, Hash256, Share};

/// The full blocks of `ids`, as node `index` holds them.
fn blocks_of(net: &Net, index: usize, ids: Vec<Hash256>) -> Vec<Block> {
    net.call(index, move |node| {
        ids.iter()
            .map(|id| node.chain().blocks().get(id).expect("held").block().clone())
            .collect()
    })
}

fn bare_share(block: &Block) -> Share {
    Share {
        header: block.share_header.clone(),
        candidate: block.candidate.clone(),
    }
}

/// Mines `count` blocks on node 0 and starts a node that has no peers.
fn a_chain_and_a_node_alone(count: usize) -> (Net, Vec<Block>, usize) {
    let mut net = Net::start(1);
    let ids: Vec<Hash256> = (0..count)
        .map(|_| net.mine_block_now(0, *ALICE, 30))
        .collect();
    let blocks = blocks_of(&net, 0, ids);
    let alone = net.add_node_with(local_config(Vec::new()));
    (net, blocks, alone)
}

fn best_block(net: &Net, index: usize) -> Hash256 {
    net.call(index, |node| *node.chain().best_block().id())
}

#[test]
fn a_waiting_block_keeps_its_place_when_its_own_share_arrives() {
    let (net, blocks, alone) = a_chain_and_a_node_alone(2);
    let [parent, block] = [blocks[0].clone(), blocks[1].clone()];
    let id = share_id(&block.share_header);
    let share = bare_share(&block);
    let peer = PeerId::random();
    net.call(alone, move |node| {
        node.take_block_from(block, peer).expect("taken");
        assert!(node.is_waiting(&id), "the block waits for its parent");
        node.take_share_from(share, peer).expect("taken");
        assert!(node.is_waiting(&id));
        node.take_block_from(parent, peer).expect("taken");
    });
    // The node has no peers: the block can only come from the waiting list.
    wait_until(20, "the waiting block is added", || {
        best_block(&net, alone) == id
    });
    let stats = net.call(alone, |node| node.stats());
    assert_eq!(stats.requests_sent, 0);
}

#[test]
fn a_share_with_a_wrong_candidate_that_others_wait_for_is_replaced_from_another_peer() {
    let (net, blocks, alone) = a_chain_and_a_node_alone(4);
    let tip = share_id(&blocks[3].share_header);
    // The right header of the second block, with a candidate it does not
    // commit to: it waits for its parent like the right share would.
    let mut wrong = bare_share(&blocks[1]);
    wrong.candidate.state_root = Hash256([7; 32]);
    let wrong_id = share_id(&wrong.header);
    let next = blocks[2].clone();
    let next_id = share_id(&next.share_header);
    let liar = PeerId::random();
    net.call(alone, move |node| {
        node.take_share_from(wrong, liar).expect("taken");
        node.take_block_from(next, liar).expect("taken");
        assert!(node.is_waiting(&wrong_id) && node.is_waiting(&next_id));
        // The next block lacks the second share, which waits: it is not
        // asked for again.
        assert_eq!(node.stats().fetch_skipped, 1);
    });
    let seed = net.address_of(0);
    net.call(alone, move |node| node.dial(seed));
    wait_until(30, "the node reaches the tip from its honest peer", || {
        best_block(&net, alone) == tip
    });
    net.call(alone, move |node| {
        assert!(!node.is_waiting(&wrong_id) && !node.is_waiting(&next_id));
    });
}

#[test]
fn a_pass_over_the_waiting_list_does_not_ask_for_a_parent_that_waits_further_on() {
    let mut net = Net::start(1);
    let ids: Vec<Hash256> = (0..3).map(|_| net.mine_block_now(0, *ALICE, 30)).collect();
    let blocks = blocks_of(&net, 0, ids);
    // This node ticks only when the test says so.
    let mut config = local_config(Vec::new());
    config.tick = Duration::from_secs(3600);
    let alone = net.add_node_with(config);
    let [child, parent] = [blocks[2].clone(), blocks[1].clone()];
    let peer = PeerId::random();
    let skipped = net.call(alone, move |node| {
        // The child first, then its parent, both behind the first block,
        // which the node lacks.
        node.take_block_from(child, peer).expect("taken");
        node.take_block_from(parent, peer).expect("taken");
        let before = node.stats().fetch_skipped;
        node.tick_now().expect("a tick");
        node.stats().fetch_skipped - before
    });
    // In a tick the child wants its parent twice: when the tick asks for
    // what waiting items lack, and in the pass that tries them again. The
    // parent waits both times, so neither asks a peer for it.
    assert_eq!(skipped, 2);
}
