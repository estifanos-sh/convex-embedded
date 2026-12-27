//! docs/spec/storage/owner.yaml, Lease

use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use super::StorageError;

pub(super) struct OwnerLease {
    file: File,
    taken: AtomicU64,
}

impl OwnerLease {
    pub(super) fn take(path: &str, path_key: &str) -> Result<Option<Self>, StorageError> {
        Self::open(path, path_key, &locked)
    }

    pub(super) fn try_take(path: &str, path_key: &str) -> Result<Option<Self>, StorageError> {
        Self::open(path, path_key, &|file| {
            file.try_lock().map_err(|error| match error {
                TryLockError::WouldBlock => held(),
                TryLockError::Error(error) => error.into(),
            })
        })
    }

    fn open(
        path: &str,
        path_key: &str,
        lock: &dyn Fn(&File) -> Result<(), StorageError>,
    ) -> Result<Option<Self>, StorageError> {
        if path == ":memory:" || path.starts_with("file::memory:") {
            return Ok(None);
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(Path::new(path_key).with_added_extension("owner"))?;
        lock(&file)?;
        let lease = Self {
            file,
            taken: AtomicU64::new(0),
        };
        lease.advance()?;
        Ok(Some(lease))
    }

    /// docs/spec/storage/owner.yaml, Suspended
    pub(super) fn suspend(&self) -> Result<(), StorageError> {
        self.file.unlock().map_err(StorageError::from)
    }

    pub(super) fn resume(&self) -> Result<bool, StorageError> {
        locked(&self.file)?;
        let taken = self.taken.load(Ordering::Acquire);
        Ok(self.advance()? == taken)
    }

    fn advance(&self) -> Result<u64, StorageError> {
        let mut bytes = [0; 8];
        let read = self.file.read_at(&mut bytes, 0)?;
        let found = if read == bytes.len() {
            u64::from_le_bytes(bytes)
        } else {
            0
        };
        let next = found.wrapping_add(1);
        self.file.write_all_at(&next.to_le_bytes(), 0)?;
        self.taken.store(next, Ordering::Release);
        Ok(found)
    }
}

fn locked(file: &File) -> Result<(), StorageError> {
    loop {
        match file.lock() {
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            locked => return locked.map_err(StorageError::from),
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn held() -> StorageError {
    StorageError::from(std::io::Error::new(
        ErrorKind::WouldBlock,
        "another open store holds the path",
    ))
}
