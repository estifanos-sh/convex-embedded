use super::scoped;
use crate::store::StorageError;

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

    /// Folds the log and runs every merge that calls for, as one store job.
    pub fn write(&self) -> Result<(), StorageError> {
        self.store.read(|txn| txn.driver.checkpoint())
    }
}
