//! The encrypted key file.

use sc_wallet::keyfile::{KeyFileError, WalletContents, load, open, save, seal_with};
use sc_wallet::phrase::Entropy;

/// Small Argon2 settings, so the tests run fast. The defaults are tested
/// once.
fn sealed(passphrase: &str) -> (WalletContents, Vec<u8>) {
    let contents = WalletContents {
        entropy: Entropy::from_bytes([9; 32]),
        addresses: 3,
    };
    let bytes = seal_with(&contents, passphrase, 64, 1, 1).unwrap();
    (contents, bytes)
}

#[test]
fn a_sealed_wallet_opens_with_its_passphrase() {
    let (contents, bytes) = sealed("correct horse");
    let opened = open(&bytes, "correct horse").unwrap();
    assert_eq!(opened.entropy.as_bytes(), contents.entropy.as_bytes());
    assert_eq!(opened.addresses, 3);
}

#[test]
fn the_default_settings_work() {
    let contents = WalletContents {
        entropy: Entropy::from_bytes([1; 32]),
        addresses: 1,
    };
    let bytes = sc_wallet::keyfile::seal(&contents, "p").unwrap();
    assert_eq!(open(&bytes, "p").unwrap().entropy.as_bytes(), &[1; 32]);
}

#[test]
fn the_entropy_is_not_in_the_file() {
    let (_, bytes) = sealed("p");
    assert!(!bytes.windows(32).any(|window| window == [9; 32]));
}

#[test]
fn a_wrong_passphrase_does_not_open_it() {
    let (_, bytes) = sealed("correct horse");
    assert!(matches!(
        open(&bytes, "wrong horse"),
        Err(KeyFileError::WrongPassphrase)
    ));
}

#[test]
fn any_changed_byte_stops_it_opening() {
    let (_, bytes) = sealed("p");
    for position in 0..bytes.len() {
        let mut changed = bytes.clone();
        changed[position] ^= 0x01;
        assert!(open(&changed, "p").is_err(), "byte {position}");
    }
}

#[test]
fn a_file_that_asks_for_too_much_memory_is_refused_before_argon2_runs() {
    let (_, mut bytes) = sealed("p");
    // The memory setting follows the 8-byte magic and the format byte.
    bytes[9..13].copy_from_slice(&u32::MAX.to_le_bytes());
    let started = std::time::Instant::now();
    assert!(matches!(open(&bytes, "p"), Err(KeyFileError::BadSettings)));
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
}

#[test]
fn other_files_are_not_taken_for_key_files() {
    assert!(matches!(
        open(b"hello", "p"),
        Err(KeyFileError::NotAKeyFile)
    ));
}

#[test]
fn a_new_wallet_never_replaces_a_file() {
    let dir = std::env::temp_dir().join(format!("scarecrow-test-keyfile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("wallet.dat");
    let (_, bytes) = sealed("p");
    save(&path, &bytes, false).unwrap();
    assert!(matches!(
        save(&path, &bytes, false),
        Err(KeyFileError::AlreadyExists)
    ));
    // An update replaces it.
    save(&path, &bytes, true).unwrap();
    assert_eq!(load(&path, "p").unwrap().addresses, 3);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
