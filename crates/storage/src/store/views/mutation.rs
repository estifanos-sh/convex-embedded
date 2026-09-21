use super::Scope;
use super::{scoped, subviews};
use crate::sql;
use crate::store::{
    text_value, MutationCall, MutationRecord, MutationStatus, OriginKind, StorageError, Value,
};

scoped! { Mutation, Cache }

subviews!(Mutation { cache: Cache });

impl Mutation<'_> {
    pub fn write(&self, call: &MutationCall) -> Result<MutationRecord, StorageError> {
        self.scope.run(|txn| {
            if let Some(record) = txn.mutation_record(&call.mutation_id)? {
                txn.store().clear_absent_mutation(&call.mutation_id);
                txn.ensure_mutation_call_matches(call)?;
                return Ok(record);
            }
            txn.store().clear_absent_mutation(&call.mutation_id);
            txn.atomic(|| {
                txn.driver.execute(
                    sql::ledger::WRITE_MUTATION,
                    vec![
                        text_value(txn.identity_key),
                        text_value(&call.mutation_id),
                        text_value(&call.name),
                        text_value(&call.args),
                        text_value(MutationStatus::Accepted.as_str().to_owned()),
                    ],
                )?;
                txn.origin_mutation_write(call, MutationStatus::Accepted, None, None, None)?;
                Ok(MutationRecord {
                    commit_seq: None,
                    error: None,
                    mutation_id: call.mutation_id.clone(),
                    result: None,
                    status: MutationStatus::Accepted,
                })
            })
        })
    }

    pub fn fail(&self, mutation_id: &str, error: &str) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            if let Some((name, args)) = txn.store().take_absent_mutation_call_for_fail(mutation_id)
            {
                return txn.atomic(|| {
                    txn.driver.execute(
                        sql::ledger::WRITE_FAILED_MUTATION,
                        vec![
                            text_value(txn.identity_key),
                            text_value(mutation_id),
                            text_value(name),
                            text_value(args),
                            text_value(MutationStatus::Failed.as_str().to_owned()),
                            Value::Null,
                            text_value(error),
                            Value::Null,
                        ],
                    )?;
                    txn.origin_delete(OriginKind::Mutation, mutation_id.as_bytes())
                });
            }
            txn.store().clear_absent_mutation(mutation_id);
            txn.atomic(|| {
                txn.driver.execute(
                    sql::ledger::FAIL_MUTATION,
                    vec![
                        text_value(MutationStatus::Failed.as_str().to_owned()),
                        text_value(error),
                        text_value(txn.identity_key),
                        text_value(mutation_id),
                        text_value(MutationStatus::Committed.as_str().to_owned()),
                    ],
                )?;
                txn.origin_delete(OriginKind::Mutation, mutation_id.as_bytes())
            })
        })
    }
}

impl Cache<'_> {
    pub fn read(&self, call: &MutationCall) -> Result<MutationRecord, StorageError> {
        self.scope.run(|txn| {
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
        self.scope.run(|txn| {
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
