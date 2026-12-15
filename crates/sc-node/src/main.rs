//! `scarecrowd`: the Scarecrow node, with its built-in miner and RPC.
//!
//! Options:
//!
//! - `--network testnet`: the only network phase 1 accepts.
//! - `--data-dir <path>`: where blocks, state, shares and the peer list are
//!   stored. The default is `.scarecrow/testnet` in the home directory.
//! - `--seed <address>`: a seed peer, as a multiaddress such as
//!   `/ip4/192.0.2.1/tcp/28280`. May be repeated.
//! - `--listen <ip:port>`: an address to accept peers on, such as
//!   `0.0.0.0:28280` or `[::]:28280`. May be repeated. The default is port
//!   28280 on every IPv4 interface.
//! - `--mine`: turns on the built-in miner. It needs `--address`.
//! - `--address <address>`: the address that receives mining rewards. The
//!   node refuses one the wallet cannot sign for.
//! - `--threads <n>`: miner threads. The default is half the cores.
//! - `--rpc-bind <ip:port>`: the RPC address, which serves every method.
//!   The default is `127.0.0.1:28281`.
//! - `--rpc-public <ip:port>`: a second RPC address that serves the read
//!   methods only, for an explorer. Off by default.

#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use sc_crypto::decode_address;
use sc_net::{Config, Multiaddr, NodeClient, SystemClock, start};
use sc_node::mining::{self, MiningStats, wallet_can_sign_for};
use sc_node::rpc::{self, Access, MiningInfo, RpcContext};
use sc_pow::{ProofOfWork, SharedCaches, Verifier, self_test};
use sc_primitives::constants::DEFAULT_RPC_PORT;
use sc_primitives::{Address, Network};

const USAGE: &str = "usage: scarecrowd [--network testnet] [--data-dir <path>] \
                     [--seed <address>]... [--listen <ip:port>]... \
                     [--mine --address <address> [--threads <n>]] \
                     [--rpc-bind <ip:port>] [--rpc-public <ip:port>]";

/// The options given on the command line.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    data_dir: Option<PathBuf>,
    seeds: Vec<Multiaddr>,
    listen: Vec<Multiaddr>,
    mine: bool,
    address: Option<Address>,
    threads: Option<usize>,
    rpc_bind: SocketAddr,
    rpc_public: Option<SocketAddr>,
}

fn socket_address(name: &str, text: &str) -> Result<SocketAddr, String> {
    text.parse::<SocketAddr>()
        .map_err(|_| format!("{name}: {text} is not an ip:port address"))
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        data_dir: None,
        seeds: Vec::new(),
        listen: Vec::new(),
        mine: false,
        address: None,
        threads: None,
        rpc_bind: SocketAddr::from(([127, 0, 0, 1], DEFAULT_RPC_PORT)),
        rpc_public: None,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--network" => {
                let network = value("--network")?;
                if network != "testnet" {
                    return Err(format!(
                        "unknown network {network}: phase 1 has the test network only"
                    ));
                }
            }
            "--data-dir" => options.data_dir = Some(PathBuf::from(value("--data-dir")?)),
            "--seed" => {
                let seed = value("--seed")?;
                let address = seed
                    .parse::<Multiaddr>()
                    .map_err(|_| format!("{seed} is not a multiaddress"))?;
                options.seeds.push(address);
            }
            "--listen" => {
                let text = value("--listen")?;
                options
                    .listen
                    .push(listen_address(socket_address("--listen", &text)?));
            }
            "--mine" => options.mine = true,
            "--address" => {
                let text = value("--address")?;
                let address = decode_address(Network::Testnet, &text)
                    .map_err(|error| format!("--address: {text} is not an address: {error}"))?;
                if !wallet_can_sign_for(&address) {
                    return Err(format!(
                        "--address: the wallet cannot sign for {text}, so rewards sent there \
                         could never be spent"
                    ));
                }
                options.address = Some(address);
            }
            "--threads" => {
                let text = value("--threads")?;
                let threads = text
                    .parse::<usize>()
                    .ok()
                    .filter(|threads| *threads > 0)
                    .ok_or(format!("--threads: {text} is not a number of threads"))?;
                options.threads = Some(threads);
            }
            "--rpc-bind" => options.rpc_bind = socket_address("--rpc-bind", &value("--rpc-bind")?)?,
            "--rpc-public" => {
                options.rpc_public = Some(socket_address("--rpc-public", &value("--rpc-public")?)?);
            }
            "--version" => return Err(format!("scarecrowd {}", env!("CARGO_PKG_VERSION"))),
            "--help" | "-h" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    if options.mine && options.address.is_none() {
        return Err("--mine needs --address: the address that receives the rewards".to_string());
    }
    if !options.mine && (options.address.is_some() || options.threads.is_some()) {
        return Err("--address and --threads are miner options: give --mine too".to_string());
    }
    Ok(options)
}

/// The multiaddress for a TCP socket address.
fn listen_address(address: SocketAddr) -> Multiaddr {
    let ip = match address {
        SocketAddr::V4(v4) => format!("/ip4/{}", v4.ip()),
        SocketAddr::V6(v6) => format!("/ip6/{}", v6.ip()),
    };
    format!("{ip}/tcp/{}", address.port())
        .parse()
        .expect("an IP address and a port make a multiaddress")
}

/// `.scarecrow/testnet` in the home directory, on every platform.
fn default_data_dir() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join(".scarecrow").join("testnet"))
}

/// Half the cores, at least one.
fn default_miner_threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    (cores / 2).max(1)
}

/// Starts the RPC servers on a thread of their own. Returns once they
/// listen, or with the reason they cannot.
fn start_rpc(
    context: RpcContext,
    local: SocketAddr,
    public: Option<SocketAddr>,
) -> Result<(), String> {
    if !local.ip().is_loopback() {
        tracing::warn!(
            "--rpc-bind {local} is not a loopback address: anyone who can reach it can submit \
             transactions and read the miner's status. --rpc-public serves the read methods only"
        );
    }
    let (ready, started) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("scarecrow-rpc".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = ready.send(Err(format!("the RPC runtime did not start: {error}")));
                    return;
                }
            };
            runtime.block_on(async move {
                let mut handles = Vec::new();
                let mut addresses = vec![(local, Access::Local)];
                addresses.extend(public.map(|address| (address, Access::Public)));
                for (address, access) in addresses {
                    match rpc::serve(address, context.clone(), access).await {
                        Ok((bound, handle)) => {
                            tracing::info!("RPC ({access:?} methods) on {bound}");
                            handles.push(handle);
                        }
                        Err(error) => {
                            let _ = ready.send(Err(format!("RPC on {address}: {error}")));
                            return;
                        }
                    }
                }
                let _ = ready.send(Ok(()));
                for handle in handles {
                    handle.stopped().await;
                }
            });
        })
        .map_err(|error| format!("the RPC thread did not start: {error}"))?;
    started
        .recv()
        .unwrap_or_else(|_| Err("the RPC thread stopped".to_string()))
}

/// Starts the miner on a thread of its own.
fn start_miner(node: NodeClient, address: Address, threads: usize, stats: Arc<MiningStats>) {
    let stop = AtomicBool::new(false);
    let spawned = std::thread::Builder::new()
        .name("scarecrow-miner".to_string())
        .spawn(move || {
            if let Err(error) = mining::run(
                &node,
                address,
                threads,
                Arc::new(SystemClock),
                &stop,
                &stats,
            ) {
                tracing::error!("the miner stopped: {error}");
            }
        });
    if let Err(error) = spawned {
        tracing::error!("the miner did not start: {error}");
    }
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();

    let options = match parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    let Some(data_dir) = options.data_dir.clone().or_else(default_data_dir) else {
        eprintln!("no data directory: give --data-dir");
        return ExitCode::FAILURE;
    };
    if let Err(error) = self_test() {
        eprintln!("RandomX self-test failed: {error}");
        return ExitCode::FAILURE;
    }

    let mut config = Config::testnet(Some(data_dir), options.seeds.clone());
    if !options.listen.is_empty() {
        config.listen = options.listen.clone();
    }
    // The workers share one RandomX cache per key: 256 MB each, whatever
    // the number of workers.
    let caches = SharedCaches::new();
    let pow: sc_net::PowFactory =
        Arc::new(move || Box::new(Verifier::sharing(caches.clone())) as Box<dyn ProofOfWork>);
    let handle = match start(config, pow, Arc::new(SystemClock)) {
        Ok(handle) => handle,
        Err(error) => {
            eprintln!("the node did not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    tracing::info!(
        "scarecrowd {} on the test network, peer ID {}, listening on {}",
        env!("CARGO_PKG_VERSION"),
        handle.peer_id(),
        handle.listen_address()
    );

    let mining = options
        .address
        .filter(|_| options.mine)
        .map(|address| MiningInfo {
            address,
            threads: options.threads.unwrap_or_else(default_miner_threads),
            stats: Arc::new(MiningStats::default()),
        });
    let context = RpcContext {
        node: handle.client(),
        mining: mining.clone(),
    };
    if let Err(error) = start_rpc(context, options.rpc_bind, options.rpc_public) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    if let Some(mining) = mining {
        tracing::info!("mining with {} threads", mining.threads);
        start_miner(
            handle.client(),
            mining.address,
            mining.threads,
            mining.stats,
        );
    }

    match handle.wait() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("the node stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn the_options_are_read() {
        let options = parse(args(&[
            "--network",
            "testnet",
            "--data-dir",
            "node-a",
            "--seed",
            "/ip4/127.0.0.1/tcp/28280",
            "--seed",
            "/ip4/127.0.0.1/tcp/28282",
        ]))
        .unwrap();
        assert_eq!(options.data_dir, Some(PathBuf::from("node-a")));
        assert_eq!(options.seeds.len(), 2);
    }

    #[test]
    fn listen_addresses_are_read_as_ip_and_port() {
        let options = parse(args(&[
            "--listen",
            "127.0.0.1:28290",
            "--listen",
            "[::1]:28291",
        ]))
        .unwrap();
        assert_eq!(
            options.listen,
            vec![
                "/ip4/127.0.0.1/tcp/28290".parse::<Multiaddr>().unwrap(),
                "/ip6/::1/tcp/28291".parse::<Multiaddr>().unwrap(),
            ]
        );
        assert!(parse(args(&["--listen", "/ip4/127.0.0.1/tcp/1"])).is_err());
        assert!(parse(args(&["--listen", "localhost:1"])).is_err());
    }

    #[test]
    fn another_network_is_refused() {
        assert!(parse(args(&["--network", "mainnet"])).is_err());
    }

    #[test]
    fn a_seed_that_is_not_a_multiaddress_is_refused() {
        assert!(parse(args(&["--seed", "192.0.2.1:28280"])).is_err());
    }

    fn test_address(scheme_id: u8) -> String {
        sc_crypto::encode_address(
            Network::Testnet,
            &Address {
                scheme_id,
                key_hash: [7; 32],
            },
        )
    }

    #[test]
    fn the_miner_options_are_read() {
        let address = test_address(sc_primitives::constants::SCHEME_ID_ML_DSA_44);
        let options = parse(args(&["--mine", "--address", &address, "--threads", "3"])).unwrap();
        assert!(options.mine);
        assert_eq!(options.threads, Some(3));
        assert!(options.address.is_some());
    }

    #[test]
    fn mining_needs_an_address_and_miner_options_need_mining() {
        assert!(parse(args(&["--mine"])).is_err());
        let address = test_address(sc_primitives::constants::SCHEME_ID_ML_DSA_44);
        assert!(parse(args(&["--address", &address])).is_err());
        assert!(parse(args(&["--threads", "2"])).is_err());
        assert!(parse(args(&["--mine", "--address", &address, "--threads", "0"])).is_err());
    }

    #[test]
    fn the_node_refuses_to_mine_to_an_address_the_wallet_cannot_sign_for() {
        let treasury = sc_crypto::encode_address(Network::Testnet, &sc_crypto::treasury_address());
        let error = parse(args(&["--mine", "--address", &treasury])).unwrap_err();
        assert!(error.contains("cannot sign"), "{error}");
        assert!(parse(args(&["--mine", "--address", &test_address(0x02)])).is_err());
    }

    #[test]
    fn the_rpc_options_are_read_and_default_to_localhost() {
        let options = parse(args(&[])).unwrap();
        assert_eq!(options.rpc_bind, "127.0.0.1:28281".parse().unwrap());
        assert_eq!(options.rpc_public, None);
        let options = parse(args(&[
            "--rpc-bind",
            "127.0.0.1:9000",
            "--rpc-public",
            "0.0.0.0:9001",
        ]))
        .unwrap();
        assert_eq!(options.rpc_bind, "127.0.0.1:9000".parse().unwrap());
        assert_eq!(options.rpc_public, Some("0.0.0.0:9001".parse().unwrap()));
    }
}
