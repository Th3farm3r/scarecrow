//! Whether this machine has the memory to mine.

use sysinfo::{MemoryRefreshKind, System};

/// The memory a miner needs, in bytes: 2,080 MiB for the dataset, 256 MiB for
/// the cache it is built from, and 64 MiB for the threads' scratchpads and
/// compiled programs.
pub const MINING_MEMORY: u64 = 2_400 * 1024 * 1024;

/// The memory that programs can still take without swapping, in bytes, or
/// `None` if the system does not say.
fn available_memory() -> Option<u64> {
    let mut system = System::new().ok()?;
    system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
    if system.total_memory() == 0 {
        return None;
    }
    Some(system.available_memory())
}

/// Whether a miner fits in the memory that is free now, or `None` if the
/// system does not say.
pub fn enough_to_mine() -> Option<bool> {
    available_memory().map(|available| available >= MINING_MEMORY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_machine_reports_its_memory() {
        let available = available_memory().expect("the system says how much memory is free");
        // Between 16 MiB and 1 PiB: the unit is bytes.
        assert!(
            (16 * 1024 * 1024..1 << 50).contains(&available),
            "{available}"
        );
        assert!(enough_to_mine().is_some());
    }
}
