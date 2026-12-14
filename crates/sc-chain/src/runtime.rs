//! The host's view of a runtime.

use sc_runtime::{RuntimeOutput, TransferInput};

/// Something that decides what a transfer does.
///
/// The host trusts nothing a runtime returns. Every output goes through
/// [`crate::checked_output`] before any balance changes.
pub trait Runtime {
    /// Returns the balance changes of a transfer, or a rejection.
    fn apply_transfer(&self, input: &TransferInput<'_>) -> RuntimeOutput;
}

/// The runtime compiled into the node: the `sc-runtime` crate, called
/// directly. In phase 2 a WASM runtime loaded from the chain takes its place.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeRuntime;

impl Runtime for NativeRuntime {
    fn apply_transfer(&self, input: &TransferInput<'_>) -> RuntimeOutput {
        sc_runtime::apply_transfer(input)
    }
}
