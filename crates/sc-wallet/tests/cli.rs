//! `scarecrow-cli` from end to end: the real binary, against a local node
//! that mines with the stand-in for RandomX and serves the RPC.

#[path = "../../sc-net/tests/common/mod.rs"]
mod common;

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use common::{Net, TestClock, local_config};
use sc_crypto::encode_address;
use sc_node::mining_control::MiningControl;
use sc_node::rpc::RpcContext;
use sc_node::rpc_server::{self, Cookie, Endpoint};
use sc_primitives::Network;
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
        mining: MiningControl::new(net.node(0).client(), net.clock.clone()),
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
