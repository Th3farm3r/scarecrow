//! The files it creates, as the operating system sees them.

#[path = "../../../testing/private_file.rs"]
mod private_file;

use std::io::Write;

use private_file::assert_private;

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "scarecrow-test-private-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_new_file_belongs_to_its_owner_alone_and_stays_so_under_a_new_name() {
    let dir = temp("create");
    let path = dir.join("new");
    let mut file = sc_private_file::create(&path).unwrap();
    file.write_all(b"secret").unwrap();
    file.sync_all().unwrap();
    drop(file);
    assert_private(&path);

    // The key file and the token are written under another name first, and
    // take the place of an older file.
    let renamed = dir.join("renamed");
    std::fs::write(&renamed, "old").unwrap();
    std::fs::rename(&path, &renamed).unwrap();
    assert_private(&renamed);
    assert_eq!(std::fs::read(&renamed).unwrap(), b"secret");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_existing_file_is_never_taken_over() {
    let dir = temp("existing");
    let path = dir.join("file");
    std::fs::write(&path, "old").unwrap();
    let error = sc_private_file::create(&path).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&path).unwrap(), b"old");
    std::fs::remove_dir_all(dir).unwrap();
}
