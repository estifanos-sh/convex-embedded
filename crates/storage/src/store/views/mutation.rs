use super::{scoped, subviews};
use crate::store::StorageError;

scoped! { Mutation, Receipt }

subviews!(Mutation { receipt: Receipt });

impl Receipt<'_> {
    /// Deletes the receipts whose answers `owner` acknowledged.
    pub fn delete(&self, owner: &str, mutation_ids: &[String]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver
                    .keys(&mut |keys| keys.mutation_delete(&identity, owner, mutation_ids))
            })
        })
    }

    /// Deletes every receipt of a worker that ended, which can replay none of them.
    pub fn clear(&self, owner: &str) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver
                    .keys(&mut |keys| keys.mutation_owner_clear(&identity, owner))
            })
        })
    }

    /// Every worker a receipt is kept for.
    pub fn owners(&self) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.mutation_owners_read(&identity))
        })
    }
}
