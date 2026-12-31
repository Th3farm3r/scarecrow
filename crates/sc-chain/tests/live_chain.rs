//! What a real chain says about two designs for the third update: whether the
//! next share always tells if a share is a block, without its hash, and what
//! the shares and blocks take in memory. By hand:
//!
//! `LIVE=<a copy of a data directory> cargo test --release -p sc-chain --test
//! live_chain -- --ignored --nocapture`

use std::collections::BTreeSet;

use sc_chain::{Chain, NativeRuntime};
use sc_primitives::Hash256;

#[test]
#[ignore = "by hand: reads a copy of a node's data directory"]
fn the_next_share_tells_whether_a_share_is_a_block() {
    let dir = std::env::var("LIVE").expect("LIVE names a copy of a data directory");
    let chain = Chain::open(Box::new(NativeRuntime), std::path::Path::new(&dir)).expect("it opens");
    let shares = chain.shares();
    let tip = *chain.best_block().id();

    // Newest first, each share with the one above it on the best chain.
    let on_chain: Vec<_> = shares.chain_from(&tip).collect();
    let genesis = *shares.genesis_id();
    let (mut blocks, mut wrong) = (0u64, 0u64);
    for pair in on_chain.windows(2) {
        let (above, share) = (pair[0], pair[1]);
        if *share.id() == genesis {
            continue;
        }
        // What the hash says, and what the next share's candidate names.
        let by_hash = share.is_block_by_work();
        let by_next = above.share().candidate.prev_block == *share.id();
        blocks += u64::from(by_hash);
        wrong += u64::from(by_hash != by_next);
    }

    // The same blocks as on the main chain, the tip aside.
    let main: BTreeSet<Hash256> = chain
        .blocks()
        .chain_from(&tip)
        .map(|block| *block.id())
        .collect();
    let named: BTreeSet<Hash256> = on_chain
        .windows(2)
        .filter(|pair| pair[0].share().candidate.prev_block == *pair[1].id())
        .map(|pair| *pair[1].id())
        .chain([tip])
        .collect();

    // What is off the chain has no share above it to tell, and is hashed.
    let ids: BTreeSet<Hash256> = on_chain.iter().map(|share| *share.id()).collect();
    let mut off = 0u64;
    let mut off_blocks = 0u64;
    let mut listed = BTreeSet::new();
    for share in &on_chain {
        listed.extend(share.header().uncles.ids().iter().copied());
    }
    for share in shares.iter().filter(|share| !ids.contains(share.id())) {
        off += 1;
        off_blocks += u64::from(share.is_block_by_work());
    }
    println!(
        "height {}: {} shares on the chain, {blocks} of them blocks below the tip; {wrong} told wrongly by the next share",
        chain.best_block().height(),
        on_chain.len() - 1,
    );
    println!(
        "the main chain's blocks are the ones named: {}",
        main == named
    );
    println!(
        "off the chain: {off} shares, {} of them listed as uncles, {off_blocks} blocks by work",
        listed.len()
    );
    assert!(
        blocks > 1_000,
        "the copy holds too short a chain to say anything"
    );
    assert_eq!(wrong, 0);
    assert_eq!(main, named);
}
