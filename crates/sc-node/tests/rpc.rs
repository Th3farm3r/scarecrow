//! The RPC, through a real client over HTTP and WebSocket, against local
//! nodes that mine with the stand-in for RandomX.

#[path = "../../sc-net/tests/common/mod.rs"]
mod common;

use std::time::Duration;

use common::{ALICE, BOB, Net, TestClock, local_config, wait_until};
use jsonrpsee::server::ServerHandle;
use jsonrpsee_core::client::{ClientT, Error as ClientError, SubscriptionClientT};
use jsonrpsee_core::rpc_params;
use jsonrpsee_http_client::{HttpClient, HttpClientBuilder};
use jsonrpsee_ws_client::WsClientBuilder;
use sc_node::rpc::{self, Access, NOT_FOUND, REJECTED, RpcContext};
use serde_json::Value;

/// A server for one node, on a port the system picks.
struct Served {
    runtime: tokio::runtime::Runtime,
    address: std::net::SocketAddr,
    _handle: ServerHandle,
}

impl Served {
    fn new(net: &Net, index: usize, access: Access) -> Served {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let context = RpcContext {
            node: net.node(index).client(),
            mining: None,
        };
        let (address, handle) = runtime
            .block_on(rpc::serve("127.0.0.1:0".parse().unwrap(), context, access))
            .unwrap();
        Served {
            runtime,
            address,
            _handle: handle,
        }
    }

    fn client(&self) -> HttpClient {
        HttpClientBuilder::default()
            .build(format!("http://{}", self.address))
            .unwrap()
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

#[test]
fn the_read_methods_report_the_chain() {
    let net = Net::start(1);
    net.mine_blocks(0, *ALICE, 3, &[0]);
    let served = Served::new(&net, 0, Access::Local);
    let best = net.best_block(0).to_string();
    let height = net.best_height(0);

    let info = served.ok("get_info", vec![]);
    assert_eq!(info["best_block"]["id"], best);
    assert_eq!(info["best_block"]["height"], height);
    assert_eq!(info["best_share"]["id"], net.best_share(0).to_string());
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
    let reward = payouts["reward"].as_u64().unwrap();
    assert_eq!(
        payouts["miners"][0]["amount"].as_u64().unwrap() + payouts["treasury"].as_u64().unwrap(),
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

    // Alice's rewards are locked until height 5,760.
    let account = served.ok("get_account", vec![text(&net, &ALICE).into()]);
    assert_eq!(account["balance"], 0);
    let locked = account["locked"].as_array().unwrap();
    assert_eq!(locked.len(), 1);
    assert_eq!(locked[0]["day"], 0);
    assert_eq!(locked[0]["unlocks_at_height"], 5_760);
    assert!(locked[0]["amount"].as_u64().unwrap() > 0);

    let window = served.ok("get_share_window", vec![]);
    let miners = window["miners"].as_array().unwrap();
    assert_eq!(miners.len(), 1);
    assert_eq!(miners[0]["address"], text(&net, &ALICE));
    assert_eq!(
        miners[0]["next_block_payout"],
        window["next_block_miner_pool"]
    );

    assert_eq!(served.ok("get_pool", vec![]), Value::Array(Vec::new()));
    let status = served.ok("get_mining_status", vec![]);
    assert_eq!(status["mining"], false);
}

#[test]
fn the_public_address_serves_the_read_methods_only() {
    let net = Net::start(1);
    let served = Served::new(&net, 0, Access::Public);
    served.ok("get_info", vec![]);
    served.ok("get_pool", vec![]);
    let method_not_found = -32601;
    assert_eq!(
        error_code(served.call("submit_transaction", vec!["00".into()])),
        method_not_found
    );
    assert_eq!(
        error_code(served.call("get_mining_status", vec![])),
        method_not_found
    );
}

/// A node whose data directory holds a chain of 5,762 blocks mined by
/// Alice, whose first rewards are spendable. Returns the directory to delete.
fn funded_net(name: &str) -> (Net, usize, std::path::PathBuf) {
    let dir =
        std::env::temp_dir().join(format!("scarecrow-test-rpc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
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
    let served = Served::new(&net, node, Access::Local);

    let transfer = net.call(node, |node| {
        common::transfer(node.chain().best_state(), 1, 0, *BOB, 1_000_000, 1_000_000)
    });
    let raw = hex::encode(sc_primitives::encode(&transfer));
    let id = served.ok("submit_transaction", vec![raw.clone().into()]);
    assert_eq!(id, sc_crypto::transaction_id(&transfer).to_string());

    let status = served.ok("get_transaction", vec![id.clone()]);
    assert_eq!(status["status"], "pool");
    assert_eq!(status["transaction"]["amount"], 1_000_000);
    let pool = served.ok("get_pool", vec![]);
    assert_eq!(pool[0]["id"], id);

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
    assert_eq!(bob["balance"], 1_000_000);
    let alice = served.ok("get_account", vec![text(&net, &ALICE).into()]);
    assert_eq!(alice["nonce"], 1);
    assert_eq!(alice["key_stored"], true);

    let unknown = served.ok("get_transaction", vec![format!("{:064x}", 7).into()]);
    assert_eq!(unknown["status"], "unknown");
    drop(net);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn subscribe_reports_new_shares_blocks_and_best_chain_changes() {
    let net = Net::start(1);
    let served = Served::new(&net, 0, Access::Public);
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
