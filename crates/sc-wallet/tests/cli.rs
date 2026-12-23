//! `scarecrow-cli` from end to end: the real binary, against a local node
//! that mines with the stand-in for RandomX and serves the RPC.

#[path = "../../sc-net/tests/common/mod.rs"]
mod common;

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use common::{Net, TestClock, local_config};
use sc_chain::state_root::state_root;
use sc_crypto::encode_address;
use sc_node::mining_control::MiningControl;
use sc_node::rpc::RpcContext;
use sc_node::rpc_server::{self, Cookie, Endpoint};
use sc_primitives::Network;
use sc_primitives::constants::{LOCK_BUCKET_BLOCKS, LOCK_RELEASE_AFTER_BUCKETS};
use sc_wallet::keys::wallet_key;
use sc_wallet::phrase::from_phrase;

/// A phrase from BIP39's vectors.
const PHRASE: &str = "hamster diagram private dutch cause delay private meat slide toddler razor \
                      book happy fancy gospel tennis maple dilemma loan word shrug inflict delay \
                      length";

fn address(index: u32) -> String {
    let entropy = from_phrase(PHRASE).unwrap();
    encode_address(Network::Testnet, &wallet_key(&entropy, index).address)
}

struct Cli {
    wallet: PathBuf,
    rpc: String,
    data_dir: PathBuf,
}

impl Cli {
    fn run(&self, args: &[&str], stdin: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_scarecrow-cli"))
            .arg("--wallet")
            .arg(&self.wallet)
            .arg("--rpc")
            .arg(&self.rpc)
            .arg("--data-dir")
            .arg(&self.data_dir)
            .args(args)
            .env("SCARECROW_PASSPHRASE", "test passphrase")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn ok(&self, args: &[&str], stdin: &str) -> String {
        let output = self.run(args, stdin);
        assert!(
            output.status.success(),
            "{args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn fails(&self, args: &[&str], stdin: &str) -> String {
        let output = self.run(args, stdin);
        assert!(!output.status.success(), "{args:?} should fail");
        String::from_utf8(output.stderr).unwrap()
    }
}

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("scarecrow-test-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn serve(net: &Net, index: usize, cookie: Cookie) -> (tokio::runtime::Runtime, String) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let context = RpcContext {
        node: net.node(index).client(),
        mining: MiningControl::new(net.node(0).client(), net.clock.clone(), true),
    };
    let (bound, handle) = runtime
        .block_on(rpc_server::serve(
            "127.0.0.1:0".parse().unwrap(),
            context,
            Endpoint::Local(cookie),
        ))
        .unwrap();
    // The server runs as long as the runtime.
    std::mem::forget(handle);
    (runtime, format!("http://{bound}"))
}

#[test]
fn a_new_wallet_shows_its_phrase_once_and_the_phrase_restores_it() {
    let dir = temp("new");
    let first = Cli {
        wallet: dir.join("first.dat"),
        rpc: "http://127.0.0.1:1".to_string(),
        data_dir: dir.clone(),
    };
    let shown = first.ok(&["new-wallet"], "");
    let words: Vec<&str> = shown
        .lines()
        .filter_map(|line| line.trim().split_once(". "))
        .filter(|(number, _)| number.parse::<u32>().is_ok())
        .map(|(_, word)| word)
        .collect();
    assert_eq!(words.len(), 24);
    let address_line = shown
        .lines()
        .find(|line| line.starts_with("Address 0: "))
        .unwrap();
    // The words come first, then what to do with them, then the reminder.
    let order: Vec<usize> = [
        " 1. ",
        "Write these 24 words down now. They are shown only once.",
        "Address 0: ",
        "The wallet file: ",
        "Without the 24 words, nobody can restore this wallet.",
    ]
    .iter()
    .map(|part| {
        shown
            .find(part)
            .unwrap_or_else(|| panic!("{part}: {shown}"))
    })
    .collect();
    assert!(order.is_sorted(), "{shown}");
    // Its input is no terminal, so it did not wait for Enter.
    assert!(!shown.contains("Press Enter"));

    // The phrase is not in the file.
    let file = std::fs::read(&first.wallet).unwrap();
    for word in &words {
        assert!(
            !file
                .windows(word.len())
                .any(|window| window == word.as_bytes())
        );
    }

    // A second new wallet does not replace the first.
    assert!(first.fails(&["new-wallet"], "").contains("not replaced"));

    let restored = Cli {
        wallet: dir.join("restored.dat"),
        rpc: first.rpc.clone(),
        data_dir: dir.clone(),
    };
    let output = restored.ok(&["restore"], &format!("{}\n", words.join(" ")));
    assert!(output.contains(address_line), "{output}");
    assert!(output.contains("The wallet file: "), "{output}");
    assert!(
        output.contains("Without the 24 words, nobody can restore this wallet."),
        "{output}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn restore_new_address_balance_send_and_history_work_against_a_node() {
    let dir = temp("node");
    // A chain of 5,762 blocks mined to the wallet's address 0, so that its
    // first rewards are spendable.
    let data = dir.join("node");
    std::fs::create_dir_all(&data).unwrap();
    let entropy = from_phrase(PHRASE).unwrap();
    let miner = wallet_key(&entropy, 0).address;
    let last = common::build_chain_in(&data, miner, 5_762);
    let mut net = Net::start_at(0, TestClock::at(last));
    let mut config = local_config(Vec::new());
    config.data_dir = Some(data.clone());
    let node = net.add_node_with(config);
    let (_runtime, url) = serve(&net, node, Cookie::create(&data).unwrap());
    let mut cli = Cli {
        wallet: dir.join("wallet.dat"),
        rpc: url,
        data_dir: data.clone(),
    };

    let output = cli.ok(&["restore", "--addresses", "2"], &format!("{PHRASE}\n"));
    assert!(output.contains(&format!("Address 0: {}", address(0))));
    assert!(output.contains(&format!("Address 1: {}", address(1))));
    let output = cli.ok(&["new-address"], "");
    assert_eq!(output.trim(), format!("Address 2: {}", address(2)));

    let balance = cli.ok(&["balance"], "");
    assert!(
        balance.contains("unlocks at height 6480, spendable from 6481"),
        "{balance}"
    );
    let spendable = net.call(node, move |node| node.chain().best_state().balance(&miner));
    assert!(spendable > 0);
    assert!(
        balance.contains(&format!(
            "{}  {} straw spendable",
            address(0),
            sc_wallet::transfer::format_straw(spendable)
        )),
        "{balance}"
    );

    // An address from before ML-DSA-87 is refused before anything is signed.
    let mut old = sc_crypto::treasury_address();
    old.scheme_id = 0x01;
    let error = cli.fails(
        &["send", &encode_address(Network::Testnet, &old), "1.5"],
        "",
    );
    assert!(error.contains("signature scheme"), "{error}");

    // Send 1.5 straw from address 0 to address 1, and mine it.
    let output = cli.ok(&["send", &address(1), "1.5"], "");
    assert!(
        output.starts_with("Sent 1.5 straw from address 0"),
        "{output}"
    );
    wait_for_pool(&net, node);
    net.mine_block_now(node, miner, common::BLOCK_GAP);
    let balance = cli.ok(&["balance"], "");
    assert!(
        balance.contains(&format!("{}  1.5 straw spendable", address(1))),
        "{balance}"
    );

    let history = cli.ok(&["history", "--from", "5762"], "");
    assert!(
        history.contains(&format!("sent      1.5 straw to {}", address(1))),
        "{history}"
    );
    assert!(
        history.contains(&format!("received  1.5 straw from {}", address(0))),
        "{history}"
    );
    assert!(history.contains("mined"), "{history}");

    // Two sends from one address wait in the pool together, and one block
    // takes both.
    for _ in 0..2 {
        let output = cli.ok(&["send", &address(1), "0.25"], "");
        assert!(
            output.starts_with("Sent 0.25 straw from address 0"),
            "{output}"
        );
    }
    assert_eq!(net.call(node, |node| node.pool().len()), 2);
    net.mine_block_now(node, miner, common::BLOCK_GAP);
    assert!(net.call(node, |node| node.pool().is_empty()));
    let balance = cli.ok(&["balance"], "");
    assert!(
        balance.contains(&format!("{}  2 straw spendable", address(1))),
        "{balance}"
    );

    // A transfer in the pool takes most of address 0, though its balance does
    // not show it yet. The node refuses another like it, and says why.
    let rest = net.call(node, move |node| node.chain().best_state().balance(&miner));
    let most = sc_wallet::transfer::format_straw(rest - 10_000_000);
    cli.ok(&["send", &address(2), &most], "");
    let error = cli.fails(&["send", &address(2), &most], "");
    assert!(error.contains("the node refused the transfer"), "{error}");
    // A smaller one comes from address 1 instead. These are its first two
    // transfers: only the first may carry its key, and one block takes both.
    for _ in 0..2 {
        let output = cli.ok(&["send", &address(2), "0.5"], "");
        assert!(
            output.starts_with("Sent 0.5 straw from address 1"),
            "{output}"
        );
    }
    assert_eq!(net.call(node, |node| node.pool().len()), 3);
    net.mine_block_now(node, miner, common::BLOCK_GAP);
    assert!(net.call(node, |node| node.pool().is_empty()));

    // The wallet says so when it has no token, has another node's, or is
    // pointed at another machine.
    cli.data_dir = dir.join("elsewhere");
    let error = cli.fails(&["balance"], "");
    assert!(error.contains("token could not be read"), "{error}");
    std::fs::create_dir_all(&cli.data_dir).unwrap();
    Cookie::create(&cli.data_dir).unwrap();
    let error = cli.fails(&["balance"], "");
    assert!(error.contains("refused the token"), "{error}");
    let url = std::mem::replace(&mut cli.rpc, "http://192.0.2.1:28281".to_string());
    let error = cli.fails(&["balance"], "");
    assert!(
        error.contains("not an http:// URL of a loopback"),
        "{error}"
    );
    cli.rpc = url;
    cli.data_dir = data;

    // More than the wallet holds is refused before anything is sent.
    let error = cli.fails(&["send", &address(1), "1000000"], "");
    assert!(error.contains("no address of this wallet holds"), "{error}");
    drop(net);
    let _ = std::fs::remove_dir_all(&dir);
}

fn wait_for_pool(net: &Net, node: usize) {
    common::wait_until(10, "the transfer reaches the pool", || {
        net.call(node, |node| !node.pool().is_empty())
    });
}

#[test]
fn a_reorganization_across_an_unlock_undoes_the_wallet_s_transfer_on_every_node() {
    // Three nodes start from one chain, mined to the wallet's address 0, that
    // ends three blocks before its first rewards unlock.
    const UNLOCK: u64 = LOCK_BUCKET_BLOCKS * LOCK_RELEASE_AFTER_BUCKETS;
    let dir = temp("unlock");
    let built = dir.join("built");
    std::fs::create_dir_all(&built).unwrap();
    let entropy = from_phrase(PHRASE).unwrap();
    let saver = wallet_key(&entropy, 0).address;
    let receiver = wallet_key(&entropy, 1).address;
    let last = common::build_chain_in(&built, saver, UNLOCK - 3);
    let mut net = Net::start_at(0, TestClock::at(last));
    for index in 0..3 {
        let data = dir.join(format!("node-{index}"));
        common::copy_dir(&built, &data);
        let seeds = (0..index).map(|other| net.address_of(other)).collect();
        let mut config = local_config(seeds);
        config.data_dir = Some(data);
        net.add_node_with(config);
    }
    net.wait_fully_connected(&[0, 1, 2]);
    let data_dir = dir.join("node-0");
    let (_runtime, url) = serve(&net, 0, Cookie::create(&data_dir).unwrap());
    let cli = Cli {
        wallet: dir.join("wallet.dat"),
        rpc: url,
        data_dir,
    };
    cli.ok(&["restore", "--addresses", "2"], &format!("{PHRASE}\n"));
    let balances = |index: usize| {
        net.call(index, move |node| {
            let state = node.chain().best_state();
            (state.balance(&saver), state.balance(&receiver))
        })
    };
    let mine = |index: usize, miner, reaches: &[usize]| {
        let id = net.mine_block_now(index, miner, common::BLOCK_GAP);
        net.wait_for_share(reaches, id);
    };

    // The third node goes its own way. On the side of the other two, the
    // reward cannot be sent until the block that unlocks it is there.
    net.call(2, |node| node.pause());
    for _ in UNLOCK - 2..UNLOCK {
        mine(0, *common::ALICE, &[0, 1]);
    }
    assert_eq!(balances(0), (0, 0));
    cli.fails(&["send", &address(1), "1.5"], "");
    mine(0, *common::ALICE, &[0, 1]);
    let (reward, _) = balances(0);
    assert!(reward > 0);
    cli.ok(&["send", &address(1), "1.5"], "");
    wait_for_pool(&net, 1);
    mine(1, *common::ALICE, &[0, 1]);
    net.wait_agree(&[0, 1], 30);
    let sent = (
        reward - 150_000_000 - sc_wallet::transfer::minimum_fee(true),
        150_000_000,
    );
    assert_eq!((balances(0), balances(1)), (sent, sent));

    // The third node's side crosses the unlock without the transfer, and is
    // the longer one.
    for _ in UNLOCK - 2..=UNLOCK + 3 {
        mine(2, *common::CAROL, &[2]);
    }
    assert_eq!(balances(2), (reward, 0));
    let longer = net.best_block(2);
    net.call(2, |node| node.resume());
    net.wait_agree(&[2, 0, 1], 60);
    assert_eq!(net.best_block(0), longer);
    assert_eq!((balances(0), balances(1)), ((reward, 0), (reward, 0)));

    // The transfer waits again, and is mined on the side all now follow.
    wait_for_pool(&net, 0);
    mine(0, *common::ALICE, &[0, 1, 2]);
    net.wait_agree(&[0, 1, 2], 30);
    for index in 0..3 {
        assert_eq!(balances(index), sent, "node {index}");
    }
    let root = |index: usize| net.call(index, |node| state_root(node.chain().best_state()));
    assert_eq!((root(0), root(0)), (root(1), root(2)));
    let balance = cli.ok(&["balance"], "");
    assert!(
        balance.contains(&format!("{}  1.5 straw spendable", address(1))),
        "{balance}"
    );
    drop(net);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The audit's case (wallet F3): any passphrase of one character or more
/// was taken, and a copy of the wallet file can be tried offline. A new one
/// needs 8 characters (DECISIONS.md, Q161).
#[test]
fn a_new_passphrase_needs_8_characters() {
    let dir = temp("short");
    let wallet = dir.join("wallet.dat");
    let run = |passphrase: &str, args: &[&str], stdin: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_scarecrow-cli"))
            .arg("--wallet")
            .arg(&wallet)
            .args(["--rpc", "http://127.0.0.1:1"])
            .arg("--data-dir")
            .arg(&dir)
            .args(args)
            .env("SCARECROW_PASSPHRASE", passphrase)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // It may refuse the passphrase and end before it reads anything.
        let written = child.stdin.take().unwrap().write_all(stdin.as_bytes());
        if let Err(error) = written {
            assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
        }
        child.wait_with_output().unwrap()
    };
    for args in [&["new-wallet"][..], &["restore"][..]] {
        let refused = run("straw1", args, &format!("{PHRASE}\n"));
        let said = String::from_utf8_lossy(&refused.stderr).into_owned();
        assert!(!refused.status.success(), "{args:?} was taken");
        assert!(said.contains("at least 8 characters"), "{args:?}: {said}");
        assert!(!wallet.exists());
    }
    let made = run("12345678", &["restore"], &format!("{PHRASE}\n"));
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
