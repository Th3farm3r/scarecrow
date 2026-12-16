//! The options that stop `scarecrowd` at start, with the real binary.

use std::process::Command;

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
