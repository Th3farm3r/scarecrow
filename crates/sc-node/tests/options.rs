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
