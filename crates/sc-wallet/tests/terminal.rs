//! `scarecrow-cli` on a terminal: a pseudo-terminal made by `script`, from
//! util-linux, with its echo on, as a user's terminal has.

#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A phrase from BIP39's vectors.
const PHRASE: &str = "hamster diagram private dutch cause delay private meat slide toddler razor \
                      book happy fancy gospel tennis maple dilemma loan word shrug inflict delay \
                      length";

/// Waits up to `seconds` for `done`.
fn wait_for(seconds: u64, what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(seconds),
            "timed out waiting: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The audit's case (gaps F13): `restore` read the 24 words with the
/// terminal's echo on, so they stood in full on the screen and in its
/// scrollback, which the guide tells users never to let happen. Now a
/// phrase typed on a terminal is not shown, as a passphrase is not; one
/// piped in by a script is read as before (DECISIONS.md, Q160).
#[test]
fn restore_on_a_terminal_does_not_show_the_phrase() {
    let dir = std::env::temp_dir().join(format!("scarecrow-test-tty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let wallet = dir.join("wallet.dat");
    let command = format!(
        "{} --wallet {} restore",
        env!("CARGO_BIN_EXE_scarecrow-cli"),
        wallet.display()
    );
    let mut child = Command::new("script")
        .args([
            "--quiet",
            "--echo",
            "always",
            "--command",
            &command,
            "/dev/null",
        ])
        .env("SCARECROW_PASSPHRASE", "test passphrase")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("util-linux's script runs");
    let screen = Arc::new(Mutex::new(Vec::new()));
    let mut output = child.stdout.take().unwrap();
    let shown = screen.clone();
    let reader = std::thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        while let Ok(count) = output.read(&mut buffer) {
            if count == 0 {
                break;
            }
            shown.lock().unwrap().extend_from_slice(&buffer[..count]);
        }
    });
    let text = || String::from_utf8_lossy(&screen.lock().unwrap()).into_owned();
    wait_for(20, "the prompt", || text().contains("Recovery phrase: "));
    // The prompt comes before the echo is turned off.
    std::thread::sleep(Duration::from_millis(500));
    let mut input = child.stdin.take().unwrap();
    input.write_all(format!("{PHRASE}\n").as_bytes()).unwrap();
    input.flush().unwrap();
    wait_for(20, "the wallet", || {
        child.try_wait().unwrap().is_some() && wallet.exists()
    });
    drop(input);
    reader.join().unwrap();
    let screen = text();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!screen.contains("hamster diagram"), "{screen}");
    assert!(screen.contains("Recovery phrase: "), "{screen}");
}
