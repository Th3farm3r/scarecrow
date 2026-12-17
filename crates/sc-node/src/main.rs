//! `scarecrowd`: the Scarecrow node, with its built-in miner and RPC.
//!
//! Options:
//!
//! - `--network testnet`: the only network phase 1 accepts.
//! - `--data-dir <path>`: where blocks, state, shares and the peer list are
//!   stored. The default is `.scarecrow/testnet` in the home directory.
//! - `--seed <address>`: a seed peer, as a multiaddress such as
//!   `/ip4/192.0.2.1/tcp/28280`. May be repeated. The default is the test
//!   network's two public seeds; naming any seed replaces them.
//! - `--listen <ip:port>`: an address to accept peers on, such as
//!   `0.0.0.0:28280` or `[::]:28280`. May be repeated. The default is port
//!   28280 on every IPv4 interface.
//! - `--mine`: starts the built-in miner with the node. It needs `--address`.
//!   The RPC's `start_mining` and `stop_mining` switch it while the node runs.
//! - `--address <address>`: the address that receives mining rewards. The
//!   node refuses one the wallet cannot sign for.
//! - `--threads <n>`: miner threads. The default is half the cores.
//! - `--rpc-bind <ip:port>`: the RPC address, which serves every method to
//!   callers that hold the token in the data directory. Loopback addresses
//!   only. The default is `127.0.0.1:28281`.
//! - `--rpc-public <ip:port>`: a second RPC address that serves the read
//!   methods only, for an explorer. Off by default. An address that is not
//!   loopback needs the next two options.
//! - `--rpc-public-cert <file>`, `--rpc-public-key <file>`: the TLS
//!   certificate chain and key of `--rpc-public`, both PEM.

#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use sc_crypto::decode_address;
use sc_net::{Config, Multiaddr, SystemClock, start};
use sc_node::mining::wallet_can_sign_for;
use sc_node::mining_control::MiningControl;
use sc_node::rpc::RpcContext;
use sc_node::rpc_server::{self, Cookie, Endpoint, Tls, check_local_address, check_public_address};
use sc_pow::{ProofOfWork, SharedCaches, Verifier, self_test};
use sc_primitives::constants::{DEFAULT_RPC_PORT, TESTNET_SEEDS};
use sc_primitives::{Address, Network};

const USAGE: &str = "usage: scarecrowd [--network testnet] [--data-dir <path>] \
                     [--seed <address>]... [--listen <ip:port>]... \
                     [--mine --address <address> [--threads <n>]] \
                     [--rpc-bind <ip:port>] \
                     [--rpc-public <ip:port> \
                     [--rpc-public-cert <file> --rpc-public-key <file>]]";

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
    rpc_public_cert: Option<PathBuf>,
    rpc_public_key: Option<PathBuf>,
}

fn socket_address(name: &str, text: &str) -> Result<SocketAddr, String> {
    text.parse::<SocketAddr>()
        .map_err(|_| format!("{name}: {text} is not an ip:port address"))
}

/// Why the program ends before it begins.
#[derive(Debug)]
enum Stop {
    /// What was asked for: the version, or the help.
    Answer(String),
    /// The options are wrong.
    Mistake(String),
}

impl<T: Into<String>> From<T> for Stop {
    fn from(message: T) -> Stop {
        Stop::Mistake(message.into())
    }
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, Stop> {
    let mut options = Options {
        data_dir: None,
        seeds: Vec::new(),
        listen: Vec::new(),
        mine: false,
        address: None,
        threads: None,
        rpc_bind: SocketAddr::from(([127, 0, 0, 1], DEFAULT_RPC_PORT)),
        rpc_public: None,
        rpc_public_cert: None,
        rpc_public_key: None,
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
                    )
                    .into());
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
                    .push(tcp_multiaddr(socket_address("--listen", &text)?));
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
                    )
                    .into());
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
            "--rpc-public-cert" => {
                options.rpc_public_cert = Some(PathBuf::from(value("--rpc-public-cert")?));
            }
            "--rpc-public-key" => {
                options.rpc_public_key = Some(PathBuf::from(value("--rpc-public-key")?));
            }
            "--version" => {
                return Err(Stop::Answer(format!(
                    "scarecrowd {}",
                    env!("CARGO_PKG_VERSION")
                )));
            }
            "--help" | "-h" => return Err(Stop::Answer(USAGE.to_string())),
            other => return Err(format!("unknown option {other}\n{USAGE}").into()),
        }
    }
    if options.seeds.is_empty() {
        options.seeds = default_seeds();
    }
    if options.mine && options.address.is_none() {
        return Err("--mine needs --address: the address that receives the rewards".into());
    }
    if !options.mine && (options.address.is_some() || options.threads.is_some()) {
        return Err("--address and --threads are miner options: give --mine too".into());
    }
    check_local_address(options.rpc_bind)?;
    if options.rpc_public_cert.is_some() != options.rpc_public_key.is_some() {
        return Err("--rpc-public-cert and --rpc-public-key go together".into());
    }
    let has_tls = options.rpc_public_cert.is_some();
    match options.rpc_public {
        Some(address) => check_public_address(address, has_tls)?,
        None if has_tls => {
            return Err("--rpc-public-cert and --rpc-public-key need --rpc-public".into());
        }
        None => {}
    }
    Ok(options)
}

/// The multiaddress for a TCP socket address.
fn tcp_multiaddr(address: SocketAddr) -> Multiaddr {
    let ip = match address {
        SocketAddr::V4(v4) => format!("/ip4/{}", v4.ip()),
        SocketAddr::V6(v6) => format!("/ip6/{}", v6.ip()),
    };
    format!("{ip}/tcp/{}", address.port())
        .parse()
        .expect("an IP address and a port make a multiaddress")
}

/// The test network's public seeds.
fn default_seeds() -> Vec<Multiaddr> {
    TESTNET_SEEDS
        .iter()
        .map(|seed| tcp_multiaddr(seed.parse().expect("a seed is an IP address and port")))
        .collect()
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
fn start_rpc(context: RpcContext, endpoints: Vec<(SocketAddr, Endpoint)>) -> Result<(), String> {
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
                for (address, endpoint) in endpoints {
                    let serves = match &endpoint {
                        Endpoint::Local(_) => "every method, with the token",
                        Endpoint::Public(None) => "the read methods",
                        Endpoint::Public(Some(_)) => "the read methods, over TLS",
                    };
                    match rpc_server::serve(address, context.clone(), endpoint).await {
                        Ok((bound, handle)) => {
                            tracing::info!("RPC on {bound}: {serves}");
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

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();

    let options = match parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(Stop::Answer(answer)) => {
            println!("{answer}");
            return ExitCode::SUCCESS;
        }
        Err(Stop::Mistake(message)) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    let Some(data_dir) = options.data_dir.clone().or_else(default_data_dir) else {
        eprintln!("no data directory: give --data-dir");
        return ExitCode::FAILURE;
    };
    let tls = match (&options.rpc_public_cert, &options.rpc_public_key) {
        (Some(certificate), Some(key)) => match Tls::load(certificate, key) {
            Ok(tls) => Some(tls),
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        },
        _ => None,
    };
    if let Err(error) = self_test() {
        eprintln!("RandomX self-test failed: {error}");
        return ExitCode::FAILURE;
    }

    let mut config = Config::testnet(Some(data_dir.clone()), options.seeds.clone());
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

    let mining = MiningControl::new(handle.client(), Arc::new(SystemClock));
    let context = RpcContext {
        node: handle.client(),
        mining: mining.clone(),
    };
    // The node holds the data directory by now, so this never replaces the
    // token of another node that runs on it.
    let cookie = match Cookie::create(&data_dir) {
        Ok(cookie) => cookie,
        Err(error) => {
            eprintln!("the RPC token could not be written to the data directory: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut endpoints = vec![(options.rpc_bind, Endpoint::Local(cookie))];
    endpoints.extend(
        options
            .rpc_public
            .map(|address| (address, Endpoint::Public(tls))),
    );
    if let Err(error) = start_rpc(context, endpoints) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    if let Some(address) = options.address.filter(|_| options.mine) {
        let threads = options.threads.unwrap_or_else(default_miner_threads);
        if let Err(error) = mining.start(address, threads) {
            tracing::error!("the miner did not start: {error}");
        }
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

    /// What `parse` says about options it refuses.
    fn mistake(list: &[&str]) -> String {
        match parse(args(list)) {
            Err(Stop::Mistake(message)) => message,
            _ => panic!("{list:?} should be refused"),
        }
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
    fn the_public_seeds_are_the_default_and_a_named_seed_replaces_them() {
        let seeds = parse(args(&[])).unwrap().seeds;
        assert_eq!(seeds.len(), 2);
        assert_eq!(seeds, default_seeds());
        let named = "/ip4/127.0.0.1/tcp/28280";
        let seeds = parse(args(&["--seed", named])).unwrap().seeds;
        assert_eq!(seeds, [named.parse::<Multiaddr>().unwrap()]);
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
        let address = test_address(sc_primitives::constants::SCHEME_ID_ML_DSA_87);
        let options = parse(args(&["--mine", "--address", &address, "--threads", "3"])).unwrap();
        assert!(options.mine);
        assert_eq!(options.threads, Some(3));
        assert!(options.address.is_some());
    }

    #[test]
    fn mining_needs_an_address_and_miner_options_need_mining() {
        assert!(parse(args(&["--mine"])).is_err());
        let address = test_address(sc_primitives::constants::SCHEME_ID_ML_DSA_87);
        assert!(parse(args(&["--address", &address])).is_err());
        assert!(parse(args(&["--threads", "2"])).is_err());
        assert!(parse(args(&["--mine", "--address", &address, "--threads", "0"])).is_err());
    }

    #[test]
    fn the_node_refuses_to_mine_to_an_address_the_wallet_cannot_sign_for() {
        let treasury = sc_crypto::encode_address(Network::Testnet, &sc_crypto::treasury_address());
        let error = mistake(&["--mine", "--address", &treasury]);
        assert!(error.contains("cannot sign"), "{error}");
        for other in [0x01, 0x02] {
            assert!(parse(args(&["--mine", "--address", &test_address(other)])).is_err());
        }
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
            "127.0.0.1:9001",
        ]))
        .unwrap();
        assert_eq!(options.rpc_bind, "127.0.0.1:9000".parse().unwrap());
        assert_eq!(options.rpc_public, Some("127.0.0.1:9001".parse().unwrap()));
    }

    #[test]
    fn the_full_rpc_is_refused_on_an_address_that_is_not_loopback() {
        for address in ["0.0.0.0:28281", "192.0.2.1:28281", "[::]:28281"] {
            let error = mistake(&["--rpc-bind", address]);
            assert!(error.contains("not a loopback address"), "{error}");
        }
        assert!(parse(args(&["--rpc-bind", "[::1]:28281"])).is_ok());
    }

    #[test]
    fn the_public_rpc_needs_a_certificate_and_key_away_from_loopback() {
        let public = ["--rpc-public", "0.0.0.0:9001"];
        let error = mistake(&public);
        assert!(error.contains("--rpc-public-cert"), "{error}");
        let cert = ["--rpc-public-cert", "cert.pem"];
        let key = ["--rpc-public-key", "key.pem"];
        assert!(parse(args(&[public, cert].concat())).is_err());
        assert!(parse(args(&[public, key].concat())).is_err());
        assert!(parse(args(&[public, cert, key].concat())).is_ok());
        // Without --rpc-public they would silently do nothing.
        assert!(parse(args(&[cert, key].concat())).is_err());
    }
}
