use crate::keyspace::ledger::{MutationRow, Outcome};
use super::{scoped, subviews};
use crate::sql;
use crate::store::{
    text_value, Disposition, MutationCall, MutationRecord, MutationStatus, OriginKind,
    StorageError, Value, REMOTE_PUSH_ENVELOPE_PREFIX,
};

scoped! { Mutation, Cache }

subviews!(Mutation { cache: Cache });

impl Mutation<'_> {
    pub fn fail(&self, mutation_id: &str, error: &str) -> Result<(), StorageError> {
        self.store.read(|txn| {
            if let Some((name, args)) = txn.store().take_absent_mutation_call_for_fail(mutation_id)
            {
                return txn.atomic(|| {
                    let identity = txn.identity_key.read();
                    txn.driver.keys(|keys| {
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
                txn.driver.keys(|keys| {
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
                            commit_seq: Some(None),
                        },
                    )
                })?;
                txn.origin_delete(OriginKind::Mutation, mutation_id.as_bytes())
            })
        })
    }
}

impl Mutation<'_> {
    pub fn disposition(&self, mutation_id: &str) -> Result<Disposition, StorageError> {
        self.store.read(|txn| {
            let envelope = txn
                .driver
                .run_row(
                    sql::replication::READ_REMOTE_PUSH_ENVELOPE,
                    vec![
                        text_value(txn.identity_key),
                        text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}")),
                    ],
                    |row| Ok((row.int(0)?, row.optional_text(1)?)),
                )?
                .map(|(commit_seq, stored)| {
                    let stored = stored.ok_or_else(|| {
                        StorageError::IncompatibleStore(format!(
                            "push envelope {mutation_id} has no payload"
                        ))
                    })?;
                    let replay_id = serde_json::from_str::<serde_json::Value>(
                        &txn.hydrate_push_envelope(&stored)?,
                    )
                    .ok()
                    .and_then(|value| value.get("replayId")?.as_str().map(str::to_owned))
                    .unwrap_or_else(|| mutation_id.to_owned());
                    Ok::<_, StorageError>((commit_seq, replay_id))
                })
                .transpose()?;
            let record = txn.mutation_record(mutation_id)?;
            Ok(match (record, envelope) {
                (None, None) => Disposition::Absent,
                (Some(record), None) => match record.status {
                    MutationStatus::Accepted => Disposition::Absent,
                    MutationStatus::Failed => Disposition::Failed {
                        error: record.error.unwrap_or_default(),
                    },
                    MutationStatus::Committed => Disposition::Committed {
                        commit_seq: committed_seq(&record)?,
                        result: record.result,
                    },
                    MutationStatus::Rejected => Disposition::Rejected {
                        commit_seq: committed_seq(&record)?,
                        error: record.error.unwrap_or_default(),
                    },
                },
                (record, Some((commit_seq, replay_id))) => {
                    if record.is_some_and(|record| {
                        record.status != MutationStatus::Committed
                            || record.commit_seq != Some(commit_seq)
                    }) {
                        return Err(StorageError::IncompatibleStore(format!(
                            "queued push envelope {mutation_id} disagrees with its mutation record"
                        )));
                    }
                    Disposition::Queued {
                        commit_seq,
                        replay_id,
                    }
                }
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

fn committed_seq(record: &MutationRecord) -> Result<i64, StorageError> {
    record.commit_seq.ok_or_else(|| {
        StorageError::IncompatibleStore(format!(
            "committed mutation {} has no commit sequence",
            record.mutation_id
        ))
    })
}
