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
        if memory(path) {
            return Ok(None);
        }
        let file = owner_file(path_key)?;
        locked(&file)?;
        Self::taken(file).map(Some)
    }

    pub(super) fn try_take(path: &str, path_key: &str) -> Result<Option<Self>, StorageError> {
        if memory(path) {
            return Ok(None);
        }
        let file = owner_file(path_key)?;
        file.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => held(),
            TryLockError::Error(error) => StorageError::Owner(error),
        })?;
        Self::taken(file).map(Some)
    }

    fn taken(file: File) -> Result<Self, StorageError> {
        let lease = Self {
            file,
            taken: AtomicU64::new(0),
        };
        lease.advance()?;
        Ok(lease)
    }

    /// docs/spec/storage/owner.yaml, Suspended
    pub(super) fn suspend(&self) -> Result<(), StorageError> {
        self.file.unlock().map_err(StorageError::Owner)
    }

    pub(super) fn resume(&self) -> Result<bool, StorageError> {
        locked(&self.file)?;
        let taken = self.taken.load(Ordering::Acquire);
        Ok(self.advance()? == taken)
    }

    fn advance(&self) -> Result<u64, StorageError> {
        let mut bytes = [0; 8];
        let read = self
            .file
            .read_at(&mut bytes, 0)
            .map_err(StorageError::Owner)?;
        let found = if read == bytes.len() {
            u64::from_le_bytes(bytes)
        } else {
            0
        };
        let next = found.wrapping_add(1);
        self.file
            .write_all_at(&next.to_le_bytes(), 0)
            .map_err(StorageError::Owner)?;
        self.taken.store(next, Ordering::Release);
        Ok(found)
    }
}

fn memory(path: &str) -> bool {
    path == ":memory:" || path.starts_with("file::memory:")
}

fn owner_file(path_key: &str) -> Result<File, StorageError> {
    let owner_extension = Path::new(path_key).extension().map_or_else(
        || "owner".to_owned(),
        |extension| format!("{}.owner", extension.to_string_lossy()),
    );
    Ok(OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(Path::new(path_key).with_extension(owner_extension))?)
}

fn locked(file: &File) -> Result<(), StorageError> {
    loop {
        match file.lock() {
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            locked => return locked.map_err(StorageError::Owner),
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn held() -> StorageError {
    StorageError::Owner(std::io::Error::new(
        ErrorKind::WouldBlock,
        "another open store holds the path",
    ))
}
