//! Creates files that only their owner can read or write: the wallet's key
//! file and the node's RPC token.
//!
//! On Unix the file has mode 0600. On Windows it has an access control list
//! with one entry, which gives the user who runs the program full control, and
//! takes nothing from the folder it is in. As root can on Unix, a Windows
//! administrator can still take the file over.
//!
//! The file is private from the moment it exists, or before anything can be
//! written to it.
//!
//! The crate holds the workspace's calls to Windows, and so also
//! [`alone_in_console`], which the programs ask before they end, and
//! [`lower_thread_priority`], which the node's extra checkers use.

#![deny(unsafe_code)]

// Windows' own functions can only be called from `unsafe` code. This module
// holds all of it.
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

#[cfg(windows)]
pub use windows::{alone_in_console, create, lower_thread_priority};

// Linux's call to lower one thread's priority is `unsafe` too, and stays here.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod linux;

#[cfg(target_os = "linux")]
pub use linux::lower_thread_priority;

/// Makes the calling thread give way to the other programs of the computer.
/// macOS and the other Unixes have no such thing for a single thread, so it
/// changes nothing there.
#[cfg(all(unix, not(target_os = "linux")))]
pub fn lower_thread_priority() {}

/// Whether this program is alone in a console that Windows opened for it, as
/// when it is started with a double click. Such a console closes as soon as
/// the program ends, with whatever it said. Never on Unix.
#[cfg(unix)]
pub fn alone_in_console() -> bool {
    false
}

/// What a terminal program says before it ends in a console of its own.
/// Two lines, so that a narrow window never breaks the address.
pub const TERMINAL_ONLY: &str = "This program runs in a terminal.\nThe wallet with a window is a \
                                 separate download: donotbuystraw.com/docs/download.";

/// Before a terminal program ends with help or an error: if it is alone in
/// its console, says [`TERMINAL_ONLY`] and waits for Enter, so that the
/// window does not vanish before it is read.
pub fn hold_a_lone_console() {
    if alone_in_console() {
        eprintln!();
        eprintln!("{TERMINAL_ONLY}");
        eprintln!("Press Enter to close this window.");
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }
}

#[cfg(unix)]
use std::fs::{File, OpenOptions};
#[cfg(unix)]
use std::io;
#[cfg(unix)]
use std::path::Path;

/// Creates a new, empty file that only its owner can read or write, and opens
/// it for writing. Fails if something with that name exists.
#[cfg(unix)]
pub fn create(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}
