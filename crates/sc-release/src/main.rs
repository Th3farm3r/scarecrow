//! `scarecrow-release`: signs and verifies the checksums of a release.
//!
//! ```text
//! scarecrow-release create-key <secret key file> <public key file>
//! scarecrow-release sign <secret key file> <file>
//! scarecrow-release verify <public key file> <file> [<signature file>]
//! ```
//!
//! `sign` writes the signature to the file's name with `.sig` added, which
//! is where `verify` looks for it. The passphrase of the secret key is asked
//! for on the terminal, or read from `SCARECROW_PASSPHRASE`.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use sc_release::{ReleaseKey, verify};
use sc_wallet::keyfile;
use sc_wallet::passphrase::{new_passphrase, passphrase};

const USAGE: &str = "usage:
  scarecrow-release create-key <secret key file> <public key file>
  scarecrow-release sign <secret key file> <file>
  scarecrow-release verify <public key file> <file> [<signature file>]";

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}

fn signature_path(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".sig");
    PathBuf::from(name)
}

fn create_key(secret: &Path, public: &Path) -> Result<(), String> {
    for path in [secret, public] {
        if path.exists() {
            return Err(format!("{} exists; it is not replaced", path.display()));
        }
    }
    let passphrase = new_passphrase()?;
    let key = ReleaseKey::generate();
    let sealed = key.seal(&passphrase).map_err(|error| error.to_string())?;
    keyfile::save(secret, &sealed, false).map_err(|error| error.to_string())?;
    std::fs::write(public, format!("{}\n", key.public_key()))
        .map_err(|error| format!("{}: {error}", public.display()))?;
    println!("Public key: {}", key.public_key());
    println!(
        "Keep {} and its passphrase safe, with a copy offline.",
        secret.display()
    );
    println!("Without both, no later release can be signed with this key.");
    Ok(())
}

fn sign(secret: &Path, file: &Path) -> Result<(), String> {
    let message = read(file)?;
    let sealed = read(secret)?;
    let key = ReleaseKey::open(&sealed, &passphrase("Passphrase: ")?).map_err(|e| e.to_string())?;
    let signature = key.sign(&message).map_err(|error| error.to_string())?;
    let path = signature_path(file);
    std::fs::write(&path, signature).map_err(|error| format!("{}: {error}", path.display()))?;
    println!("Signed. The signature is in {}", path.display());
    Ok(())
}

/// The public key file's text. Windows PowerShell 5.1 writes `echo … > file`
/// in UTF-16 with a byte order mark, and some editors put a mark before UTF-8:
/// both are read too.
fn key_text(bytes: Vec<u8>) -> Result<String, String> {
    let not_text = || "the public key is not text".to_string();
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let (pairs, odd) = rest.as_chunks::<2>();
        if !odd.is_empty() {
            return Err(not_text());
        }
        let units: Vec<u16> = pairs.iter().map(|pair| unit(*pair)).collect();
        String::from_utf16(&units).map_err(|_| not_text())
    };
    match bytes.as_slice() {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8(rest.to_vec()).map_err(|_| not_text()),
        _ => String::from_utf8(bytes).map_err(|_| not_text()),
    }
}

fn check(public: &Path, file: &Path, signature: &Path) -> Result<(), String> {
    let key = key_text(read(public)?)?;
    verify(&key, &read(file)?, &read(signature)?).map_err(|error| error.to_string())?;
    println!("Good signature.");
    Ok(())
}

fn run(args: &[String]) -> Result<(), String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["create-key", secret, public] => create_key(Path::new(secret), Path::new(public)),
        ["sign", secret, file] => sign(Path::new(secret), Path::new(file)),
        ["verify", public, file] => {
            let file = Path::new(file);
            check(Path::new(public), file, &signature_path(file))
        }
        ["verify", public, file, signature] => {
            check(Path::new(public), Path::new(file), Path::new(signature))
        }
        _ => Err(USAGE.to_string()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            // A double click shows the help in a window that stays open.
            sc_private_file::hold_a_lone_console();
            ExitCode::FAILURE
        }
    }
}
