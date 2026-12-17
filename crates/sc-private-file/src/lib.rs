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

#![deny(unsafe_code)]

// Windows' own functions can only be called from `unsafe` code. This module
// holds all of it.
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

#[cfg(windows)]
pub use windows::create;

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
