//! The runtime's transaction rules, one function for each rule.
//!
//! These decide what a transfer does. The rules that decide who may act are
//! the host's, in `sc-chain`.

use sc_primitives::constants::SCHEME_ID_ML_DSA_44;

use crate::interface::{Rejection, TransferInput};

/// Rule: the amount is at least 1 wisp.
pub fn amount_is_at_least_one_wisp(input: &TransferInput<'_>) -> Result<(), Rejection> {
    if input.body.amount == 0 {
        return Err(Rejection::AmountIsZero);
    }
    Ok(())
}

/// Rule: the fee is at least the encoded size in bytes times the fee rate.
pub fn fee_covers_encoded_size(input: &TransferInput<'_>) -> Result<(), Rejection> {
    let minimum =
        u128::from(input.encoded_len) * u128::from(input.settings.fee_rate_wisps_per_byte);
    if u128::from(input.body.fee) < minimum {
        return Err(Rejection::FeeTooLow {
            minimum,
            offered: input.body.fee,
        });
    }
    Ok(())
}

/// Rule: the recipient is a scheme 0x01 address, or the treasury address.
pub fn recipient_is_allowed(input: &TransferInput<'_>) -> Result<(), Rejection> {
    let recipient = &input.body.recipient;
    if recipient.scheme_id == SCHEME_ID_ML_DSA_44 || *recipient == input.settings.treasury_address {
        return Ok(());
    }
    Err(Rejection::RecipientNotAllowed)
}

/// Rule: the amount plus the fee fits the sender's spendable balance.
pub fn amount_plus_fee_fits_balance(input: &TransferInput<'_>) -> Result<(), Rejection> {
    let needed = u128::from(input.body.amount) + u128::from(input.body.fee);
    if needed > u128::from(input.sender_balance) {
        return Err(Rejection::InsufficientBalance {
            needed,
            available: input.sender_balance,
        });
    }
    Ok(())
}

/// Rule: the recipient's balance can hold the amount without overflowing.
///
/// Total supply stays far below the 64-bit limit, so this cannot fail on a
/// real chain. The rule exists so that no input makes the arithmetic wrap.
pub fn amount_fits_recipient_balance(input: &TransferInput<'_>) -> Result<(), Rejection> {
    if input.body.sender == input.body.recipient {
        // A transfer to oneself adds nothing to the balance.
        return Ok(());
    }
    if input
        .recipient_balance
        .checked_add(input.body.amount)
        .is_none()
    {
        return Err(Rejection::RecipientBalanceOverflows);
    }
    Ok(())
}
