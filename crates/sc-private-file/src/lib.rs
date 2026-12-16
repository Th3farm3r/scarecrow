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

#![forbid(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io;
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

/// Creates a new, empty file that only its owner can read or write, and opens
/// it for writing. Fails if something with that name exists.
#[cfg(windows)]
pub fn create(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_permissions::constants::{SeObjectType, SecurityInformation};
    use windows_permissions::utilities::current_process_sid;
    use windows_permissions::wrappers::SetSecurityInfo;
    use windows_permissions::{LocalBox, SecurityDescriptor};

    /// Windows' `GENERIC_WRITE`, and `WRITE_DAC`: the right to change the list.
    const WRITE_AND_RESTRICT: u32 = 0x4000_0000 | 0x0004_0000;

    // With a share mode of 0, no one else can open the file while this handle
    // is open, so no one has it open from before the list is in place.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(WRITE_AND_RESTRICT)
        .share_mode(0)
        .open(path)?;

    // D: the list. P: protected, so the folder's entries are not added to it.
    // A: allow. FA: full control of the file.
    let only_the_user: LocalBox<SecurityDescriptor> =
        format!("D:P(A;;FA;;;{})", *current_process_sid()?).parse()?;
    let restricted = SetSecurityInfo(
        &mut file,
        SeObjectType::SE_FILE_OBJECT,
        SecurityInformation::Dacl | SecurityInformation::ProtectedDacl,
        None,
        None,
        only_the_user.dacl(),
        None,
    );
    if let Err(error) = restricted {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(file)
}
