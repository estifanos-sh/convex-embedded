use super::{
    AuthoritativeRow, DeleteIn, DocWrite, EmbeddedStore, FxHashMap, FxHashSet, IdMap,
    IdMappingContent, RemoteMember, RemoteSettlementOutcome, RemoteSettlementWrite, RowHead,
    StorageError, TableDef, Txn, WriteBatch,
};

use value::Value;

mod adopt;
mod doc;
mod membership;
mod page;
mod queued;
mod settle;
mod settled;

#[derive(Default)]
pub(super) struct ResultDisclosure<'a> {
    pub(super) retained: FxHashSet<RemoteMember>,
    pub(super) released: FxHashSet<RemoteMember>,
    pub(super) replacing: &'a [String],
}

pub(super) struct PartsDisclosure {
    replacing: Vec<String>,
    retained: FxHashSet<RemoteMember>,
    released: FxHashSet<RemoteMember>,
}

#[derive(Clone, Copy)]
pub(super) struct Applied<'a> {
    ids: &'a [crate::types::RemoteIdMap],
    dropped: &'a [crate::types::RemoteRowTarget<'a>],
    schedules: &'a [crate::types::RemoteScheduleMap],
    projections: &'a [AuthoritativeRow],
    revisions: &'a [crate::types::RemoteRevisionMap],
}

fn rejected_data(rows: Option<&crate::types::SettledRows>) -> Option<&Value> {
    match rows {
        Some(crate::types::SettledRows::Refused { data, .. }) => data.as_deref(),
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
                    self.replicated_def(target.table)?;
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
        ids: &[crate::types::RemoteIdMap],
        schedules: &[crate::types::RemoteScheduleMap],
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
        schedules: &[crate::types::RemoteScheduleMap],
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
            self.replicated_def(target.table)?;
            if target.local_document_id.is_empty()
                || !row_ids.insert((target.table, &*target.local_document_id))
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

pub(super) fn adopt_batch(
    table: &TableDef,
    record: &AuthoritativeRow,
    row: Option<value::Shared>,
    local_id: &str,
    stale_document_ids: &FxHashSet<String>,
    filed: bool,
) -> Result<WriteBatch<'static>, StorageError> {
    let delete = |id: &str| DeleteIn {
        id: id.to_owned(),
        table: record.table.clone(),
    };
    let mapping = |mapping: IdMappingContent| IdMap {
        created_time: record.received_time,
        local_id: local_id.to_owned(),
        mapping,
        table: record.table.clone(),
        updated_time: record.received_time,
    };
    Ok(match row {
        Some(row) => WriteBatch {
            doc_writes: vec![DocWrite::encoded(
                table,
                local_id,
                std::borrow::Cow::Borrowed(row.bytes()),
                record.received_time,
            )?],
            id_mappings: if filed {
                Vec::new()
            } else {
                vec![mapping(IdMappingContent::Mapped {
                    convex_id: record.server_document_id.clone(),
                })]
            },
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

/// docs/spec/storage/ids.md, First; docs/spec/principles.yaml, Cost
#[derive(Default)]
pub(super) struct Found {
    pub(super) mapping: Option<IdMap>,
    pub(super) head: Option<RowHead>,
}

/// docs/spec/sync/pages.yaml, Unchanged, Echo
pub(super) enum Stood {
    Kept(RowHead),
    Landed { head: RowHead, first: bool },
    Edited { head: RowHead, first: bool },
}

impl Stood {
    pub(super) const fn head(&self) -> &RowHead {
        match self {
            Self::Kept(head) | Self::Landed { head, .. } | Self::Edited { head, .. } => head,
        }
    }

    /// docs/spec/storage/ids.md, Unnamed
    pub(super) const fn first(&self) -> Option<&RowHead> {
        match self {
            Self::Landed { head, first: true } | Self::Edited { head, first: true } => Some(head),
            Self::Kept(_) | Self::Landed { .. } | Self::Edited { .. } => None,
        }
    }
}

/// docs/spec/storage/ids.md, First
pub(super) type Located = rustc_hash::FxHashMap<RemoteMember, Stood>;

/// docs/spec/storage/ids.md, Cost: the rows one landing resolved, by table and hosted id; a row
/// it names nowhere is one it never resolved.
#[derive(Default)]
pub(super) struct Ids(FxHashMap<String, FxHashMap<String, Filing>>);

/// docs/spec/storage/ids.md, Cost
pub(super) enum Filing {
    Local(String),
    Unmapped,
}

impl Ids {
    pub(super) fn get(&self, table: &str, hosted: &str) -> Option<&Filing> {
        self.0.get(table)?.get(hosted)
    }

    pub(super) fn file(&mut self, table: &str, hosted: &str, filing: Filing) {
        let filed = match self.0.get_mut(table) {
            Some(filed) => filed,
            None => self.0.entry(table.to_owned()).or_default(),
        };
        filed.insert(hosted.to_owned(), filing);
    }
}

impl Filing {
    pub(super) fn local(&self) -> Option<&str> {
        match self {
            Self::Local(local) => Some(local),
            Self::Unmapped => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Deletion {
    None,
    Unsettled,
    Settled,
}

pub(super) struct Membered {
    pub(super) deleted: usize,
    pub(super) entered: Vec<RemoteMember>,
    pub(super) exited: Vec<RemoteMember>,
    pub(super) unlisted: Vec<String>,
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
    #[inline(never)]
    pub(super) fn header_write(
        &self,
        identity: &str,
        commit_seq: i64,
        mutation_id: &str,
        (updated_time, counter): (i64, u64),
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            keys.remote_write(identity, commit_seq, mutation_id, (updated_time, counter))
        })?;
        self.driver.queued_note(commit_seq);
        Ok(())
    }

    pub(super) fn header_delete(&self, commit_seq: i64) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.remote_delete(&identity, commit_seq))
    }
}
