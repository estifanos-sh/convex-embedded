use super::{
    AuthoritativeRow, DeleteIn, DocWrite, EmbeddedStore, FxHashSet, IdMapping, IdMappingContent,
    RemoteMember, RemoteSettlementOutcome, RemoteSettlementWrite, StorageError, TableDef, Txn,
    WriteBatch,
};
use crate::keyspace::remote::Watermark;

use value::Value;

mod adopt;
mod doc;
mod membership;
mod page;
mod queued;
mod settle;
mod settled;

/// What the retained result owning a subscription still discloses: the rows it keeps, the rows
/// its previous version disclosed and this one no longer does, and its key.
#[derive(Default)]
pub(super) struct ResultDisclosure<'a> {
    pub(super) retained: FxHashSet<RemoteMember>,
    pub(super) released: FxHashSet<RemoteMember>,
    pub(super) replacing: &'a [String],
}

/// What the result parts a page write lands and drops disclose: the stored parts they replace,
/// the rows the new parts keep, and the rows only the replaced ones named.
pub(super) struct PartsDisclosure {
    replacing: Vec<String>,
    retained: FxHashSet<RemoteMember>,
    released: FxHashSet<RemoteMember>,
}

/// What an applied settlement writes, borrowed from its outcome.
#[derive(Clone, Copy)]
pub(super) struct Applied<'a> {
    ids: &'a [crate::types::RemoteIdMapping],
    dropped: &'a [crate::types::RemoteRowTarget],
    schedules: &'a [crate::types::RemoteScheduleMapping],
    projections: &'a [AuthoritativeRow],
    revisions: &'a [crate::types::RemoteRevisionMapping],
}

/// The `ConvexError` data a rejected record carries, as the deployment disclosed it: what a
/// Convex client reads as `error.data`.
fn rejected_data(rows: Option<&crate::types::SettledRows>) -> Option<&Value> {
    match rows {
        Some(crate::types::SettledRows::Refused { data, .. }) => data.as_ref(),
        _ => None,
    }
}

impl EmbeddedStore {
    pub(super) fn validate_remote_push_settlement(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<(), StorageError> {
        if settlement.mutation_id.is_empty() || settlement.expected_commit_seq < 0 {
            return Err(StorageError::Unsatisfiable(
                "remote push settlement requires a mutation ID and commit sequence".to_owned(),
            ));
        }
        match &settlement.outcome {
            RemoteSettlementOutcome::Applied {
                ids,
                dropped,
                schedules,
                projections,
                ..
            } => {
                for target in dropped {
                    self.replicated_def(&target.table)?;
                }
                self.validate_remote_push_applied(ids, schedules, projections)?;
            }
            RemoteSettlementOutcome::Rejected {
                schedules,
                targets,
                projections,
                ..
            } => self.validate_remote_push_rejected(schedules, targets, projections)?,
        }
        Ok(())
    }

    pub(super) fn validate_remote_push_applied(
        &self,
        ids: &[crate::types::RemoteIdMapping],
        schedules: &[crate::types::RemoteScheduleMapping],
        projections: &[AuthoritativeRow],
    ) -> Result<(), StorageError> {
        let mut local_ids = FxHashSet::default();
        let mut server_ids = FxHashSet::default();
        for mapping in ids {
            self.replicated_def(&mapping.table)?;
            if mapping.local_document_id.is_empty()
                || mapping.server_document_id.is_empty()
                || !local_ids.insert((mapping.table.as_str(), mapping.local_document_id.as_str()))
                || !server_ids.insert((mapping.table.as_str(), mapping.server_document_id.as_str()))
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push settlement contains an invalid or duplicate ID mapping".to_owned(),
                ));
            }
        }
        Self::validate_remote_schedule_mappings(schedules)?;
        for projection in projections {
            self.replicated_def(&projection.table)?;
        }
        Ok(())
    }

    pub(super) fn validate_remote_schedule_mappings(
        schedules: &[crate::types::RemoteScheduleMapping],
    ) -> Result<(), StorageError> {
        let mut local_ids = FxHashSet::default();
        let mut server_ids = FxHashSet::default();
        for mapping in schedules {
            if mapping.local_id.is_empty()
                || mapping.server_id.is_empty()
                || !local_ids.insert(mapping.local_id.as_str())
                || !server_ids.insert(mapping.server_id.as_str())
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push settlement contains an invalid or duplicate schedule mapping"
                        .to_owned(),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn validate_remote_push_rejected(
        &self,
        schedules: &[String],
        targets: &[crate::types::RemoteRowTarget],
        projections: &[AuthoritativeRow],
    ) -> Result<(), StorageError> {
        let mut schedule_ids = FxHashSet::default();
        for job_id in schedules {
            if job_id.is_empty() || !schedule_ids.insert(job_id.as_str()) {
                return Err(StorageError::Unsatisfiable(
                    "remote push rejection contains an invalid or duplicate schedule".to_owned(),
                ));
            }
        }
        let mut row_ids = FxHashSet::default();
        for target in targets {
            self.replicated_def(&target.table)?;
            if target.local_document_id.is_empty()
                || !row_ids.insert((target.table.as_str(), target.local_document_id.as_str()))
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push rejection contains an invalid or duplicate row".to_owned(),
                ));
            }
        }
        for projection in projections {
            self.replicated_def(&projection.table)?;
        }
        Ok(())
    }

    pub(super) fn observe_authoritative_clocks(&self, records: &[AuthoritativeRow]) {
        self.observe_clock(Self::authoritative_clock(records));
    }

    /// The latest deployment time among `records`.
    pub(super) fn authoritative_clock(records: &[AuthoritativeRow]) -> Option<i64> {
        records
            .iter()
            .filter_map(|record| record.logical_clock)
            .max()
    }

    pub(super) fn observe_clock(&self, value: Option<i64>) {
        if let Some(value) = value {
            self.clock.lock().observe(crate::clock::creation(value));
        }
    }
}

// Adopting one authoritative row writes its projection and mapping when the server has a row,
// its deletion when the server has none, and drops the stale local rows either way.
pub(super) fn adopt_batch(
    table: &TableDef,
    record: &AuthoritativeRow,
    row: Option<Value>,
    local_id: &str,
    stale_document_ids: &FxHashSet<String>,
) -> Result<WriteBatch<'static>, StorageError> {
    let delete = |id: &str| DeleteIn {
        id: id.to_owned(),
        table: record.table.clone(),
    };
    let mapping = |mapping: IdMappingContent| IdMapping {
        created_time: record.received_time,
        local_id: local_id.to_owned(),
        mapping,
        table: record.table.clone(),
        updated_time: record.received_time,
    };
    Ok(match row {
        Some(row) => WriteBatch {
            doc_writes: vec![DocWrite::listed(
                table,
                local_id,
                match row {
                    Value::Object(fields) => fields,
                    _ => {
                        return Err(StorageError::Unsatisfiable(
                            "a remote projection is not an object".to_owned(),
                        ));
                    }
                },
                record.received_time,
            )],
            id_mappings: vec![mapping(IdMappingContent::Mapped {
                convex_id: record.server_document_id.clone(),
            })],
            deletes: stale_document_ids.iter().map(|id| delete(id)).collect(),
            ..WriteBatch::default()
        },
        None => WriteBatch {
            id_mappings: vec![mapping(IdMappingContent::Deleted {
                convex_id: Some(record.server_document_id.clone()),
            })],
            deletes: std::iter::once(local_id)
                .chain(stale_document_ids.iter().map(String::as_str))
                .collect::<FxHashSet<_>>()
                .into_iter()
                .map(delete)
                .collect(),
            ..WriteBatch::default()
        },
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Deletion {
    None,
    Pending,
    Settled,
}

/// What a membership write changed: the projections it deleted, and the members that entered
/// and left.
pub(super) struct Membered {
    pub(super) deleted: usize,
    pub(super) entered: Vec<RemoteMember>,
    pub(super) exited: Vec<RemoteMember>,
}

impl Txn<'_> {}

#[must_use]
pub(super) fn remote_doc_id_encode(table: &str, server_document_id: &str) -> String {
    let mut hash = value::Hasher::new(value::Domain::PROJECTION_LOCAL_ID);
    hash.bytes(table.as_bytes())
        .bytes(server_document_id.as_bytes());
    let mut bits = [0; 16];
    bits.copy_from_slice(&hash.finish()[..16]);
    value::Minted { table, bits }.text()
}

impl Txn<'_> {
    /// Writes a queued push's watermark; its envelope is its origin record's.
    pub(super) fn watermark_write(
        &self,
        watermark: &str,
        commit_seq: i64,
        updated_time: i64,
    ) -> Result<(), StorageError> {
        self.watermark_write_for_identity(
            &self.identity_key.read(),
            watermark,
            commit_seq,
            updated_time,
        )
    }

    #[inline(never)]
    pub(super) fn watermark_write_for_identity(
        &self,
        identity: &str,
        watermark: &str,
        commit_seq: i64,
        updated_time: i64,
    ) -> Result<(), StorageError> {
        let row = Watermark {
            commit_seq,
            queued: true,
            updated_time,
        };
        self.driver
            .keys(&mut |keys| keys.remote_write(identity, watermark, &row))
    }

    #[inline(never)]
    pub(super) fn watermark_read(
        &self,
        watermark: &str,
    ) -> Result<Option<Watermark>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.remote_read(&identity, watermark))
    }

    pub(super) fn watermark_delete(&self, watermark: &str) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.remote_delete(&identity, watermark))
    }
}

/// docs/spec/mutations/admission.yaml, Asked: a record in a neighbour's custody is answered by its
/// seed alone, so a rewrite of it would settle what the deployment never ran.
#[cold]
#[optimize(size)]
#[inline(never)]
fn handed() -> StorageError {
    StorageError::Invariant("a record a neighbour holds in custody is rewritten".to_owned())
}
