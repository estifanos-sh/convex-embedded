use crate::keyspace::ledger::MutationRow;
use crate::store::StorageError;
use crate::store::receivers::{scoped, subviews};
use crate::types::{MutationRecord, MutationStatus};

scoped! { Mutation, Receipt }

subviews!(Mutation { receipt: Receipt });

impl Receipt<'_> {
    pub fn read(
        &self,
        owner: &str,
        mutation_id: &str,
    ) -> Result<Option<MutationRecord>, StorageError> {
        self.store
            .read(|txn| txn.mutation_record(owner, mutation_id))
    }

    /// docs/spec/runtime/tabs.yaml, Hosted
    pub fn send(&self, owner: &str, mutation_id: &str) -> Result<(), StorageError> {
        self.write(
            owner,
            mutation_id,
            &MutationRow {
                status: MutationStatus::Sent,
                result: None,
                error: None,
            },
        )
    }

    pub fn answer(
        &self,
        owner: &str,
        mutation_id: &str,
        answer: Result<&value::Value, &str>,
    ) -> Result<(), StorageError> {
        self.write(
            owner,
            mutation_id,
            &match answer {
                Ok(result) => MutationRow {
                    status: MutationStatus::Committed,
                    result: Some(result),
                    error: None,
                },
                Err(error) => MutationRow {
                    status: MutationStatus::Failed,
                    result: None,
                    error: Some(error),
                },
            },
        )
    }

    fn write(
        &self,
        owner: &str,
        mutation_id: &str,
        row: &MutationRow<'_>,
    ) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                txn.receipts_drain()?;
                let selector = &txn.store().selector_key;
                txn.driver
                    .keys(&mut |keys| keys.mutation_write(selector, owner, mutation_id, row))
            })?;
            txn.store().acks.lock().clear();
            Ok(())
        })
    }

    /// docs/spec/runtime/tabs.yaml, Receipt
    pub fn ack(&self, owner: &str, mutation_ids: &[String]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.store().acks.lock().extend(
                mutation_ids
                    .iter()
                    .map(|mutation_id| (owner.to_owned(), mutation_id.clone())),
            );
            Ok(())
        })
    }

    pub fn flush(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            if txn.store().acks.lock().is_empty() {
                return Ok(());
            }
            txn.atomic(|| txn.receipts_drain())?;
            txn.store().acks.lock().clear();
            Ok(())
        })
    }

    /// docs/spec/runtime/tabs.yaml, Receipt
    pub fn keep(&self, owner: &str, mutation_ids: &[String]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let selector = &txn.store().selector_key;
                txn.driver
                    .keys(&mut |keys| keys.mutation_owner_keep(selector, owner, mutation_ids))
            })
        })
    }

    pub fn clear(&self, owner: &str) -> Result<(), StorageError> {
        self.keep(owner, &[])
    }

    pub fn owners(&self) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| {
            let selector = &txn.store().selector_key;
            txn.driver
                .keys(&mut |keys| keys.mutation_owners_read(selector))
        })
    }
}
