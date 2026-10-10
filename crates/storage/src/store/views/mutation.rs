use super::{scoped, subviews};
use crate::keyspace::ledger::MutationRow;
use crate::store::{MutationCall, MutationRecord, MutationStatus, StorageError};

scoped! { Mutation, Cache, Receipt }

subviews!(Mutation {
    cache: Cache,
    receipt: Receipt
});

impl Mutation<'_> {
    /// Records a failed handler's error for the worker its call was accepted for, which a replay
    /// of the id answers until that worker acknowledges it.
    pub fn fail(&self, mutation_id: &str, error: &str) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let Some(owner) = txn.store().clear_absent_mutation(mutation_id) else {
                return Ok(());
            };
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver.keys(&mut |keys| {
                    keys.mutation_insert(
                        &identity,
                        mutation_id,
                        &MutationRow {
                            owner: &owner,
                            status: MutationStatus::Failed,
                            result: None,
                            error: Some(error),
                            data: None,
                        },
                    )
                })
            })
        })
    }
}

impl Cache<'_> {
    /// The receipt a replay of `call` answers, or the call accepted for `owner`.
    pub fn read(&self, call: &MutationCall, owner: &str) -> Result<MutationRecord, StorageError> {
        self.store.read(|txn| {
            if let Some(record) = txn.mutation_record(&call.mutation_id)? {
                txn.store().clear_absent_mutation(&call.mutation_id);
                return Ok(record);
            }
            txn.store().remember_absent_mutation(call, owner)?;
            Ok(MutationRecord {
                data: None,
                error: None,
                mutation_id: call.mutation_id.clone(),
                result: None,
                status: MutationStatus::Accepted,
            })
        })
    }
}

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
