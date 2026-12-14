//! Runs the RandomX self-test and reports the result through the exit code.
//!
//! `ci/check-randomx.sh` runs this on the real build, where it must pass, and
//! on a build with a wrong salt, where it must fail.

use std::process::ExitCode;

fn main() -> ExitCode {
    match sc_pow::self_test() {
        Ok(()) => {
            println!("RandomX self-test passed.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
