//! Builds the RandomX library with the Scarecrow Argon salt.
//!
//! RandomX fixes its salt at compile time, in `src/configuration.h`. This
//! script copies the pinned source to the build directory, replaces the one
//! salt line, and builds the copy. If the upstream line is not found exactly
//! once, the build fails: a library with the wrong salt must never be linked.
//!
//! Nothing else in RandomX's configuration is changed.

use std::path::{Path, PathBuf};
use std::{env, fs};

use sc_primitives::constants::RANDOMX_ARGON_SALT;

/// The salt line of RandomX v1.2.3, exactly as upstream wrote it.
const UPSTREAM_SALT_LINE: &str = "#define RANDOMX_ARGON_SALT         \"RandomX\\x03\"";

/// A build made with this variable set to `1` gets a salt that is wrong on
/// purpose. It exists for one check in `ci/check-randomx.sh`, which proves
/// that the startup self-test refuses such a build. It cannot set any other
/// salt, and a node built this way does not start.
const WRONG_SALT_VARIABLE: &str = "SC_POW_WRONG_SALT_FOR_SELF_TEST";

/// The salt used when [`WRONG_SALT_VARIABLE`] is set.
const WRONG_SALT: &str = "WrongSaltForTest";

fn main() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("set by cargo"));
    let upstream = manifest_dir.join("vendor").join("RandomX");
    let configuration = upstream.join("src").join("configuration.h");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=vendor/RandomX/CMakeLists.txt");
    println!("cargo:rerun-if-changed=vendor/RandomX/src");
    println!("cargo:rerun-if-changed=vendor/RandomX/vcxproj/h2inc.ps1");
    println!("cargo:rerun-if-env-changed={WRONG_SALT_VARIABLE}");

    assert!(
        configuration.is_file(),
        "the RandomX source is missing: run `git submodule update --init`"
    );

    let salt = match env::var(WRONG_SALT_VARIABLE).as_deref() {
        Ok("1") => {
            println!(
                "cargo:warning=RandomX is being built with a wrong salt on purpose. This build fails its self-test."
            );
            WRONG_SALT
        }
        Ok(other) => panic!("{WRONG_SALT_VARIABLE} may only be set to 1, not {other:?}"),
        Err(_) => RANDOMX_ARGON_SALT,
    };

    // Work on a copy, so the pinned source stays exactly as upstream wrote it.
    let patched = out_dir.join("randomx-source");
    if patched.exists() {
        fs::remove_dir_all(&patched).expect("remove the old patched copy");
    }
    fs::create_dir_all(&patched).expect("create the patched copy");
    fs::copy(
        upstream.join("CMakeLists.txt"),
        patched.join("CMakeLists.txt"),
    )
    .expect("copy CMakeLists.txt");
    copy_tree(&upstream.join("src"), &patched.join("src"));
    // The script that gives Visual Studio's assembler the same constants.
    let for_assembler = Path::new("vcxproj").join("h2inc.ps1");
    fs::create_dir_all(patched.join("vcxproj")).expect("create a directory");
    fs::copy(upstream.join(&for_assembler), patched.join(&for_assembler)).expect("copy h2inc.ps1");

    patch_salt(&patched.join("src").join("configuration.h"), salt);

    // RandomX is always built optimized, whatever the Rust profile: a debug
    // build of it is far too slow to verify shares. `ARCH=default` keeps the
    // binary portable, where `native` would tie it to the build machine's CPU.
    let build = cmake::Config::new(&patched)
        .profile("Release")
        .define("ARCH", "default")
        .build_target("randomx")
        .build();

    // Visual Studio's build files put the library in a folder named after the
    // profile. It also names the C++ library to link by itself, and other
    // compilers do not.
    let target = |name: &str| env::var(name).expect("set by cargo");
    let msvc = target("CARGO_CFG_TARGET_ENV") == "msvc";
    let library = build.join("build").join(if msvc { "Release" } else { "" });
    println!("cargo:rustc-link-search=native={}", library.display());
    println!("cargo:rustc-link-lib=static=randomx");
    if msvc {
        // `SeLockMemoryPrivilege`, which RandomX asks for large pages.
        println!("cargo:rustc-link-lib=dylib=advapi32");
    } else if target("CARGO_CFG_TARGET_OS") == "macos" {
        println!("cargo:rustc-link-lib=dylib=c++");
    } else {
        println!("cargo:rustc-link-lib=dylib=stdc++");
    }
}

/// Replaces the salt line, and fails unless exactly one line was replaced and
/// the new salt is one RandomX accepts.
fn patch_salt(configuration: &Path, salt: &str) {
    assert!(
        salt.len() >= 8,
        "RandomX needs a salt of at least 8 characters"
    );
    assert!(
        salt.bytes().all(|byte| byte.is_ascii_alphanumeric()),
        "the salt must be plain letters and digits, so it needs no escaping in C"
    );

    let original = fs::read_to_string(configuration).expect("read configuration.h");
    let found = original.matches(UPSTREAM_SALT_LINE).count();
    assert!(
        found == 1,
        "expected the upstream salt line exactly once in configuration.h, found it {found} times. \
         The RandomX source is not the pinned v1.2.3."
    );

    let new_line = format!("#define RANDOMX_ARGON_SALT         \"{salt}\"");
    let patched = original.replace(UPSTREAM_SALT_LINE, &new_line);
    assert!(
        patched.matches("#define RANDOMX_ARGON_SALT").count() == 1
            && patched.matches(&new_line).count() == 1,
        "the salt line was not replaced cleanly"
    );
    assert!(
        original.lines().count() == patched.lines().count(),
        "patching the salt changed the number of lines"
    );
    fs::write(configuration, patched).expect("write configuration.h");
}

/// Copies a directory and everything under it.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create a directory");
    let mut entries: Vec<_> = fs::read_dir(from)
        .expect("read a directory")
        .map(|entry| entry.expect("read a directory entry"))
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let target = to.join(entry.file_name());
        if entry.file_type().expect("read a file type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy a file");
        }
    }
}
