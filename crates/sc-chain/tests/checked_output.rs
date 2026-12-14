//! The host's checks on what a runtime returns.
//!
//! Each test puts a runtime that misbehaves in one way behind the host and
//! shows the host refuses its output and changes nothing.

mod common;

use std::collections::BTreeMap;

use common::{FUNDED, alice, bob, carol, funded_state, minimum_fee, transfer};
use sc_chain::checked_output::{
    self, OutputError, changes_sum_to_zero_with_the_fee, check_output, net_changes,
    no_balance_goes_negative, only_the_sender_is_debited,
    sender_is_debited_no_more_than_amount_plus_fee,
};
use sc_chain::{
    NativeRuntime, Runtime, State, TransactionError, apply_transaction, credit_rewards,
    host_settings,
};
use sc_crypto::treasury_address;
use sc_primitives::{Address, Network, Transaction, Wisps};
use sc_runtime::{BalanceChange, RuntimeOutput, TransferInput};

/// A runtime that ignores the transfer and returns fixed changes.
struct FixedRuntime(Vec<BalanceChange>);

impl Runtime for FixedRuntime {
    fn apply_transfer(&self, _input: &TransferInput<'_>) -> RuntimeOutput {
        Ok(self.0.clone())
    }
}

fn change(address: Address, delta: i128) -> BalanceChange {
    BalanceChange { address, delta }
}

const AMOUNT: Wisps = 1_000;

/// Alice funded, Bob holding 1,000, and a valid transfer of 1,000 from Alice
/// to Bob. Carol holds nothing.
fn scene() -> (State, Transaction) {
    let mut state = funded_state(alice().address);
    let seed = transfer(&state, alice(), bob().address, 1_000);
    apply_transaction(
        &mut state,
        &NativeRuntime,
        &host_settings(),
        Network::Testnet,
        &seed,
    )
    .unwrap();
    let transaction = transfer(&state, alice(), bob().address, AMOUNT);
    (state, transaction)
}

fn fee() -> i128 {
    i128::from(minimum_fee(false))
}

fn apply_with(
    state: &mut State,
    transaction: &Transaction,
    changes: Vec<BalanceChange>,
) -> Result<Wisps, TransactionError> {
    apply_transaction(
        state,
        &FixedRuntime(changes),
        &host_settings(),
        Network::Testnet,
        transaction,
    )
}

/// Asserts that the host refuses the output for `expected` and changes
/// nothing: no balance, no nonce, no key, no bucket.
fn assert_output_refused(changes: Vec<BalanceChange>, expected: OutputError) {
    let (state, transaction) = scene();
    let mut after = state.clone();
    assert_eq!(
        apply_with(&mut after, &transaction, changes),
        Err(TransactionError::Output(expected))
    );
    assert_eq!(after, state, "refused output must change nothing");
}

#[test]
fn the_honest_output_is_applied() {
    let (mut state, transaction) = scene();
    let alice_before = state.balance(&alice().address);
    let honest = vec![
        change(alice().address, -(i128::from(AMOUNT) + fee())),
        change(bob().address, i128::from(AMOUNT)),
    ];
    assert_eq!(
        apply_with(&mut state, &transaction, honest),
        Ok(minimum_fee(false))
    );
    assert_eq!(
        state.balance(&alice().address),
        alice_before - AMOUNT - minimum_fee(false)
    );
    assert_eq!(state.balance(&bob().address), 2_000);
    assert_eq!(state.nonce(&alice().address), 2);
}

// --- Rule: no balance but the sender's falls -----------------------------------------

#[test]
fn output_that_debits_the_recipient_is_refused() {
    assert_output_refused(
        vec![
            change(alice().address, 500 - fee()),
            change(bob().address, -500),
        ],
        OutputError::DebitsAnotherAccount(bob().address),
    );
}

#[test]
fn output_that_debits_a_third_account_is_refused() {
    // The sums are right and the sender pays the fee, but Bob's coins move to
    // Carol.
    assert_output_refused(
        vec![
            change(alice().address, -fee()),
            change(bob().address, -1_000),
            change(carol().address, 1_000),
        ],
        OutputError::DebitsAnotherAccount(bob().address),
    );
}

#[test]
fn output_that_debits_the_treasury_is_refused() {
    assert_output_refused(
        vec![
            change(alice().address, -fee()),
            change(treasury_address(), -50_000_000),
            change(bob().address, 50_000_000),
        ],
        OutputError::DebitsAnotherAccount(treasury_address()),
    );
}

// --- Rule: the sender's falls by no more than the amount plus the fee ----------------

#[test]
fn output_that_debits_the_sender_too_much_is_refused() {
    assert_output_refused(
        vec![
            change(alice().address, -(i128::from(AMOUNT) + fee() + 1)),
            change(bob().address, i128::from(AMOUNT) + 1),
        ],
        OutputError::DebitsSenderTooMuch,
    );
}

#[test]
fn output_that_empties_the_sender_is_refused() {
    let (state, _) = scene();
    let balance = i128::from(state.balance(&alice().address));
    assert_output_refused(
        vec![
            change(alice().address, -balance),
            change(carol().address, balance - fee()),
        ],
        OutputError::DebitsSenderTooMuch,
    );
}

#[test]
fn a_debit_split_across_entries_is_added_up() {
    // Each entry is within the limit. Together they are not.
    assert_output_refused(
        vec![
            change(alice().address, -(i128::from(AMOUNT) + fee())),
            change(alice().address, -(i128::from(AMOUNT) + fee())),
            change(bob().address, 2 * i128::from(AMOUNT) + fee()),
        ],
        OutputError::DebitsSenderTooMuch,
    );
}

// --- Rule: the changes sum to zero with the fee pool counted -------------------------

#[test]
fn output_that_makes_coins_is_refused() {
    assert_output_refused(
        vec![
            change(alice().address, -(i128::from(AMOUNT) + fee())),
            change(bob().address, i128::from(AMOUNT) + 1),
        ],
        OutputError::DoesNotSumToZero,
    );
}

#[test]
fn output_that_destroys_coins_is_refused() {
    assert_output_refused(
        vec![
            change(alice().address, -(i128::from(AMOUNT) + fee())),
            change(bob().address, i128::from(AMOUNT) - 1),
        ],
        OutputError::DoesNotSumToZero,
    );
}

#[test]
fn output_that_keeps_the_fee_is_refused() {
    assert_output_refused(
        vec![
            change(alice().address, -i128::from(AMOUNT)),
            change(bob().address, i128::from(AMOUNT)),
        ],
        OutputError::DoesNotSumToZero,
    );
}

#[test]
fn empty_output_is_refused() {
    assert_output_refused(vec![], OutputError::DoesNotSumToZero);
}

#[test]
fn output_that_credits_out_of_nothing_is_refused() {
    assert_output_refused(
        vec![change(carol().address, 1_000_000_000)],
        OutputError::DoesNotSumToZero,
    );
}

// --- Rule: no balance goes negative ---------------------------------------------------

#[test]
fn output_that_leaves_the_sender_negative_is_refused() {
    // Carol holds 1,000 wisps and signs a transfer of 2,000. The honest
    // runtime rejects it. This runtime returns the changes anyway.
    let mut state = funded_state(alice().address);
    let seed = transfer(&state, alice(), carol().address, 1_000);
    apply_transaction(
        &mut state,
        &NativeRuntime,
        &host_settings(),
        Network::Testnet,
        &seed,
    )
    .unwrap();

    let transaction = transfer(&state, carol(), bob().address, 2_000);
    let fee = i128::from(minimum_fee(true));
    let before = state.clone();
    assert_eq!(
        apply_with(
            &mut state,
            &transaction,
            vec![
                change(carol().address, -(2_000 + fee)),
                change(bob().address, 2_000),
            ],
        ),
        Err(TransactionError::Output(OutputError::NegativeBalance(
            carol().address
        )))
    );
    assert_eq!(state, before);
}

// --- Other hostile shapes --------------------------------------------------------------

#[test]
fn output_whose_sums_overflow_is_refused() {
    assert_output_refused(
        vec![
            change(bob().address, i128::MAX),
            change(bob().address, i128::MAX),
        ],
        OutputError::Overflows,
    );
    assert_output_refused(
        vec![
            change(bob().address, i128::MAX),
            change(carol().address, i128::MAX),
        ],
        OutputError::Overflows,
    );
}

#[test]
fn a_runtime_cannot_touch_locked_coins() {
    // Carol has a locked reward. Output that names her can only change her
    // balance, which is zero, so a debit is refused, and her bucket stays.
    let (mut state, transaction) = scene();
    credit_rewards(&mut state, 30_000, 0, &[(carol().address, 900_000_000)]).unwrap();
    let before = state.clone();
    assert_eq!(
        apply_with(
            &mut state,
            &transaction,
            vec![
                change(alice().address, -fee()),
                change(carol().address, -900_000_000),
                change(bob().address, 900_000_000),
            ],
        ),
        Err(TransactionError::Output(OutputError::DebitsAnotherAccount(
            carol().address
        )))
    );
    assert_eq!(state, before);
    assert_eq!(state.locked(&carol().address, 41), 900_000_000);
}

#[test]
fn a_refused_transaction_does_not_reach_the_runtime() {
    /// A runtime that must never be called.
    struct Unreachable;
    impl Runtime for Unreachable {
        fn apply_transfer(&self, _input: &TransferInput<'_>) -> RuntimeOutput {
            panic!("the host called the runtime for a transaction it should have refused");
        }
    }

    let (state, mut transaction) = scene();
    transaction.signature[0] ^= 0x01;
    let mut after = state.clone();
    assert!(
        apply_transaction(
            &mut after,
            &Unreachable,
            &host_settings(),
            Network::Testnet,
            &transaction,
        )
        .is_err()
    );
    assert_eq!(after, state);
}

/// The four rules allow one thing that an honest runtime never does: paying
/// the amount to an address other than the recipient. The specification's
/// rules stop a runtime taking coins from anyone but the sender. They do not
/// tie the credit to the recipient. This test records that, and the question
/// is logged in DECISIONS.md.
#[test]
fn the_four_rules_do_not_tie_the_credit_to_the_recipient() {
    let (mut state, transaction) = scene();
    assert_eq!(transaction.body.recipient, bob().address);
    let redirected = vec![
        change(alice().address, -(i128::from(AMOUNT) + fee())),
        change(carol().address, i128::from(AMOUNT)),
    ];
    assert!(apply_with(&mut state, &transaction, redirected).is_ok());
    assert_eq!(state.balance(&carol().address), AMOUNT);
}

// --- The rule functions on their own ----------------------------------------------------

fn net(changes: &[BalanceChange]) -> checked_output::NetChanges {
    net_changes(changes).unwrap()
}

#[test]
fn each_rule_function_breaks_on_its_own() {
    let (state, transaction) = scene();
    let body = &transaction.body;
    let limit = i128::from(AMOUNT) + fee();
    let honest = net(&[
        change(alice().address, -limit),
        change(bob().address, i128::from(AMOUNT)),
    ]);
    assert_eq!(only_the_sender_is_debited(body, &honest), Ok(()));
    assert_eq!(
        sender_is_debited_no_more_than_amount_plus_fee(body, &honest),
        Ok(())
    );
    assert_eq!(changes_sum_to_zero_with_the_fee(body, &honest), Ok(()));
    assert!(no_balance_goes_negative(|address| state.balance(address), &honest).is_ok());

    let debits_bob = net(&[change(bob().address, -1)]);
    assert_eq!(
        only_the_sender_is_debited(body, &debits_bob),
        Err(OutputError::DebitsAnotherAccount(bob().address))
    );

    let too_much = net(&[change(alice().address, -limit - 1)]);
    assert_eq!(
        sender_is_debited_no_more_than_amount_plus_fee(body, &too_much),
        Err(OutputError::DebitsSenderTooMuch)
    );
    // The sender may be debited less, or even credited: that rule alone
    // allows it, and the sum rule decides.
    let credited = net(&[change(alice().address, 5)]);
    assert_eq!(
        sender_is_debited_no_more_than_amount_plus_fee(body, &credited),
        Ok(())
    );
    assert_eq!(
        changes_sum_to_zero_with_the_fee(body, &credited),
        Err(OutputError::DoesNotSumToZero)
    );

    let negative = net(&[change(carol().address, -1)]);
    assert_eq!(
        no_balance_goes_negative(|address| state.balance(address), &negative),
        Err(OutputError::NegativeBalance(carol().address))
    );
}

#[test]
fn a_balance_that_would_pass_the_64_bit_limit_is_refused() {
    let (_, transaction) = scene();
    let mut balances = BTreeMap::new();
    balances.insert(alice().address, FUNDED);
    balances.insert(bob().address, u64::MAX - 999);
    let honest = [
        change(alice().address, -(i128::from(AMOUNT) + fee())),
        change(bob().address, i128::from(AMOUNT)),
    ];
    assert_eq!(
        check_output(
            &transaction.body,
            |address| balances.get(address).copied().unwrap_or(0),
            &honest,
        ),
        Err(OutputError::Overflows)
    );
}

#[test]
fn check_output_returns_the_new_balances() {
    let (state, transaction) = scene();
    let honest = [
        change(alice().address, -(i128::from(AMOUNT) + fee())),
        change(bob().address, i128::from(AMOUNT)),
    ];
    let new_balances =
        check_output(&transaction.body, |address| state.balance(address), &honest).unwrap();
    assert_eq!(new_balances.len(), 2);
    assert_eq!(new_balances[&bob().address], 2_000);
}
