use super::{scoped, subviews};
use crate::keyspace::ledger::MutationRow;
use crate::store::StorageError;
use crate::types::MutationStatus;

scoped! { Mutation, Receipt }

subviews!(Mutation { receipt: Receipt });

impl Receipt<'_> {
    /// The request id the deployment's mutation `mutation_id` was sent under, when a receipt
    /// records it: a replay of it goes again under that id.
    pub fn sent(&self, mutation_id: &str) -> Result<Option<u32>, StorageError> {
        self.store.read(|txn| {
            Ok(txn
                .mutation_record(mutation_id)?
                .filter(|record| record.status == MutationStatus::Sent)
                .and_then(|record| match record.result {
                    Some(value::Value::Int64(request)) => u32::try_from(request).ok(),
                    _ => None,
                }))
        })
    }

    /// Records, for `owner` that may replay it, that the deployment's mutation `mutation_id` was
    /// sent under `request`. Kept until `owner` acknowledges its answer or ends, as every receipt.
    pub fn send(&self, owner: &str, mutation_id: &str, request: u32) -> Result<(), StorageError> {
        let request = value::Value::Int64(i64::from(request));
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver.keys(&mut |keys| {
                    keys.mutation_insert(
                        &identity,
                        mutation_id,
                        &MutationRow {
                            owner,
                            status: MutationStatus::Sent,
                            result: Some(&request),
                            error: None,
                            data: None,
                        },
                    )
                })
            })
        })
    }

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

    /// Deletes every receipt of `owner` but those of `kept`, which is sorted: a worker that ended keeps none, and
    /// one that attaches to a new term keeps only the answers it still awaits.
    pub fn keep(&self, owner: &str, kept: &[&str]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver
                    .keys(&mut |keys| keys.mutation_owner_keep(&identity, owner, kept))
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
