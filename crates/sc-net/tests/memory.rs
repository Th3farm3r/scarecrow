//! What a node holds in memory for a long chain. The chain is made with the
//! stand-in for RandomX, a share about every 10 seconds and a block whenever
//! the shares' work reaches the block difficulty, with a transfer now and
//! then; a node in a process of its own then loads it. By hand, in this order:
//!
//! ```text
//! MEMORY_DIR=<new folder> MEMORY_DAYS=45 cargo test --release -p sc-net --test memory make -- --ignored --nocapture
//! MEMORY_DIR=<the folder> cargo test --release -p sc-net --test memory load_chain -- --ignored --nocapture --exact
//! MEMORY_DIR=<the folder> MEMORY_DAYS=45 cargo test --release -p sc-net --test memory load_node -- --ignored --nocapture --exact
//! ```
//!
//! `MEMORY_BLOCKS=<n>` makes instead a chain of `n` blocks and no other
//! shares, so that what a share takes and what a block adds can be told
//! apart. `make` keeps a copy of the folder after every 15 days, beside it.

mod common;

use std::path::PathBuf;
use std::time::Instant;

use common::fake_pow::FakePow;
use common::{BLOCK_GAP, HASH_RATE, copy_dir, local_config, start_node, wait_until};
use sc_chain::chain::OLD_AFTER_SECS;
use sc_chain::template::{candidate_on, share_header_on};
use sc_chain::{Chain, NativeRuntime};
use sc_crypto::ml_dsa_87::SigningKey;
use sc_crypto::{address_from_public_key, block_candidate_id, tx_root};
use sc_primitives::constants::{
    CHAIN_ID_TESTNET, GENESIS_TIMESTAMP, SCHEME_ID_ML_DSA_87, TRANSACTION_SIGNATURE_CONTEXT,
    TRANSACTION_VERSION,
};
use sc_primitives::{Address, Block, BlockCandidate, Hash256, Share, Transaction, TransactionBody};

/// Counts the bytes the program holds from the allocator, exactly, apart from
/// what the allocator keeps for itself.
struct Counting;

static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[allow(unsafe_code)]
// SAFETY: every call goes on to the system allocator unchanged; only a count
// is kept beside it.
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size(), std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        LIVE.fetch_sub(layout.size(), std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
        LIVE.fetch_add(size, std::sync::atomic::Ordering::Relaxed);
        LIVE.fetch_sub(layout.size(), std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Bytes held from the allocator now, in kB.
fn live() -> u64 {
    u64::try_from(LIVE.load(std::sync::atomic::Ordering::Relaxed) / 1024).unwrap()
}

const DAY: u64 = 86_400;
/// A copy of the chain is kept after this many days.
const MARK: u64 = 15;
/// One block in this many carries a transfer, once the payer has coins.
const TRANSFER_EVERY: u64 = 8;

fn folder() -> PathBuf {
    PathBuf::from(std::env::var("MEMORY_DIR").expect("MEMORY_DIR names the chain's folder"))
}

fn days() -> u64 {
    std::env::var("MEMORY_DAYS").map_or(45, |days| days.parse().expect("MEMORY_DAYS is a number"))
}

/// The process's memory now and at its highest, in kB, as the kernel counts it.
fn memory() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.trim().trim_end_matches(" kB").trim().parse().ok())
            .unwrap_or(0)
    };
    (field("VmRSS:"), field("VmHWM:"))
}

/// Gives the allocator's free memory back to the system, so that what is left
/// is what the program holds.
#[allow(unsafe_code)]
fn trim() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: glibc's malloc_trim only gives free pages back.
        unsafe {
            malloc_trim(0);
        }
    }
}

fn megabytes(kb: u64) -> String {
    format!("{}.{} MB", kb / 1024, (kb % 1024) * 10 / 1024)
}

fn on_disk(path: &std::path::Path) -> u64 {
    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| match entry.metadata() {
                    Ok(meta) if meta.is_dir() => on_disk(&entry.path()),
                    Ok(meta) => meta.len(),
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

struct Payer {
    key: SigningKey,
    public_key: Vec<u8>,
    address: Address,
}

fn person(fill: u8) -> Payer {
    let key = SigningKey::from_seed(&[fill; 32]).expect("a seed makes a key");
    let public_key = key.public_key();
    let address = address_from_public_key(SCHEME_ID_ML_DSA_87, &public_key);
    Payer {
        key,
        public_key,
        address,
    }
}

/// A small transfer from the payer, if it has the coins for it.
fn transfer(chain: &Chain, payer: &Payer, to: Address, number: u64) -> Option<Transaction> {
    let state = chain.best_state();
    let amount = 1_000 + number % 1_000;
    let fee = 7_500 * 100;
    if state.balance(&payer.address) < amount + fee {
        return None;
    }
    let body = TransactionBody {
        version: TRANSACTION_VERSION,
        chain_id: CHAIN_ID_TESTNET,
        scheme_id: SCHEME_ID_ML_DSA_87,
        sender: payer.address,
        nonce: state.nonce(&payer.address),
        recipient: to,
        amount,
        fee,
        public_key: state
            .stored_key(&payer.address)
            .is_none()
            .then(|| payer.public_key.clone()),
    };
    let mut transaction = Transaction {
        body,
        signature: Vec::new(),
    };
    transaction.signature = payer
        .key
        .sign(&transaction.signing_bytes(), TRANSACTION_SIGNATURE_CONTEXT)
        .ok()?;
    Some(transaction)
}

/// A block on the best share and best block, with these transfers if the
/// chain takes them, and without if not.
fn block_on(chain: &Chain, miner: Address, now: u64, transfers: Vec<Transaction>) -> Block {
    let parent = chain.best_block();
    let mut share_header = share_header_on(chain, chain.best_share(), miner, now).unwrap();
    let (candidate, transactions) = match candidate_on(chain, parent, &share_header, &transfers) {
        Ok(candidate) => (candidate, transfers),
        Err(_) => (
            candidate_on(chain, parent, &share_header, &[]).unwrap(),
            Vec::new(),
        ),
    };
    share_header.block_commitment = block_candidate_id(&candidate);
    share_header.nonce = u64::try_from(
        candidate
            .block_difficulty
            .max(share_header.share_difficulty),
    )
    .unwrap();
    Block {
        share_header,
        candidate,
        transactions,
    }
}

fn share_on(chain: &Chain, miner: Address, now: u64) -> Share {
    let parent = chain.best_block();
    let mut header = share_header_on(chain, chain.best_share(), miner, now).unwrap();
    let candidate = BlockCandidate {
        height: parent.height() + 1,
        prev_block: *parent.id(),
        tx_root: tx_root(&[]),
        state_root: Hash256::ZERO,
        block_difficulty: parent.next_block_difficulty().unwrap(),
    };
    header.block_commitment = block_candidate_id(&candidate);
    header.nonce = u64::try_from(header.share_difficulty).unwrap();
    Share { header, candidate }
}

#[test]
#[ignore = "by hand: makes a chain of many days"]
fn make() {
    let dir = folder();
    assert!(!dir.exists(), "MEMORY_DIR must be a new folder");
    std::fs::create_dir_all(&dir).unwrap();
    let only_blocks: Option<u64> = std::env::var("MEMORY_BLOCKS")
        .ok()
        .map(|blocks| blocks.parse().expect("MEMORY_BLOCKS is a number"));
    let mut chain = Chain::open(Box::new(NativeRuntime), &dir).expect("a data dir opens");
    let mut pow = FakePow::new();
    // Eight miners, of whom the first also pays.
    let miners: Vec<Payer> = (1u8..=8).map(person).collect();
    let payee = person(9).address;
    let started = Instant::now();
    let mut now = GENESIS_TIMESTAMP;
    let (mut shares, mut blocks, mut transfers, mut work) = (0u64, 0u64, 0u64, 0u128);
    let mut next_mark = GENESIS_TIMESTAMP + MARK * DAY;
    let end = GENESIS_TIMESTAMP + days() * DAY;
    loop {
        let miner = &miners[usize::try_from(shares % 8).unwrap()];
        let header = share_header_on(&chain, chain.best_share(), miner.address, now).unwrap();
        let is_block = match only_blocks {
            Some(_) => {
                now += BLOCK_GAP + u64::try_from(header.share_difficulty / HASH_RATE).unwrap();
                true
            }
            None => {
                now += u64::try_from(header.share_difficulty / HASH_RATE).unwrap();
                work += header.share_difficulty;
                work >= chain.best_block().next_block_difficulty().unwrap()
            }
        };
        // To a clock that is ahead, the chain is old and need not wait for the disk.
        let later = now + 2 * OLD_AFTER_SECS;
        if is_block {
            work = 0;
            let paying = if blocks % TRANSFER_EVERY == 0 {
                transfer(&chain, &miners[0], payee, blocks)
            } else {
                None
            };
            let block = block_on(&chain, miner.address, now, paying.into_iter().collect());
            transfers += u64::try_from(block.transactions.len()).unwrap();
            chain.add_block(&block, later, &mut pow).unwrap();
            blocks += 1;
        } else {
            let share = share_on(&chain, miner.address, now);
            chain.add_share(&share, later, &mut pow).unwrap();
        }
        shares += 1;
        let done = match only_blocks {
            Some(count) => blocks >= count,
            None => now >= end,
        };
        if now >= next_mark && !done && only_blocks.is_none() {
            chain.storage().write_out().unwrap();
            let day = (now - GENESIS_TIMESTAMP) / DAY;
            let copy = dir.with_file_name(format!(
                "{}-{day}d",
                dir.file_name().unwrap().to_string_lossy()
            ));
            copy_dir(&dir, &copy);
            println!(
                "day {day}: {shares} shares, {blocks} blocks, {transfers} transfers, {} s",
                started.elapsed().as_secs()
            );
            next_mark += MARK * DAY;
        }
        if done {
            break;
        }
    }
    chain.storage().write_out().unwrap();
    println!(
        "made: {shares} shares, {blocks} blocks, {transfers} transfers, {} days of chain time, on disk {}, {} s",
        (now - GENESIS_TIMESTAMP) / DAY,
        megabytes(on_disk(&dir) / 1024),
        started.elapsed().as_secs()
    );
}

#[test]
#[ignore = "by hand: loads a chain that `make` made"]
fn load_chain() {
    let dir = folder();
    trim();
    let (before, _) = memory();
    let began = Instant::now();
    let chain = Chain::open(Box::new(NativeRuntime), &dir).expect("the chain opens");
    let took = began.elapsed();
    let (loaded, highest) = memory();
    trim();
    let (trimmed, _) = memory();
    let shares = u64::try_from(chain.shares().len()).unwrap();
    let blocks = chain.best_block().height();
    let held = trimmed.saturating_sub(before);
    // What each part holds: a copy of it costs what it does.
    let base = live();
    let shares_copy = chain.shares().clone();
    let in_shares = live() - base;
    drop(shares_copy);
    let base = live();
    let blocks_copy = chain.blocks().clone();
    let in_blocks = live() - base;
    drop(blocks_copy);
    let base = live();
    let state_copy = chain.best_state().clone();
    let in_state = live() - base;
    drop(state_copy);
    println!(
        "the chain alone: {shares} shares, {blocks} blocks, opened in {} ms",
        took.as_millis()
    );
    println!(
        "  memory: {} before, {} loaded, {} at the highest, {} with the free given back",
        megabytes(before),
        megabytes(loaded),
        megabytes(highest),
        megabytes(trimmed)
    );
    println!(
        "  held for the chain: {}, {} bytes a share counting blocks among them",
        megabytes(held),
        held * 1024 / shares.max(1)
    );
    println!(
        "  from the allocator: {} in all; the shares {} ({} bytes each), the blocks {} ({} bytes each), the state {}",
        megabytes(live()),
        megabytes(in_shares),
        in_shares * 1024 / shares.max(1),
        megabytes(in_blocks),
        in_blocks * 1024 / blocks.max(1),
        megabytes(in_state)
    );
    drop(chain);
}

#[test]
#[ignore = "by hand: starts a node on a chain that `make` made"]
fn load_node() {
    let dir = folder();
    trim();
    let (before, _) = memory();
    let clock = common::TestClock::at(GENESIS_TIMESTAMP + (days() + 1) * DAY);
    let mut config = local_config(Vec::new());
    config.data_dir = Some(dir);
    let began = Instant::now();
    let node = start_node(config, &clock);
    let took = began.elapsed();
    // A few ticks, for whatever the node does once it runs.
    let ticks = Instant::now();
    wait_until(10, "a few seconds", || {
        ticks.elapsed() >= std::time::Duration::from_secs(5)
    });
    let (loaded, highest) = memory();
    trim();
    let (trimmed, _) = memory();
    println!("the node: started in {} ms", took.as_millis());
    println!(
        "  memory: {} before, {} running, {} at the highest, {} with the free given back",
        megabytes(before),
        megabytes(loaded),
        megabytes(highest),
        megabytes(trimmed)
    );
    drop(node);
}

#[test]
#[ignore = "by hand: a new node catches up from one that loaded a chain that `make` made"]
fn sync() {
    let dir = folder();
    let work = std::env::temp_dir().join(format!("memory-sync-{}", std::process::id()));
    let (served, fresh) = (work.join("served"), work.join("fresh"));
    copy_dir(&dir, &served);
    let clock = common::TestClock::at(GENESIS_TIMESTAMP + (days() + 1) * DAY);
    let mut config = local_config(Vec::new());
    config.data_dir = Some(served);
    let seed = start_node(config, &clock);
    let height = |node: &sc_net::NodeHandle| {
        node.call(|node| node.chain().best_block().height())
            .expect("the node runs")
    };
    let target = height(&seed);
    let mut config = local_config(vec![seed.listen_address().clone()]);
    config.data_dir = Some(fresh.clone());
    let began = Instant::now();
    let node = start_node(config, &clock);
    wait_until(24 * 3600, "the new node catches up", || {
        height(&node) >= target
    });
    let took = began.elapsed();
    drop(node);
    let (_, highest) = memory();
    println!(
        "a new node caught up with {target} blocks in {:.1} s; {} on disk, {} at the highest for both nodes",
        took.as_secs_f64(),
        megabytes(on_disk(&fresh) / 1024),
        megabytes(highest)
    );
    drop(seed);
    let _ = std::fs::remove_dir_all(&work);
}
