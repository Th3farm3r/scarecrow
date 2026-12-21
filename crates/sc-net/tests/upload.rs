//! What one peer can make a node send (DECISIONS.md, Q158).

mod common;

use std::time::{Duration, Instant};

use common::{ALICE, Net, local_config, wait_until};
use sc_net::PeerId;
use sc_net::protocol::{Request, Response};

/// Node 0 with 30 blocks, and a hog connected to it. Returns the network,
/// the hog, and node 0's peer ID.
fn seed_and_hog() -> (Net, usize, PeerId) {
    let mut net = Net::start(1);
    net.mine_blocks(0, *ALICE, 30, &[]);
    let hog = net.add_node_with(local_config(vec![net.address_of(0)]));
    net.wait_fully_connected(&[0, hog]);
    let seed = net.call(0, |node| node.peer_id());
    (net, hog, seed)
}

/// Bytes of answers node 0 has sent: what the limits govern. A refusal and
/// the stream it comes on cost about as much as the request.
fn sent(net: &Net) -> u64 {
    net.call(0, |node| {
        node.traffic()
            .totals()
            .kinds
            .iter()
            .map(|(_, sent)| sent)
            .sum()
    })
}

/// The audit's case (network F8): the upload limit was one queue for all,
/// first come first served. A peer that kept asking for share chains and
/// headers held the next 15 s of it, and every newcomer's request to catch
/// up was refused. (On rc.4 the newcomer still got the chain, one share at
/// a time, through the requests for a single share the limit did not
/// count.) Now each peer has a fair share, and only the hog is refused.
#[test]
fn a_peer_that_keeps_asking_does_not_take_the_upload_limit_from_a_newcomer() {
    let (mut net, hog, seed) = seed_and_hog();
    // So that the newcomer catches up from node 0, not from the hog.
    net.call(hog, |node| node.claim_heights(0, 0));
    net.call(0, |node| node.set_upload_limit(Some(200_000)));
    let ask = |net: &Net| {
        net.call(hog, move |node| {
            node.ask_raw(
                seed,
                Request::ShareChain {
                    tip: None,
                    max: 128,
                },
                4,
            );
            node.ask_raw(
                seed,
                Request::Headers {
                    locator: vec![*node.chain().blocks().genesis_id()],
                    max: 64,
                },
                4,
            );
        });
    };
    // The hog fills the queue first.
    for _ in 0..20 {
        ask(&net);
        std::thread::sleep(Duration::from_millis(100));
    }
    let late = net.add_node_with(local_config(vec![net.address_of(0)]));
    let tip = net.best_share(0);
    let start = Instant::now();
    while net.best_share(late) != tip {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the newcomer did not catch up in 60 s beside the hog"
        );
        ask(&net);
        std::thread::sleep(Duration::from_millis(100));
    }
    let refusals = net.call(late, |node| node.stats().no_help);
    assert_eq!(refusals, 0, "the newcomer's requests refused");
}

/// The audit's case (network F8): a request for one block was never held
/// back, so asking for a block in a loop filled the upload whatever limit
/// was set. Now it counts against the limit like any other answer.
#[test]
fn single_blocks_asked_for_in_a_loop_keep_to_the_upload_limit() {
    let (net, hog, seed) = seed_and_hog();
    let limit = 40_000;
    net.call(0, move |node| node.set_upload_limit(Some(limit)));
    let id = net.call(0, |node| *node.chain().best_block().id());
    let before = sent(&net);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        net.call(hog, move |node| {
            node.ask_raw(seed, Request::Blocks(vec![id]), 20)
        });
        std::thread::sleep(Duration::from_millis(50));
    }
    let seconds = start.elapsed().as_secs_f64();
    let rate = (sent(&net) - before) as f64 / seconds;
    eprintln!("node 0 sent {rate:.0} bytes a second with a limit of {limit}");
    // Gossip is not limited: room for it.
    assert!(rate < 1.5 * limit as f64, "{rate:.0} bytes a second");
}

/// The audit's case (network F9): with no upload limit, which is how seeds
/// run, one peer could make a node send as much as it liked, and the same
/// block asked for 8 times in one request was sent 8 times. Now a block is
/// sent once per request, and a peer's answers keep to a rate of its own.
#[test]
fn one_peer_cannot_make_a_node_without_a_limit_send_without_end() {
    let (net, hog, seed) = seed_and_hog();
    let id = net.call(0, |node| *node.chain().best_block().id());

    // The same block 8 times in one request.
    net.call(hog, move |node| {
        node.ask_raw(seed, Request::Blocks(vec![id; 8]), 1)
    });
    wait_until(10, "the answer", || {
        !net.call(hog, |node| node.raw_answers()).is_empty()
    });
    match &net.call(hog, |node| node.raw_answers())[0] {
        Response::Blocks(blocks) => assert_eq!(blocks.len(), 1, "copies of the block"),
        other => panic!("answered {other:?}"),
    }

    // Then as fast as it can.
    let before = sent(&net);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        net.call(hog, move |node| {
            node.ask_raw(seed, Request::Blocks(vec![id; 8]), 20)
        });
        std::thread::sleep(Duration::from_millis(20));
    }
    let seconds = start.elapsed().as_secs_f64();
    let rate = (sent(&net) - before) as f64 / seconds;
    eprintln!("node 0 sent {rate:.0} bytes a second to one peer");
    assert!(
        rate < 1.5 * sc_net::answers::PEER_ANSWER_RATE as f64,
        "{rate:.0} bytes a second"
    );
}
