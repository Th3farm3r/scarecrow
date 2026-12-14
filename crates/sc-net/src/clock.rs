//! The node's clock.
//!
//! Consensus reads a clock in one place only: the rule that a share may be
//! at most 60 seconds ahead of it. The network also uses it for bans and
//! budgets. The node never sets its clock from peers.

use std::time::{SystemTime, UNIX_EPOCH};

/// A source of the time, in whole seconds since the Unix epoch.
pub trait Clock: Send + Sync {
    /// The time now.
    fn now(&self) -> u64;
}

/// The machine's clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0)
    }
}
