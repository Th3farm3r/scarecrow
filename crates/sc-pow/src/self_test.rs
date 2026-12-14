//! The check a node runs at startup: one hash against a known answer.
//!
//! The salt is compiled into the RandomX library. A library built with any
//! other salt computes different hashes, and a node that used it would split
//! from the network without any error. This check makes such a build refuse
//! to run.

use std::fmt;
use std::sync::Arc;

use crate::randomx::{Cache, HASH_LEN, LightVm, RandomxError};

/// The key of the self-test.
pub const SELF_TEST_KEY: &[u8] = b"scarecrow self-test key";

/// The input of the self-test.
pub const SELF_TEST_INPUT: &[u8] = b"scarecrow self-test input";

/// The RandomX v1.2.3 hash of [`SELF_TEST_INPUT`] under [`SELF_TEST_KEY`] with
/// the salt `ScarecrowTestRX`.
///
/// It was computed by `tests/vectors/randomx_vectors.cpp`, a C++ program that
/// calls the library directly and shares no code with this binding. It is the
/// first line of `tests/vectors/randomx_scarecrow.txt`.
pub const SELF_TEST_HASH: [u8; HASH_LEN] = [
    0x97, 0xeb, 0x3b, 0x71, 0x53, 0x0e, 0xb9, 0xdd, 0x3b, 0x64, 0x49, 0xc7, 0x26, 0x5e, 0x39, 0xb8,
    0x1d, 0x52, 0x35, 0xd6, 0x27, 0xfd, 0x9a, 0x58, 0xe0, 0xc7, 0x65, 0x7e, 0x00, 0x31, 0xd7, 0x5f,
];

/// Why the self-test failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelfTestError {
    /// The library could not be set up.
    Randomx(RandomxError),
    /// The library computed a hash other than the known answer. It was built
    /// with the wrong salt or is otherwise not the pinned RandomX.
    WrongHash {
        /// The hash this build computed.
        computed: [u8; HASH_LEN],
    },
}

impl fmt::Display for SelfTestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SelfTestError::Randomx(error) => write!(f, "RandomX self-test could not run: {error}"),
            SelfTestError::WrongHash { .. } => write!(
                f,
                "RandomX self-test failed: this build computes the wrong hash. \
                 It was not built with the Scarecrow salt and must not be used."
            ),
        }
    }
}

impl std::error::Error for SelfTestError {}

/// Hashes the self-test input and compares the result with the known answer.
///
/// A node calls this before it does anything else, and does not start if it
/// fails. It takes about half a second.
pub fn self_test() -> Result<(), SelfTestError> {
    let cache = Cache::new(SELF_TEST_KEY).map_err(SelfTestError::Randomx)?;
    let mut machine = LightVm::new(Arc::new(cache)).map_err(SelfTestError::Randomx)?;
    check_known_hash(machine.hash(SELF_TEST_INPUT))
}

/// Compares a computed self-test hash with the known answer.
pub fn check_known_hash(computed: [u8; HASH_LEN]) -> Result<(), SelfTestError> {
    if computed != SELF_TEST_HASH {
        return Err(SelfTestError::WrongHash { computed });
    }
    Ok(())
}
