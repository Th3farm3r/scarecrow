//! The host's checks on what a runtime returns.
//!
//! The runtime never writes state. It returns balance changes, and the host
//! applies them only if every rule here holds. A runtime that breaks one, by
//! fault or by design, makes the transaction invalid and changes nothing.
//!
//! There are two layers. Four general rules hold for every kind of
//! transaction and are the backstop. On top of them, each kind of transaction
//! has an exact-effect rule: a signature authorizes one exact outcome, and the
//! host enforces that outcome. The runtime decides whether a transaction is
//! acceptable, and never where its coins go. Phase 1 has one kind, the
//! transfer. A new kind needs its own exact-effect rule here.

use std::collections::BTreeMap;
use std::fmt;

use sc_primitives::{Address, TransactionBody, Wisps};
use sc_runtime::BalanceChange;

/// Why the host refused a runtime's output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputError {
    /// A balance other than the sender's would fall.
    DebitsAnotherAccount(Address),
    /// The sender's balance would fall by more than the amount plus the fee.
    DebitsSenderTooMuch,
    /// The changes plus the fee do not sum to zero, so coins would be made or
    /// destroyed.
    DoesNotSumToZero,
    /// A balance would go below zero.
    NegativeBalance(Address),
    /// A balance or a sum would pass the limit of its integer type.
    Overflows,
    /// A transfer's sender would not lose exactly the amount plus the fee, or
    /// exactly the fee when it pays itself.
    SenderNotDebitedExactly,
    /// A transfer's named recipient would not gain exactly the amount.
    RecipientNotCreditedExactly,
    /// A transfer would change the balance of an address that is neither its
    /// sender nor its named recipient.
    PaysAnotherAddress(Address),
}

impl fmt::Display for OutputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OutputError::DebitsAnotherAccount(_) => {
                write!(f, "runtime output debits an account other than the sender")
            }
            OutputError::DebitsSenderTooMuch => {
                write!(
                    f,
                    "runtime output debits the sender more than amount plus fee"
                )
            }
            OutputError::DoesNotSumToZero => {
                write!(f, "runtime output does not sum to zero with the fee")
            }
            OutputError::NegativeBalance(_) => {
                write!(f, "runtime output leaves a negative balance")
            }
            OutputError::Overflows => write!(f, "runtime output overflows"),
            OutputError::SenderNotDebitedExactly => {
                write!(f, "runtime output does not debit the sender exactly")
            }
            OutputError::RecipientNotCreditedExactly => {
                write!(f, "runtime output does not credit the recipient exactly")
            }
            OutputError::PaysAnotherAddress(_) => {
                write!(
                    f,
                    "runtime output pays an address the transfer does not name"
                )
            }
        }
    }
}

impl std::error::Error for OutputError {}

/// The net change of each address. An address named twice has its changes
/// added up, so splitting a debit across entries gains nothing.
pub type NetChanges = BTreeMap<Address, i128>;

/// Adds up the changes for each address.
pub fn net_changes(changes: &[BalanceChange]) -> Result<NetChanges, OutputError> {
    let mut net = NetChanges::new();
    for change in changes {
        let entry = net.entry(change.address).or_insert(0);
        *entry = entry
            .checked_add(change.delta)
            .ok_or(OutputError::Overflows)?;
    }
    Ok(net)
}

/// Rule: no balance but the sender's falls.
pub fn only_the_sender_is_debited(
    body: &TransactionBody,
    net: &NetChanges,
) -> Result<(), OutputError> {
    for (address, &delta) in net {
        if *address != body.sender && delta < 0 {
            return Err(OutputError::DebitsAnotherAccount(*address));
        }
    }
    Ok(())
}

/// Rule: the sender's balance falls by no more than the amount plus the fee.
pub fn sender_is_debited_no_more_than_amount_plus_fee(
    body: &TransactionBody,
    net: &NetChanges,
) -> Result<(), OutputError> {
    let limit = i128::from(body.amount) + i128::from(body.fee);
    let sender_delta = net.get(&body.sender).copied().unwrap_or(0);
    if sender_delta < -limit {
        return Err(OutputError::DebitsSenderTooMuch);
    }
    Ok(())
}

/// Rule: the changes sum to exactly minus the fee. The output does not name
/// the fee pool, and the fee in the transaction is the fee that enters it.
pub fn changes_sum_to_zero_with_the_fee(
    body: &TransactionBody,
    net: &NetChanges,
) -> Result<(), OutputError> {
    let mut sum = i128::from(body.fee);
    for &delta in net.values() {
        sum = sum.checked_add(delta).ok_or(OutputError::Overflows)?;
    }
    if sum != 0 {
        return Err(OutputError::DoesNotSumToZero);
    }
    Ok(())
}

/// Rule: no balance goes negative. Returns the new balance of every address
/// the output names.
pub fn no_balance_goes_negative(
    balance_of: impl Fn(&Address) -> Wisps,
    net: &NetChanges,
) -> Result<BTreeMap<Address, Wisps>, OutputError> {
    let mut new_balances = BTreeMap::new();
    for (address, &delta) in net {
        let new_balance = i128::from(balance_of(address))
            .checked_add(delta)
            .ok_or(OutputError::Overflows)?;
        if new_balance < 0 {
            return Err(OutputError::NegativeBalance(*address));
        }
        let new_balance = Wisps::try_from(new_balance).map_err(|_| OutputError::Overflows)?;
        new_balances.insert(*address, new_balance);
    }
    Ok(new_balances)
}

/// Exact-effect rule for a transfer: the sender loses exactly the amount plus
/// the fee, the named recipient gains exactly the amount, and no other balance
/// changes. When the sender is the recipient, its net change is exactly minus
/// the fee.
pub fn transfer_has_exact_effect(
    body: &TransactionBody,
    net: &NetChanges,
) -> Result<(), OutputError> {
    let amount = i128::from(body.amount);
    let fee = i128::from(body.fee);
    let change_of = |address: &Address| net.get(address).copied().unwrap_or(0);

    if body.sender == body.recipient {
        if change_of(&body.sender) != -fee {
            return Err(OutputError::SenderNotDebitedExactly);
        }
    } else {
        if change_of(&body.sender) != -(amount + fee) {
            return Err(OutputError::SenderNotDebitedExactly);
        }
        if change_of(&body.recipient) != amount {
            return Err(OutputError::RecipientNotCreditedExactly);
        }
    }
    for (address, &delta) in net {
        if *address != body.sender && *address != body.recipient && delta != 0 {
            return Err(OutputError::PaysAnotherAddress(*address));
        }
    }
    Ok(())
}

/// Checks a runtime's output for a transfer: the four general rules, then the
/// transfer's exact effect.
///
/// Returns the new balance of every address the output names. Nothing is
/// written here: the caller applies the balances once every check has passed.
pub fn check_output(
    body: &TransactionBody,
    balance_of: impl Fn(&Address) -> Wisps,
    changes: &[BalanceChange],
) -> Result<BTreeMap<Address, Wisps>, OutputError> {
    let net = net_changes(changes)?;
    // The general rules, for every kind of transaction.
    only_the_sender_is_debited(body, &net)?;
    sender_is_debited_no_more_than_amount_plus_fee(body, &net)?;
    changes_sum_to_zero_with_the_fee(body, &net)?;
    let new_balances = no_balance_goes_negative(balance_of, &net)?;
    // The exact effect of this kind of transaction.
    transfer_has_exact_effect(body, &net)?;
    Ok(new_balances)
}
