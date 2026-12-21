//! The options that stop `scarecrowd` at start, with the real binary.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Runs `scarecrowd` with options it must refuse, and returns what it says.
/// It must stop before it touches the data directory.
fn refused(args: &[&str]) -> String {
    let dir = std::env::temp_dir().join(format!("scarecrow-test-options-{}", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_scarecrowd"))
        .arg("--data-dir")
        .arg(&dir)
        .args(args)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{args:?} should stop the node");
    assert!(!dir.exists(), "{args:?} started the node");
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn a_local_rpc_address_that_is_not_loopback_stops_the_node() {
    let error = refused(&["--rpc-bind", "0.0.0.0:0"]);
    assert!(error.contains("not a loopback address"), "{error}");
}

#[test]
fn a_public_rpc_address_without_a_certificate_stops_the_node() {
    let error = refused(&["--rpc-public", "0.0.0.0:0"]);
    assert!(error.contains("--rpc-public-cert"), "{error}");
}

#[test]
fn a_certificate_that_cannot_be_read_stops_the_node() {
    let error = refused(&[
        "--rpc-public",
        "0.0.0.0:0",
        "--rpc-public-cert",
        "missing-cert.pem",
        "--rpc-public-key",
        "missing-key.pem",
    ]);
    assert!(error.contains("certificate could not be read"), "{error}");
}

#[test]
fn a_port_that_another_program_uses_stops_the_node_and_is_named() {
    let dir = std::env::temp_dir().join(format!("scarecrow-test-port-{}", std::process::id()));
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = taken.local_addr().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_scarecrowd"))
        .arg("--data-dir")
        .arg(&dir)
        .args(["--listen", &address.to_string()])
        .args(["--seed", "/ip4/127.0.0.1/tcp/1"])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    let port = address.port().to_string();
    assert!(error.contains("cannot listen on"), "{error}");
    assert!(error.contains(&port), "{error}");
    // Windows answers with either number when another program has the port.
    let taken = ["in use", "os error 10048", "os error 10013"];
    assert!(taken.iter().any(|words| error.contains(words)), "{error}");
}

#[test]
fn the_version_and_the_help_are_answers_and_not_failures() {
    for (option, says) in [
        ("--version", env!("CARGO_PKG_VERSION")),
        ("--help", "--rpc-bind"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_scarecrowd"))
            .arg(option)
            .output()
            .unwrap();
        assert!(output.status.success(), "{option}");
        assert!(output.stderr.is_empty(), "{option}");
        assert!(String::from_utf8(output.stdout).unwrap().contains(says));
    }
}

/// An address the wallet can sign for.
fn miner_address() -> String {
    sc_crypto::encode_address(
        sc_primitives::Network::Testnet,
        &sc_primitives::Address {
            scheme_id: sc_primitives::constants::SCHEME_ID_ML_DSA_87,
            key_hash: [7; 32],
        },
    )
}

/// Runs `scarecrowd` on loopback, with no seed it could reach, and options
/// it must refuse. Returns what it says. A node that is still running after
/// 10 seconds is stopped, and the test fails: it started.
fn refused_on_loopback(args: &[&str]) -> String {
    let dir = std::env::temp_dir().join(format!("scarecrow-test-mine-{}", std::process::id()));
    let mut child = Command::new(env!("CARGO_BIN_EXE_scarecrowd"))
        .arg("--data-dir")
        .arg(&dir)
        .args(["--listen", "127.0.0.1:0", "--rpc-bind", "127.0.0.1:0"])
        .args(["--seed", "/ip4/127.0.0.1/tcp/9"])
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let started = dir.exists();
    let _ = std::fs::remove_dir_all(&dir);
    let mut error = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut error)
        .unwrap();
    assert!(
        status.is_some_and(|status| !status.success()),
        "{args:?} should stop the node: {error}"
    );
    assert!(!started, "{args:?} started the node");
    error
}

/// The audit's case (gaps F2): `start_mining` over the RPC refused more
/// threads than the machine has, and a machine without the memory, but
/// `--mine` checked neither and started the miner, which on a machine with
/// too little memory builds its 2 GB dataset until the system ends the
/// node. Now `--mine` is refused as `start_mining` is, before the node
/// starts (DECISIONS.md, Q160).
#[test]
fn mine_with_more_threads_than_the_machine_has_stops_the_node() {
    let address = miner_address();
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = (cores + 1).to_string();
    let error = refused_on_loopback(&["--mine", "--address", &address, "--threads", &threads]);
    assert!(error.contains("this machine can mine with 1 to"), "{error}");
}
