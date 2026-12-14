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

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use sc_net::{Config, Multiaddr, SystemClock, start};
use sc_pow::{ProofOfWork, Verifier, self_test};

const USAGE: &str =
    "usage: scarecrowd [--network testnet] [--data-dir <path>] [--seed <address>]...";

/// The options given on the command line.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    data_dir: Option<PathBuf>,
    seeds: Vec<Multiaddr>,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        data_dir: None,
        seeds: Vec::new(),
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
            "--version" => return Err(format!("scarecrowd {}", env!("CARGO_PKG_VERSION"))),
            "--help" | "-h" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    Ok(options)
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

    let config = Config::testnet(Some(data_dir), options.seeds);
    let pow = Box::new(|| Box::new(Verifier::default()) as Box<dyn ProofOfWork>);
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
