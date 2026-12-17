//! The runtime's rules, each broken on its own, and the shape of its output.

use proptest::prelude::*;
use sc_primitives::constants::{FEE_RATE_WISPS_PER_BYTE, SCHEME_ID_ML_DSA_87, SCHEME_ID_TREASURY};
use sc_primitives::{Address, TransactionBody, Wisps};
use sc_runtime::{BalanceChange, Rejection, Settings, TransferInput, apply_transfer, rules};

const ENCODED_LEN: u64 = 2_600;
const MINIMUM_FEE: Wisps = ENCODED_LEN * FEE_RATE_WISPS_PER_BYTE;

fn address(scheme_id: u8, fill: u8) -> Address {
    Address {
        scheme_id,
        key_hash: [fill; 32],
    }
}

fn sender() -> Address {
    address(SCHEME_ID_ML_DSA_87, 0xA1)
}

fn recipient() -> Address {
    address(SCHEME_ID_ML_DSA_87, 0xB2)
}

fn treasury() -> Address {
    address(SCHEME_ID_TREASURY, 0x77)
}

fn settings() -> Settings {
    Settings {
        fee_rate_wisps_per_byte: FEE_RATE_WISPS_PER_BYTE,
        treasury_address: treasury(),
    }
}

/// A body that passes every runtime rule when the sender holds 1,000,000.
fn valid_body() -> TransactionBody {
    TransactionBody {
        version: 1,
        chain_id: 2,
        scheme_id: SCHEME_ID_ML_DSA_87,
        sender: sender(),
        nonce: 0,
        recipient: recipient(),
        amount: 500,
        fee: MINIMUM_FEE,
        public_key: None,
    }
}

const SENDER_BALANCE: Wisps = 1_000_000;

fn run(
    body: &TransactionBody,
    sender_balance: Wisps,
    recipient_balance: Wisps,
) -> sc_runtime::RuntimeOutput {
    let settings = settings();
    apply_transfer(&TransferInput {
        body,
        encoded_len: ENCODED_LEN,
        sender_balance,
        recipient_balance,
        settings: &settings,
    })
}

#[test]
fn a_valid_transfer_debits_the_sender_and_credits_the_recipient() {
    let body = valid_body();
    assert_eq!(
        run(&body, SENDER_BALANCE, 0),
        Ok(vec![
            BalanceChange {
                address: sender(),
                delta: -i128::from(500 + MINIMUM_FEE),
            },
            BalanceChange {
                address: recipient(),
                delta: 500,
            },
        ])
    );
}

#[test]
fn a_transfer_to_oneself_costs_only_the_fee() {
    let mut body = valid_body();
    body.recipient = sender();
    assert_eq!(
        run(&body, SENDER_BALANCE, SENDER_BALANCE),
        Ok(vec![BalanceChange {
            address: sender(),
            delta: -i128::from(MINIMUM_FEE),
        }])
    );
}

#[test]
fn the_whole_balance_can_be_spent() {
    let body = valid_body();
    assert!(run(&body, 500 + MINIMUM_FEE, 0).is_ok());
}

#[test]
fn rule_amount_is_at_least_one_wisp() {
    let mut body = valid_body();
    body.amount = 0;
    assert_eq!(run(&body, SENDER_BALANCE, 0), Err(Rejection::AmountIsZero));
    body.amount = 1;
    assert!(run(&body, SENDER_BALANCE, 0).is_ok());
}

#[test]
fn rule_fee_covers_encoded_size() {
    let mut body = valid_body();
    body.fee = MINIMUM_FEE - 1;
    assert_eq!(
        run(&body, SENDER_BALANCE, 0),
        Err(Rejection::FeeTooLow {
            minimum: u128::from(MINIMUM_FEE),
            offered: MINIMUM_FEE - 1,
        })
    );
    body.fee = MINIMUM_FEE + 1;
    assert!(run(&body, SENDER_BALANCE, 0).is_ok());
}

#[test]
fn rule_recipient_is_allowed() {
    let mut body = valid_body();

    // The treasury address is allowed.
    body.recipient = treasury();
    assert!(run(&body, SENDER_BALANCE, 0).is_ok());

    // Another scheme 0x00 address is not, and neither is an unknown scheme.
    for not_allowed in [
        address(SCHEME_ID_TREASURY, 0x78),
        address(0x01, 0xB2),
        address(0x02, 0xB2),
        address(0xFF, 0xB2),
    ] {
        body.recipient = not_allowed;
        assert_eq!(
            run(&body, SENDER_BALANCE, 0),
            Err(Rejection::RecipientNotAllowed)
        );
    }
}

#[test]
fn rule_amount_plus_fee_fits_balance() {
    let body = valid_body();
    let needed = 500 + MINIMUM_FEE;
    assert_eq!(
        run(&body, needed - 1, 0),
        Err(Rejection::InsufficientBalance {
            needed: u128::from(needed),
            available: needed - 1,
        })
    );
}

#[test]
fn rule_amount_plus_fee_fits_balance_does_not_wrap() {
    let mut body = valid_body();
    body.amount = Wisps::MAX;
    body.fee = Wisps::MAX;
    assert_eq!(
        run(&body, Wisps::MAX, 0),
        Err(Rejection::InsufficientBalance {
            needed: 2 * u128::from(Wisps::MAX),
            available: Wisps::MAX,
        })
    );
}

#[test]
fn rule_amount_fits_recipient_balance() {
    let body = valid_body();
    assert_eq!(
        run(&body, SENDER_BALANCE, Wisps::MAX - 499),
        Err(Rejection::RecipientBalanceOverflows)
    );
    assert!(run(&body, SENDER_BALANCE, Wisps::MAX - 500).is_ok());
}

#[test]
fn each_rule_function_can_be_called_on_its_own() {
    let body = valid_body();
    let settings = settings();
    let input = TransferInput {
        body: &body,
        encoded_len: ENCODED_LEN,
        sender_balance: SENDER_BALANCE,
        recipient_balance: 0,
        settings: &settings,
    };
    assert_eq!(rules::amount_is_at_least_one_wisp(&input), Ok(()));
    assert_eq!(rules::fee_covers_encoded_size(&input), Ok(()));
    assert_eq!(rules::recipient_is_allowed(&input), Ok(()));
    assert_eq!(rules::amount_plus_fee_fits_balance(&input), Ok(()));
    assert_eq!(rules::amount_fits_recipient_balance(&input), Ok(()));
}

fn any_address() -> impl Strategy<Value = Address> {
    (0u8..5, 0u8..4).prop_map(|(scheme_id, fill)| address(scheme_id, fill))
}

proptest! {
    /// For any input at all, the runtime does not panic, and whatever it
    /// accepts meets the four general conditions the host will check and has
    /// the exact effect of a transfer.
    #[test]
    fn accepted_output_always_meets_the_host_conditions(
        sender in any_address(),
        recipient in any_address(),
        amount in prop_oneof![0u64..5_000, any::<u64>()],
        fee in prop_oneof![0u64..600_000, any::<u64>()],
        sender_balance in prop_oneof![0u64..2_000_000, any::<u64>()],
        recipient_balance in prop_oneof![0u64..2_000_000, any::<u64>()],
        encoded_len in 0u64..9_000,
    ) {
        let mut body = valid_body();
        body.sender = sender;
        body.recipient = recipient;
        body.amount = amount;
        body.fee = fee;
        let settings = settings();
        let recipient_balance = if sender == recipient { sender_balance } else { recipient_balance };
        let output = apply_transfer(&TransferInput {
            body: &body,
            encoded_len,
            sender_balance,
            recipient_balance,
            settings: &settings,
        });
        if let Ok(changes) = output {
            let mut sum = 0i128;
            for change in &changes {
                sum += change.delta;
                if change.address == sender {
                    // The sender falls by no more than the amount plus the fee,
                    // and not below zero.
                    prop_assert!(-change.delta <= i128::from(amount) + i128::from(fee));
                    prop_assert!(i128::from(sender_balance) + change.delta >= 0);
                } else {
                    // Nobody else falls.
                    prop_assert!(change.delta >= 0);
                    prop_assert!(i128::from(recipient_balance) + change.delta <= i128::from(Wisps::MAX));
                }
            }
            // The changes sum to exactly minus the fee.
            prop_assert_eq!(sum + i128::from(fee), 0);

            // The exact effect: the sender pays the amount and the fee, the
            // recipient receives the amount, and nobody else is named.
            let change_of = |address: Address| -> i128 {
                changes
                    .iter()
                    .filter(|change| change.address == address)
                    .map(|change| change.delta)
                    .sum()
            };
            if sender == recipient {
                prop_assert_eq!(change_of(sender), -i128::from(fee));
            } else {
                prop_assert_eq!(change_of(sender), -(i128::from(amount) + i128::from(fee)));
                prop_assert_eq!(change_of(recipient), i128::from(amount));
            }
            prop_assert!(changes.iter().all(|change| change.address == sender || change.address == recipient));
        }
    }
}
