//! Each transaction rule, broken on its own.
//!
//! Every test starts from a valid signed transfer and changes one thing. Where
//! the change is in the signed fields, the transfer is signed again, so the
//! signature rule still holds and only the rule under test breaks.

mod common;

use common::{
    FUNDED, alice, bob, carol, funded_state, minimum_fee, sign, sign_with_context, transfer,
    transfer_body,
};
use sc_chain::transaction_rules::AuthError;
use sc_chain::{NativeRuntime, State, TransactionError, apply_transaction, host_settings};
use sc_crypto::{SignatureError, address_from_public_key, treasury_address};
use sc_primitives::constants::{CHAIN_ID_MAINNET, SCHEME_ID_ML_DSA_87, SCHEME_ID_TREASURY};
use sc_primitives::{Address, Network, Transaction, Wisps};
use sc_runtime::Rejection;

fn apply(state: &mut State, transaction: &Transaction) -> Result<Wisps, TransactionError> {
    apply_transaction(
        state,
        &NativeRuntime,
        &host_settings(),
        Network::Testnet,
        transaction,
    )
}

/// Asserts that the transaction is refused for `expected` and changes nothing.
fn assert_refused(state: &State, transaction: &Transaction, expected: TransactionError) {
    let mut after = state.clone();
    assert_eq!(apply(&mut after, transaction), Err(expected));
    assert_eq!(&after, state, "a refused transaction must change nothing");
}

/// A state in which Alice has spent once, so her key is stored.
fn state_with_alice_key_stored() -> State {
    let mut state = funded_state(alice().address);
    let first = transfer(&state, alice(), bob().address, 1_000);
    apply(&mut state, &first).unwrap();
    assert!(state.stored_key(&alice().address).is_some());
    state
}

// --- Valid transfers ----------------------------------------------------------

#[test]
fn a_valid_first_spend_moves_coins_raises_the_nonce_and_stores_the_key() {
    let mut state = funded_state(alice().address);
    let transaction = transfer(&state, alice(), bob().address, 1_000);
    let fee = minimum_fee(true);
    assert_eq!(fee, 732_400);

    assert_eq!(apply(&mut state, &transaction), Ok(fee));

    assert_eq!(state.balance(&alice().address), FUNDED - 1_000 - fee);
    assert_eq!(state.balance(&bob().address), 1_000);
    assert_eq!(state.nonce(&alice().address), 1);
    assert_eq!(
        state.stored_key(&alice().address),
        Some(alice().public_key.as_slice())
    );
    // The recipient has not spent, so it has no authentication record.
    assert_eq!(state.nonce(&bob().address), 0);
    assert_eq!(state.stored_key(&bob().address), None);
    assert_eq!(state.auth_records().count(), 1);
}

#[test]
fn a_later_spend_carries_no_key_and_pays_a_smaller_fee() {
    let mut state = state_with_alice_key_stored();
    let transaction = transfer(&state, alice(), bob().address, 2_000);
    assert_eq!(transaction.body.public_key, None);
    assert_eq!(minimum_fee(false), 472_800);

    assert_eq!(apply(&mut state, &transaction), Ok(minimum_fee(false)));
    assert_eq!(state.nonce(&alice().address), 2);
    assert_eq!(state.balance(&bob().address), 3_000);
}

#[test]
fn a_transfer_to_the_treasury_is_valid() {
    let mut state = funded_state(alice().address);
    let before = state.balance(&treasury_address());
    let transaction = transfer(&state, alice(), treasury_address(), 5_000);
    apply(&mut state, &transaction).unwrap();
    assert_eq!(state.balance(&treasury_address()), before + 5_000);
}

#[test]
fn spending_the_whole_balance_removes_the_balance_entry() {
    let mut state = funded_state(alice().address);
    let amount = FUNDED - minimum_fee(true);
    let transaction = transfer(&state, alice(), bob().address, amount);
    apply(&mut state, &transaction).unwrap();
    assert_eq!(state.balance(&alice().address), 0);
    assert!(
        state
            .balances()
            .all(|(address, _)| *address != alice().address)
    );
    // The authentication record stays, so the nonce can never repeat.
    assert_eq!(state.nonce(&alice().address), 1);
}

// --- The host's rules: who may act -----------------------------------------------

#[test]
fn rule_version_is_known() {
    let state = funded_state(alice().address);
    for version in [0, 2, 255] {
        let mut body = transfer_body(&state, alice(), bob().address, 1_000);
        body.version = version;
        assert_refused(
            &state,
            &sign(alice(), body),
            TransactionError::Auth(AuthError::UnknownVersion(version)),
        );
    }
}

#[test]
fn rule_chain_id_matches() {
    let state = funded_state(alice().address);
    let mut body = transfer_body(&state, alice(), bob().address, 1_000);
    body.chain_id = CHAIN_ID_MAINNET;
    assert_refused(
        &state,
        &sign(alice(), body),
        TransactionError::Auth(AuthError::WrongChainId {
            expected: 2,
            actual: 1,
        }),
    );
}

#[test]
fn rule_key_is_supplied_exactly_when_none_is_stored_missing_key() {
    let state = funded_state(alice().address);
    let mut body = transfer_body(&state, alice(), bob().address, 1_000);
    body.public_key = None;
    assert_refused(
        &state,
        &sign(alice(), body),
        TransactionError::Auth(AuthError::KeyMissing),
    );
}

#[test]
fn rule_key_is_supplied_exactly_when_none_is_stored_extra_key() {
    let state = state_with_alice_key_stored();
    let mut body = transfer_body(&state, alice(), bob().address, 1_000);
    // The right key, the right nonce and a fee that covers the larger size.
    body.public_key = Some(alice().public_key.clone());
    body.fee = minimum_fee(true);
    assert_refused(
        &state,
        &sign(alice(), body),
        TransactionError::Auth(AuthError::KeySuppliedButAlreadyStored),
    );
}

#[test]
fn rule_key_hashes_to_sender() {
    // Bob signs a transfer from Alice's address with his own key. The
    // signature is valid under the key supplied, so only this rule breaks.
    let state = funded_state(alice().address);
    let mut body = transfer_body(&state, alice(), bob().address, 1_000);
    body.public_key = Some(bob().public_key.clone());
    assert_refused(
        &state,
        &sign(bob(), body),
        TransactionError::Auth(AuthError::KeyDoesNotMatchSender),
    );
}

#[test]
fn rule_key_hashes_to_sender_binds_the_scheme_id() {
    // The right key under another scheme ID gives another address.
    let state = funded_state(alice().address);
    for scheme_id in [0x01, 0x02] {
        let mut body = transfer_body(&state, alice(), bob().address, 1_000);
        body.scheme_id = scheme_id;
        assert_refused(
            &state,
            &sign(alice(), body),
            TransactionError::Auth(AuthError::KeyDoesNotMatchSender),
        );
    }
}

#[test]
fn rule_nonce_matches() {
    let state = state_with_alice_key_stored();
    for nonce in [0, 2, u64::MAX] {
        let mut body = transfer_body(&state, alice(), bob().address, 1_000);
        body.nonce = nonce;
        assert_refused(
            &state,
            &sign(alice(), body),
            TransactionError::Auth(AuthError::WrongNonce {
                expected: 1,
                actual: nonce,
            }),
        );
    }
}

#[test]
fn rule_signature_verifies_rejects_a_changed_signature() {
    let state = funded_state(alice().address);
    let mut transaction = transfer(&state, alice(), bob().address, 1_000);
    transaction.signature[100] ^= 0x01;
    assert_refused(
        &state,
        &transaction,
        TransactionError::Auth(AuthError::Signature(SignatureError::Invalid)),
    );
}

#[test]
fn rule_signature_verifies_rejects_a_changed_body() {
    // Every signed field is covered: changing one after signing breaks the
    // signature. The recipient, the amount and the fee are changed here.
    let state = funded_state(alice().address);
    let signed = transfer(&state, alice(), bob().address, 1_000);

    let mut changed = signed.clone();
    changed.body.recipient = carol().address;
    let mut more = signed.clone();
    more.body.amount = 2_000;
    let mut dearer = signed.clone();
    dearer.body.fee += 1;

    for transaction in [changed, more, dearer] {
        assert_refused(
            &state,
            &transaction,
            TransactionError::Auth(AuthError::Signature(SignatureError::Invalid)),
        );
    }
}

#[test]
fn rule_signature_verifies_rejects_the_wrong_context_string() {
    let state = funded_state(alice().address);
    let body = transfer_body(&state, alice(), bob().address, 1_000);
    for context in [b"scarecrow/tx/v2".as_slice(), b"".as_slice()] {
        assert_refused(
            &state,
            &sign_with_context(alice(), body.clone(), context),
            TransactionError::Auth(AuthError::Signature(SignatureError::Invalid)),
        );
    }
}

#[test]
fn rule_signature_verifies_rejects_a_signature_of_the_wrong_length() {
    let state = funded_state(alice().address);
    let mut transaction = transfer(&state, alice(), bob().address, 1_000);
    transaction.signature.pop();
    assert_refused(
        &state,
        &transaction,
        TransactionError::Auth(AuthError::Signature(SignatureError::WrongSignatureLength {
            expected: 4_627,
            actual: 4_626,
        })),
    );
}

#[test]
fn rule_signature_verifies_rejects_an_unknown_scheme() {
    // An address made under another scheme from Alice's key. The key hashes to
    // the sender, so only the scheme table refuses it. 0x01 was ML-DSA-44.
    for scheme_id in [0x01, 0x02] {
        let sender = address_from_public_key(scheme_id, &alice().public_key);
        let state = funded_state(sender);
        let mut body = transfer_body(&state, alice(), bob().address, 1_000);
        body.scheme_id = scheme_id;
        body.sender = sender;
        assert_refused(
            &state,
            &sign(alice(), body),
            TransactionError::Auth(AuthError::Signature(SignatureError::UnknownScheme(
                scheme_id,
            ))),
        );
    }
}

#[test]
fn nothing_can_spend_from_the_treasury() {
    // The treasury holds coins, and no key hashes to its address.
    let state = funded_state(alice().address);
    assert!(state.balance(&treasury_address()) > 0);

    for scheme_id in [SCHEME_ID_TREASURY, SCHEME_ID_ML_DSA_87] {
        let mut body = transfer_body(&state, alice(), bob().address, 1_000);
        body.sender = treasury_address();
        body.scheme_id = scheme_id;
        assert_refused(
            &state,
            &sign(alice(), body),
            TransactionError::Auth(AuthError::KeyDoesNotMatchSender),
        );
    }
}

#[test]
fn a_scheme_0x00_address_made_from_a_key_still_cannot_spend() {
    // Scheme 0x00 has no signature rule, whatever key the address came from.
    let sender = address_from_public_key(SCHEME_ID_TREASURY, &alice().public_key);
    let state = funded_state(sender);
    let mut body = transfer_body(&state, alice(), bob().address, 1_000);
    body.scheme_id = SCHEME_ID_TREASURY;
    body.sender = sender;
    assert_refused(
        &state,
        &sign(alice(), body),
        TransactionError::Auth(AuthError::Signature(SignatureError::UnknownScheme(0x00))),
    );
}

#[test]
fn a_transaction_cannot_be_replayed() {
    // First spend: the replay carries a key that is now stored.
    let mut state = funded_state(alice().address);
    let first = transfer(&state, alice(), bob().address, 1_000);
    apply(&mut state, &first).unwrap();
    assert_refused(
        &state,
        &first,
        TransactionError::Auth(AuthError::KeySuppliedButAlreadyStored),
    );

    // Later spend: the replay carries a nonce that has been used.
    let second = transfer(&state, alice(), bob().address, 1_000);
    apply(&mut state, &second).unwrap();
    assert_refused(
        &state,
        &second,
        TransactionError::Auth(AuthError::WrongNonce {
            expected: 2,
            actual: 1,
        }),
    );
}

#[test]
fn signing_one_transfer_twice_lets_only_one_into_the_chain() {
    let mut state = state_with_alice_key_stored();
    let body = transfer_body(&state, alice(), bob().address, 1_000);
    let one = sign(alice(), body.clone());
    let two = sign(alice(), body);
    assert_ne!(one.signature, two.signature, "signing is randomized");

    apply(&mut state, &one).unwrap();
    assert!(matches!(
        apply(&mut state, &two),
        Err(TransactionError::Auth(AuthError::WrongNonce { .. }))
    ));
}

// --- The runtime's rules, reached through the host --------------------------------

#[test]
fn rule_amount_is_at_least_one_wisp() {
    let state = funded_state(alice().address);
    let body = transfer_body(&state, alice(), bob().address, 0);
    assert_refused(
        &state,
        &sign(alice(), body),
        TransactionError::Rejected(Rejection::AmountIsZero),
    );
}

#[test]
fn rule_fee_covers_encoded_size() {
    let mut state = funded_state(alice().address);
    let mut body = transfer_body(&state, alice(), bob().address, 1_000);
    body.fee = minimum_fee(true) - 1;
    assert_refused(
        &state,
        &sign(alice(), body.clone()),
        TransactionError::Rejected(Rejection::FeeTooLow {
            minimum: 732_400,
            offered: 732_399,
        }),
    );

    // One wisp more and the same transfer is valid.
    body.fee += 1;
    assert_eq!(apply(&mut state, &sign(alice(), body)), Ok(732_400));
}

#[test]
fn rule_fee_covers_encoded_size_counts_the_supplied_key() {
    // A first spend that pays only the fee of a later spend is refused.
    let state = funded_state(alice().address);
    let mut body = transfer_body(&state, alice(), bob().address, 1_000);
    body.fee = minimum_fee(false);
    assert!(matches!(
        apply(&mut state.clone(), &sign(alice(), body)),
        Err(TransactionError::Rejected(Rejection::FeeTooLow { .. }))
    ));
}

#[test]
fn rule_recipient_is_allowed() {
    let state = funded_state(alice().address);
    let not_allowed = [
        // Scheme 0x00 but not the treasury address.
        Address {
            scheme_id: SCHEME_ID_TREASURY,
            key_hash: [0x55; 32],
        },
        // The treasury's hash under an unknown scheme.
        Address {
            scheme_id: 0x02,
            key_hash: treasury_address().key_hash,
        },
        // Bob's hash under ML-DSA-44's old scheme ID, and under an unknown one.
        Address {
            scheme_id: 0x01,
            key_hash: bob().address.key_hash,
        },
        Address {
            scheme_id: 0xFF,
            key_hash: bob().address.key_hash,
        },
    ];
    for recipient in not_allowed {
        let body = transfer_body(&state, alice(), recipient, 1_000);
        assert_refused(
            &state,
            &sign(alice(), body),
            TransactionError::Rejected(Rejection::RecipientNotAllowed),
        );
    }
}

#[test]
fn rule_amount_plus_fee_fits_balance() {
    let mut state = funded_state(alice().address);
    let fee = minimum_fee(true);
    let body = transfer_body(&state, alice(), bob().address, FUNDED - fee + 1);
    assert_refused(
        &state,
        &sign(alice(), body),
        TransactionError::Rejected(Rejection::InsufficientBalance {
            needed: u128::from(FUNDED) + 1,
            available: FUNDED,
        }),
    );

    // One wisp less and the transfer is valid.
    let body = transfer_body(&state, alice(), bob().address, FUNDED - fee);
    assert_eq!(apply(&mut state, &sign(alice(), body)), Ok(fee));
}

#[test]
fn an_address_with_no_coins_cannot_spend() {
    let state = funded_state(alice().address);
    let body = transfer_body(&state, bob(), alice().address, 1);
    assert_refused(
        &state,
        &sign(bob(), body),
        TransactionError::Rejected(Rejection::InsufficientBalance {
            needed: 1 + u128::from(minimum_fee(true)),
            available: 0,
        }),
    );
}
