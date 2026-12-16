//! Checks that only the owner of a file can read it, for tests only. Test
//! code includes this file by path.

use std::path::Path;

/// Panics unless the file's mode is 0600.
#[cfg(unix)]
pub fn assert_private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// Panics unless the file's access control list has one entry, for the user
/// who runs the test. Windows' own `icacls` reads the list, so the check does
/// not rest on the library that wrote it.
#[cfg(windows)]
pub fn assert_private(path: &Path) {
    let run = |program: &str, argument: &std::ffi::OsStr| {
        let output = std::process::Command::new(program)
            .arg(argument)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout).to_lowercase()
    };
    let user = run("whoami", "/user".as_ref());
    let user = user.lines().last().unwrap();
    let user = user.rsplit_once(' ').unwrap().0.trim();
    // One line for each entry, such as `C:\file MACHINE\user:(F)`.
    let list = run("icacls", path.as_os_str());
    let entries: Vec<&str> = list.lines().filter(|line| line.contains(":(")).collect();
    assert_eq!(entries.len(), 1, "{list}");
    assert!(entries[0].ends_with(&format!("{user}:(f)")), "{list}");
}
