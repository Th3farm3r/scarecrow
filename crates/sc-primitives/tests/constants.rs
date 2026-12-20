//! Checks that the constants agree with each other and with the specification.

use sc_primitives::Network;
use sc_primitives::constants::*;

#[test]
fn a_day_of_blocks_matches_the_block_time_target() {
    assert_eq!(BLOCKS_PER_DAY * BLOCK_TIME_TARGET_SECS, 24 * 60 * 60);
}

#[test]
fn the_reward_ramp_is_thirty_days() {
    assert_eq!(REWARD_RAMP_BLOCKS, 30 * BLOCKS_PER_DAY);
}

#[test]
fn the_full_reward_is_ten_straw() {
    assert_eq!(FULL_BLOCK_REWARD, 1_000_000_000);
}

#[test]
fn the_fee_rate_is_a_thousandth_of_a_straw_per_kilobyte() {
    assert_eq!(FEE_RATE_WISPS_PER_BYTE * 1_000, WISPS_PER_STRAW / 1_000);
}

#[test]
fn the_payout_window_is_about_six_hours_of_shares() {
    assert_eq!(PAYOUT_WINDOW_SHARES * SHARE_TIME_TARGET_SECS, 6 * 60 * 60);
}

#[test]
fn uncle_weights_sum_to_the_whole_difficulty() {
    assert_eq!(UNCLE_WEIGHT_PERCENT + UNCLE_INCLUDER_WEIGHT_PERCENT, 100);
}

#[test]
fn every_locked_reward_waits_at_least_seven_days() {
    // The last block of a bucket waits the shortest time.
    let shortest_wait = (LOCK_RELEASE_AFTER_BUCKETS - 1) * LOCK_BUCKET_BLOCKS + 1;
    assert!(shortest_wait > 7 * BLOCKS_PER_DAY);
}

#[test]
fn the_salt_meets_the_randomx_minimum_length() {
    assert!(RANDOMX_ARGON_SALT.len() >= 8);
}

#[test]
fn a_transaction_with_a_key_and_a_signature_fits_the_size_limit() {
    const { assert!(ML_DSA_87_PUBLIC_KEY_LEN + ML_DSA_87_SIGNATURE_LEN + 200 < MAX_TRANSACTION_SIZE) };
}

#[test]
fn networks_have_distinct_chain_ids_and_prefixes() {
    assert_eq!(Network::Testnet.chain_id(), 2);
    assert_eq!(Network::Mainnet.chain_id(), 1);
    assert_eq!(Network::Testnet.address_prefix(), "tscrw");
    assert_eq!(Network::Mainnet.address_prefix(), "scrw");
}

#[test]
fn the_genesis_timestamp_is_the_start_of_the_network() {
    // 19:00 UTC, 20,808 days after 1 January 1970.
    assert_eq!(GENESIS_TIMESTAMP, 20_808 * 86_400 + 19 * 3_600);
    assert_eq!(GENESIS_TIMESTAMP, 1_797_879_600);
}

#[test]
fn the_genesis_note_is_short_text() {
    assert_eq!(
        GENESIS_NOTE,
        b"Scarecrow rehearsal of 0.1.0-rc.4. This is not the test network. Bitcoin 980970 0000000000000000000027b9cdf4570a6073e71f3e3840c49c27207f67180aac."
    );
    assert!(GENESIS_NOTE.is_ascii());
}

#[test]
fn the_state_namespaces_are_distinct() {
    assert_eq!(STATE_NAMESPACE_BALANCES, 1);
    assert_eq!(STATE_NAMESPACE_AUTH_RECORDS, 2);
    assert_eq!(STATE_NAMESPACE_LOCK_LEDGER, 3);
}
