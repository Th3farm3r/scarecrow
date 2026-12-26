//! While a node catches up, blocks wait for the shares between them. Their
//! headers aren't hashed again meanwhile, and the blocks and headers aren't
//! asked for again (DECISIONS.md, Q178).

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::{ALICE, BOB, Builder, CAROL, Net, TestClock, local_config, make_share, wait_until};
use sc_net::{Clock, NodeStats};
use sc_primitives::RuleHeights;

/// A seed with a chain of about 160 blocks and 1,100 shares, every fourth
/// block of which beat a branch of three shares.
fn seed_with_forks(name: &str) -> (Net, PathBuf) {
    let name = format!("scarecrow-test-once-{name}-{}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let mut builder = Builder::open(&dir, RuleHeights::default());
    for _ in 0..40 {
        builder.extend(*ALICE, 2, 11);
        builder.lose_a_block(*CAROL, *BOB);
    }
    let clock = TestClock::at(builder.now);
    drop(builder);
    let mut net = Net::start_at(0, clock);
    let mut config = local_config(Vec::new());
    config.data_dir = Some(dir.clone());
    net.add_node_with(config);
    (net, dir)
}

fn stats(net: &Net, node: usize) -> NodeStats {
    net.call(node, |node| node.stats())
}

#[test]
fn a_first_sync_hashes_every_share_once_and_asks_for_every_block_once() {
    let (mut net, dir) = seed_with_forks("sync");
    let blocks = net.best_height(0);
    let fresh = net.add_node_with(local_config(vec![net.address_of(0)]));
    net.wait_agree(&[0, fresh], 60);
    let shares = net.call(fresh, |node| node.chain().shares().len() as u64 - 1);
    let stats = stats(&net, fresh);
    assert!(blocks >= 160 && shares >= 1_000, "{blocks}, {shares}");
    assert_eq!(stats.pow_checks, shares, "no share is hashed twice");
    assert_eq!(stats.blocks_received_again, 0);
    // The next headers are asked for once half of the last ones are done.
    let again = stats.headers_received_again;
    assert!(again < blocks, "{again} headers of {blocks} came again");
    assert_eq!(stats.offences, 0);
    drop(net);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The seed gives headers and blocks, but no share chain. The node asks it
/// again now and then, not as fast as it answers, and catches up from another
/// peer once there is one.
#[test]
fn a_peer_that_holds_back_the_shares_is_asked_seldom_and_does_not_hold_the_node() {
    let (mut net, dir) = seed_with_forks("holds-back");
    let honest = net.add_node_with(local_config(vec![net.address_of(0)]));
    net.wait_agree(&[0, honest], 60);
    net.call(honest, |node| node.pause());
    net.call(0, |node| node.answer_share_chains_with(|_| Vec::new()));
    let fresh = net.add_node_with(local_config(vec![net.address_of(0)]));
    wait_until(20, "the fresh node has asked for blocks", || {
        stats(&net, fresh).items_received >= 32
    });
    let before = stats(&net, fresh).requests_sent;
    std::thread::sleep(Duration::from_secs(5));
    let asked = stats(&net, fresh).requests_sent - before;
    assert!(asked < 1_000, "{asked} requests in 5 s");
    assert_eq!(net.best_height(fresh), 0);
    net.call(honest, |node| node.resume());
    let address = net.address_of(honest);
    net.call(fresh, move |node| node.dial(address));
    net.wait_agree(&[honest, fresh], 45);
    drop(net);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A silent peer sends a share on the seed's newest block by gossip, so the
/// node asks that peer for the block. Meanwhile the seed's headers name only
/// what is asked for already, and are not asked for over and over.
#[test]
fn headers_are_asked_for_seldom_while_another_peer_owes_their_block() {
    let mut net = Net::start(1);
    net.mine_block_now(0, *ALICE, 30);
    let now = net.clock.now();
    let above = net.call(0, move |node| make_share(node, *BOB, now));
    let silent = net.add_node_with(local_config(Vec::new()));
    net.call(silent, |node| node.answer_nothing());
    let fresh = net.add_node_with(local_config(vec![net.address_of(silent)]));
    net.wait_fully_connected(&[silent, fresh]);
    let before = stats(&net, fresh).requests_sent;
    net.call(silent, move |node| node.broadcast_share(&above));
    wait_until(10, "the fresh node asks the silent peer", || {
        stats(&net, fresh).requests_sent > before
    });
    let address = net.address_of(0);
    net.call(fresh, move |node| node.dial(address));
    std::thread::sleep(Duration::from_secs(4));
    let asked = stats(&net, fresh).requests_sent - before;
    assert!(asked < 200, "{asked} requests in 4 s");
    let tip = net.best_block(0);
    wait_until(60, "the fresh node reaches the tip", || {
        net.best_block(fresh) == tip
    });
}
