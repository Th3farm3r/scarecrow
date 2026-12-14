//! The one function the runtime exposes.

use alloc::vec;

use crate::interface::{BalanceChange, RuntimeOutput, TransferInput};
use crate::rules;

/// Decides what a transfer does.
///
/// Returns the balance changes of a valid transfer, or the first rule it
/// breaks. The sender pays the amount and the fee, and the recipient receives
/// the amount. The fee is credited to nobody here: the changes sum to minus
/// the fee, and the host adds the fee to the block's fee pool.
pub fn apply_transfer(input: &TransferInput<'_>) -> RuntimeOutput {
    rules::amount_is_at_least_one_wisp(input)?;
    rules::fee_covers_encoded_size(input)?;
    rules::recipient_is_allowed(input)?;
    rules::amount_plus_fee_fits_balance(input)?;
    rules::amount_fits_recipient_balance(input)?;

    let body = input.body;
    let amount = i128::from(body.amount);
    let fee = i128::from(body.fee);

    if body.sender == body.recipient {
        // The amount leaves and returns. Only the fee is paid.
        return Ok(vec![BalanceChange {
            address: body.sender,
            delta: -fee,
        }]);
    }
    Ok(vec![
        BalanceChange {
            address: body.sender,
            delta: -(amount + fee),
        },
        BalanceChange {
            address: body.recipient,
            delta: amount,
        },
    ])
}
