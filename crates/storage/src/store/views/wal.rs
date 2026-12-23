use super::scoped;
use crate::store::StorageError;

scoped! { Wal }

impl Wal<'_> {
    pub fn fence_write(&self) -> Result<(), StorageError> {
        self.store.read(|txn| txn.driver.wal_fence_write())
    }

    /// docs/spec/storage/durability.md, Asked
    pub fn fences(&self) -> Result<u64, StorageError> {
        self.store.read(|txn| Ok(txn.driver.fences()))
    }

    /// docs/spec/storage/durability.md, Asked
    pub fn begun(&self) -> Result<u64, StorageError> {
        self.store.read(|txn| Ok(txn.driver.begun()))
    }

    /// docs/spec/storage/durability.md, Sent
    pub fn committed(&self) -> Result<i64, StorageError> {
        self.store.read(|txn| match txn.store().commit_seq.read() {
            Some(last) => Ok(last),
            None => txn.commit_seq_high(),
        })
    }

    /// docs/spec/storage/durability.md, Asked
    pub fn fence_ask(&self) -> Result<(), StorageError> {
        self.store.read(|txn| txn.driver.fence_ask())
    }

    /// docs/spec/storage/durability.md, Asked, Marker
    pub fn fence_after(&self) -> Result<u64, StorageError> {
        self.store.read(|txn| {
            txn.driver.fence_ask()?;
            Ok(txn.driver.begun() + 1)
        })
    }
}
