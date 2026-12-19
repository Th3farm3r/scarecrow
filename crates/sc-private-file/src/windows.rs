//! The access control list of a private file on Windows, and whether a
//! program is alone in its console.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, GENERIC_WRITE};
use windows_sys::Win32::Security::Authorization::{SE_FILE_OBJECT, SetSecurityInfo};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, AddAccessAllowedAce, DACL_SECURITY_INFORMATION,
    GetTokenInformation, InitializeAcl, PROTECTED_DACL_SECURITY_INFORMATION, PSID,
    SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_ALL_ACCESS, WRITE_DAC};
use windows_sys::Win32::System::Console::GetConsoleProcessList;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Memory for a structure and the user's identifier after it. Its items are
/// as strictly aligned as anything Windows puts there.
type Buffer = [u64; 16];

/// The bytes of a [`Buffer`].
const BUFFER_LEN: u32 = size_of::<Buffer>() as u32;

// The longest identifier fits behind either structure.
const _: () = assert!(size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize <= 128);
const _: () = assert!(
    size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() + SECURITY_MAX_SID_SIZE as usize <= 128
);
const _: () = assert!(align_of::<TOKEN_USER>() <= 8 && align_of::<ACL>() <= 8);

/// Creates a new, empty file that only its owner can read or write, and opens
/// it for writing. Fails if something with that name exists.
pub fn create(path: &Path) -> io::Result<File> {
    // With a share mode of 0, no one else can open the file while this handle
    // is open, so no one has it open from before the list is in place.
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_WRITE | WRITE_DAC)
        .share_mode(0)
        .open(path)?;
    if let Err(error) = allow_only_the_user(&file) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(file)
}

/// What a Windows function that answers with a truth value said.
fn checked(answer: i32) -> io::Result<()> {
    if answer == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Gives the file a list with one entry: full control for the user who runs
/// the program.
fn allow_only_the_user(file: &File) -> io::Result<()> {
    let mut user: Buffer = [0; 16];
    read_the_user(&mut user)?;
    // SAFETY: `read_the_user` filled the buffer with a `TOKEN_USER`, for which
    // it is large enough and aligned.
    let sid: PSID = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };

    let mut memory: Buffer = [0; 16];
    let list = memory.as_mut_ptr().cast::<ACL>();
    // SAFETY: `list` points to `BUFFER_LEN` bytes of our own, aligned for an
    // `ACL`. Both functions write within the length they are given or find in
    // the list. `sid` points into `user`, which lives to the end of this
    // function and is not written to again.
    unsafe {
        checked(InitializeAcl(list, BUFFER_LEN, ACL_REVISION))?;
        checked(AddAccessAllowedAce(
            list,
            ACL_REVISION,
            FILE_ALL_ACCESS,
            sid,
        ))?;
    }

    // Protected: the folder's entries are not added to the list.
    let what = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
    // SAFETY: the handle is open while `file` is borrowed, and has the right
    // to change the list. `list` is a whole list that outlives the call. The
    // parts that are null are not named in `what`, so Windows ignores them.
    let answer = unsafe {
        SetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            what,
            null_mut(),
            null_mut(),
            list,
            null(),
        )
    };
    if answer != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(answer.cast_signed()));
    }
    Ok(())
}

/// Fills the buffer with the `TOKEN_USER` of the user who runs this program.
/// The pointer to the identifier in it points into the same buffer.
fn read_the_user(buffer: &mut Buffer) -> io::Result<()> {
    let mut token = null_mut();
    // SAFETY: the process's own pseudo handle is always valid, and `token` is
    // a place for one handle.
    checked(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) })?;
    // SAFETY: the call succeeded, so `token` is an open handle that nothing
    // else closes.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut written = 0;
    // SAFETY: the token is open, and Windows writes at most `BUFFER_LEN`
    // bytes, which the buffer has. If they are too few, it fails.
    checked(unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            BUFFER_LEN,
            &raw mut written,
        )
    })
}

/// Whether this process is the only one in its console: Windows opened the
/// console for it, as it does for a program started with a double click.
/// Started from a terminal, the terminal's own process shares the console.
pub fn alone_in_console() -> bool {
    let mut processes = [0u32; 2];
    // SAFETY: the list has room for two process IDs, and its length says so.
    // The call writes no more, and returns how many processes share the
    // console, or 0 if the process has no console.
    let count = unsafe { GetConsoleProcessList(processes.as_mut_ptr(), 2) };
    count == 1
}

/// Makes the calling thread give way to the other programs of the computer:
/// its priority becomes below normal. A failure leaves it as it was.
pub fn lower_thread_priority() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };
    // SAFETY: the pseudo handle of the calling thread needs no closing, and
    // the call changes only that thread's priority.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}
