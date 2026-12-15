//! `scarecrowd`: the Scarecrow node.
//!
//! At milestone 6 the node joins the network, syncs, and passes on shares,
//! blocks and transactions. The miner and RPC options arrive at milestone 7.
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

#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use sc_net::{Config, Multiaddr, SystemClock, start};
use sc_pow::{ProofOfWork, SharedCaches, Verifier, self_test};

const USAGE: &str = "usage: scarecrowd [--network testnet] [--data-dir <path>] \
                     [--seed <address>]... [--listen <ip:port>]...";

/// The options given on the command line.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    data_dir: Option<PathBuf>,
    seeds: Vec<Multiaddr>,
    listen: Vec<Multiaddr>,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        data_dir: None,
        seeds: Vec::new(),
        listen: Vec::new(),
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
                let address = text
                    .parse::<SocketAddr>()
                    .map_err(|_| format!("{text} is not an ip:port address"))?;
                options.listen.push(listen_address(address));
            }
            "--version" => return Err(format!("scarecrowd {}", env!("CARGO_PKG_VERSION"))),
            "--help" | "-h" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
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

fn default_data_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".scarecrow").join("testnet"))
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
    let Some(data_dir) = options.data_dir.or_else(default_data_dir) else {
        eprintln!("no data directory: give --data-dir");
        return ExitCode::FAILURE;
    };
    if let Err(error) = self_test() {
        eprintln!("RandomX self-test failed: {error}");
        return ExitCode::FAILURE;
    }

    let mut config = Config::testnet(Some(data_dir), options.seeds);
    if !options.listen.is_empty() {
        config.listen = options.listen;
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

    #[test]
    fn the_miner_options_are_not_taken_yet() {
        assert!(parse(args(&["--mine"])).is_err());
    }
}
