//! A second, plain statement of the reward rules, kept by the test itself.
//!
//! The model does not read the chain. A test tells it which shares it mined
//! and which blocks it found, and the model works out every balance and
//! bucket from the specification's own sentences. The test then compares
//! the node's state with it.

use std::collections::BTreeMap;

use sc_chain::State;
use sc_crypto::treasury_address;
use sc_primitives::Address;

/// A share as the model sees it.
#[derive(Clone)]
pub struct ModelShare {
    pub miner: Address,
    pub difficulty: u128,
    /// The miner and the difficulty of each uncle the share included.
    pub uncles: Vec<(Address, u128)>,
}

/// A transfer as the model sees it.
pub struct ModelTransfer {
    pub sender: Address,
    pub recipient: Address,
    pub amount: u64,
    pub fee: u64,
}

#[derive(Default)]
pub struct Model {
    /// The shares of the chain after the genesis share, oldest first.
    pub shares: Vec<ModelShare>,
    /// Spendable wisps, the treasury's included.
    pub balances: BTreeMap<Address, u64>,
    /// Locked wisps by (day, address).
    pub locked: BTreeMap<(u64, Address), u64>,
    /// Every wisp issued so far.
    pub issued: u128,
    /// What the last block paid each miner.
    pub last_payouts: BTreeMap<Address, u64>,
}

impl Model {
    pub fn new() -> Model {
        Model::default()
    }

    /// Records a share that is not a block.
    pub fn share(&mut self, share: ModelShare) {
        self.shares.push(share);
    }

    /// Records a block at `height` whose own share is `share`, with the
    /// transfers it holds, and applies it.
    pub fn block(&mut self, height: u64, share: ModelShare, transfers: &[ModelTransfer]) {
        // 1. Buckets that mature at this height are released.
        if height.is_multiple_of(720) && height / 720 >= 8 {
            let day = height / 720 - 8;
            let matured: Vec<(u64, Address)> = self
                .locked
                .keys()
                .filter(|(bucket_day, _)| *bucket_day == day)
                .copied()
                .collect();
            for key in matured {
                let wisps = self.locked.remove(&key).unwrap();
                *self.balances.entry(key.1).or_insert(0) += wisps;
            }
        }

        // 2. The transactions, in order.
        let mut fees: u64 = 0;
        for transfer in transfers {
            *self.balances.get_mut(&transfer.sender).unwrap() -= transfer.amount + transfer.fee;
            *self.balances.entry(transfer.recipient).or_insert(0) += transfer.amount;
            fees += transfer.fee;
        }
        self.balances.retain(|_, wisps| *wisps > 0);

        // 3. The rewards.
        let reward = (1_000_000_000u128 * u128::from(height.min(21_600)) / 21_600) as u64;
        let treasury_cut = reward / 10;
        let fee_treasury = fees / 2;
        let miner_pool = reward - treasury_cut + fees - fee_treasury;
        if treasury_cut + fee_treasury > 0 {
            *self.balances.entry(treasury_address()).or_insert(0) += treasury_cut + fee_treasury;
        }
        self.issued += u128::from(reward);

        // The payout window: the 2,160 shares before the block's own share.
        let first = self.shares.len().saturating_sub(2_160);
        let mut weights: BTreeMap<Address, u128> = BTreeMap::new();
        for window_share in &self.shares[first..] {
            *weights.entry(window_share.miner).or_insert(0) += window_share.difficulty;
            for (uncle_miner, uncle_difficulty) in &window_share.uncles {
                let own = uncle_difficulty * 80 / 100;
                *weights.entry(*uncle_miner).or_insert(0) += own;
                *weights.entry(window_share.miner).or_insert(0) += uncle_difficulty - own;
            }
        }
        let total: u128 = weights.values().sum();
        let mut payouts: BTreeMap<Address, u64> = BTreeMap::new();
        let mut paid = 0u64;
        for (miner, weight) in &weights {
            // With no weight at all there is nothing to divide by, and
            // nobody is paid a part.
            if let Some(part) = (u128::from(miner_pool) * weight).checked_div(total) {
                payouts.insert(*miner, part as u64);
                paid += part as u64;
            }
        }
        // Dust, or the whole pool when the window is empty.
        *payouts.entry(share.miner).or_insert(0) += miner_pool - paid;
        for (miner, wisps) in &payouts {
            if *wisps > 0 {
                *self.locked.entry((height / 720, *miner)).or_insert(0) += wisps;
            }
        }
        self.last_payouts = payouts;

        self.shares.push(share);
    }

    /// Compares every balance and bucket of the node's state with the model.
    pub fn assert_matches(&self, state: &State, height: u64) {
        let balances: BTreeMap<Address, u64> = state
            .balances()
            .map(|(address, wisps)| (*address, wisps))
            .collect();
        assert_eq!(balances, self.balances, "balances after block {height}");
        let locked: BTreeMap<(u64, Address), u64> = state
            .lock_ledger()
            .map(|(day, address, wisps)| ((day, *address), wisps))
            .collect();
        assert_eq!(locked, self.locked, "lock ledger after block {height}");
        // Supply is conserved: everything issued is in a balance or a bucket.
        assert_eq!(
            state.total_balances() + state.total_locked(),
            self.issued,
            "supply after block {height}"
        );
    }
}
