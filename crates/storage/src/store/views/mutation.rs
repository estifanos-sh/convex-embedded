use super::{scoped, subviews};
use crate::keyspace::ledger::{MutationRow, Outcome, Seq};
use crate::store::{MutationCall, MutationRecord, MutationStatus, OriginKind, StorageError};

scoped! { Mutation, Cache }

subviews!(Mutation { cache: Cache });

impl Mutation<'_> {
    pub fn fail(&self, mutation_id: &str, error: &str) -> Result<(), StorageError> {
        self.store.read(|txn| {
            if let Some((name, args)) = txn.store().take_absent_mutation_call_for_fail(mutation_id)
            {
                return txn.atomic(|| {
                    let identity = txn.identity_key.read();
                    txn.driver.keys(&mut |keys| {
                        keys.mutation_insert(
                            &identity,
                            mutation_id,
                            &MutationRow {
                                name: &name,
                                args: &args,
                                status: MutationStatus::Failed,
                                result: None,
                                error: Some(error),
                                commit_seq: None,
                            },
                        )
                    })?;
                    txn.origin_delete(OriginKind::Mutation, mutation_id.as_bytes())
                });
            }
            txn.store().clear_absent_mutation(mutation_id);
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver.keys(&mut |keys| {
                    keys.mutation_settle(
                        &identity,
                        mutation_id,
                        &|status| {
                            !matches!(status, MutationStatus::Committed | MutationStatus::Rejected)
                        },
                        &Outcome {
                            status: MutationStatus::Failed,
                            result: None,
                            error: Some(error),
                            commit_seq: Seq::Write(None),
                        },
                    )
                })?;
                txn.origin_delete(OriginKind::Mutation, mutation_id.as_bytes())
            })
        })
    }
}

impl Cache<'_> {
    pub fn read(&self, call: &MutationCall) -> Result<MutationRecord, StorageError> {
        self.store.read(|txn| {
            if let Some(record) = txn.mutation_record(&call.mutation_id)? {
                txn.store().clear_absent_mutation(&call.mutation_id);
                txn.ensure_mutation_call_matches(call)?;
                return Ok(record);
            }
            txn.store().remember_absent_mutation(call)?;
            Ok(MutationRecord {
                commit_seq: None,
                error: None,
                mutation_id: call.mutation_id.clone(),
                result: None,
                status: MutationStatus::Accepted,
            })
        })
    }

    pub fn write(&self, call: &MutationCall) -> Result<MutationRecord, StorageError> {
        self.store.read(|txn| {
            txn.store().remember_absent_mutation(call)?;
            Ok(MutationRecord {
                commit_seq: None,
                error: None,
                mutation_id: call.mutation_id.clone(),
                result: None,
                status: MutationStatus::Accepted,
            })
        })
    }
}
