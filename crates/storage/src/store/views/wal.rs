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
}
