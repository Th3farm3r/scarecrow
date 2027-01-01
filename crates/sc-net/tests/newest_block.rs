//! A block's share without its body, and blocks whose shares are held
//! (DECISIONS.md, Q149).

mod common;

use common::{ALICE, BOB, Net, make_block, wait_until};
use sc_chain::template::share_header_on;
use sc_crypto::{block_candidate_id, share_id};
use sc_net::Clock;
use sc_primitives::{BlockCandidate, Share};

/// A share that meets the block difficulty comes by gossip, and its body
/// never does. A child of it comes too, and must wait for that body. The
/// node mines on from the parent, and the child does not wait for ever.
#[test]
fn a_block_share_whose_body_never_comes_is_not_waited_for_for_ever() {
    let mut net = Net::start(1);
    let rogue = net.add_node();
    net.wait_fully_connected(&[0, rogue]);
    net.mine_blocks(0, *ALICE, 1, &[0, rogue]);
    let parent = net.best_share(0);

    let now = net.clock.now();
    let bare = net.call(rogue, move |node| {
        let block = make_block(node, *BOB, now);
        node.submit_share(Share {
            header: block.share_header,
            candidate: block.candidate,
        })
        .unwrap()
    });
    net.wait_for_share(&[0], bare);
    // The child names the bare share's block, as it must.
    let child = net.call(rogue, move |node| {
        let chain = node.chain();
        let on = chain.shares().get(&bare).unwrap();
        let mut header = share_header_on(chain, &on, *BOB, now + 1).unwrap();
        let candidate = BlockCandidate {
            height: on.share().candidate.height + 1,
            prev_block: bare,
            tx_root: on.share().candidate.tx_root,
            state_root: on.share().candidate.state_root,
            block_difficulty: on.share().candidate.block_difficulty,
        };
        header.block_commitment = block_candidate_id(&candidate);
        header.nonce = u64::try_from(header.share_difficulty).unwrap();
        let child = Share { header, candidate };
        node.broadcast_share(&child);
        share_id(&child.header)
    });
    wait_until(10, "the child waits for the body", || {
        net.call(0, move |node| node.is_waiting(&child))
    });

    // The node mines on from the parent of the bare share.
    assert_eq!(net.best_share(0), parent);
    let mined = net.mine(0, *ALICE);
    let mined_parent = net.call(0, move |node| {
        node.chain()
            .shares()
            .get(&mined.id)
            .unwrap()
            .header()
            .prev_share
    });
    assert_eq!(mined_parent, parent);

    // And the child stops waiting.
    wait_until(20, "the child no longer waits", || {
        !net.call(0, move |node| node.is_waiting(&child))
    });
}

/// A block whose share the node holds needs no hash, but its body still
/// costs a check. Sent unasked, it takes from its sender's budget.
#[test]
fn a_block_whose_share_is_held_takes_from_the_senders_budget() {
    let mut net = Net::start(1);
    let rogue = net.add_node();
    net.wait_fully_connected(&[0, rogue]);
    net.mine_blocks(0, *ALICE, 1, &[0, rogue]);

    // Forty sibling blocks on the best share. The node gets their shares
    // first, from its own miner.
    let now = net.clock.now();
    let blocks = net.call(rogue, move |node| {
        (0..40u64)
            .map(|extra| {
                let mut block = make_block(node, *BOB, now);
                block.share_header.nonce += extra;
                block
            })
            .collect::<Vec<_>>()
    });
    for block in &blocks {
        let share = Share {
            header: block.share_header.clone(),
            candidate: block.candidate.clone(),
        };
        net.call(0, move |node| node.submit_share(share).unwrap());
    }
    let last = share_id(&blocks[39].share_header);
    net.wait_for_share(&[0], last);

    let before = net.call(0, |node| node.stats());
    net.call(rogue, move |node| {
        for block in &blocks {
            node.broadcast_block(block);
        }
    });
    wait_until(30, "forty blocks judged", || {
        let stats = net.call(0, |node| node.stats());
        let held = net.call(0, move |node| {
            node.chain()
                .blocks()
                .ids_at_height(node.chain().best_block().height())
                .len()
        });
        held as u64 + stats.dropped_over_budget - before.dropped_over_budget >= 40
    });
    let stats = net.call(0, |node| node.stats());
    assert_eq!(stats.dropped_over_budget - before.dropped_over_budget, 10);
}
