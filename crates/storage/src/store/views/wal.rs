use super::scoped;
use crate::store::{Ordering, StorageError};

scoped! { Wal }

impl Wal<'_> {
    pub fn fence_write(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            if txn.store().path_key.starts_with(":memory:") {
                return Err(StorageError::Unsatisfiable(
                    "temporary in-memory storage cannot provide a durability fence".into(),
                ));
            }
            txn.driver.wal_fence_write()
        })
    }

    pub fn write(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.driver.wal_write()?;
            txn.store()
                .wal_checkpoint_due
                .store(false, Ordering::Release);
            Ok(())
        })
    }

    /// Whether the last commit left the WAL past [`crate::WAL_CHECKPOINT_FRAMES`]. Lock-free, so a
    /// host whose commit fast path returns only a sequence can still read the store's demand.
    #[must_use]
    pub fn checkpoint_due(&self) -> bool {
        self.store
            .read(|txn| txn.store().wal_checkpoint_due.load(Ordering::Acquire))
    }
}
