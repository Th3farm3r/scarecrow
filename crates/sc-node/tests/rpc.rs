//! The RPC, through a real client over HTTP and WebSocket, against local
//! nodes that mine with the stand-in for RandomX.

#[path = "../../sc-net/tests/common/mod.rs"]
mod common;
#[path = "../../../testing/private_file.rs"]
mod private_file;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{ALICE, BOB, Net, TestClock, local_config, wait_until};
use jsonrpsee::server::ServerHandle;
use jsonrpsee_core::client::{ClientT, Error as ClientError, SubscriptionClientT};
use jsonrpsee_core::rpc_params;
use jsonrpsee_http_client::{HeaderMap, HeaderValue, HttpClient, HttpClientBuilder};
use jsonrpsee_ws_client::WsClientBuilder;
use private_file::assert_private;
use sc_node::mining_control::MiningControl;
use sc_node::rpc::{NOT_FOUND, REJECTED, RpcContext};
use sc_node::rpc_server::{self, Cookie, Endpoint, Tls};
use sc_primitives::constants::RPC_COOKIE_FILE;
use serde_json::Value;
use tokio_rustls::rustls;

/// A new, empty directory.
fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("scarecrow-test-rpc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A token, and the directory it was written to, which is deleted again.
fn cookie(name: &str) -> Cookie {
    let dir = temp(name);
    let cookie = Cookie::create(&dir).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    cookie
}

/// A miner that computes nothing: it waits until it is stopped.
fn idle_miner() -> MiningControl {
    MiningControl::with_miner(|_, _, stop, _| {
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    })
}

/// A server for one node, on a port the system picks.
struct Served {
    runtime: tokio::runtime::Runtime,
    address: std::net::SocketAddr,
    /// The value of the Authorization header its own client sends.
    authorization: Option<String>,
    _handle: ServerHandle,
}

impl Served {
    /// The local address, which serves every method.
    fn local(net: &Net, index: usize, cookie: Cookie) -> Served {
        Served::with_miner(net, index, cookie, idle_miner())
    }

    /// The local address, for a miner of the test's own.
    fn with_miner(net: &Net, index: usize, cookie: Cookie, mining: MiningControl) -> Served {
        let authorization = Some(cookie.header_value());
        Served::new(net, index, Endpoint::Local(cookie), authorization, mining)
    }

    /// The public address, without TLS.
    fn public(net: &Net, index: usize) -> Served {
        Served::new(net, index, Endpoint::Public(None), None, idle_miner())
    }

    fn new(
        net: &Net,
        index: usize,
        endpoint: Endpoint,
        authorization: Option<String>,
        mining: MiningControl,
    ) -> Served {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let context = RpcContext {
            node: net.node(index).client(),
            mining,
        };
        let (address, handle) = runtime
            .block_on(rpc_server::serve(
                "127.0.0.1:0".parse().unwrap(),
                context,
                endpoint,
            ))
            .unwrap();
        Served {
            runtime,
            address,
            authorization,
            _handle: handle,
        }
    }

    fn client(&self) -> HttpClient {
        let headers = self.authorization.iter().map(|value| {
            (
                http::header::AUTHORIZATION,
                HeaderValue::from_str(value).unwrap(),
            )
        });
        HttpClientBuilder::default()
            .set_headers(HeaderMap::from_iter(headers))
            .build(format!("http://{}", self.address))
            .unwrap()
    }

    /// The whole answer to a `get_info` sent by hand with these headers, so
    /// that a test can send what no client library would.
    fn raw(&self, headers: &[(&str, &str)]) -> String {
        raw_get_info(TcpStream::connect(self.address).unwrap(), headers)
    }

    fn call(&self, method: &str, params: Vec<Value>) -> Result<Value, ClientError> {
        let client = self.client();
        self.runtime.block_on(async move {
            let mut list = jsonrpsee_core::params::ArrayParams::new();
            for param in params {
                list.insert(param).unwrap();
            }
            client.request::<Value, _>(method, list).await
        })
    }

    fn ok(&self, method: &str, params: Vec<Value>) -> Value {
        self.call(method, params)
            .unwrap_or_else(|error| panic!("{method} failed: {error}"))
    }
}

fn error_code(result: Result<Value, ClientError>) -> i32 {
    match result {
        Err(ClientError::Call(error)) => error.code(),
        other => panic!("expected an error from the method, got {other:?}"),
    }
}

fn text(net: &Net, address: &sc_primitives::Address) -> String {
    let _ = net;
    sc_crypto::encode_address(sc_primitives::Network::Testnet, address)
}

/// An amount: a decimal string of wisps, never a JSON number.
fn wisps(value: &Value) -> u64 {
    value
        .as_str()
        .expect("an amount is a string")
        .parse()
        .unwrap()
}

fn raw_get_info(mut stream: impl Read + Write, headers: &[(&str, &str)]) -> String {
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"get_info"}"#;
    let mut request = format!(
        "POST / HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str(&format!("\r\n{body}"));
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    // The far end may close a TLS stream without saying so first.
    let _ = stream.read_to_string(&mut answer);
    answer
}

#[track_caller]
fn assert_status(answer: &str, status: u16) {
    assert!(
        answer.starts_with(&format!("HTTP/1.1 {status} ")),
        "expected {status}, got {answer}"
    );
    // Whatever the answer, no other site's page may read it.
    assert!(
        !answer.to_ascii_lowercase().contains("access-control-"),
        "{answer}"
    );
}

#[test]
fn the_versions_of_peers_are_counted_and_no_other_text_is_repeated() {
    let count = |agents: &[&str]| -> Vec<(String, usize)> {
        sc_node::rpc::peer_versions(agents.iter().copied())
            .into_iter()
            .collect()
    };
    let named = |name: &str, count| (name.to_string(), count);
    assert_eq!(count(&[]), vec![]);
    assert_eq!(
        count(&[
            "scarecrowd/0.1.0",
            "scarecrowd/0.2.0-rc.1",
            "scarecrowd/0.1.0"
        ]),
        vec![named("0.1.0", 2), named("0.2.0-rc.1", 1)]
    );
    for strange in [
        "",
        "scarecrowd/",
        "scarecrowd/0.1",
        "scarecrowd/0.1.0.0",
        "scarecrowd/0.1.0-rc.",
        "scarecrowd/0.1.0-beta",
        "scarecrowd/0.1.00000",
        "scarecrowd/0.1.0 <b>",
        "scarecrowd/buy.my.coin",
        "Scarecrowd/0.1.0",
        "0.1.0",
    ] {
        assert_eq!(count(&[strange]), vec![named("other", 1)], "{strange}");
    }
    // Made-up versions don't make the list long, nor push real ones out.
    let mut many: Vec<String> = (0..60).map(|n| format!("scarecrowd/9.9.{n}")).collect();
    many.extend([
        "scarecrowd/0.1.0".to_string(),
        "scarecrowd/0.1.0".to_string(),
    ]);
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let counted = count(&many);
    assert_eq!(counted.len(), 9);
    assert!(counted.contains(&named("0.1.0", 2)) && counted.contains(&named("other", 53)));
}

#[test]
fn get_info_counts_the_versions_of_connected_peers() {
    let net = Net::start(3);
    net.wait_fully_connected(&[0, 1, 2]);
    let served = Served::local(&net, 0, cookie("versions"));
    let own = env!("CARGO_PKG_VERSION");
    wait_until(10, "both have shaken hands", || {
        served.ok("get_info", vec![])["peer_versions"][own] == 2
    });
}

#[test]
fn the_read_methods_report_the_chain() {
    let net = Net::start(1);
    net.mine_blocks(0, *ALICE, 3, &[0]);
    let served = Served::local(&net, 0, cookie("read"));
    let best = net.best_block(0).to_string();
    let height = net.best_height(0);

    let info = served.ok("get_info", vec![]);
    assert_eq!(info["best_block"]["id"], best);
    assert_eq!(info["best_block"]["height"], height);
    assert_eq!(info["best_share"]["id"], net.best_share(0).to_string());
    assert_eq!(info["clock_warning"], false);
    assert_eq!(info["randomx_mode"], "light");
    assert_eq!(info["randomx_jit"], true);
    assert!(info["enough_memory_to_mine"].is_boolean());
    assert_eq!(info["network"], "testnet");
    assert!(
        info["block_difficulty"]
            .as_str()
            .unwrap()
            .parse::<u128>()
            .is_ok()
    );

    let by_height = served.ok("get_block", vec![height.into()]);
    assert_eq!(by_height["id"], best);
    assert_eq!(by_height["on_best_chain"], true);
    assert_eq!(by_height["share"]["miner"], text(&net, &ALICE));
    // Alice mined every share, so she receives the whole miner pool.
    let payouts = &by_height["payouts"];
    assert_eq!(payouts["miners"].as_array().unwrap().len(), 1);
    assert_eq!(payouts["miners"][0]["address"], text(&net, &ALICE));
    assert_eq!(payouts["unlocks_at_height"], 5_760);
    let reward = wisps(&payouts["reward"]);
    assert_eq!(
        wisps(&payouts["miners"][0]["amount"]) + wisps(&payouts["treasury"]),
        reward
    );
    let by_id = served.ok("get_block", vec![best.clone().into()]);
    assert_eq!(by_id["height"], height);
    assert_eq!(
        error_code(served.call("get_block", vec![999.into()])),
        NOT_FOUND
    );
    assert_eq!(
        error_code(served.call("get_block", vec!["not hex".into()])),
        -32602
    );

    let share = served.ok("get_share", vec![net.best_share(0).to_string().into()]);
    assert_eq!(share["on_best_share_chain"], true);
    // Any 64-bit number can be a share's nonce, so it is a string.
    assert!(share["nonce"].as_str().unwrap().parse::<u64>().is_ok());

    // Alice's rewards are locked until height 5,760.
    let account = served.ok("get_account", vec![text(&net, &ALICE).into()]);
    assert_eq!(account["balance"], "0");
    let locked = account["locked"].as_array().unwrap();
    assert_eq!(locked.len(), 1);
    assert_eq!(locked[0]["day"], 0);
    assert_eq!(locked[0]["unlocks_at_height"], 5_760);
    assert!(wisps(&locked[0]["amount"]) > 0);

    let window = served.ok("get_share_window", vec![]);
    let miners = window["miners"].as_array().unwrap();
    assert_eq!(miners.len(), 1);
    assert_eq!(miners[0]["address"], text(&net, &ALICE));
    assert_eq!(
        miners[0]["next_block_payout"],
        window["next_block_miner_pool"]
    );

    let pool = served.ok("get_pool", vec![]);
    assert_eq!(pool["total"], 0);
    assert_eq!(pool["pages"], 0);
    assert_eq!(pool["transactions"], Value::Array(Vec::new()));
    let status = served.ok("get_mining_status", vec![]);
    assert_eq!(status["mining"], false);
}

#[test]
fn the_public_address_serves_the_read_methods_only() {
    let net = Net::start(1);
    let served = Served::public(&net, 0);
    served.ok("get_info", vec![]);
    served.ok("get_pool", vec![]);
    let method_not_found = -32601;
    assert_eq!(
        error_code(served.call("submit_transaction", vec!["00".into()])),
        method_not_found
    );
    for method in [
        "get_mining_status",
        "start_mining",
        "stop_mining",
        "get_peers",
        "get_bans",
        "ban_peer",
        "lift_ban",
        "disconnect_peer",
        "get_traffic",
        "set_upload_limit",
        "get_window_at",
        "get_block_list",
    ] {
        assert_eq!(
            error_code(served.call(method, vec![])),
            method_not_found,
            "{method}"
        );
    }
}

#[test]
fn the_local_address_tells_of_peers_traffic_and_the_past() {
    let net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    net.mine_blocks(0, *ALICE, 4, &[0, 1]);
    let served = Served::local(&net, 0, cookie("peers"));

    let peers = served.ok("get_peers", vec![]);
    assert_eq!(peers.as_array().unwrap().len(), 1);
    let peer = &peers[0];
    // Each test node listens on a loopback address of its own (Q152).
    assert!(peer["address"].as_str().unwrap().starts_with("127."));
    assert!(peer["agent"].as_str().unwrap().starts_with("scarecrowd/"));
    let id = peer["id"].as_str().unwrap().to_string();

    let traffic = served.ok("get_traffic", vec![]);
    assert!(traffic["since_start"]["wire"]["sent"].as_u64().unwrap() > 0);
    assert!(traffic["since_start"]["blocks"]["sent"].as_u64().unwrap() > 0);
    assert_eq!(traffic["slice_seconds"], 900);
    assert!(!traffic["slices"].as_array().unwrap().is_empty());
    assert_eq!(traffic["upload_limit"], Value::Null);
    assert_eq!(served.ok("set_upload_limit", vec![50_000.into()]), 50_000);
    assert_eq!(served.ok("get_traffic", vec![])["upload_limit"], 50_000);
    assert_eq!(served.ok("set_upload_limit", vec![0.into()]), Value::Null);

    assert_eq!(served.ok("ban_peer", vec![id.clone().into()]), true);
    let bans = served.ok("get_bans", vec![]);
    assert_eq!(bans[0]["target"], id.as_str());
    assert_eq!(bans[0]["kind"], "peer");
    assert_eq!(bans[0]["by_hand"], true);
    assert_eq!(served.ok("lift_ban", vec![id.clone().into()]), true);
    assert_eq!(served.ok("get_bans", vec![]), Value::Array(Vec::new()));
    assert_eq!(served.ok("disconnect_peer", vec![id.into()]), false);
    let invalid_params = -32602;
    assert_eq!(
        error_code(served.call("ban_peer", vec!["not a peer".into()])),
        invalid_params
    );

    // The window as it was at share height 2: all of it Alice's.
    let window = served.ok("get_window_at", vec![2.into()]);
    assert_eq!(window["ends_at"]["height"], 2);
    assert_eq!(window["miners"].as_array().unwrap().len(), 1);
    assert_eq!(window["miners"][0]["address"], text(&net, &ALICE));
    let not_found = sc_node::rpc::NOT_FOUND;
    assert_eq!(
        error_code(served.call("get_window_at", vec![10_000.into()])),
        not_found
    );

    let blocks = served.ok("get_block_list", vec![1.into(), 3.into()]);
    let heights: Vec<u64> = blocks
        .as_array()
        .unwrap()
        .iter()
        .map(|block| block["height"].as_u64().unwrap())
        .collect();
    assert_eq!(heights, vec![1, 2, 3]);
    assert_eq!(blocks[0]["finder"], text(&net, &ALICE));
    assert_eq!(blocks[0]["transfers"], 0);
    assert_eq!(
        error_code(served.call("get_block_list", vec![0.into(), 5_000.into()])),
        invalid_params
    );
}

#[test]
fn mining_is_switched_while_the_node_runs() {
    let net = Net::start(1);
    net.mine_blocks(0, *ALICE, 3, &[0]);
    let served = Served::local(&net, 0, cookie("switch"));
    let alice = text(&net, &ALICE);

    let status = served.ok("start_mining", vec![alice.clone().into(), 1.into()]);
    assert_eq!(status["mining"], true);
    assert_eq!(status["address"], alice);
    assert_eq!(status["threads"], 1);
    assert_eq!(status["error"], Value::Null);
    assert_eq!(status["begins_at"], Value::Null);
    // Alice mined every share of the window, so the estimate is the pool.
    let window = served.ok("get_share_window", vec![]);
    assert_eq!(
        status["estimated_next_block_payout"],
        window["next_block_miner_pool"]
    );
    assert_eq!(served.ok("get_mining_status", vec![]), status);
    let info = served.ok("get_info", vec![]);
    assert_eq!(info["randomx_mode"], "fast");
    assert_eq!(info["enough_memory_to_mine"], true);

    // Another address replaces the first.
    let bob = text(&net, &BOB);
    let status = served.ok("start_mining", vec![bob.clone().into(), 1.into()]);
    assert_eq!(status["address"], bob);

    // Stopping twice is not an error.
    for _ in 0..2 {
        let status = served.ok("stop_mining", vec![]);
        assert_eq!(status["mining"], false);
        assert_eq!(status["address"], Value::Null);
    }
    assert_eq!(served.ok("get_info", vec![])["randomx_mode"], "light");
}

#[test]
fn start_mining_takes_its_parameters_by_name_too() {
    let net = Net::start(1);
    let served = Served::local(&net, 0, cookie("by-name"));
    let alice = text(&net, &ALICE);
    let call = |name: &'static str| {
        let client = served.client();
        let address = alice.clone();
        served.runtime.block_on(async move {
            let mut params = jsonrpsee_core::params::ObjectParams::new();
            params.insert("address", address).unwrap();
            params.insert(name, 1).unwrap();
            client.request::<Value, _>("start_mining", params).await
        })
    };
    assert_eq!(error_code(call("thread")), -32602);
    assert_eq!(call("threads").unwrap()["address"], alice);
    served.ok("stop_mining", vec![]);
}

#[test]
fn start_mining_refuses_what_could_not_work() {
    let net = Net::start(1);
    let served = Served::local(&net, 0, cookie("refused"));
    let alice = text(&net, &ALICE);
    let treasury = text(&net, &sc_crypto::treasury_address());
    let too_many = std::thread::available_parallelism().unwrap().get() + 1;
    for params in [
        vec![],
        vec![alice.clone().into()],
        vec![alice.clone().into(), 0.into()],
        vec![alice.clone().into(), too_many.into()],
        vec![alice.clone().into(), (-1).into()],
        vec![alice.clone().into(), "1".into()],
        vec![alice.into(), 1.into(), 1.into()],
        vec!["not an address".into(), 1.into()],
        // The wallet cannot sign for the treasury.
        vec![treasury.into(), 1.into()],
    ] {
        assert_eq!(error_code(served.call("start_mining", params)), -32602);
    }
    assert_eq!(served.ok("get_mining_status", vec![])["mining"], false);
}

/// The real miner, switched through the RPC: it builds the dataset, hashes,
/// stops, and starts again.
#[test]
#[ignore = "builds the 2 GB dataset twice; ci/check.sh runs it"]
fn start_mining_runs_the_real_miner() {
    let net = Net::start(1);
    net.mine_blocks(0, *ALICE, 1, &[0]);
    let mining = MiningControl::new(net.node(0).client(), net.clock.clone(), true);
    let served = Served::with_miner(&net, 0, cookie("real"), mining.clone());
    let alice = text(&net, &ALICE);
    let threads = std::thread::available_parallelism().unwrap().get();
    for _ in 0..2 {
        served.ok("start_mining", vec![alice.clone().into(), threads.into()]);
        wait_until(120, "the first hashes", || {
            let state = mining.state();
            assert_eq!(state.error, None);
            state.running.unwrap().stats.hashes.load(Ordering::Relaxed) > 0
        });
        served.ok("stop_mining", vec![]);
        wait_until(30, "the miner's end", || !mining.holds_memory());
        assert_eq!(mining.state().error, None);
    }
}

/// Before the network starts, the real miner waits, says until when, and
/// computes nothing. Switched off it ends at once; switched on again it waits
/// again.
#[test]
fn the_miner_waits_for_the_network_to_start() {
    use sc_node::mining::first_share_counts_at;
    use sc_primitives::constants::GENESIS_TIMESTAMP;
    let net = Net::start_at(1, TestClock::at(GENESIS_TIMESTAMP - 3 * 3_600));
    let mining = MiningControl::new(net.node(0).client(), net.clock.clone(), true);
    let served = Served::with_miner(&net, 0, cookie("waits"), mining.clone());
    let alice = text(&net, &ALICE);
    for _ in 0..2 {
        served.ok("start_mining", vec![alice.clone().into(), 2.into()]);
        wait_until(10, "it waits", || {
            served.ok("get_mining_status", vec![])["begins_at"] == first_share_counts_at()
        });
        std::thread::sleep(Duration::from_millis(300));
        let status = served.ok("get_mining_status", vec![]);
        assert_eq!(status["mining"], true);
        assert_eq!(status["hash_rate"], 0);
        assert_eq!(status["error"], Value::Null);
        let stats = mining.state().running.unwrap().stats;
        assert_eq!(stats.hashes.load(Ordering::Relaxed), 0);
        let switched = std::time::Instant::now();
        assert_eq!(served.ok("stop_mining", vec![])["begins_at"], Value::Null);
        wait_until(2, "it ends at once", || !mining.holds_memory());
        assert!(switched.elapsed() < Duration::from_secs(1));
    }
}

/// The waiting real miner builds its dataset shortly before the start, and
/// begins at the start's second.
#[test]
#[ignore = "builds the 2 GB dataset; ci/check.sh runs it"]
fn the_waiting_miner_begins_at_the_start() {
    use sc_node::mining::first_share_counts_at;
    let begins = first_share_counts_at();
    let net = Net::start_at(1, TestClock::at(begins - 10));
    let mining = MiningControl::new(net.node(0).client(), net.clock.clone(), true);
    mining.start(*ALICE, 2).unwrap();
    let stats = mining.state().running.unwrap().stats;
    wait_until(10, "it waits", || stats.begins() == Some(begins));
    std::thread::sleep(Duration::from_secs(20));
    assert_eq!(stats.hashes.load(Ordering::Relaxed), 0, "nothing before");
    net.clock.advance(10);
    wait_until(120, "the first share, which the node takes", || {
        assert_eq!(mining.state().error, None);
        stats.shares.load(Ordering::Relaxed) + stats.blocks.load(Ordering::Relaxed) > 0
    });
    assert_eq!(stats.begins(), None);
    // The node took it. The test network checks proof of work with a
    // stand-in, so a share of real RandomX goes no further.
    mining.stop();
    wait_until(30, "the miner's end", || !mining.holds_memory());
}

/// Without a peer on its network, a miner computes nothing and says why. It
/// ends at once when switched off. With `--mine-alone`'s setting it would
/// mine: see the tests above.
#[test]
fn a_miner_without_a_peer_waits_for_one() {
    let net = Net::start(1);
    net.mine_blocks(0, *ALICE, 1, &[0]);
    let mining = MiningControl::new(net.node(0).client(), net.clock.clone(), false);
    let served = Served::with_miner(&net, 0, cookie("alone"), mining.clone());
    served.ok("start_mining", vec![text(&net, &ALICE).into(), 2.into()]);
    wait_until(10, "it waits for a peer", || {
        served.ok("get_mining_status", vec![])["waits_for"] == "peers"
    });
    std::thread::sleep(Duration::from_secs(2));
    let status = served.ok("get_mining_status", vec![]);
    assert_eq!(status["mining"], true);
    assert_eq!(status["hash_rate"], 0);
    assert_eq!(status["error"], Value::Null);
    let stats = mining.state().running.unwrap().stats;
    assert_eq!(stats.hashes.load(Ordering::Relaxed), 0);
    assert_eq!(served.ok("get_info", vec![])["peers"], 0);
    // Held by its gate, the miner leaves the node's cores to catching up.
    let node = net.node(0).client();
    assert_eq!(node.call(|node| node.miner_running()), Some(false));
    let switched = std::time::Instant::now();
    served.ok("stop_mining", vec![]);
    wait_until(3, "it ends at once", || !mining.holds_memory());
    assert!(switched.elapsed() < Duration::from_secs(2));
}

/// Once the network has moved on to rules it does not know, the node says so,
/// and once it is left behind its miner waits: what it mined would be lost
/// (DECISIONS.md, Q170).
#[test]
fn an_outdated_node_says_so_and_one_left_behind_does_not_mine() {
    let net = Net::start(2);
    net.wait_fully_connected(&[0, 1]);
    net.mine_blocks(0, *ALICE, 3, &[0, 1]);
    net.wait_agree(&[0, 1], 30);
    let mining = MiningControl::new(net.node(0).client(), net.clock.clone(), false);
    let served = Served::with_miner(&net, 0, cookie("outdated"), mining.clone());
    let headers = net.newer_headers(0, 3, 40);
    net.serve_newer(1, headers);
    wait_until(60, "it has the newer headers", || {
        net.call(0, |node| node.newer_lead()) >= 35
    });
    assert_eq!(served.ok("get_info", vec![])["outdated"], false);
    net.pass_minutes(0, 31);
    let info = served.ok("get_info", vec![]);
    assert_eq!(info["outdated"], true);
    // It knows for sure, so there is no hint.
    assert_eq!(info["maybe_outdated"], false);
    net.pass_minutes(0, 90);
    // Switched on only now: before, it would have begun.
    served.ok("start_mining", vec![text(&net, &ALICE).into(), 2.into()]);
    wait_until(10, "its miner waits for that", || {
        served.ok("get_mining_status", vec![])["waits_for"] == "outdated"
    });
    std::thread::sleep(Duration::from_secs(2));
    let stats = mining.state().running.unwrap().stats;
    assert_eq!(stats.hashes.load(Ordering::Relaxed), 0);
    mining.stop();
}

/// A waiting miner begins by itself once a peer on its network connects
/// and the node has caught up.
#[test]
#[ignore = "builds the 2 GB dataset; ci/check.sh runs it"]
fn the_miner_begins_once_a_peer_connects() {
    let mut net = Net::start(1);
    net.mine_blocks(0, *ALICE, 1, &[0]);
    let mining = MiningControl::new(net.node(0).client(), net.clock.clone(), false);
    mining.start(*ALICE, 2).unwrap();
    let stats = mining.state().running.unwrap().stats;
    wait_until(10, "it waits for a peer", || {
        stats.waits_for() == Some(sc_node::mining_gate::Waits::Peers)
    });
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(stats.hashes.load(Ordering::Relaxed), 0, "nothing before");
    let node = net.node(0).client();
    assert_eq!(node.call(|node| node.miner_running()), Some(false));
    let other = net.add_node();
    net.wait_fully_connected(&[0, other]);
    wait_until(120, "the first hashes", || {
        assert_eq!(mining.state().error, None);
        stats.hashes.load(Ordering::Relaxed) > 0
    });
    assert_eq!(stats.waits_for(), None);
    assert_eq!(node.call(|node| node.miner_running()), Some(true));
    mining.stop();
    wait_until(30, "the miner's end", || !mining.holds_memory());
    assert_eq!(node.call(|node| node.miner_running()), Some(false));
}

/// A node whose data directory holds a chain of 5,762 blocks mined by
/// Alice, whose first rewards are spendable. Returns the directory to delete.
fn funded_net(name: &str) -> (Net, usize, std::path::PathBuf) {
    let dir = temp(name);
    let last = common::build_chain_in(&dir, *ALICE, 5_762);
    let mut net = Net::start_at(0, TestClock::at(last));
    let mut config = local_config(Vec::new());
    config.data_dir = Some(dir.clone());
    let index = net.add_node_with(config);
    (net, index, dir)
}

#[test]
fn a_submitted_transaction_is_in_the_pool_then_in_a_block() {
    let (net, node, dir) = funded_net("submit");
    let served = Served::local(&net, node, cookie("submit-token"));

    let transfer = net.call(node, |node| {
        common::transfer(node.chain().best_state(), 1, 0, *BOB, 1_000_000, 1_000_000)
    });
    let raw = hex::encode(sc_primitives::encode(&transfer));
    let id = served.ok("submit_transaction", vec![raw.clone().into()]);
    assert_eq!(id, sc_crypto::transaction_id(&transfer).to_string());

    let status = served.ok("get_transaction", vec![id.clone()]);
    assert_eq!(status["status"], "pool");
    assert_eq!(status["transaction"]["amount"], "1000000");
    let pool = served.ok("get_pool", vec![]);
    assert_eq!(pool["total"], 1);
    assert_eq!(pool["pages"], 1);
    let shown = &pool["transactions"][0];
    assert_eq!(shown["id"], id);
    assert_eq!(shown["sender"], text(&net, &ALICE));
    assert_eq!(shown["recipient"], text(&net, &BOB));
    assert_eq!(shown["amount"], "1000000");
    assert_eq!(shown["fee"], "1000000");
    assert_eq!(shown["size"], raw.len() / 2);
    assert!(shown.get("raw").is_none());
    let past_the_end = served.ok("get_pool", vec![1.into()]);
    assert_eq!(past_the_end["total"], 1);
    assert_eq!(past_the_end["transactions"], Value::Array(Vec::new()));
    assert_eq!(
        error_code(served.call("get_pool", vec!["first".into()])),
        -32602
    );

    // The account's own nonce has not moved, and the next one counts the pool.
    let alice = served.ok("get_account", vec![text(&net, &ALICE).into()]);
    assert_eq!(alice["nonce"], 0);
    assert_eq!(alice["next_nonce"], 1);

    // The same nonce again is refused, with the reason.
    let again = net.call(node, |node| {
        common::transfer(node.chain().best_state(), 1, 0, *BOB, 2_000_000, 1_000_000)
    });
    let raw_again = hex::encode(sc_primitives::encode(&again));
    assert_eq!(
        error_code(served.call("submit_transaction", vec![raw_again.into()])),
        REJECTED
    );
    assert_eq!(
        error_code(served.call("submit_transaction", vec!["zz".into()])),
        -32602
    );

    let block = net.mine_block_now(node, *ALICE, common::BLOCK_GAP);
    let status = served.ok("get_transaction", vec![id.clone()]);
    assert_eq!(status["status"], "block");
    assert_eq!(status["block"]["id"], block.to_string());
    let shown = served.ok("get_block", vec![block.to_string().into()]);
    assert_eq!(shown["transactions"][0]["id"], id);
    assert_eq!(shown["transactions"][0]["raw"], raw);

    let bob = served.ok("get_account", vec![text(&net, &BOB).into()]);
    assert_eq!(bob["balance"], "1000000");
    let alice = served.ok("get_account", vec![text(&net, &ALICE).into()]);
    assert_eq!(alice["nonce"], 1);
    assert_eq!(alice["next_nonce"], 1);
    assert_eq!(alice["key_stored"], true);

    let unknown = served.ok("get_transaction", vec![format!("{:064x}", 7).into()]);
    assert_eq!(unknown["status"], "unknown");
    drop(net);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn subscribe_reports_new_shares_blocks_and_best_chain_changes() {
    let net = Net::start(1);
    let served = Served::public(&net, 0);
    let url = format!("ws://{}", served.address);
    let mut subscription = served.runtime.block_on(async {
        let client = WsClientBuilder::default().build(url).await.unwrap();
        let subscription = client
            .subscribe::<Value, _>("subscribe", rpc_params![], "unsubscribe")
            .await
            .unwrap();
        // The client must live as long as the subscription.
        Box::leak(Box::new(client));
        subscription
    });

    let block = net.mine_block_now(0, *ALICE, common::BLOCK_GAP).to_string();
    let mut seen = Vec::new();
    wait_until(30, "three events", || {
        let next = served.runtime.block_on(async {
            tokio::time::timeout(Duration::from_millis(100), subscription.next()).await
        });
        if let Ok(Some(Ok(event))) = next {
            seen.push(event);
        }
        seen.len() >= 3
    });
    assert_eq!(seen[0]["type"], "share");
    assert_eq!(seen[0]["id"], block);
    assert_eq!(seen[0]["is_block"], true);
    assert_eq!(seen[1]["type"], "block");
    assert_eq!(seen[1]["height"], 1);
    assert_eq!(seen[2]["type"], "best_chain");
    assert_eq!(seen[2]["best"]["id"], block);
    assert_eq!(seen[2]["undone"], 0);
}

#[test]
fn the_full_rpc_refuses_a_request_without_the_token() {
    let net = Net::start(1);
    let served = Served::local(&net, 0, cookie("token"));
    let token = served.authorization.clone().unwrap();
    let host = served.address.to_string();

    let answer = served.raw(&[("Host", &host), ("Authorization", &token)]);
    assert_status(&answer, 200);
    assert!(answer.contains("best_block"), "{answer}");

    assert_status(&served.raw(&[("Host", &host)]), 401);
    let wrong = format!("Bearer {}", "0".repeat(64));
    let half = &token[..token.len() - 1];
    let bare = token.strip_prefix("Bearer ").unwrap();
    for given in [wrong.as_str(), half, bare, "Bearer ", ""] {
        let answer = served.raw(&[("Host", &host), ("Authorization", given)]);
        assert_status(&answer, 401);
        assert!(!answer.contains("best_block"), "{answer}");
    }
    // The right token beside a wrong one is not a token.
    let answer = served.raw(&[
        ("Host", &host),
        ("Authorization", &token),
        ("Authorization", &wrong),
    ]);
    assert_status(&answer, 401);
}

#[test]
fn a_websocket_to_the_full_rpc_needs_the_token_too() {
    let net = Net::start(1);
    let served = Served::local(&net, 0, cookie("websocket"));
    let url = format!("ws://{}", served.address);
    let token = served.authorization.clone().unwrap();
    served.runtime.block_on(async {
        assert!(WsClientBuilder::default().build(&url).await.is_err());
        let headers = HeaderMap::from_iter([(
            http::header::AUTHORIZATION,
            HeaderValue::from_str(&token).unwrap(),
        )]);
        let client = WsClientBuilder::default()
            .set_headers(headers)
            .build(&url)
            .await
            .unwrap();
        let info: Value = client.request("get_info", rpc_params![]).await.unwrap();
        assert_eq!(info["network"], "testnet");
    });
}

#[test]
fn every_address_refuses_a_host_header_that_names_another_site() {
    let net = Net::start(1);
    let local = Served::local(&net, 0, cookie("host"));
    let public = Served::public(&net, 0);
    for served in [&local, &public] {
        let token = served.authorization.clone().unwrap_or_default();
        let ask = |host: &str| served.raw(&[("Host", host), ("Authorization", &token)]);
        for host in [
            served.address.to_string().as_str(),
            "localhost",
            "LOCALHOST:28281",
            "127.0.0.1",
            "[::1]:28281",
        ] {
            assert_status(&ask(host), 200);
        }
        for host in [
            "node.example",
            "node.example:28281",
            "localhost.node.example",
            "127.0.0.1.node.example",
            "localhost@192.0.2.1",
            "node.example@localhost",
            "192.0.2.1:28281",
            "0.0.0.0:28281",
        ] {
            assert_status(&ask(host), 403);
        }
        // A good name does not make up for a bad one beside it.
        let both = served.raw(&[
            ("Host", "localhost"),
            ("Host", "node.example"),
            ("Authorization", &token),
        ]);
        assert!(!both.contains("best_block"), "{both}");
        let none = served.raw(&[("Authorization", &token)]);
        assert!(!none.contains("best_block"), "{none}");
    }
}

#[test]
fn each_start_writes_a_new_token_that_only_the_owner_can_read() {
    let dir = temp("cookie");
    let path = dir.join(RPC_COOKIE_FILE);
    // A file left readable to everyone does not pass its permissions on.
    std::fs::write(&path, "old").unwrap();
    std::fs::write(dir.join(format!("{RPC_COOKIE_FILE}.new")), "old").unwrap();

    let first = Cookie::create(&dir).unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    assert_eq!(first.header_value(), format!("Bearer {written}"));
    assert_eq!(written.len(), 64);
    assert_private(&path);
    let second = Cookie::create(&dir).unwrap();
    assert_ne!(first.header_value(), second.header_value());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_server_itself_refuses_addresses_the_options_refuse() {
    let net = Net::start(1);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for endpoint in [Endpoint::Local(cookie("address")), Endpoint::Public(None)] {
        let context = RpcContext {
            node: net.node(0).client(),
            mining: idle_miner(),
        };
        let served = runtime.block_on(rpc_server::serve(
            "0.0.0.0:0".parse().unwrap(),
            context,
            endpoint,
        ));
        assert_eq!(
            served.err().map(|error| error.kind()),
            Some(std::io::ErrorKind::InvalidInput)
        );
    }
}

/// Writes a self-signed certificate for these names, and its key.
fn write_certificate(dir: &Path, names: &[&str]) -> (PathBuf, PathBuf, rcgen::Certificate) {
    let names: Vec<String> = names.iter().map(ToString::to_string).collect();
    let made = rcgen::generate_simple_self_signed(names).unwrap();
    let (certificate, key) = (dir.join("cert.pem"), dir.join("key.pem"));
    std::fs::write(&certificate, made.cert.pem()).unwrap();
    std::fs::write(&key, made.signing_key.serialize_pem()).unwrap();
    (certificate, key, made.cert)
}

#[test]
fn the_public_address_serves_the_names_of_its_certificate_over_tls() {
    let dir = temp("tls");
    let names = ["barn.example", "*.barn.example", "192.0.2.1"];
    let (certificate, key, issued) = write_certificate(&dir, &names);
    let net = Net::start(1);
    let tls = Tls::load(&certificate, &key).unwrap();
    let served = Served::new(&net, 0, Endpoint::Public(Some(tls)), None, idle_miner());

    // A client that trusts this certificate only.
    let mut roots = rustls::RootCertStore::empty();
    roots.add(issued.der().clone()).unwrap();
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let config = Arc::new(config);
    let ask = |host: &str| {
        let name = "barn.example".try_into().unwrap();
        let connection = rustls::ClientConnection::new(config.clone(), name).unwrap();
        let stream = TcpStream::connect(served.address).unwrap();
        raw_get_info(
            rustls::StreamOwned::new(connection, stream),
            &[("Host", host)],
        )
    };
    for host in [
        "barn.example",
        "barn.example:443",
        "www.barn.example",
        "192.0.2.1",
    ] {
        let answer = ask(host);
        assert_status(&answer, 200);
        assert!(answer.contains("best_block"), "{answer}");
    }
    for host in ["node.example", "barn.example.node.example", "192.0.2.2"] {
        assert_status(&ask(host), 403);
    }

    // Plain HTTP gets no answer from it.
    let plain = served.raw(&[("Host", "barn.example")]);
    assert!(!plain.contains("best_block"), "{plain}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_certificate_without_its_own_key_is_refused() {
    let (one, two) = (temp("tls-one"), temp("tls-two"));
    let (certificate, key, _) = write_certificate(&one, &["barn.example"]);
    let (_, other_key, _) = write_certificate(&two, &["barn.example"]);
    assert!(Tls::load(&certificate, &key).is_ok());
    assert!(Tls::load(&certificate, &other_key).is_err());
    assert!(Tls::load(&key, &key).is_err());
    assert!(Tls::load(&one.join("missing.pem"), &key).is_err());
    std::fs::remove_dir_all(one).unwrap();
    std::fs::remove_dir_all(two).unwrap();
}

#[test]
fn the_public_address_holds_at_most_256_websockets() {
    let net = Net::start(1);
    let public = Served::public(&net, 0);
    let url = format!("ws://{}", public.address);
    public.runtime.block_on(async {
        let connect = || WsClientBuilder::default().build(&url);
        // Loopback clients are not counted by address, so one test machine
        // can reach the limit on all of them.
        let mut open = Vec::new();
        for _ in 0..rpc_server::MAX_PUBLIC_WEBSOCKETS {
            open.push(connect().await.unwrap());
        }
        assert!(connect().await.is_err());
        // Plain requests are still answered.
        let http = public.client();
        let info: Value = http.request("get_info", rpc_params![]).await.unwrap();
        assert_eq!(info["network"], "testnet");
        // A WebSocket that closes makes room for another.
        drop(open.pop());
        for _ in 0..100 {
            if connect().await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("a closed WebSocket did not make room");
    });
}
