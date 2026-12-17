//! A disk in memory for the node's database, to cut the power of.

use std::sync::{Arc, Mutex};

use redb::{BackendError, StorageBackend};

/// A disk that loses power. Writes reach it for certain only with the next
/// flush.
#[derive(Clone, Debug, Default)]
pub struct Disk(Arc<Mutex<DiskContents>>);

#[derive(Debug, Default)]
pub struct DiskContents {
    /// What the program reads back.
    seen: Vec<u8>,
    /// What was there at the last flush.
    flushed: Vec<u8>,
    /// The writes since, in order.
    since: Vec<(usize, Vec<u8>)>,
    flushes: u32,
}

impl Disk {
    /// The disk after a power cut: what was flushed, and of every write since
    /// only those that `kept` picks, since a disk writes in any order.
    pub fn after_a_power_cut(&self, mut kept: impl FnMut() -> bool) -> Disk {
        let contents = self.0.lock().unwrap();
        let mut left = contents.flushed.clone();
        for (offset, data) in &contents.since {
            if kept() {
                let end = offset + data.len();
                left.resize(left.len().max(end), 0);
                left[*offset..end].copy_from_slice(data);
            }
        }
        // The file's new length is kept or lost like a write.
        if kept() {
            left.resize(left.len().max(contents.seen.len()), 0);
        }
        Disk(Arc::new(Mutex::new(DiskContents {
            seen: left.clone(),
            flushed: left,
            ..DiskContents::default()
        })))
    }

    /// What is on it.
    #[allow(dead_code)]
    pub fn contents(&self) -> Vec<u8> {
        self.0.lock().unwrap().seen.clone()
    }

    /// How often it was flushed.
    #[allow(dead_code)]
    pub fn flushes(&self) -> u32 {
        self.0.lock().unwrap().flushes
    }
}

impl StorageBackend for Disk {
    fn len(&self) -> Result<u64, BackendError> {
        Ok(self.0.lock().unwrap().seen.len() as u64)
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
        let offset = offset as usize;
        out.copy_from_slice(&self.0.lock().unwrap().seen[offset..offset + out.len()]);
        Ok(())
    }

    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        self.0.lock().unwrap().seen.resize(len as usize, 0);
        Ok(())
    }

    fn sync_data(&self) -> Result<(), BackendError> {
        let mut contents = self.0.lock().unwrap();
        contents.flushed = contents.seen.clone();
        contents.since.clear();
        contents.flushes += 1;
        Ok(())
    }

    fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
        let mut contents = self.0.lock().unwrap();
        let offset = offset as usize;
        contents.seen[offset..offset + data.len()].copy_from_slice(data);
        contents.since.push((offset, data.to_vec()));
        Ok(())
    }
}
