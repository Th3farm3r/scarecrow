//! `scarecrow-release` from end to end, with the real binary.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "scarecrow-test-release-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(dir: &Path, passphrase: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_scarecrow-release"))
        .current_dir(dir)
        .env("SCARECROW_PASSPHRASE", passphrase)
        .args(args)
        .output()
        .unwrap()
}

#[track_caller]
fn fails(output: &Output, reason: &str) {
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains(reason), "{error}");
}

#[test]
fn a_signed_file_verifies_and_anything_else_does_not() {
    let dir = temp("sign");
    let ok = |args: &[&str]| {
        let output = run(&dir, "the release passphrase", args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    ok(&["create-key", "secret.key", "release.pub"]);
    ok(&["create-key", "other.key", "other.pub"]);
    let sums = dir.join("SHA256SUMS");
    std::fs::write(&sums, "aa  scarecrowd\n").unwrap();
    ok(&["sign", "secret.key", "SHA256SUMS"]);
    ok(&["verify", "release.pub", "SHA256SUMS"]);
    ok(&["verify", "release.pub", "SHA256SUMS", "SHA256SUMS.sig"]);
    assert_eq!(
        std::fs::read(dir.join("SHA256SUMS.sig")).unwrap().len(),
        7_856
    );

    // A key is never replaced, and opens with its passphrase only.
    let again = run(
        &dir,
        "the release passphrase",
        &["create-key", "secret.key", "new.pub"],
    );
    fails(&again, "not replaced");
    fails(
        &run(&dir, "two", &["sign", "secret.key", "SHA256SUMS"]),
        "passphrase is wrong",
    );

    fails(
        &run(&dir, "", &["verify", "other.pub", "SHA256SUMS"]),
        "BAD SIGNATURE",
    );
    std::fs::write(&sums, "ab  scarecrowd\n").unwrap();
    fails(
        &run(&dir, "", &["verify", "release.pub", "SHA256SUMS"]),
        "BAD SIGNATURE",
    );
    std::fs::write(&sums, "aa  scarecrowd\n").unwrap();
    std::fs::write(dir.join("SHA256SUMS.sig"), "short").unwrap();
    fails(
        &run(&dir, "", &["verify", "release.pub", "SHA256SUMS"]),
        "BAD SIGNATURE",
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_signature_for_another_purpose_is_refused() {
    use slh_dsa::{Sha2_128s, SigningKey, VerifyingKey};
    let key = SigningKey::<Sha2_128s>::slh_keygen_internal(&[1; 16], &[2; 16], &[3; 16]);
    let public: &VerifyingKey<Sha2_128s> = key.as_ref();
    let public = hex::encode(public.to_bytes());
    let sign = |context: &[u8]| {
        key.try_sign_with_context(b"file", context, None)
            .unwrap()
            .to_vec()
    };
    assert!(sc_release::verify(&public, b"file", &sign(sc_release::CONTEXT)).is_ok());
    assert!(sc_release::verify(&public, b"file", &sign(b"")).is_err());
    assert!(sc_release::verify(&public, b"file", &sign(b"scarecrow/tx/v1")).is_err());
}

#[test]
fn a_key_written_in_windows_powershell_is_read() {
    // `echo <key> > scarecrow-release.pub`, as the download page says, writes
    // UTF-16 with a byte order mark in Windows PowerShell 5.1, and UTF-8 with
    // one after `Out-File -Encoding utf8`. Both end lines with CR LF.
    let dir = temp("powershell");
    let created = run(
        &dir,
        "the release passphrase",
        &["create-key", "secret.key", "release.pub"],
    );
    assert!(created.status.success());
    std::fs::write(dir.join("SHA256SUMS"), "aa  scarecrowd\n").unwrap();
    let signed = run(
        &dir,
        "the release passphrase",
        &["sign", "secret.key", "SHA256SUMS"],
    );
    assert!(signed.status.success());
    let key = std::fs::read_to_string(dir.join("release.pub")).unwrap();
    let line = format!("{}\r\n", key.trim());

    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend(line.encode_utf16().flat_map(u16::to_le_bytes));
    let mut utf16_big = vec![0xfe, 0xff];
    utf16_big.extend(line.encode_utf16().flat_map(u16::to_be_bytes));
    let mut utf8 = vec![0xef, 0xbb, 0xbf];
    utf8.extend(line.as_bytes());
    for (name, bytes) in [
        ("utf16.pub", utf16),
        ("utf16-big.pub", utf16_big),
        ("utf8.pub", utf8),
        ("crlf.pub", line.into_bytes()),
    ] {
        std::fs::write(dir.join(name), bytes).unwrap();
        let output = run(&dir, "", &["verify", name, "SHA256SUMS"]);
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout), "Good signature.\n");
    }

    // A key in UTF-16 without its mark, or cut short, is still refused.
    let bare: Vec<u8> = key
        .trim()
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(dir.join("bare.pub"), bare).unwrap();
    assert!(
        !run(&dir, "", &["verify", "bare.pub", "SHA256SUMS"])
            .status
            .success()
    );
    std::fs::write(dir.join("odd.pub"), [0xff, 0xfe, b'f']).unwrap();
    assert!(
        !run(&dir, "", &["verify", "odd.pub", "SHA256SUMS"])
            .status
            .success()
    );
    std::fs::remove_dir_all(dir).unwrap();
}
