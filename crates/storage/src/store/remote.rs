use super::{
    AuthoritativeApplyResult, AuthoritativeRow, CommitOptions, CommitResult, CommitSource,
    DeleteIn, DocWrite, EmbeddedStore, FxHashSet, IdMapping, IdMappingContent, Ident, OriginKind,
    ProjectionRemoteIdMapping, REMOTE_PUSH_ENVELOPE_PREFIX, RemoteMember, RemotePageWrite,
    RemotePageWriteResult, RemoteSettlementOutcome, RemoteSettlementWrite,
    RemoteSettlementWriteResult, ResultEntry, RowHead, StorageError, TableDef, Txn, WriteBatch,
    push_decode, push_encode,
};
use crate::keyspace::remote::Watermark;
use crate::push::{Image, Push};
use std::borrow::Cow;

use value::Value;

use crate::types::{HeldRow, Holding, Membership, RecordOrder, RowKey};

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

impl Txn<'_> {
    pub(super) fn write_projection_head(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
        existing: Option<&RowHead>,
        current_rev_id: String,
    ) -> Result<(), StorageError> {
        let head = Self::projection_head(record, local_id, existing, current_rev_id);
        self.remote_doc_write(&head)?;
        self.origin_remote_projection_write(&head, record.row.as_ref())
    }

    /// The projection head `record` leaves for the row `local_id`.
    pub(super) fn projection_head(
        record: &AuthoritativeRow,
        local_id: &str,
        existing: Option<&RowHead>,
        current_rev_id: String,
    ) -> RowHead {
        RowHead {
            current_rev_id,
            server_base: Some(record.plain_hash.clone()),
            local_document_id: local_id.to_owned(),
            held: true,
            server_document_id: record.server_document_id.clone(),
            table: record.table.clone(),
            updated_time: record.received_time,
            logical_clock: record.clock(existing),
        }
    }

    pub(super) fn write_push_envelope(
        &self,
        push: crate::types::CommitPush,
        mutation: &crate::types::CommitMutation,
        result: &CommitResult,
    ) -> Result<(), StorageError> {
        let crate::types::CommitPush {
            mutation_id,
            mut record,
            now_ms,
            author,
            ..
        } = push;
        if record.mutation_id != mutation_id {
            return Err(StorageError::Unsatisfiable(
                "push envelope mutation id does not match commit".to_owned(),
            ));
        }
        record.commit_seq = result.commit_seq;
        let mutation_id = mutation_id.as_str();
        if !self
            .driver
            .outbox_read(&mut |outbox| outbox.carrying(mutation_id))
        {
            self.driver.outbox_stage(self.carried(&record, mutation)?)?;
        }
        self.queued_hold(&mut record)?;
        record.mutation_id.clear();
        let encoded = push_encode(&record);
        drop(record);
        self.watermark_write(
            &format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}"),
            result.commit_seq,
            now_ms,
        )?;
        if let Some(author) = author {
            self.origin_record_put(
                mutation_id.as_bytes(),
                &crate::types::Origin::PushAuthor(author),
            )?;
        }
        let payload = crate::types::Origin::PushEnvelope(encoded).encode();
        self.origin_write(
            crate::types::OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            payload,
        )
    }

    /// The outbox's record of the queued `push`: the call as Convex receives it, the plain
    /// values its run left in each row it wrote, and the receipt its commit keeps, each id they
    /// name bound to the hosted id the store maps it to, so it reads the same once the store is
    /// gone; an id no hosted id maps yet is a row a write still queued inserts, which the outbox
    /// binds when that write settles. docs/spec/storage/outbox.md, Call
    pub(super) fn carried(
        &self,
        push: &Push,
        mutation: &crate::types::CommitMutation,
    ) -> Result<crate::outbox::Frame, StorageError> {
        let text = self.hosted_text(&push.args, push.args.size() + 256)?;
        let receipt = match mutation {
            crate::types::CommitMutation::Terminal {
                owner,
                mutation_id,
                result,
            } => Some(crate::outbox::Receipt {
                owner: owner.clone(),
                mutation: mutation_id.clone(),
                result: self.hosted_text(result, result.size())?,
            }),
            crate::types::CommitMutation::None => None,
        };
        let mut images = Vec::with_capacity(push.after_images.len());
        for image in &push.after_images {
            let (Image::Value { table, row_id, .. } | Image::Deleted { table, row_id }) = image;
            if table == super::revision::REVISIONS {
                continue;
            }
            let hosted = self
                .id_read(table, row_id)?
                .and_then(|mapping| mapping.convex_id().map(str::to_owned));
            let mut image = image.clone();
            match &mut image {
                Image::Value { row_id, value, .. } => {
                    self.hosted_bind(table, value)?;
                    if let Some(hosted) = hosted {
                        *row_id = hosted;
                    }
                }
                Image::Deleted { row_id, .. } => {
                    if let Some(hosted) = hosted {
                        *row_id = hosted;
                    }
                }
            }
            images.push(image);
        }
        Ok(crate::outbox::Frame::Call {
            id: push.mutation_id.clone(),
            identity: self.identity_key.read().as_ref().to_owned(),
            path: push.function_name.clone(),
            args: text,
            inserts: push
                .inserts
                .iter()
                .map(|insert| (insert.table.clone(), insert.local_id.clone()))
                .collect(),
            images,
            receipt,
        })
    }

    /// `value` as Convex JSON, each id it names that a hosted id maps written as that id.
    fn hosted_text(&self, value: &value::Value, capacity: usize) -> Result<String, StorageError> {
        let hosted = self.hosted_names(value)?;
        let mut text = String::with_capacity(capacity);
        if hosted.is_empty() {
            crate::json::write(value, &mut text);
        } else {
            let mut value = value.clone();
            value.rename(&|text| hosted.get(text).cloned());
            crate::json::write(&value, &mut text);
        }
        Ok(text)
    }

    /// Writes the queued `push` back under `mutation_id` as the store holds it.
    pub(super) fn queued_push_held_write(
        &self,
        mutation_id: &str,
        push: &Push,
    ) -> Result<(), StorageError> {
        if self.store().custody.lock().contains(&(push.counter + 1)) {
            return Err(handed());
        }
        let mut held = push.clone();
        held.mutation_id.clear();
        let payload = crate::types::Origin::PushEnvelope(push_encode(&held)).encode();
        self.origin_write(
            crate::types::OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            payload,
        )
    }

    /// The push `mutation_id` queued, each image rebuilt whole.
    pub(super) fn queued_push(&self, mutation_id: &str) -> Result<Option<Push>, StorageError> {
        let Some(mut push) = self.queued_push_held(mutation_id)? else {
            return Ok(None);
        };
        let identity = self.identity_key.read();
        self.queued_read(self.driver.generation(), &identity, &mut push)?;
        Ok(Some(push))
    }

    /// The push `mutation_id` queued, as it goes on the wire: its runtime and fingerprint named,
    /// each image left what its write changed against its row's queued base, since the call
    /// names a written row by its id alone.
    pub(super) fn queued_push_sent(&self, mutation_id: &str) -> Result<Option<Push>, StorageError> {
        let Some(mut push) = self.queued_push_held(mutation_id)? else {
            return Ok(None);
        };
        let identity = self.identity_key.read();
        self.queued_named(self.driver.generation(), &identity, &mut push)?;
        Ok(Some(push))
    }

    /// The push `mutation_id` queued, as the store holds it: each image what its write changed
    /// against its row's queued base.
    pub(super) fn queued_push_held(&self, mutation_id: &str) -> Result<Option<Push>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| {
                keys.origin_bytes_read(
                    &identity,
                    OriginKind::PushEnvelope as i64,
                    mutation_id.as_bytes(),
                )
            })?
            .map(|bytes| push_decode(mutation_id, &bytes))
            .transpose()
    }

    pub(super) fn remote_settlement_write(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        let commit_seq = self.remote_push_commit_seq(settlement)?;
        if let Some(ts) = settlement.observed {
            self.commit_ts_observe(ts)?;
        }
        let queued = self.queued_push(&settlement.mutation_id)?;
        let left = match (&settlement.rows, &queued) {
            (Some(rows), Some(push)) if rows.archives() => self.fields_images(push)?,
            _ => Vec::new(),
        };
        let settling = super::revision::Settling::new(queued.as_ref(), left);
        let mut projection = match &settlement.outcome {
            RemoteSettlementOutcome::Applied {
                ids,
                dropped,
                schedules,
                projections,
                revisions,
                ..
            } => self.remote_push_apply(
                settlement,
                &Applied {
                    ids,
                    dropped,
                    schedules,
                    projections,
                    revisions,
                },
                &settling,
            )?,
            RemoteSettlementOutcome::Rejected {
                rejection: _,
                schedules,
                targets,
                projections,
            } => self.remote_push_reject(settlement, schedules, targets, projections, &settling)?,
        };
        projection.committed.extend(self.rev_settle(
            commit_seq,
            &settlement.outcome,
            settlement.now_ms,
        )?);
        let (settled, gone): (Vec<_>, &[crate::types::RemoteRowTarget]) = match &settlement.outcome
        {
            RemoteSettlementOutcome::Applied { ids, dropped, .. } => (
                ids.iter()
                    .filter(|mapping| {
                        mapping.table != super::revision::REVISIONS
                            && value::Minted::decode(&mapping.local_document_id)
                                .is_some_and(|minted| minted.table == mapping.table)
                    })
                    .map(|mapping| super::refs::Settled {
                        table: &mapping.table,
                        minted: &mapping.local_document_id,
                        hosted: &mapping.server_document_id,
                    })
                    .collect(),
                dropped,
            ),
            RemoteSettlementOutcome::Rejected { targets, .. } => (Vec::new(), targets),
        };
        for target in gone {
            self.refs_drop(&target.table, &target.local_document_id)?;
        }
        projection.committed.extend(self.rekey(&settled)?);
        for row in &settled {
            projection.committed.extend(self.rev_refile(
                &settlement.mutation_id,
                row.table,
                row.minted,
                row.hosted,
                &mut projection.reroots,
            )?);
        }
        let mut flipped = Vec::new();
        if let (Some(rows), Some(push)) = (&settlement.rows, &queued) {
            projection
                .committed
                .extend(self.fields_settle(push, rows, &mut flipped)?);
        }
        Ok(RemoteSettlementWriteResult {
            projection,
            flipped,
        })
    }

    #[inline(never)]
    pub(super) fn remote_push_commit_seq(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<i64, StorageError> {
        let watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{}", settlement.mutation_id);
        let commit_seq = self
            .watermark_read(&watermark)?
            .map(|row| row.commit_seq)
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "push envelope {} must exist before settlement",
                    settlement.mutation_id
                ))
            })?;
        if commit_seq != settlement.expected_commit_seq {
            return Err(StorageError::Unsatisfiable(format!(
                "push settlement commit sequence {} does not match queued sequence {commit_seq}",
                settlement.expected_commit_seq
            )));
        }
        Ok(commit_seq)
    }

    pub(super) fn remote_push_apply(
        &self,
        settlement: &RemoteSettlementWrite,
        applied: &Applied<'_>,
        settling: &super::revision::Settling<'_>,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let Applied {
            ids,
            dropped,
            schedules,
            projections,
            revisions,
        } = *applied;
        self.schedule_remote_complete(schedules, settlement.now_ms)?;
        // A row this mutation inserted that the deployment's run did not make leaves the device
        // before the mutation settles, as a rejected write's row does.
        let mut dropped_rows = Vec::new();
        for target in dropped {
            let (_, removed) = self.remote_settle_rejected_dirty(
                &settlement.mutation_id,
                target,
                settlement.expected_commit_seq,
                settlement.now_ms,
                settling,
            )?;
            dropped_rows.extend(removed);
        }
        dropped_rows.extend(self.rev_unmade(settlement, revisions, settling)?);
        let committed_at = match &settlement.outcome {
            RemoteSettlementOutcome::Applied { committed_at, .. } => *committed_at,
            RemoteSettlementOutcome::Rejected { .. } => None,
        };
        if !ids.is_empty() {
            self.driver.outbox_stage(crate::outbox::Frame::Bound {
                identity: self.identity_key.read().as_ref().to_owned(),
                pairs: ids
                    .iter()
                    .map(|mapping| {
                        (
                            mapping.local_document_id.clone(),
                            mapping.server_document_id.clone(),
                        )
                    })
                    .collect(),
            })?;
        }
        for mapping in ids {
            self.projection_map_remote_id(
                &mapping.table,
                &mapping.server_document_id,
                Some(&mapping.local_document_id),
                settlement.now_ms,
                committed_at,
            )?;
        }
        self.remote_settled_write(projections)?;
        for projection in projections
            .iter()
            .filter(|projection| projection.row.is_none())
        {
            self.projection_map_remote_id(
                &projection.table,
                &projection.server_document_id,
                projection.local_document_id.as_deref(),
                settlement.now_ms,
                projection.logical_clock,
            )?;
        }
        let mut projection =
            self.remote_settle_applied(projections, settlement.expected_commit_seq)?;
        projection.committed.extend(self.remote_settle_uncarried(
            settlement,
            projections,
            settling,
        )?);
        projection.committed.extend(dropped_rows);
        // A Head or `none` applies the mutation as the deployment's run wrote it, not as its
        // device did: each row whose collaborative fields the device wrote keeps the version the
        // device showed as a `rejected` revision, as a refused write's does.
        if settlement
            .rows
            .as_ref()
            .is_some_and(crate::types::SettledRows::archives)
        {
            let retained = self.remote_push_archive(settlement, settling)?;
            projection.committed.extend(self.rev_list_retained(
                settling,
                None,
                &retained,
                settlement.now_ms,
            )?);
            projection.reroots.extend(retained);
        }
        self.remote_push_complete(&settlement.mutation_id)?;
        Ok(projection)
    }

    /// docs/spec/mutations/settlement.yaml, Written
    fn remote_settle_uncarried(
        &self,
        settlement: &RemoteSettlementWrite,
        projections: &[AuthoritativeRow],
        settling: &super::revision::Settling<'_>,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let Some(push) = settling.push else {
            return Ok(Vec::new());
        };
        let committed_at = match &settlement.outcome {
            RemoteSettlementOutcome::Applied { committed_at, .. } => *committed_at,
            RemoteSettlementOutcome::Rejected { .. } => None,
        };
        let carried: FxHashSet<(&str, &str)> = projections
            .iter()
            .filter_map(|projection| {
                Some((
                    projection.table.as_str(),
                    projection.local_document_id.as_deref()?,
                ))
            })
            .collect();
        let mut committed = Vec::new();
        for image in &push.after_images {
            let (Image::Value { table, row_id, .. } | Image::Deleted { table, row_id }) = image;
            if table == super::revision::REVISIONS
                || carried.contains(&(table.as_str(), row_id.as_str()))
            {
                continue;
            }
            if let (Image::Value { .. }, Some(at)) = (image, committed_at)
                && self.remote_settle_unanswered(
                    table,
                    row_id,
                    settlement.expected_commit_seq,
                    at,
                )?
            {
                continue;
            }
            let (_, restored) = self.remote_settle_rejected_dirty(
                &settlement.mutation_id,
                &crate::types::RemoteRowTarget {
                    table: table.clone(),
                    local_document_id: row_id.clone(),
                    retain: false,
                },
                settlement.expected_commit_seq,
                settlement.now_ms,
                settling,
            )?;
            committed.extend(restored);
        }
        Ok(committed)
    }

    /// The accepted row stays in its origin record for `remote_settled_restore`.
    pub(super) fn remote_settle_unanswered(
        &self,
        table: &str,
        local_id: &str,
        expected_commit_seq: i64,
        at: i64,
    ) -> Result<bool, StorageError> {
        if self
            .read_dirty_head(table, local_id)?
            .is_none_or(|dirty| dirty.updated_commit_seq != expected_commit_seq)
        {
            return Ok(false);
        }
        let Some(head) = self.remote_doc_read(table, local_id)? else {
            return Ok(false);
        };
        self.clear_pending_row(table, local_id)?;
        self.fields_kept_apply(table, local_id)?;
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.settled_write(&identity, at, table, &head.server_document_id)?;
            keys.projection_write(
                &identity,
                &RowHead {
                    held: false,
                    logical_clock: head.logical_clock.max(at),
                    ..head.clone()
                },
            )
        })?;
        Ok(true)
    }

    fn remote_settled_restore(
        &self,
        member: &RemoteMember,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<(), StorageError> {
        let Some(head) = self.remote_projection_read(&member.table, &member.server_document_id)?
        else {
            return Ok(());
        };
        let local_id = head.local_document_id.as_str();
        let kept = RowKey {
            table: member.table.clone(),
            document_id: local_id.to_owned(),
        };
        if self.row_has_pending_edit(&member.table, local_id)? {
            return Ok(());
        }
        if head.held {
            projection.kept.push(kept);
            return Ok(());
        }
        let accepted = self.origin_accepted_row(&member.table, local_id)?;
        let live = accepted.is_some();
        let restored =
            self.adopt_accepted_row(&member.table, local_id, accepted, head.updated_time)?;
        if restored.rows.is_empty() {
            projection.kept.push(kept);
        }
        projection.committed.push(restored);
        if live {
            self.origin_base_forget(&member.table, local_id)?;
            self.remote_doc_write(&RowHead { held: true, ..head })?;
        }
        Ok(())
    }

    /// Archives the after-image of each row whose collaborative fields the queued push wrote.
    fn remote_push_archive(
        &self,
        settlement: &RemoteSettlementWrite,
        settling: &super::revision::Settling<'_>,
    ) -> Result<Vec<crate::types::RetainedRevision>, StorageError> {
        let push = settling.push.ok_or_else(|| {
            StorageError::Invariant("settled push envelope is missing".to_owned())
        })?;
        let mut retained = Vec::new();
        for image in &push.after_images {
            if let Image::Value {
                table,
                row_id,
                collaborative,
                ..
            } = image
            {
                if collaborative.is_empty() {
                    continue;
                }
                retained.extend(self.archive_after_image(
                    &settlement.mutation_id,
                    table,
                    row_id,
                    settlement.now_ms,
                    settling,
                )?);
            }
        }
        Ok(retained)
    }

    #[inline(never)]
    pub(super) fn remote_push_reject(
        &self,
        settlement: &RemoteSettlementWrite,
        schedules: &[String],
        targets: &[crate::types::RemoteRowTarget],
        projections: &[AuthoritativeRow],
        settling: &super::revision::Settling<'_>,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let (error, refused) = match &settlement.outcome {
            RemoteSettlementOutcome::Rejected { rejection, .. } => (
                rejection.record(),
                Some(super::revision::Refused::of(
                    *rejection,
                    rejected_data(settlement.rows.as_ref()),
                )),
            ),
            RemoteSettlementOutcome::Applied { .. } => (String::new(), None),
        };
        for job_id in schedules {
            self.schedule_fail(job_id, settlement.now_ms, &error)?;
        }
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        for target in targets {
            let (reroot, commit) = self.remote_settle_rejected_dirty(
                &settlement.mutation_id,
                target,
                settlement.expected_commit_seq,
                settlement.now_ms,
                settling,
            )?;
            reroots.extend(reroot);
            committed.extend(commit);
        }
        committed.extend(self.rev_list_retained(settling, refused, &reroots, settlement.now_ms)?);
        let authoritative =
            self.remote_settle_applied(projections, settlement.expected_commit_seq)?;
        committed.extend(authoritative.committed);
        reroots.extend(authoritative.reroots);
        self.remote_push_complete(&settlement.mutation_id)?;
        Ok(AuthoritativeApplyResult {
            committed,
            reroots,
            disclosed: FxHashSet::default(),
            deleted: authoritative.deleted,
            kept: Vec::new(),
        })
    }

    /// Lets the push `op_id` go once its answer is in hand, the outbox's call with it.
    pub(super) fn remote_push_complete(&self, op_id: &str) -> Result<(), StorageError> {
        self.driver
            .outbox_stage(crate::outbox::Frame::Settled(vec![op_id.to_owned()]))?;
        let push_watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{op_id}");
        self.watermark_delete(&push_watermark)?;
        self.queued_release(op_id)?;
        self.origin_delete(OriginKind::PushEnvelope, op_id.as_bytes())?;
        self.origin_delete_held(OriginKind::PushAuthor, op_id.as_bytes())?;
        self.queued_drain()
    }

    /// docs/spec/sync/pages.yaml, Rejected
    pub(super) fn remote_settle_rejected_dirty(
        &self,
        mutation_id: &str,
        target: &crate::types::RemoteRowTarget,
        expected_commit_seq: i64,
        now_ms: i64,
        settling: &super::revision::Settling<'_>,
    ) -> Result<(Option<crate::types::RetainedRevision>, Option<CommitResult>), StorageError> {
        let (table, local_id) = (target.table.as_str(), target.local_document_id.as_str());
        let retain = target.retain;
        Ident::decode(table)?;
        if self
            .read_dirty_head(table, local_id)?
            .is_some_and(|head| head.updated_commit_seq != expected_commit_seq)
        {
            // A later local write stands on the row and keeps it pending; the rejected write
            // survives only in its own after-image, which is archived beside that write.
            let reroot = if retain {
                self.archive_after_image(mutation_id, table, local_id, now_ms, settling)?
            } else {
                None
            };
            return Ok((reroot, None));
        }
        if !self.row_has_pending_edit(table, local_id)? {
            // No device row carries the write (an outbox replay ran nothing here): its revision
            // is its after-image alone.
            self.fields_kept_apply(table, local_id)?;
            let reroot = if retain {
                self.archive_after_image(mutation_id, table, local_id, now_ms, settling)?
            } else {
                None
            };
            return Ok((reroot, None));
        }
        let projection = self.remote_doc_read(table, local_id)?;
        if projection.is_none()
            && matches!(
                self.id_read(table, local_id)?,
                Some(IdMapping {
                    mapping: IdMappingContent::Deleted { convex_id: Some(_) },
                    ..
                })
            )
        {
            return Err(StorageError::Desync {
                table: table.to_owned(),
                row_id: local_id.to_owned(),
                lacks: "projection head",
            });
        }
        let accepted_row = if projection.is_some() {
            self.origin_accepted_row(table, local_id)?
        } else {
            None
        };
        let reroot = if retain {
            self.materialize_dirty_head_for_row(table, local_id)?;
            self.archive_current_rev(table, local_id, Some(mutation_id), now_ms)?
                .map(|archived_rev_id| crate::types::RetainedRevision {
                    table: table.to_owned(),
                    local_document_id: local_id.to_owned(),
                    archived_rev_id,
                })
        } else {
            None
        };
        let hosted = projection.filter(|_| accepted_row.is_some());
        let restored = self.adopt_accepted_row(table, local_id, accepted_row, now_ms)?;
        if let Some(head) = hosted.as_ref().filter(|head| !head.held) {
            self.remote_doc_write(&RowHead {
                held: true,
                ..head.clone()
            })?;
        }
        // Nothing committed, so the row waits for no deployment time: it leaves at the next
        // release unless a held query lists it then.
        if let Some(head) = hosted {
            let identity = self.identity_key.read();
            self.driver.keys(&mut |keys| {
                keys.settled_write(&identity, 0, table, &head.server_document_id)?;
                Ok(())
            })?;
        }
        Ok((reroot, Some(restored)))
    }

    /// Writes the row as the deployment last answered it over whatever the device wrote: its
    /// accepted value, or its deletion when the deployment holds none.
    /// The mapping of a row the device deleted that the deployment still holds, live again under
    /// the hosted id its deletion kept: a write of this device the deployment did not apply (a
    /// Head, a refusal) leaves the row as the deployment holds it, its id included, so a page
    /// that discloses the row resolves it (merge model A: the head run decides).
    fn id_revived(
        &self,
        table: &str,
        local_id: &str,
        now_ms: i64,
    ) -> Result<Vec<IdMapping>, StorageError> {
        Ok(match self.id_read(table, local_id)? {
            Some(IdMapping {
                mapping:
                    IdMappingContent::Deleted {
                        convex_id: Some(convex_id),
                    },
                created_time,
                ..
            }) => vec![IdMapping {
                table: table.to_owned(),
                local_id: local_id.to_owned(),
                mapping: IdMappingContent::Mapped { convex_id },
                created_time,
                updated_time: now_ms,
            }],
            _ => Vec::new(),
        })
    }

    pub(super) fn adopt_accepted_row(
        &self,
        table: &str,
        local_id: &str,
        accepted_row: Option<Value>,
        now_ms: i64,
    ) -> Result<CommitResult, StorageError> {
        let accepted = accepted_row.is_some();
        let batch = match accepted_row {
            Some(mut row) => {
                self.fields_overlay(table, local_id, &mut row)?;
                let held = self.doc_read(table, local_id)?;
                let same = held.is_some_and(|held| held == row);
                let doc_writes = if same {
                    Vec::new()
                } else {
                    vec![DocWrite::listed(
                        self.store().def(table)?.as_ref(),
                        local_id,
                        crate::data::Data::fields(row)?,
                        now_ms,
                    )]
                };
                WriteBatch {
                    doc_writes,
                    id_mappings: self.id_revived(table, local_id, now_ms)?,
                    ..WriteBatch::default()
                }
            }
            None => WriteBatch {
                deletes: vec![DeleteIn {
                    table: table.to_owned(),
                    id: local_id.to_owned(),
                }],
                ..WriteBatch::default()
            },
        };
        let restored = self.commit(
            batch,
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        if accepted {
            self.clear_current_rev(table, local_id)?;
        } else {
            self.rev_delete_current(table, local_id)?;
            self.origin_base_forget(table, local_id)?;
        }
        self.clear_pending_row(table, local_id)?;
        self.fields_kept_apply(table, local_id)?;
        Ok(restored)
    }

    /// Archive the row as the rejected push `mutation_id` left it, read from its queued
    /// after-image, without touching the row's current rev.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn archive_after_image(
        &self,
        mutation_id: &str,
        table: &str,
        local_id: &str,
        now_ms: i64,
        settling: &super::revision::Settling<'_>,
    ) -> Result<Option<crate::types::RetainedRevision>, StorageError> {
        if settling.push.is_none() {
            return Err(StorageError::Unsatisfiable(
                "rejected push envelope is missing".to_owned(),
            ));
        }
        self.fields_disown(mutation_id, table, local_id)?;
        self.archive_row_image(
            mutation_id,
            settling.images.get(table, local_id),
            table,
            local_id,
            now_ms,
        )
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn archive_row_image(
        &self,
        mutation_id: &str,
        image: Option<&Image>,
        table: &str,
        local_id: &str,
        now_ms: i64,
    ) -> Result<Option<crate::types::RetainedRevision>, StorageError> {
        let Some(image) = image.cloned() else {
            return Ok(None);
        };
        let row = match image {
            Image::Value {
                value: Value::Object(mut fields),
                creation_time,
                ..
            } => {
                fields.insert("_id".to_owned(), Value::String(local_id.to_owned()));
                fields.insert("_creationTime".to_owned(), Value::Float64(creation_time));
                Some(Value::Object(fields))
            }
            _ => None,
        };
        let key = crate::types::RowKey {
            table: table.to_owned(),
            document_id: local_id.to_owned(),
        };
        let def = self.store().def(table)?;
        let state =
            super::snapshot::projection_to_state(&key, Some(def.as_ref()), row.as_ref(), now_ms)?;
        let archived_rev_id = super::snapshot::refused_rev_id(mutation_id, table, local_id);
        self.rev_checkpoint_write(
            &crate::types::RevState {
                key: crate::types::RevKey {
                    rev_id: archived_rev_id.clone(),
                    row: key,
                },
                lifecycle: crate::types::RevLifecycle::Archived {
                    parent: "main".to_owned(),
                },
                ..state
            },
            now_ms,
        )?;
        Ok(Some(crate::types::RetainedRevision {
            table: table.to_owned(),
            local_document_id: local_id.to_owned(),
            archived_rev_id,
        }))
    }

    /// Writes each of `records`: a record the caller hands over is moved into the store's write,
    /// and one it lends is copied once, where the store must own the row. With `unheld`, each
    /// record failed `remote_projection_held`, so a known one is adopted without asking again.
    #[expect(
        clippy::too_many_lines,
        reason = "one transaction's steps, in the order the answer's rows take them"
    )]
    pub(super) fn remote_doc_page_write(
        &self,
        records: Vec<Cow<'_, AuthoritativeRow>>,
        unheld: bool,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        let mut disclosed = FxHashSet::default();
        let mut delivered = FxHashSet::default();
        self.hosted_numbers_note(&records)?;
        for mut record in records {
            if record.table == super::revision::REVISIONS {
                self.rev_pulled(&mut record)?;
            }
            let mapping = self.projection_map_remote_id(
                &record.table,
                &record.server_document_id,
                record.local_document_id.as_deref(),
                record.received_time,
                None,
            )?;
            let local_id = mapping.local_id;
            let stale_document_ids = mapping.stale_document_ids;
            self.localize(&mut record)?;
            for stale_id in &stale_document_ids {
                self.detach_stale_projection_document(&record, stale_id, &mut reroots)?;
            }
            let existing = self.remote_doc_read(&record.table, &local_id)?;
            if record.table == super::revision::REVISIONS
                && self.rev_beneath(&record, &local_id, existing.as_ref())?
            {
                continue;
            }
            let order = record.order(existing.as_ref());
            // A pending local write stands over the row until its own settlement replaces it,
            // as a Convex optimistic update does: the deployment's row becomes its base.
            if self.row_has_pending_edit(&record.table, &local_id)? {
                if !matches!(order, RecordOrder::Stale) {
                    self.remote_doc_base_write(&record, &local_id)?;
                }
                if let Some(commit) =
                    self.delete_stale_projection_rows(&record.table, &stale_document_ids)?
                {
                    committed.push(commit);
                }
                continue;
            }
            let order = if matches!(order, RecordOrder::Known)
                && record.row.is_some()
                && (unheld || !self.doc_has(&record.table, &local_id)?)
            {
                RecordOrder::Adopt
            } else {
                order
            };
            match order {
                RecordOrder::Stale => {}
                RecordOrder::Known => {
                    // The row is as the store holds it: its head moves only where the record
                    // moves it, and it keeps the time it was last received.
                    if let Some(existing) = &existing {
                        let mut head = Self::projection_head(
                            &record,
                            &local_id,
                            Some(existing),
                            existing.current_rev_id.clone(),
                        );
                        head.updated_time = existing.updated_time;
                        if head != *existing {
                            self.remote_doc_write(&head)?;
                        }
                    }
                    self.origin_base_forget(&record.table, &local_id)?;
                    self.clear_current_rev(&record.table, &local_id)?;
                }
                RecordOrder::Adopt => {
                    let table = self.store().def(&record.table)?;
                    // The head is made before the row moves into the commit, and written after
                    // it as before: all of it is one store transaction, the page's, so their
                    // order inside it changes nothing durable. No pending write stands on the
                    // row, so the documents hold what the deployment accepted.
                    let deleted = record.row.is_none();
                    let previous = if deleted { None } else { existing.as_ref() };
                    let head =
                        Self::projection_head(&record, &local_id, previous, "main".to_owned());
                    let mut row = record.to_mut().row.take();
                    let overlaid = self.session_landed(&record.table, &local_id, &mut row)?;
                    if let Some(row) = row.as_mut().filter(|_| !overlaid) {
                        self.fields_overlay(&record.table, &local_id, row)?;
                    }
                    let mut batch =
                        adopt_batch(&table, &record, row, &local_id, &stale_document_ids)?;
                    if overlaid {
                        batch.doc_writes.clear();
                    }
                    committed.push(self.commit(
                        batch,
                        &CommitOptions {
                            source: CommitSource::Remote,
                            ..CommitOptions::default()
                        },
                    )?);
                    if deleted {
                        self.rev_delete_current(&record.table, &local_id)?;
                        delivered.insert(RowKey {
                            table: record.table.clone(),
                            document_id: local_id.clone(),
                        });
                    } else if existing.is_none() {
                        disclosed.insert(RowKey {
                            table: record.table.clone(),
                            document_id: local_id.clone(),
                        });
                    }
                    self.remote_doc_write(&head)?;
                    self.origin_base_forget(&record.table, &local_id)?;
                    self.clear_current_rev(&record.table, &local_id)?;
                    continue;
                }
            }
            if let Some(commit) =
                self.delete_stale_projection_rows(&record.table, &stale_document_ids)?
            {
                committed.push(commit);
            }
        }
        Ok(AuthoritativeApplyResult {
            committed,
            reroots,
            disclosed,
            deleted: delivered,
            kept: Vec::new(),
        })
    }

    /// Writes a subscription's membership as `members`, deleting and writing only the members
    /// that left or entered, against the committed membership the store keeps. A page that keeps
    /// what it holds names none (`None`) and reads none. The page's part keeps the members that
    /// left until its next write, unless it `stands` unchanged. Each row it carries (`Holding`)
    /// is written with the fields the page discloses of it. Answers the members that entered and
    /// left, and deletes the projections of rows no result keeps.
    pub(super) fn membership_snapshot_write(
        &self,
        subscription: &str,
        members: Option<(&Membership, &[Holding], &[RemoteMember])>,
        (stands, read_at): (bool, Option<i64>),
        disclosure: &ResultDisclosure<'_>,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<Membered, StorageError> {
        let ResultDisclosure {
            retained,
            released,
            replacing,
        } = disclosure;
        let identity = self.identity_key.read();
        let (mut entered, mut exited) = (Vec::new(), Vec::new());
        let mut held = Vec::new();
        match members {
            None => {}
            Some((Membership::Changed { removed, .. }, carried, withheld)) => {
                held.extend(carried);
                (entered, exited) =
                    self.membership_changed(&identity, subscription, carried, removed, withheld)?;
            }
            Some((Membership::Whole(members), carried, _)) => {
                let incoming = members.iter().collect::<FxHashSet<_>>();
                if incoming.len() != members.len() {
                    return Err(StorageError::Unsatisfiable(
                        "remote pull membership contains a duplicate row".to_owned(),
                    ));
                }
                held.extend(
                    carried
                        .iter()
                        .filter(|holding| incoming.contains(&holding.member)),
                );
                let stored = self
                    .driver
                    .keys(&mut |keys| keys.memberships(&identity, subscription))?;
                {
                    let held = stored.iter().collect::<FxHashSet<_>>();
                    entered.extend(
                        members
                            .iter()
                            .filter(|member| !held.contains(member))
                            .cloned(),
                    );
                }
                exited.extend(
                    stored
                        .into_iter()
                        .filter(|member| !incoming.contains(member)),
                );
            }
        }
        for member in &entered {
            self.store().def(&member.table)?;
        }
        self.membership_holdings_write(&identity, subscription, &held, &entered)?;
        if let Some((members, carried, withheld)) = members {
            self.membership_withheld_write(&identity, subscription, members, carried, withheld)?;
        }
        if entered.is_empty() && exited.is_empty() && released.is_empty() {
            return Ok(Membered {
                deleted: 0,
                entered,
                exited,
            });
        }

        if !exited.is_empty() {
            self.driver.keys(&mut |keys| {
                let Some(page) = keys.membership_page(&identity, subscription)? else {
                    return Ok(());
                };
                for member in &exited {
                    keys.membership_delete(&identity, page, member)?;
                }
                keys.membership_leave(&identity, subscription, page)
            })?;
        }
        if !exited.is_empty() && !stands {
            self.membership_keep(subscription, &exited, replacing)?;
        }

        let mut projection_deleted = 0;
        let mut leaving = exited.iter().cloned().collect::<FxHashSet<_>>();
        leaving.extend(released.iter().cloned());
        for exited in &leaving {
            if retained.contains(exited)
                || self.membership_row_has_edge(exited)?
                || self.result_member_disclosed(exited, replacing)?
            {
                continue;
            }
            self.fields_unlisting(exited.clone(), read_at)?;
            if self.membership_projection_delete(exited, projection)? {
                projection_deleted += 1;
            }
        }
        Ok(Membered {
            deleted: projection_deleted,
            entered,
            exited,
        })
    }

    /// The rows a `rows` answer carries that `subscription` does not hold yet, and those of
    /// `removed` it does: only what the answer changed is read, and the members it leaves alone
    /// stay.
    fn membership_changed(
        &self,
        identity: &str,
        subscription: &str,
        carried: &[Holding],
        removed: &[RemoteMember],
        withheld: &[RemoteMember],
    ) -> Result<(Vec<RemoteMember>, Vec<RemoteMember>), StorageError> {
        let (mut entered, mut exited) = (Vec::new(), Vec::new());
        self.driver.keys(&mut |keys| {
            let Some(page) = keys.membership_page(identity, subscription)? else {
                entered.extend(carried.iter().map(|holding| holding.member.clone()));
                return Ok(());
            };
            for holding in carried {
                let member = &holding.member;
                if !keys.membership_holds(
                    identity,
                    page,
                    &member.table,
                    &member.server_document_id,
                )? {
                    entered.push(member.clone());
                }
            }
            for member in removed.iter().chain(withheld) {
                if keys.membership_holds(
                    identity,
                    page,
                    &member.table,
                    &member.server_document_id,
                )? {
                    exited.push(member.clone());
                }
            }
            Ok(())
        })?;
        Ok((entered, exited))
    }

    /// docs/spec/sync/pages.yaml, Unreturned
    fn membership_withheld_write(
        &self,
        identity: &str,
        subscription: &str,
        members: &Membership,
        carried: &[Holding],
        withheld: &[RemoteMember],
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            let page = if withheld.is_empty() {
                keys.membership_page(identity, subscription)?
            } else {
                Some(keys.membership_enter(identity, subscription)?)
            };
            let Some(page) = page else {
                return Ok(());
            };
            let mut fresh = withheld.iter().collect::<FxHashSet<_>>();
            match members {
                Membership::Whole(_) => {
                    for member in keys.withheld(identity, page)? {
                        if !fresh.remove(&member) {
                            keys.withheld_delete(identity, page, &member)?;
                        }
                    }
                }
                Membership::Changed { removed, .. } => {
                    let left = carried.iter().map(|holding| &holding.member);
                    for member in removed.iter().chain(left) {
                        if keys.withheld_holds(identity, page, member)? {
                            keys.withheld_delete(identity, page, member)?;
                        }
                    }
                }
            }
            for member in fresh {
                keys.withheld_write(identity, page, member)?;
            }
            keys.membership_leave(identity, subscription, page)
        })
    }

    /// Writes each row a page write carries with the fields the page now discloses of it, whether
    /// or not it was a member, and each other row that `entered` with none: a restarted device
    /// rebuilds what each page discloses from these.
    fn membership_holdings_write(
        &self,
        identity: &str,
        subscription: &str,
        held: &[&Holding],
        entered: &[RemoteMember],
    ) -> Result<(), StorageError> {
        if held.is_empty() && entered.is_empty() {
            return Ok(());
        }
        self.driver.keys(&mut |keys| {
            let page = keys.membership_enter(identity, subscription)?;
            for holding in held {
                keys.membership_write(identity, page, &holding.member)?;
            }
            let carried = held
                .iter()
                .map(|holding| &holding.member)
                .collect::<FxHashSet<_>>();
            for member in entered {
                if !carried.contains(member) {
                    keys.membership_write(identity, page, member)?;
                }
            }
            Ok(())
        })
    }

    /// Has the part the page under `subscription` holds of its query's result keep `members`,
    /// rows the page lets go of, unless this write replaces the part: a part discloses its page's
    /// members until its next write replaces or drops it.
    pub(super) fn membership_keep(
        &self,
        subscription: &str,
        members: &[RemoteMember],
        replacing: &[String],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let Some(page) = self
            .driver
            .keys(&mut |keys| keys.held_page_read(&identity, subscription))?
        else {
            return Ok(());
        };
        if page.result_key.is_empty()
            || replacing.contains(&ResultEntry::part_of(&page.result_key, &page.position))
        {
            return Ok(());
        }
        self.result_keep(&page.result_key, &page.position, members)
    }

    pub(super) fn membership_row_has_edge(
        &self,
        member: &RemoteMember,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.membership_row_held(&identity, &member.table, &member.server_document_id, None)
        })
    }

    pub(super) fn result_withheld_members(
        &self,
        key: &str,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let mut members = Vec::new();
            for subscription in keys.result_withheld(&identity, key)? {
                if let Some(page) = keys.membership_page(&identity, &subscription)? {
                    members.extend(keys.withheld(&identity, page)?);
                }
            }
            Ok(members)
        })
    }

    pub(super) fn result_withholding(&self, key: &str) -> Result<Vec<u64>, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let mut pages = Vec::new();
            for subscription in keys.result_withheld(&identity, key)? {
                pages.extend(keys.membership_page(&identity, &subscription)?);
            }
            Ok(pages)
        })
    }

    pub(super) fn row_withholding(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Vec<u64>, StorageError> {
        let Some(
            IdMappingContent::Mapped { convex_id: hosted }
            | IdMappingContent::Deleted {
                convex_id: Some(hosted),
            },
        ) = self
            .id_read(table, local_document_id)?
            .map(|held| held.mapping)
        else {
            return Ok(Vec::new());
        };
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.withheld_pages(&identity, table, &hosted))
    }

    pub(super) fn remote_doc_id_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .remote_projection_read(table, server_document_id)?
            .map(|head| head.local_document_id))
    }

    /// Records each live row an applied settlement wrote at the deployment's commit time: the
    /// device keeps it only while a held query lists it, so it waits until one does or every held
    /// page has answered after that time without it.
    fn remote_settled_write(&self, projections: &[AuthoritativeRow]) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        for projection in projections
            .iter()
            .filter(|projection| projection.row.is_some())
        {
            let Some(at) = projection.logical_clock else {
                continue;
            };
            self.driver.keys(&mut |keys| {
                keys.settled_write(
                    &identity,
                    at,
                    &projection.table,
                    &projection.server_document_id,
                )?;
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Releases the settled rows written at or before `through`, the deployment time every held
    /// page has answered at or after: one a held query lists, or the device's own pending write
    /// still holds, stays; every other leaves the device. The device's own revisions it holds no
    /// hosted id for wait beside them ([`Self::rev_release`]). A release reads at most `limit`
    /// of them; whether any wait still is returned beside what it changed.
    pub(super) fn remote_settled_release(
        &self,
        through: i64,
        limit: usize,
    ) -> Result<(AuthoritativeApplyResult, bool), StorageError> {
        let mut projection = AuthoritativeApplyResult::default();
        let identity = self.identity_key.read();
        let due = self
            .driver
            .keys(&mut |keys| keys.settled_through(&identity, through, limit))?;
        for (at, table, hosted) in &due {
            let newer = self.driver.keys(&mut |keys| {
                keys.settled_delete(&identity, *at, table, hosted)?;
                keys.settled_at(&identity, table, hosted)
            })?;
            if newer.is_some() {
                continue;
            }
            self.remote_settled_member(
                &RemoteMember {
                    table: table.clone(),
                    server_document_id: hosted.clone(),
                },
                &mut projection,
            )?;
        }
        let settled = self.driver.keys(&mut |keys| keys.settled_any(&identity))?;
        let awaited =
            self.rev_release(through, limit.saturating_sub(due.len()), &mut projection)?;
        Ok((projection, settled || awaited))
    }

    /// Lets a released row leave the device unless a held query lists it, which it then takes
    /// as the deployment last answered it.
    pub(super) fn remote_settled_member(
        &self,
        member: &RemoteMember,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<(), StorageError> {
        if !self.membership_row_has_edge(member)? && !self.result_member_disclosed(member, &[])? {
            self.membership_projection_delete(member, projection)?;
            Ok(())
        } else {
            self.remote_settled_restore(member, projection)
        }
    }

    pub(super) fn remote_settled_written(
        &self,
        tables: &[&str],
        after: i64,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            for table in tables {
                if keys.dirty_in(&identity, table)?
                    || keys.settled_after(&identity, table, after)?
                {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub(super) fn remote_settled_at(
        &self,
        table: &str,
        hosted: &str,
    ) -> Result<Option<i64>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.settled_at(&identity, table, hosted))
    }

    pub(super) fn membership_projection_delete(
        &self,
        member: &RemoteMember,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<bool, StorageError> {
        let Some(local_id) = self.remote_doc_id_read(&member.table, &member.server_document_id)?
        else {
            return Ok(false);
        };
        // The device's own pending write holds the row whatever pages list it; its settlement
        // queues the row for release.
        if self.row_has_pending_edit(&member.table, &local_id)? {
            return Ok(false);
        }
        let commit = self.commit(
            WriteBatch {
                deletes: vec![DeleteIn {
                    table: member.table.clone(),
                    id: local_id.clone(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        self.rev_delete_current(&member.table, &local_id)?;
        self.origin_base_forget(&member.table, &local_id)?;
        self.fields_row_left(&member.table, &local_id)?;
        projection.committed.push(commit);
        Ok(true)
    }

    pub(super) fn validate_remote_pull(&self, pull: &RemotePageWrite) -> Result<(), StorageError> {
        let mut members = FxHashSet::default();
        let named = match &pull.members {
            Membership::Whole(members)
            | Membership::Changed {
                removed: members, ..
            } => members,
        };
        for member in named {
            self.store().replicated_def(&member.table)?;
            if !members.insert((member.table.as_str(), member.server_document_id.as_str())) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull membership contains a duplicate row".to_owned(),
                ));
            }
        }
        for member in &pull.withheld {
            self.store().replicated_def(&member.table)?;
        }
        if let Membership::Changed { .. } = &pull.members {
            // A `rows` answer names as members exactly the rows it carries, and none it removes.
            let removed = std::mem::take(&mut members);
            for projection in &pull.projections {
                let row = (
                    projection.table.as_str(),
                    projection.server_document_id.as_str(),
                );
                if removed.contains(&row) {
                    return Err(StorageError::Unsatisfiable(
                        "remote pull carries a row it removes".to_owned(),
                    ));
                }
                members.insert(row);
            }
        }

        let mut projections = FxHashSet::default();
        for projection in &pull.projections {
            self.store().replicated_def(&projection.table)?;
            if projection.row.is_none() {
                return Err(StorageError::Unsatisfiable(
                    "complete remote pull pages cannot contain projection tombstones".to_owned(),
                ));
            }
            if !projections.insert((
                projection.table.as_str(),
                projection.server_document_id.as_str(),
            )) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains a duplicate authoritative projection".to_owned(),
                ));
            }
        }
        let disclosed = pull
            .results
            .iter()
            .flat_map(ResultEntry::disclosed)
            .collect::<FxHashSet<_>>();
        let disclosed = disclosed
            .iter()
            .map(|member| (member.table.as_str(), member.server_document_id.as_str()))
            .chain(members.iter().copied())
            .collect::<FxHashSet<_>>();
        if !projections.is_subset(&disclosed) {
            return Err(StorageError::Unsatisfiable(
                "remote pull projections must belong to complete membership".to_owned(),
            ));
        }

        let mut files = FxHashSet::default();
        for file in &pull.files {
            if file.storage_id.is_empty() || !files.insert(file.storage_id.as_str()) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains an invalid or duplicate file".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Writes `pull`, whose result parts its owner hands over apart, so they move into the store
    /// instead of being copied. A write of no held page (`whole`) carries a result no page holds,
    /// which replaces every part its key held.
    pub(super) fn remote_page_write(
        &self,
        pull: &RemotePageWrite,
        projections: Vec<AuthoritativeRow>,
        results: &[ResultEntry],
        whole: bool,
    ) -> Result<RemotePageWriteResult, StorageError> {
        let mut dropped = Vec::new();
        // Whether the store already holds a carried row is judged here, in the page's own
        // transaction: a write that committed after the page was prepared may have released it.
        // The rows the page carries, by hosted id, before they move into the writes.
        let carried = projections
            .iter()
            .map(|record| (record.table.clone(), record.server_document_id.clone()))
            .collect::<Vec<_>>();
        let mut fresh = Vec::new();
        let mut kept = Vec::new();
        for record in projections {
            let held = HeldRow {
                table: &record.table,
                server_document_id: &record.server_document_id,
                plain_hash: &record.plain_hash,
                live: record.row.is_some(),
            };
            if self.remote_projection_held(&held)? {
                kept.push(record);
                continue;
            }
            // Ids are never reused, so a row the deployment told this replica it deleted, named
            // live, is an answer read before that delete (docs/spec/sync/pages.yaml, Untaken); one
            // still pending stands over it (docs/spec/mutations/replay.yaml, Based).
            if held.live
                && self.deletion(&record.table, &record.server_document_id)? == Deletion::Settled
            {
                return Ok(RemotePageWriteResult {
                    projection: AuthoritativeApplyResult::default(),
                    projection_deleted: 0,
                    result_changed: None,
                    stale: true,
                    files: Vec::new(),
                    downloads: false,
                    fed: Vec::new(),
                    tailed: Vec::new(),
                    flipped: Vec::new(),
                    filed: Vec::new(),
                });
            }
            fresh.push(Cow::Owned(record));
        }
        if let (false, Some(ts)) = (fresh.is_empty(), pull.observed) {
            self.commit_ts_observe(ts)?;
        }
        let mut projection = self.remote_doc_page_write(fresh, true)?;
        if let Some(at) = pull.read_at {
            self.hosted_members_note(&pull.withheld, at)?;
        }

        let PartsDisclosure {
            replacing,
            retained,
            released,
        } = self.remote_result_disclosure(results, &mut dropped, whole)?;
        let disclosure = ResultDisclosure {
            released,
            retained,
            replacing: &replacing,
        };
        let Membered {
            deleted: projection_deleted,
            entered,
            exited,
        } = self.membership_snapshot_write(
            &pull.subscription,
            (!pull.kept).then_some((
                &pull.members,
                pull.holdings.as_slice(),
                pull.withheld.as_slice(),
            )),
            (pull.stands, pull.read_at),
            &disclosure,
            &mut projection,
        )?;
        let unmapped = self.remote_page_disclosure_verify(&carried, &entered)?;
        if !unmapped.is_empty() {
            self.remote_page_adopt(&carried, kept, &unmapped, &mut projection)?;
        }
        let (files, downloads) = if pull.kept {
            (Vec::new(), false)
        } else {
            self.remote_files_write(
                &pull.subscription,
                &pull.holdings,
                &exited,
                &pull.files,
                pull.received_time,
            )?
        };
        self.remote_page_grants(pull)?;
        let result_changed = self.remote_results_write(results, &dropped, pull.read_at)?;
        let mut written = RemotePageWriteResult {
            projection,
            projection_deleted,
            result_changed,
            stale: false,
            files,
            downloads,
            fed: Vec::new(),
            tailed: Vec::new(),
            flipped: Vec::new(),
            filed: Vec::new(),
        };
        self.fields_page_tails(&pull.tails, &mut written)?;
        Ok(written)
    }

    fn remote_page_grants(&self, pull: &RemotePageWrite) -> Result<(), StorageError> {
        for holding in pull.holdings.iter().filter(|held| !held.grants.is_empty()) {
            let member = &holding.member;
            if let Some(row) = self.id_hosted(&member.table, &member.server_document_id)? {
                self.fields_page_grants(&member.table, &row.local_id, &holding.grants)?;
            }
        }
        Ok(())
    }

    /// What the result parts a page write lands and drops disclose, before and after: the parts
    /// they replace, the rows the new parts keep, and the rows only the old ones named. A write of
    /// no held page (`whole`) drops every other part of its result's key too.
    fn remote_result_disclosure(
        &self,
        results: &[ResultEntry],
        dropped: &mut Vec<(String, String)>,
        whole: bool,
    ) -> Result<PartsDisclosure, StorageError> {
        // A part whose page left stays until the next write of its result: this one, which
        // replaces it or drops it, so a reopened entry's result never shrinks before it grows.
        let identity = self.identity_key.read();
        let keys = results
            .iter()
            .map(|entry| entry.key.as_str())
            .collect::<FxHashSet<_>>();
        for key in keys {
            for position in self
                .driver
                .keys(&mut |keys| keys.results_left(&identity, key))?
            {
                if !results
                    .iter()
                    .any(|entry| entry.key == key && entry.position == position)
                {
                    dropped.push((key.to_owned(), position));
                }
            }
        }
        if whole {
            for entry in results {
                for position in self
                    .driver
                    .keys(&mut |keys| keys.result_positions(&identity, &entry.key))?
                {
                    if position != entry.position {
                        dropped.push((entry.key.clone(), position));
                    }
                }
            }
        }
        let retained = results
            .iter()
            .flat_map(ResultEntry::disclosed)
            .collect::<FxHashSet<_>>();
        let mut previous = FxHashSet::default();
        let mut replacing = Vec::with_capacity(results.len() + dropped.len());
        for (key, position) in results
            .iter()
            .map(|entry| (entry.key.as_str(), entry.position.as_str()))
            .chain(
                dropped
                    .iter()
                    .map(|(key, position)| (key.as_str(), position.as_str())),
            )
        {
            if let Some((part, disclosed)) = self.result_part_disclosed(key, position)? {
                replacing.push(part);
                previous.extend(disclosed);
            }
        }

        let released = previous.difference(&retained).cloned().collect();
        Ok(PartsDisclosure {
            replacing,
            retained,
            released,
        })
    }

    /// Writes the result parts a page write lands at `landed` and deletes those it drops; the key
    /// of a result that changed.
    fn remote_results_write(
        &self,
        results: &[ResultEntry],
        dropped: &[(String, String)],
        landed: Option<i64>,
    ) -> Result<Option<String>, StorageError> {
        let mut changed = None;
        for entry in results {
            if self.result_write(entry, landed)? {
                changed = Some(entry.key.clone());
            }
        }
        for (key, position) in dropped {
            if self.result_part_delete(key, position)? {
                changed = Some(key.clone());
            }
        }
        Ok(changed)
    }

    /// docs/spec/sync/pages.yaml, Adopt: each disclosed row the store holds under a mapping it
    /// lost, from the row the page carries; one the page does not carry stays a desync.
    fn remote_page_adopt(
        &self,
        carried: &[(String, String)],
        kept: Vec<AuthoritativeRow>,
        unmapped: &[RemoteMember],
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<(), StorageError> {
        let adopting = kept
            .into_iter()
            .filter(|record| {
                unmapped.iter().any(|member| {
                    member.table == record.table
                        && member.server_document_id == record.server_document_id
                })
            })
            .map(Cow::Owned)
            .collect::<Vec<_>>();
        let adopted = self.remote_doc_page_write(adopting, false)?;
        projection.committed.extend(adopted.committed);
        projection.reroots.extend(adopted.reroots);
        match self
            .remote_page_disclosure_verify(carried, unmapped)?
            .into_iter()
            .next()
        {
            Some(member) => Err(StorageError::Desync {
                table: member.table,
                row_id: member.server_document_id,
                lacks: "id mapping",
            }),
            None => Ok(()),
        }
    }

    // Every row the page discloses anew must have a live mapping, a projection head, and either a
    // document, a pending local edit or a session's delete over it (docs/spec/sync/peers.yaml,
    // Released): the members that entered and the rows the page carries. A
    // member that stayed was checked when it entered, and a row a membership names keeps its
    // projection, so a page costs what it changed. One prepared point seek per check, not an `IN`
    // list per page. The disclosed rows with no live mapping, but those whose delete is pending,
    // are returned for the caller to adopt.
    pub(super) fn remote_page_disclosure_verify(
        &self,
        carried: &[(String, String)],
        entered: &[RemoteMember],
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let disclosed = entered
            .iter()
            .map(|member| (&member.table, &member.server_document_id))
            .chain(carried.iter().map(|(table, id)| (table, id)));
        let mut verified = FxHashSet::default();
        let mut unmapped = Vec::new();
        for (table, server_document_id) in disclosed {
            if !verified.insert((table, server_document_id)) {
                continue;
            }
            let desync = |lacks| StorageError::Desync {
                table: table.clone(),
                row_id: server_document_id.clone(),
                lacks,
            };
            let Some(local_id) = self.local_id_for_server(table, server_document_id)? else {
                if self.deletion(table, server_document_id)? == Deletion::Pending {
                    continue;
                }
                unmapped.push(RemoteMember {
                    table: table.clone(),
                    server_document_id: server_document_id.clone(),
                });
                continue;
            };
            if !self.remote_doc_has(table, &local_id)? {
                return Err(desync("projection head"));
            }
            if !self.doc_has(table, &local_id)?
                && !self.row_has_pending_edit(table, &local_id)?
                && !self.session_deleted(table, &local_id)?
            {
                return Err(desync("document, pending edit or session delete"));
            }
        }
        Ok(unmapped)
    }

    pub(super) fn remote_settle_applied(
        &self,
        projections: &[AuthoritativeRow],
        expected_commit_seq: i64,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let mut applicable = Vec::with_capacity(projections.len());
        // The rows this mutation's optimistic write still stands on that the settlement's own
        // row does not replace: one a newer pull already answered, or one the deployment's run
        // left as the device last pulled it. Each is written as the deployment holds it.
        let mut settled = Vec::new();
        let mut cleared = Vec::new();
        for projection in projections {
            self.store().def(&projection.table)?;
            let mapping = self.projection_map_remote_id(
                &projection.table,
                &projection.server_document_id,
                projection.local_document_id.as_deref(),
                projection.received_time,
                projection.logical_clock,
            )?;
            let local_id = mapping.local_id;
            if self
                .read_dirty_head(&projection.table, &local_id)?
                .is_some_and(|head| head.updated_commit_seq != expected_commit_seq)
            {
                self.remote_doc_base_write(projection, &local_id)?;
                continue;
            }
            if self.row_has_pending_edit(&projection.table, &local_id)? {
                self.clear_pending_row(&projection.table, &local_id)?;
                cleared.push((projection.table.as_str(), local_id.clone()));
                let existing = self.remote_doc_read(&projection.table, &local_id)?;
                if existing.is_some()
                    && !matches!(projection.order(existing.as_ref()), RecordOrder::Adopt)
                {
                    settled.push((projection.table.clone(), local_id, projection.received_time));
                }
            }
            applicable.push(projection);
        }
        let mut result =
            self.remote_doc_page_write(applicable.into_iter().map(Cow::Borrowed).collect(), false)?;
        for (table, local_id, now_ms) in settled {
            let accepted = if self.remote_doc_read(&table, &local_id)?.is_some() {
                self.origin_accepted_row(&table, &local_id)?
            } else {
                None
            };
            result
                .committed
                .push(self.adopt_accepted_row(&table, &local_id, accepted, now_ms)?);
        }
        for (table, local_id) in cleared {
            self.fields_kept_apply(table, &local_id)?;
        }
        Ok(result)
    }

    pub(super) fn remote_doc_base_write(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
    ) -> Result<(), StorageError> {
        let mut record = Cow::Borrowed(record);
        self.localize(&mut record)?;
        let existing = self.remote_doc_read(&record.table, local_id)?;
        let logical_clock = record.clock(existing.as_ref());
        let head = RowHead {
            table: record.table.clone(),
            local_document_id: local_id.to_owned(),
            current_rev_id: existing
                .as_ref()
                .map_or_else(|| "main".to_owned(), |state| state.current_rev_id.clone()),
            server_document_id: record.server_document_id.clone(),
            held: existing.as_ref().is_none_or(|state| {
                state.held && state.server_base.as_deref() == Some(record.plain_hash.as_str())
            }),
            server_base: Some(record.plain_hash.clone()),
            logical_clock,
            updated_time: record.received_time,
        };
        self.remote_doc_write(&head)?;
        self.origin_remote_projection_write(&head, record.row.as_ref())
    }

    pub(super) fn remote_doc_write(&self, state: &RowHead) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.projection_write(&identity, state))
    }

    pub(super) fn remote_doc_read(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.projection_read(&identity, table, local_document_id))
    }

    pub(super) fn remote_doc_has(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<bool, StorageError> {
        Ok(self.remote_doc_read(table, local_document_id)?.is_some())
    }

    pub(super) fn remote_projection_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.projection_by_server(&identity, table, server_document_id))
    }

    /// Whether the store holds one delivered row as delivered: one projection read and, for a
    /// live row whose adopted hash still matches, one document probe.
    pub(super) fn remote_projection_held(&self, held: &HeldRow<'_>) -> Result<bool, StorageError> {
        Ident::decode(held.table)?;
        let Some((document_id, base)) = self
            .remote_projection_read(held.table, held.server_document_id)?
            .map(|head| (head.local_document_id, head.server_base))
        else {
            return Ok(false);
        };
        if base.as_deref() != Some(held.plain_hash) {
            return Ok(false);
        }
        if !held.live {
            return Ok(true);
        }
        self.doc_has(held.table, &document_id)
    }

    /// Whether this replica deleted the row `server_document_id` names, and whether the delete
    /// still waits on the deployment.
    fn deletion(&self, table: &str, server_document_id: &str) -> Result<Deletion, StorageError> {
        Ok(match self.id_hosted(table, server_document_id)? {
            Some(IdMapping {
                mapping: IdMappingContent::Deleted { .. },
                local_id,
                ..
            }) => {
                if self.row_has_pending_edit(table, &local_id)? {
                    Deletion::Pending
                } else {
                    Deletion::Settled
                }
            }
            _ => Deletion::None,
        })
    }

    pub(super) fn local_id_for_server(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let identity = self.identity_key.read();
        Ok(self
            .driver
            .keys(&mut |keys| keys.id_mapping_by_convex(&identity, table, server_document_id))?
            .filter(|mapping| {
                mapping.local_id == server_document_id
                    || crate::types::LocalDocumentId::decode(table, &mapping.local_id).is_some()
            })
            .map(|mapping| mapping.local_id))
    }

    pub(super) fn projection_map_remote_id(
        &self,
        table: &str,
        server_document_id: &str,
        proposed_local_document_id: Option<&str>,
        now_ms: i64,
        at: Option<i64>,
    ) -> Result<ProjectionRemoteIdMapping, StorageError> {
        Ident::decode(table)?;
        if let (Some(at), Some(hosted)) = (at, value::Hosted::decode(server_document_id)) {
            self.hosted_number_note(table, hosted.table, at)?;
        }
        let held_mapping = self.id_hosted(table, server_document_id)?;
        let mapped_local_id = held_mapping.as_ref().map(|held| held.local_id.clone());
        let mapped_is_deleted = held_mapping
            .as_ref()
            .is_some_and(|held| matches!(held.mapping, IdMappingContent::Deleted { .. }));
        // A row is filed under its hosted id, except one this device inserted under the id it
        // minted, which its settlement or a resolve names, and a revision, which every copy files under
        // the id its revision's own id derives.
        let proposed_local_id = match proposed_local_document_id
            .filter(|id| crate::types::LocalDocumentId::decode(table, id).is_some())
        {
            Some(id)
                if table == super::revision::REVISIONS || self.id_read(table, id)?.is_some() =>
            {
                Some(id)
            }
            _ => None,
        };
        let local_id = match (mapped_local_id.as_deref(), proposed_local_id) {
            (Some(mapped), Some(proposed)) if mapped == server_document_id => proposed.to_owned(),
            (Some(mapped), _) => mapped.to_owned(),
            (None, Some(proposed)) => proposed.to_owned(),
            (None, None) => server_document_id.to_owned(),
        };
        let mut stale_document_ids = FxHashSet::default();
        for candidate in [mapped_local_id.as_deref(), proposed_local_id]
            .into_iter()
            .flatten()
        {
            if candidate != local_id {
                stale_document_ids.insert(candidate.to_owned());
            }
        }
        for stale_document_id in &stale_document_ids {
            let identity = self.identity_key.read();
            self.driver
                .keys(&mut |keys| keys.id_mapping_delete(&identity, table, stale_document_id))?;
        }
        let mapping = match mapped_local_id.as_deref() {
            Some(mapped) if mapped == local_id && mapped_is_deleted => IdMappingContent::Deleted {
                convex_id: Some(server_document_id.to_owned()),
            },
            _ => IdMappingContent::Mapped {
                convex_id: server_document_id.to_owned(),
            },
        };
        let held = stale_document_ids.is_empty()
            && mapped_local_id.as_deref() == Some(local_id.as_str())
            && matches!(&held_mapping, Some(held) if held.mapping == mapping);
        if !held {
            self.id_write(&IdMapping {
                created_time: now_ms,
                local_id: local_id.clone(),
                mapping,
                table: table.to_owned(),
                updated_time: now_ms,
            })?;
        }
        Ok(ProjectionRemoteIdMapping {
            local_id,
            stale_document_ids,
        })
    }
}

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
