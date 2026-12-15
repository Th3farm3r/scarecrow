//! Amounts, fees and the transfers the wallet signs.

use sc_chain::{
    NativeRuntime, State, apply_transaction, credit_rewards, host_settings, release_matured_buckets,
};
use sc_primitives::Network;
use sc_wallet::keys::wallet_key;
use sc_wallet::phrase::Entropy;
use sc_wallet::transfer::{AmountError, format_straw, minimum_fee, parse_straw, signed_transfer};

#[test]
fn amounts_are_read_in_straw_down_to_the_wisp() {
    assert_eq!(parse_straw("1"), Ok(100_000_000));
    assert_eq!(parse_straw("1.5"), Ok(150_000_000));
    assert_eq!(parse_straw(".5"), Ok(50_000_000));
    assert_eq!(parse_straw("0.00000001"), Ok(1));
    assert_eq!(parse_straw("12.34567890"), Ok(1_234_567_890));
    assert!(matches!(
        parse_straw("0.000000001"),
        Err(AmountError::TooPrecise(_))
    ));
    assert_eq!(parse_straw("0"), Err(AmountError::Zero));
    assert!(matches!(
        parse_straw("-1"),
        Err(AmountError::NotAnAmount(_))
    ));
    assert!(matches!(
        parse_straw("1e3"),
        Err(AmountError::NotAnAmount(_))
    ));
    assert!(matches!(parse_straw(""), Err(AmountError::NotAnAmount(_))));
    assert!(matches!(parse_straw("."), Err(AmountError::NotAnAmount(_))));
    assert!(matches!(
        parse_straw("1.2.3"),
        Err(AmountError::NotAnAmount(_))
    ));
    assert!(matches!(
        parse_straw("184467440738"),
        Err(AmountError::TooLarge(_))
    ));
}

#[test]
fn amounts_are_written_in_straw() {
    assert_eq!(format_straw(100_000_000), "1");
    assert_eq!(format_straw(150_000_000), "1.5");
    assert_eq!(format_straw(1), "0.00000001");
    assert_eq!(format_straw(0), "0");
}

/// A state in which address 0 of the wallet holds 9 straw, paid as mining
/// rewards and released, as on a chain.
fn funded(entropy: &Entropy) -> State {
    let mut state = State::new();
    // The whole miner pool of a block at full reward: 9 straw.
    let payouts = vec![(wallet_key(entropy, 0).address, 900_000_000)];
    credit_rewards(&mut state, 21_600, 0, &payouts).unwrap();
    release_matured_buckets(&mut state, 27_360).unwrap();
    state
}

#[test]
fn a_signed_transfer_is_valid_and_pays_the_smallest_fee() {
    let entropy = Entropy::from_bytes([5; 32]);
    let mut state = funded(&entropy);
    let key = wallet_key(&entropy, 0);
    let recipient = wallet_key(&entropy, 1).address;

    // The first carries the key, the second does not.
    let first = signed_transfer(&key, 0, false, recipient, 100_000_000);
    assert_eq!(first.body.fee, minimum_fee(true));
    assert_eq!(
        first.body.fee,
        sc_primitives::encode(&first).len() as u64 * 100
    );
    apply_transaction(
        &mut state,
        &NativeRuntime,
        &host_settings(),
        Network::Testnet,
        &first,
    )
    .unwrap();

    let second = signed_transfer(&key, 1, true, recipient, 100_000_000);
    assert!(second.body.public_key.is_none());
    assert_eq!(second.body.fee, minimum_fee(false));
    assert_eq!(
        second.body.fee,
        sc_primitives::encode(&second).len() as u64 * 100
    );
    apply_transaction(
        &mut state,
        &NativeRuntime,
        &host_settings(),
        Network::Testnet,
        &second,
    )
    .unwrap();
    assert_eq!(state.balance(&recipient), 200_000_000);
}
