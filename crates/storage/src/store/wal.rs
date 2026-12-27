use crate::store::StorageError;
use crate::store::receivers::{Lifecycle, Stepped};
use crate::surface::Fences;

impl Lifecycle<'_, Stepped> {
    pub fn fence_write(&self) -> Result<(), StorageError> {
        self.store.read(|txn| txn.driver.wal_fence_write())
    }

    /// docs/spec/storage/durability.md, Asked, Sent
    pub fn fences(&self) -> Result<Fences, StorageError> {
        self.store.read(|txn| {
            Ok(Fences {
                begun: txn.driver.begun(),
                done: txn.driver.fences(),
                committed: match txn.store().commit_seq.read() {
                    Some(last) => last,
                    None => txn.commit_seq_high()?,
                },
            })
        })
    }

    /// docs/spec/storage/durability.md, Asked, Marker
    pub fn fence_after(&self) -> Result<u64, StorageError> {
        self.store.read(|txn| {
            txn.driver.fence_ask()?;
            Ok(txn.driver.begun() + 1)
        })
    }
}
