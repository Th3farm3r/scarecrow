//! Property tests on the host state.
//!
//! - Supply is conserved: all balances, the lock ledger and the treasury
//!   always sum to the rewards issued so far.
//! - No runtime output can change the lock ledger, a nonce or a stored key.
//! - No sequence of valid blocks produces a negative balance or a repeated
//!   nonce.

mod common;

use std::collections::BTreeSet;

use common::{
    WALLETS, alice, bob, carol, funded_state, minimum_fee, sign, transfer, transfer_body,
};
use proptest::prelude::*;
use sc_chain::emission::{block_reward, block_rewards};
use sc_chain::transaction_rules::AuthError;
use sc_chain::{
    NativeRuntime, Runtime, State, TransactionError, apply_transaction, credit_rewards,
    host_settings, release_matured_buckets,
};
use sc_crypto::treasury_address;
use sc_primitives::constants::SCHEME_ID_ML_DSA_44;
use sc_primitives::{Address, Network, Transaction, Wisps};
use sc_runtime::{BalanceChange, RuntimeOutput, TransferInput};

// --- A small chain, driven through the three steps of a block -------------------------

/// One attempt to spend, drawn at random.
#[derive(Clone, Debug)]
struct Attempt {
    /// Index of the sending wallet.
    from: usize,
    /// Index into [`recipients`].
    to: usize,
    /// The amount, as parts in 1,000 of the sender's balance. Values above
    /// 1,000 ask for more than the sender holds.
    amount_per_mille: u64,
    /// Wisps of fee above the minimum.
    extra_fee: u64,
    /// Added to the correct nonce. Anything but zero makes the attempt invalid.
    nonce_offset: u64,
}

/// One block that carries spending attempts, after a run of blocks that carry
/// none.
#[derive(Clone, Debug)]
struct BusyBlock {
    /// Blocks with no transactions before this one.
    quiet_blocks_before: u64,
    /// The attempts, in order.
    attempts: Vec<Attempt>,
    /// How the miner pool is divided: weights for the four wallets.
    miner_weights: [u64; 4],
}

/// Everyone a transfer can pay: the four wallets, the treasury and an address
/// that never spends.
fn recipients() -> Vec<Address> {
    let mut all: Vec<Address> = WALLETS.iter().map(|wallet| wallet.address).collect();
    all.push(treasury_address());
    all.push(Address {
        scheme_id: SCHEME_ID_ML_DSA_44,
        key_hash: [0xEE; 32],
    });
    all
}

fn attempt() -> impl Strategy<Value = Attempt> {
    (
        0usize..4,
        0usize..6,
        prop_oneof![0u64..=1_000, Just(1_000), 1_001u64..1_500],
        prop_oneof![Just(0u64), 0u64..50_000],
        prop_oneof![9 => Just(0u64), 1 => 1u64..3],
    )
        .prop_map(
            |(from, to, amount_per_mille, extra_fee, nonce_offset)| Attempt {
                from,
                to,
                amount_per_mille,
                extra_fee,
                nonce_offset,
            },
        )
}

fn busy_block() -> impl Strategy<Value = BusyBlock> {
    (
        prop_oneof![0u64..4, 0u64..1_500],
        prop::collection::vec(attempt(), 0..4),
        [0u64..5, 0u64..5, 0u64..5, 0u64..5],
    )
        .prop_map(|(quiet_blocks_before, attempts, miner_weights)| BusyBlock {
            quiet_blocks_before,
            attempts,
            miner_weights,
        })
}

/// Divides the miner pool by the weights. Dust, or the whole pool when every
/// weight is zero, goes to the first wallet.
fn payouts(miner_pool: Wisps, weights: [u64; 4]) -> Vec<(Address, Wisps)> {
    let total: u128 = weights.iter().map(|&weight| u128::from(weight)).sum();
    let mut payouts = Vec::new();
    let mut paid: Wisps = 0;
    for (wallet, weight) in WALLETS.iter().zip(weights) {
        let weighted = u128::from(miner_pool) * u128::from(weight);
        // With no weight at all there is nothing to divide by.
        let share = Wisps::try_from(weighted.checked_div(total).unwrap_or(0)).unwrap();
        paid += share;
        payouts.push((wallet.address, share));
    }
    payouts.push((WALLETS[0].address, miner_pool - paid));
    payouts
}

/// A chain in progress, with what the properties need to remember.
struct Chain {
    state: State,
    height: u64,
    issued: u128,
    accepted: Vec<Transaction>,
    used_nonces: BTreeSet<(Address, u64)>,
}

impl Chain {
    /// A chain that holds only the genesis block.
    fn at_genesis() -> Chain {
        let mut state = State::new();
        release_matured_buckets(&mut state, 0).unwrap();
        credit_rewards(&mut state, 0, 0, &[]).unwrap();
        Chain {
            state,
            height: 0,
            issued: 0,
            accepted: Vec::new(),
            used_nonces: BTreeSet::new(),
        }
    }

    /// Applies a block with no transactions, mined by one wallet in turn.
    fn apply_quiet_block(&mut self) -> Result<(), TestCaseError> {
        let mut weights = [0u64; 4];
        weights[(self.height % 4) as usize] = 1;
        self.apply_block(&[], weights)
    }

    /// Applies the next block: release, transactions, rewards.
    fn apply_block(
        &mut self,
        attempts: &[Attempt],
        miner_weights: [u64; 4],
    ) -> Result<(), TestCaseError> {
        self.height += 1;
        release_matured_buckets(&mut self.state, self.height).unwrap();

        let mut total_fees: Wisps = 0;
        for attempt in attempts {
            total_fees += self.try_spend(attempt)?;
        }

        let rewards = block_rewards(self.height, total_fees);
        credit_rewards(
            &mut self.state,
            self.height,
            total_fees,
            &payouts(rewards.miner_pool, miner_weights),
        )
        .unwrap();
        self.issued += u128::from(block_reward(self.height));

        // Supply is conserved after every block.
        prop_assert_eq!(
            self.state.total_balances() + self.state.total_locked(),
            self.issued,
            "supply at height {}",
            self.height
        );
        Ok(())
    }

    /// Signs and applies one attempt. Returns the fee paid, or zero when the
    /// attempt was invalid and so stayed out of the block.
    fn try_spend(&mut self, attempt: &Attempt) -> Result<Wisps, TestCaseError> {
        let from = &WALLETS[attempt.from];
        let to = recipients()[attempt.to];
        let balance = self.state.balance(&from.address);
        let mut body = transfer_body(&self.state, from, to, 0);
        body.fee += attempt.extra_fee;
        body.nonce += attempt.nonce_offset;
        let spendable = balance.saturating_sub(body.fee);
        let amount = u128::from(spendable) * u128::from(attempt.amount_per_mille) / 1_000;
        body.amount = Wisps::try_from(amount).unwrap();
        let nonce = body.nonce;
        let transaction = sign(from, body);

        let before = self.state.clone();
        let result = apply_transaction(
            &mut self.state,
            &NativeRuntime,
            &host_settings(),
            Network::Testnet,
            &transaction,
        );
        match result {
            Ok(fee) => {
                // A nonce is used once, and the next one is one higher.
                prop_assert!(self.used_nonces.insert((from.address, nonce)));
                prop_assert_eq!(self.state.nonce(&from.address), nonce + 1);
                // The fee left the balances and nothing else did.
                prop_assert_eq!(
                    self.state.total_balances() + u128::from(fee),
                    before.total_balances()
                );
                self.accepted.push(transaction);
                Ok(fee)
            }
            Err(_) => {
                prop_assert_eq!(&self.state, &before, "an invalid attempt changed the state");
                Ok(0)
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Supply is conserved, no nonce repeats and no accepted transaction can
    /// be applied a second time, over chains that run through the reward ramp
    /// and many lock releases.
    #[test]
    fn supply_is_conserved_and_no_nonce_repeats(
        // Blocks with no transactions before the first busy one. The three
        // ranges start a chain young, past the first release at height 5,760,
        // and around the end of the reward ramp at height 21,600.
        warm_up_blocks in prop_oneof![0u64..100, 5_700u64..8_000, 21_000u64..23_000],
        blocks in prop::collection::vec(busy_block(), 1..40),
    ) {
        let mut chain = Chain::at_genesis();
        for _ in 0..warm_up_blocks {
            chain.apply_quiet_block()?;
        }
        for block in &blocks {
            for _ in 0..block.quiet_blocks_before {
                chain.apply_quiet_block()?;
            }
            chain.apply_block(&block.attempts, block.miner_weights)?;
        }

        // Every transaction that got in is now refused, with nothing changed.
        let end = chain.state.clone();
        for transaction in &chain.accepted {
            let result = apply_transaction(
                &mut chain.state,
                &NativeRuntime,
                &host_settings(),
                Network::Testnet,
                transaction,
            );
            prop_assert!(
                matches!(
                    result,
                    Err(TransactionError::Auth(
                        AuthError::WrongNonce { .. } | AuthError::KeySuppliedButAlreadyStored
                    ))
                ),
                "a replay was not refused: {:?}",
                result
            );
        }
        prop_assert_eq!(&chain.state, &end);

        // The nonce of each wallet is the count of its accepted transactions.
        for wallet in WALLETS.iter() {
            let sent = chain
                .accepted
                .iter()
                .filter(|transaction| transaction.body.sender == wallet.address)
                .count() as u64;
            prop_assert_eq!(chain.state.nonce(&wallet.address), sent);
        }
    }
}

#[test]
fn the_supply_test_reaches_spends_and_releases() {
    // A fixed chain, to show the helpers above do reach accepted spends and
    // released buckets, so the property is not passing on empty runs.
    let mut chain = Chain::at_genesis();
    for _ in 0..5_800 {
        chain.apply_block(&[], [1, 1, 0, 0]).unwrap();
    }
    assert!(
        chain.state.balance(&WALLETS[0].address) > 0,
        "day 0 was released"
    );
    assert!(chain.state.total_locked() > 0);
    let attempt = Attempt {
        from: 0,
        to: 2,
        amount_per_mille: 500,
        extra_fee: 0,
        nonce_offset: 0,
    };
    chain
        .apply_block(&[attempt.clone(), attempt], [0, 0, 0, 0])
        .unwrap();
    assert_eq!(chain.accepted.len(), 2);
    assert_eq!(chain.state.nonce(&WALLETS[0].address), 2);
}

// --- Arbitrary runtime output ---------------------------------------------------------

/// A runtime that returns whatever the test drew.
struct ArbitraryRuntime(Vec<BalanceChange>);

impl Runtime for ArbitraryRuntime {
    fn apply_transfer(&self, _input: &TransferInput<'_>) -> RuntimeOutput {
        Ok(self.0.clone())
    }
}

const AMOUNT: Wisps = 250_000;

/// The addresses an arbitrary output may name: the sender, the recipient, an
/// address with a locked reward, the treasury and an address with nothing.
fn named_addresses() -> [Address; 5] {
    [
        alice().address,
        bob().address,
        carol().address,
        treasury_address(),
        Address {
            scheme_id: SCHEME_ID_ML_DSA_44,
            key_hash: [0xEE; 32],
        },
    ]
}

fn any_delta() -> impl Strategy<Value = i128> {
    prop_oneof![
        -1_000_000i128..1_000_000,
        Just(-(i128::from(AMOUNT))),
        Just(i128::from(AMOUNT)),
        any::<i64>().prop_map(i128::from),
        any::<i128>(),
    ]
}

/// Output of any shape at all.
fn wild_output() -> impl Strategy<Value = Vec<BalanceChange>> {
    prop::collection::vec((0usize..5, any_delta()), 0..6).prop_map(|entries| {
        entries
            .into_iter()
            .map(|(index, delta)| BalanceChange {
                address: named_addresses()[index],
                delta,
            })
            .collect()
    })
}

/// Output that takes the fee and some part of the amount from the sender and
/// hands that part out. Much of it passes the host's checks, so the property
/// below is tested on accepted output as well as refused output.
fn plausible_output(fee: Wisps) -> impl Strategy<Value = Vec<BalanceChange>> {
    (0..=AMOUNT + 2, 0usize..5, 0..=AMOUNT, 0usize..5).prop_map(
        move |(taken, first, first_part, second)| {
            let first_part = first_part.min(taken);
            vec![
                BalanceChange {
                    address: alice().address,
                    delta: -(i128::from(taken) + i128::from(fee)),
                },
                BalanceChange {
                    address: named_addresses()[first],
                    delta: i128::from(first_part),
                },
                BalanceChange {
                    address: named_addresses()[second],
                    delta: i128::from(taken - first_part),
                },
            ]
        },
    )
}

/// The honest effect, written in a random shape: the debit and the credit are
/// each split in two, and an address the transfer does not name gets a pair of
/// entries that net to nothing. The host must accept all of these.
fn exact_output(fee: Wisps) -> impl Strategy<Value = Vec<BalanceChange>> {
    (
        0..=AMOUNT,
        0..=AMOUNT,
        2usize..5,
        -1_000i128..1_000,
        any::<bool>(),
    )
        .prop_map(move |(debit_part, credit_part, other, wobble, reversed)| {
            let total = i128::from(AMOUNT) + i128::from(fee);
            let mut changes = vec![
                BalanceChange {
                    address: alice().address,
                    delta: -i128::from(debit_part),
                },
                BalanceChange {
                    address: named_addresses()[other],
                    delta: wobble,
                },
                BalanceChange {
                    address: bob().address,
                    delta: i128::from(credit_part),
                },
                BalanceChange {
                    address: alice().address,
                    delta: -(total - i128::from(debit_part)),
                },
                BalanceChange {
                    address: named_addresses()[other],
                    delta: -wobble,
                },
                BalanceChange {
                    address: bob().address,
                    delta: i128::from(AMOUNT - credit_part),
                },
            ];
            if reversed {
                changes.reverse();
            }
            changes
        })
}

/// Alice funded, Carol with a locked reward, and a valid transfer from Alice
/// to Bob. With `key_stored`, Alice has spent before.
fn scene(key_stored: bool) -> (State, Transaction) {
    let mut state = funded_state(alice().address);
    credit_rewards(&mut state, 30_000, 0, &[(carol().address, 900_000_000)]).unwrap();
    if key_stored {
        let first = transfer(&state, alice(), bob().address, 1_000);
        apply_transaction(
            &mut state,
            &NativeRuntime,
            &host_settings(),
            Network::Testnet,
            &first,
        )
        .unwrap();
    }
    let transaction = transfer(&state, alice(), bob().address, AMOUNT);
    (state, transaction)
}

fn ledger_of(state: &State) -> Vec<(u64, Address, Wisps)> {
    state
        .lock_ledger()
        .map(|(day, address, wisps)| (day, *address, wisps))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    /// No runtime output can change the lock ledger, a nonce or a stored key.
    ///
    /// Whatever the runtime returns, the lock ledger is untouched. If the
    /// host refuses the output, nothing changes at all. If the host accepts
    /// it, the whole state is exactly what the honest runtime would have
    /// left: the output had the one effect the signature authorized, the
    /// sender's nonce rose by one and the sender's key is the one the
    /// transaction supplied. An accepted output therefore decides nothing.
    #[test]
    fn no_runtime_output_changes_the_lock_ledger_a_nonce_or_a_key(
        key_stored in any::<bool>(),
        // The scene's fee depends on whether the key is stored, so shapes for
        // both fees are drawn. Those for the wrong fee must be refused.
        output in prop_oneof![
            3 => wild_output(),
            1 => plausible_output(minimum_fee(true)),
            1 => plausible_output(minimum_fee(false)),
            2 => exact_output(minimum_fee(true)),
            2 => exact_output(minimum_fee(false)),
        ],
    ) {
        let (before, transaction) = scene(key_stored);
        let body = &transaction.body;

        let mut honest = before.clone();
        apply_transaction(
            &mut honest,
            &NativeRuntime,
            &host_settings(),
            Network::Testnet,
            &transaction,
        )
        .unwrap();

        let mut after = before.clone();
        let result = apply_transaction(
            &mut after,
            &ArbitraryRuntime(output),
            &host_settings(),
            Network::Testnet,
            &transaction,
        );

        prop_assert_eq!(ledger_of(&after), ledger_of(&before));

        match result {
            Err(error) => {
                prop_assert!(matches!(error, TransactionError::Output(_)));
                prop_assert_eq!(&after, &before);
            }
            Ok(fee) => {
                prop_assert_eq!(fee, body.fee);
                prop_assert_eq!(&after, &honest);

                // Spelled out: the nonce, the key and the two balances.
                prop_assert_eq!(after.nonce(&body.sender), before.nonce(&body.sender) + 1);
                prop_assert_eq!(
                    after.stored_key(&body.sender),
                    Some(alice().public_key.as_slice())
                );
                prop_assert_eq!(after.auth_records().count(), 1);
                prop_assert_eq!(
                    after.balance(&body.sender),
                    before.balance(&body.sender) - body.amount - body.fee
                );
                prop_assert_eq!(
                    after.balance(&body.recipient),
                    before.balance(&body.recipient) + body.amount
                );
            }
        }
    }
}
