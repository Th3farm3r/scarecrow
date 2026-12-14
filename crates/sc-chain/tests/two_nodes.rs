//! Two nodes that receive the same shares and blocks agree, whatever the
//! order.

mod common;

use common::sim::{Sim, id_of};
use common::{alice, bob, carol};
use proptest::prelude::*;
use sc_chain::state_root::state_root;
use sc_chain::{BlockError, Chain, ChainError, NativeRuntime};
use sc_primitives::{Address, Block, Hash256, Share};
use sc_sharechain::ShareError;

use common::fake_pow::FakePow;

/// Something a node can receive.
#[derive(Clone, Debug)]
enum Item {
    Share(Share),
    Block(Block),
}

fn miner(choice: u8) -> Address {
    match choice % 3 {
        0 => alice().address,
        1 => bob().address,
        _ => carol().address,
    }
}

/// The most recent block whose share is `share` or one of its ancestors. A
/// block on `share` must build on it or on one of its descendants... here,
/// on it: that keeps the block's share on its parent block's share chain.
fn last_block_on_chain(sim: &Sim, share: &Hash256) -> Hash256 {
    *sim.chain
        .shares()
        .chain_from(share)
        .find(|ancestor| sim.chain.blocks().get(ancestor.id()).is_some())
        .expect("the genesis share is the genesis block")
        .id()
}

/// Builds a history with forks on one node, and returns everything that
/// node accepted, in order.
fn history(steps: &[(u8, u8, u8)]) -> (Sim, Vec<Item>) {
    let mut sim = Sim::new();
    let mut items = Vec::new();
    let mut known_shares = vec![*sim.chain.shares().genesis_id()];
    for &(action, back, who) in steps {
        // The parent: one of the last six shares this node made.
        let parent =
            known_shares[known_shares.len() - 1 - (back as usize % known_shares.len().min(6))];
        let block = last_block_on_chain(&sim, &parent);
        if action % 4 == 0 {
            let made = sim.make_block(&parent, &block, miner(who), Vec::new());
            let id = sim.add_block(&made).unwrap();
            known_shares.push(id);
            items.push(Item::Block(made));
        } else {
            let made = sim.make_share(&parent, &block, miner(who));
            let id = sim.add_share(&made).unwrap();
            assert_eq!(id, id_of(&made));
            known_shares.push(id);
            items.push(Item::Share(made));
        }
    }
    (sim, items)
}

/// Feeds the items to a new node in the given order. An item whose parent,
/// uncle or parent block has not arrived yet is tried again later, as a
/// node does when it fetches what it is missing.
fn replay(items: &[Item], order: &[usize], now: u64) -> Chain {
    let mut chain = Chain::new(Box::new(NativeRuntime));
    let mut pow = FakePow::new();
    let mut waiting: Vec<usize> = order.to_vec();
    while !waiting.is_empty() {
        let mut still_waiting = Vec::new();
        for &index in &waiting {
            let missing = match &items[index] {
                Item::Share(share) => match chain.add_share(share, now, &mut pow) {
                    Ok(_) => false,
                    Err(ChainError::Share(
                        ShareError::ParentUnknown(_)
                        | ShareError::UncleUnknown(_)
                        | ShareError::PrevBlockUnknown(_),
                    )) => true,
                    Err(error) => panic!("a valid share is refused: {error}"),
                },
                Item::Block(block) => match chain.add_block(block, now, &mut pow) {
                    Ok(_) => false,
                    Err(ChainError::Block(BlockError::Share(
                        ShareError::ParentUnknown(_)
                        | ShareError::UncleUnknown(_)
                        | ShareError::PrevBlockUnknown(_),
                    ))) => true,
                    Err(error) => panic!("a valid block is refused: {error}"),
                },
            };
            if missing {
                still_waiting.push(index);
            }
        }
        assert!(
            still_waiting.len() < waiting.len(),
            "no waiting item could be added"
        );
        waiting = still_waiting;
    }
    chain
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Applying the same blocks on two nodes always gives the same state
    /// root. The second node receives everything in another order, and holds
    /// the same shares and blocks with the same states and the same weights.
    #[test]
    fn two_nodes_agree_whatever_the_order(
        steps in prop::collection::vec((any::<u8>(), any::<u8>(), any::<u8>()), 10..60),
        seed in any::<u64>(),
    ) {
        let (sim, items) = history(&steps);
        let first = &sim.chain;

        // A shuffle of the items, fixed by the seed.
        let mut order: Vec<usize> = (0..items.len()).collect();
        let mut state = seed;
        for index in (1..order.len()).rev() {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            order.swap(index, (state >> 33) as usize % (index + 1));
        }
        let second = replay(&items, &order, sim.now());

        prop_assert_eq!(second.shares().len(), first.shares().len());
        prop_assert_eq!(second.blocks().len(), first.blocks().len());
        for item in &items {
            match item {
                Item::Share(share) => {
                    let id = id_of(share);
                    prop_assert_eq!(
                        second.shares().get(&id).unwrap().cumulative_difficulty(),
                        first.shares().get(&id).unwrap().cumulative_difficulty()
                    );
                }
                Item::Block(block) => {
                    let id = sc_crypto::block_id(block);
                    let (a, b) = (first.blocks().get(&id).unwrap(), second.blocks().get(&id).unwrap());
                    let (state_a, state_b) = (first.state_after(&id).unwrap(), second.state_after(&id).unwrap());
                    prop_assert_eq!(&state_a, &state_b);
                    prop_assert_eq!(state_root(&state_b), block.candidate.state_root);
                    prop_assert_eq!(a.cumulative_difficulty(), b.cumulative_difficulty());
                    prop_assert_eq!(a.next_block_difficulty(), b.next_block_difficulty());
                    prop_assert_eq!(a.randomx_key_for_children(), b.randomx_key_for_children());
                }
            }
        }

        // Both nodes hold a best chain of the same weight. They hold the same
        // best block unless two blocks tie, where each keeps the one it
        // received first.
        prop_assert_eq!(
            second.best_block().cumulative_difficulty(),
            first.best_block().cumulative_difficulty()
        );
        let heaviest = first.best_block().cumulative_difficulty();
        let ties = items
            .iter()
            .filter(|item| match item {
                Item::Block(block) => {
                    first.blocks().get(&sc_crypto::block_id(block)).unwrap().cumulative_difficulty()
                        == heaviest
                }
                Item::Share(_) => false,
            })
            .count();
        if ties <= 1 {
            prop_assert_eq!(second.best_block().id(), first.best_block().id());
            // The best share of each node is on a chain through that block.
            prop_assert!(second.shares().is_on_chain_of(second.best_block().id(), second.best_share().id()));
            prop_assert_eq!(
                second.best_share().cumulative_difficulty(),
                first.best_share().cumulative_difficulty()
            );
        }
    }
}

#[test]
fn a_history_with_forks_holds_blocks_and_uncles() {
    // The histories above are only worth testing if they branch. This fixed
    // one shows what they contain.
    let steps: Vec<(u8, u8, u8)> = (0..60u8).map(|i| (i % 5, i % 3, i)).collect();
    let (sim, items) = history(&steps);
    let blocks = items
        .iter()
        .filter(|item| matches!(item, Item::Block(_)))
        .count();
    let uncles: usize = items
        .iter()
        .map(|item| match item {
            Item::Share(share) => share.header.uncles.ids().len(),
            Item::Block(block) => block.share_header.uncles.ids().len(),
        })
        .sum();
    assert!(blocks >= 10, "{blocks} blocks");
    assert!(uncles >= 10, "{uncles} uncles");
    // Not every share is on the best share chain.
    assert!(sim.chain.best_share().height() + 1 < sim.chain.shares().len() as u64);
}
