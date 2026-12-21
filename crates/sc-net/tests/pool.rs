//! The transaction pool: entry against the current state, nonce order,
//! eviction by fee per byte, and selection for a block.

use std::sync::LazyLock;

use sc_chain::{
    NativeRuntime, State, apply_transaction, credit_rewards, host_settings, release_matured_buckets,
};
use sc_crypto::address_from_public_key;
use sc_crypto::ml_dsa_87::SigningKey;
use sc_net::{PoolError, TxPool};
use sc_primitives::constants::{
    CHAIN_ID_TESTNET, SCHEME_ID_ML_DSA_87, TRANSACTION_SIGNATURE_CONTEXT, TRANSACTION_VERSION,
};
use sc_primitives::{Address, Network, Transaction, TransactionBody, Wisps};

const NETWORK: Network = Network::Testnet;

struct Wallet {
    key: SigningKey,
    public_key: Vec<u8>,
    address: Address,
}

fn wallet(fill: u8) -> Wallet {
    let key = SigningKey::from_seed(&[fill; 32]).unwrap();
    let public_key = key.public_key();
    let address = address_from_public_key(SCHEME_ID_ML_DSA_87, &public_key);
    Wallet {
        key,
        public_key,
        address,
    }
}

static WALLETS: LazyLock<Vec<Wallet>> = LazyLock::new(|| (1u8..=4).map(wallet).collect());

/// A state in which the first three wallets hold 300,000,000 wisps each,
/// paid as mining rewards and released, as on a chain.
fn funded() -> State {
    let mut state = State::new();
    let payouts: Vec<(Address, Wisps)> = WALLETS[..3]
        .iter()
        .map(|w| (w.address, 300_000_000))
        .collect();
    credit_rewards(&mut state, 21_600, 0, &payouts).unwrap();
    release_matured_buckets(&mut state, 27_360).unwrap();
    state
}

/// A transfer of `amount` from wallet `from`, with nonce `nonce` and fee
/// `fee`. It carries the key when the sender has none stored.
fn transfer(state: &State, from: usize, nonce: u64, amount: Wisps, fee: Wisps) -> Transaction {
    let sender = &WALLETS[from];
    let body = TransactionBody {
        version: TRANSACTION_VERSION,
        chain_id: CHAIN_ID_TESTNET,
        scheme_id: SCHEME_ID_ML_DSA_87,
        sender: sender.address,
        nonce,
        recipient: WALLETS[3].address,
        amount,
        fee,
        public_key: state
            .stored_key(&sender.address)
            .is_none()
            .then(|| sender.public_key.clone()),
    };
    let mut transaction = Transaction {
        body,
        signature: Vec::new(),
    };
    transaction.signature = sender
        .key
        .sign(&transaction.signing_bytes(), TRANSACTION_SIGNATURE_CONTEXT)
        .unwrap();
    transaction
}

/// A fee that pays `rate` wisps a byte for a transfer that carries a key.
fn fee_at(rate: u64) -> Wisps {
    7_500 * rate
}

/// The wallet counts a reward as spendable once the block that unlocks it is
/// the best block. The pool agrees, to the block.
#[test]
fn a_reward_enters_the_pool_when_the_block_that_unlocks_it_is_the_best() {
    let mut state = State::new();
    credit_rewards(&mut state, 21_600, 0, &[(WALLETS[0].address, 900_000_000)]).unwrap();
    let spend = transfer(&state, 0, 0, 1_000, fee_at(100));
    let mut pool = TxPool::new();

    release_matured_buckets(&mut state, 27_359).unwrap();
    assert_eq!(state.balance(&WALLETS[0].address), 0);
    assert!(
        pool.insert(spend.clone(), &state, &NativeRuntime, NETWORK)
            .is_err()
    );

    release_matured_buckets(&mut state, 27_360).unwrap();
    assert_eq!(state.balance(&WALLETS[0].address), 900_000_000);
    pool.insert(spend, &state, &NativeRuntime, NETWORK).unwrap();
}

#[test]
fn a_valid_transaction_enters_and_the_next_of_its_sender_may_follow() {
    let state = funded();
    let mut pool = TxPool::new();
    let first = transfer(&state, 0, 0, 1_000, fee_at(100));
    pool.insert(first.clone(), &state, &NativeRuntime, NETWORK)
        .unwrap();
    // The second spends with the key the first stores, so it carries none.
    let mut after = state.clone();
    apply_transaction(
        &mut after,
        &NativeRuntime,
        &host_settings(),
        NETWORK,
        &first,
    )
    .unwrap();
    let second = transfer(&after, 0, 1, 1_000, 500_000);
    pool.insert(second, &state, &NativeRuntime, NETWORK)
        .unwrap();
    assert_eq!(pool.len(), 2);
    assert_eq!(
        pool.insert(first, &state, &NativeRuntime, NETWORK),
        Err(PoolError::AlreadyKnown)
    );
}

#[test]
fn a_transaction_whose_nonce_is_not_next_is_refused() {
    let state = funded();
    let mut pool = TxPool::new();
    let skipped = transfer(&state, 0, 1, 1_000, fee_at(100));
    assert_eq!(
        pool.insert(skipped, &state, &NativeRuntime, NETWORK),
        Err(PoolError::NonceNotNext {
            expected: 0,
            actual: 1
        })
    );
}

#[test]
fn a_transaction_invalid_against_the_current_state_is_refused() {
    let state = funded();
    let mut pool = TxPool::new();
    let too_much = transfer(&state, 0, 0, 300_000_000, fee_at(100));
    assert!(matches!(
        pool.insert(too_much, &state, &NativeRuntime, NETWORK),
        Err(PoolError::Invalid(_))
    ));
    // An unfunded sender cannot pay a fee.
    let unfunded = transfer(&state, 3, 0, 1, fee_at(100));
    assert!(matches!(
        pool.insert(unfunded, &state, &NativeRuntime, NETWORK),
        Err(PoolError::Invalid(_))
    ));
    assert!(pool.is_empty());
}

#[test]
fn when_full_the_lowest_fee_per_byte_is_evicted_first() {
    let state = funded();
    let low = transfer(&state, 0, 0, 1_000, fee_at(100));
    let middle = transfer(&state, 1, 0, 1_000, fee_at(200));
    let high = transfer(&state, 2, 0, 1_000, fee_at(300));
    // Room for two.
    let mut pool = TxPool::with_capacity(low.encoded_len() * 2 + 10);
    let low_id = pool
        .insert(low.clone(), &state, &NativeRuntime, NETWORK)
        .unwrap();
    let middle_id = pool
        .insert(middle, &state, &NativeRuntime, NETWORK)
        .unwrap();
    let high_id = pool.insert(high, &state, &NativeRuntime, NETWORK).unwrap();
    assert!(!pool.contains(&low_id));
    assert!(pool.contains(&middle_id) && pool.contains(&high_id));
    // The evicted one cannot come back while the others pay more.
    assert_eq!(
        pool.insert(low, &state, &NativeRuntime, NETWORK),
        Err(PoolError::Full)
    );
}

#[test]
fn evicting_a_transaction_evicts_the_later_ones_of_its_sender() {
    let state = funded();
    let first = transfer(&state, 0, 0, 1_000, fee_at(100));
    let mut after = state.clone();
    apply_transaction(
        &mut after,
        &NativeRuntime,
        &host_settings(),
        NETWORK,
        &first,
    )
    .unwrap();
    let second = transfer(&after, 0, 1, 1_000, 2_000_000);
    let other = transfer(&state, 1, 0, 1_000, fee_at(200));
    let mut pool = TxPool::with_capacity(first.encoded_len() + second.encoded_len() + 10);
    pool.insert(first, &state, &NativeRuntime, NETWORK).unwrap();
    pool.insert(second, &state, &NativeRuntime, NETWORK)
        .unwrap();
    pool.insert(other.clone(), &state, &NativeRuntime, NETWORK)
        .unwrap();
    // The first had the lowest rate. The second depends on it and goes too.
    assert_eq!(pool.len(), 1);
    assert!(pool.contains(&sc_crypto::transaction_id(&other)));
}

#[test]
fn after_a_block_the_transactions_it_included_leave_the_pool() {
    let state = funded();
    let mut pool = TxPool::new();
    let included = transfer(&state, 0, 0, 1_000, fee_at(100));
    let waiting = transfer(&state, 1, 0, 1_000, fee_at(100));
    pool.insert(included.clone(), &state, &NativeRuntime, NETWORK)
        .unwrap();
    pool.insert(waiting.clone(), &state, &NativeRuntime, NETWORK)
        .unwrap();
    let mut next = state.clone();
    apply_transaction(
        &mut next,
        &NativeRuntime,
        &host_settings(),
        NETWORK,
        &included,
    )
    .unwrap();
    pool.revalidate(&next, &NativeRuntime, NETWORK);
    assert_eq!(pool.len(), 1);
    assert!(pool.contains(&sc_crypto::transaction_id(&waiting)));
}

#[test]
fn transactions_of_an_undone_block_return_ahead_of_their_senders_later_ones() {
    let state = funded();
    let first = transfer(&state, 0, 0, 1_000, fee_at(100));
    let mut after_first = state.clone();
    apply_transaction(
        &mut after_first,
        &NativeRuntime,
        &host_settings(),
        NETWORK,
        &first,
    )
    .unwrap();
    // A block included the first. The second, which follows it, waits.
    let second = transfer(&after_first, 0, 1, 1_000, fee_at(100));
    let mut pool = TxPool::new();
    pool.insert(second.clone(), &after_first, &NativeRuntime, NETWORK)
        .unwrap();

    // A reorganization undoes the block: the state is back to before it.
    pool.restore(vec![first.clone()], &state, &NativeRuntime, NETWORK);
    let ids: Vec<_> = pool.transactions().map(sc_crypto::transaction_id).collect();
    assert_eq!(
        ids,
        vec![
            sc_crypto::transaction_id(&first),
            sc_crypto::transaction_id(&second)
        ]
    );
    let chosen = pool.select(&state, &NativeRuntime, NETWORK, 1_000_000);
    assert_eq!(chosen, vec![first, second]);
}

#[test]
fn a_returned_transaction_that_the_new_chain_includes_does_not_return() {
    let state = funded();
    let first = transfer(&state, 0, 0, 1_000, fee_at(100));
    let mut on_new_chain = state.clone();
    apply_transaction(
        &mut on_new_chain,
        &NativeRuntime,
        &host_settings(),
        NETWORK,
        &first,
    )
    .unwrap();
    let mut pool = TxPool::new();
    pool.restore(vec![first], &on_new_chain, &NativeRuntime, NETWORK);
    assert!(pool.is_empty());
}

#[test]
fn a_block_takes_the_highest_fee_per_byte_first_and_each_sender_in_nonce_order() {
    let state = funded();
    let mut pool = TxPool::new();
    let a0 = transfer(&state, 0, 0, 1_000, fee_at(100));
    let mut after = state.clone();
    apply_transaction(&mut after, &NativeRuntime, &host_settings(), NETWORK, &a0).unwrap();
    // A high fee behind a low one.
    let a1 = transfer(&after, 0, 1, 1_000, 10_000_000);
    let b0 = transfer(&state, 1, 0, 1_000, fee_at(200));
    for transaction in [&a0, &a1, &b0] {
        pool.insert(transaction.clone(), &state, &NativeRuntime, NETWORK)
            .unwrap();
    }
    let chosen = pool.select(&state, &NativeRuntime, NETWORK, 1_000_000);
    assert_eq!(chosen, vec![b0.clone(), a0.clone(), a1.clone()]);
    // With room for one, the best rate among the next of each sender.
    let chosen = pool.select(&state, &NativeRuntime, NETWORK, b0.encoded_len());
    assert_eq!(chosen, vec![b0]);
}

#[test]
fn the_pool_lists_its_transactions_by_fee_per_byte() {
    let state = funded();
    let mut pool = TxPool::new();
    let fees = [(0, 1_000_000), (1, 1_800_000), (2, 1_400_000)];
    for (from, fee) in fees {
        let transaction = transfer(&state, from, 0, 1, fee);
        pool.insert(transaction, &state, &NativeRuntime, NETWORK)
            .unwrap();
    }
    let listed = pool.by_fee_rate();
    let order: Vec<Wisps> = listed.iter().map(|(_, t, _)| t.body.fee).collect();
    assert_eq!(order, [1_800_000, 1_400_000, 1_000_000]);
    for (id, transaction, size) in listed {
        assert_eq!(*id, sc_crypto::transaction_id(transaction));
        assert_eq!(size, sc_primitives::encode(transaction).len());
    }
}

/// A state of 100,000 funded accounts, as a chain has within months.
fn large() -> State {
    let mut state = State::new();
    let payouts: Vec<(Address, Wisps)> = (0..100_000u32)
        .map(|n| {
            let mut key_hash = [0x51; 32];
            key_hash[..4].copy_from_slice(&n.to_le_bytes());
            let address = Address {
                scheme_id: SCHEME_ID_ML_DSA_87,
                key_hash,
            };
            (address, 9_000)
        })
        .collect();
    credit_rewards(&mut state, 21_600, 0, &payouts).unwrap();
    release_matured_buckets(&mut state, 27_360).unwrap();
    state
}

/// The audit's case (network F6): a transaction sent by gossip from an
/// address that holds nothing, or with the wrong nonce, cost a copy of the
/// whole state before its nonce was read. Now 200 of them, against a state
/// of 100,000 accounts, take well under the time of one such copy each.
#[test]
fn a_transaction_that_fails_the_cheap_checks_costs_no_copy_of_the_state() {
    let state = large();
    let mut pool = TxPool::new();
    let mut transactions = Vec::new();
    for n in 0..100u64 {
        // From an address with nothing and no key, carrying no key.
        let mut nobody = transfer(&State::new(), 0, 0, 1_000, fee_at(1));
        nobody.body.sender.key_hash[..8].copy_from_slice(&n.to_le_bytes());
        nobody.body.public_key = None;
        transactions.push(nobody);
        // From a funded wallet, with a nonce far ahead.
        let mut ahead = transfer(&State::new(), 1, 1_000 + n, 1_000, fee_at(1));
        ahead.body.public_key = None;
        transactions.push(ahead);
    }
    let start = std::time::Instant::now();
    for transaction in transactions {
        assert!(
            pool.insert(transaction, &state, &NativeRuntime, NETWORK)
                .is_err()
        );
    }
    let took = start.elapsed();
    eprintln!("200 transactions took {took:?}");
    assert!(took < std::time::Duration::from_millis(50), "{took:?}");
}

/// A sender with a key whose balance cannot pay is refused before anything
/// is copied, and before its signature is checked.
#[test]
fn a_transfer_the_sender_cannot_pay_is_refused_against_the_state_read_only() {
    let state = large();
    let mut pool = TxPool::new();
    // Wallet 0 holds nothing in this state; it carries its key.
    let transactions: Vec<Transaction> = (0..100u64)
        .map(|n| transfer(&State::new(), 0, 0, 1_000 + n, fee_at(1)))
        .collect();
    let start = std::time::Instant::now();
    for transaction in transactions {
        assert!(
            pool.insert(transaction, &state, &NativeRuntime, NETWORK)
                .is_err()
        );
    }
    let took = start.elapsed();
    eprintln!("100 transactions took {took:?}");
    assert!(took < std::time::Duration::from_millis(50), "{took:?}");
}
