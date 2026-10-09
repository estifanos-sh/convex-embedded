use super::scoped;
use crate::store::{ResultEntry, StorageError};

scoped! { Results }

impl Results<'_> {
    pub fn read(&self, key: &str) -> Result<Option<ResultEntry>, StorageError> {
        self.store.read(|txn| txn.result_read(key))
    }

    /// Retains `entry` as a page carrying it would, without the page: the testkit's seed.
    #[cfg(feature = "testkit")]
    pub fn write(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.result_write(entry)))
    }

    pub fn delete(&self, key: &str) -> Result<(), StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.result_delete(key)))
    }
}
