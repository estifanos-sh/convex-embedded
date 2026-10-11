use super::scoped;
use crate::store::StorageError;

scoped! { Wal }

impl Wal<'_> {
    /// Syncs every commit the store has returned; an in-memory store's sync does nothing.
    pub fn fence_write(&self) -> Result<(), StorageError> {
        self.store.read(|txn| txn.driver.wal_fence_write())
    }
}
