use super::{
    hex, json_array_values_mut, json_bytes, json_decode, json_map_str, json_str,
    merge_effect_reference_encode, merge_hydrated_field_key, origin_key, remote_cursor_key_encode,
    remote_member_projection_hash, result_disclosed_rows, result_disclosed_rows_from_paths,
    result_paths_encode, revision_checkpoint_blob_keys, sql, text_value, ArchivedRev,
    AuthoritativeApplyResult, AuthoritativeRow, CommitOptions, CommitResult, CommitSource,
    DeleteIn, Digest, DocWrite, EmbeddedStore, FieldAt, FxHashSet, IdMapping, IdMappingContent,
    Ident, LocalEditBase, MergeChangeField, MutationStatus, OriginKind, ProjectionRemoteIdMapping,
    RemoteMember, RemotePageWrite, RemotePageWriteResult, RemoteSettlementOutcome,
    RemoteSettlementWrite, RemoteSettlementWriteResult, ResultEntry, RowChange, RowChangeOp,
    RowHead, Sha256, StorageError, SubscriptionState, SubscriptionStateDigest, TableDef, Txn,
    Value, WriteBatch, REMOTE_PUSH_ENVELOPE_PREFIX,
};
use std::sync::Arc;

use crate::types::Sha256Hex;
use crate::types::{HeldRow, RecordOrder};
use base64::Engine as _;

/// What the retained result owning a subscription still discloses: the rows it keeps, the rows
/// its previous version disclosed and this one no longer does, and its key.
#[derive(Default)]
pub(super) struct ResultDisclosure<'a> {
    pub(super) retained: FxHashSet<RemoteMember>,
    pub(super) released: FxHashSet<RemoteMember>,
    pub(super) replacing_result_key: Option<&'a str>,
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
                schedules,
                projections,
                merge,
            } => self.validate_remote_push_applied(ids, schedules, projections, merge)?,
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
        merge: &[crate::types::MergeRemoteWrite],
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
        let mut effect_ids: FxHashSet<(&str, &str, &str, &str)> = FxHashSet::default();
        for write in merge {
            self.replicated_def(&write.table)?;
            if write.id.is_empty()
                || write.field.is_empty()
                || write.effect_id.is_empty()
                || write.payload.is_empty()
                || Sha256Hex::decode(&write.hash).is_none()
                || hex(&Sha256::digest(&write.payload)) != write.hash
                || !effect_ids.insert((
                    write.table.as_str(),
                    write.id.as_str(),
                    write.field.as_str(),
                    write.effect_id.as_str(),
                ))
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push settlement contains an invalid or duplicate merge effect"
                        .to_owned(),
                ));
            }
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
        let mut server_rev_ids = FxHashSet::default();
        for target in targets {
            self.replicated_def(&target.table)?;
            if target.local_document_id.is_empty()
                || !row_ids.insert((target.table.as_str(), target.local_document_id.as_str()))
                || target
                    .server_rev_id
                    .as_deref()
                    .is_some_and(|rev_id| rev_id.is_empty() || !server_rev_ids.insert(rev_id))
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push rejection contains an invalid or duplicate row or rev".to_owned(),
                ));
            }
        }
        for projection in projections {
            self.replicated_def(&projection.table)?;
        }
        Ok(())
    }

    pub(super) fn observe_authoritative_clocks(&self, records: &[AuthoritativeRow]) {
        let mut clock = self.clock.lock();
        for value in records
            .iter()
            .filter_map(|record| record.logical_clock)
            .filter(|value| value.is_finite())
        {
            clock.observe(value);
        }
    }
}

// Adopting one authoritative row writes its projection and mapping when the server has a row,
// its deletion when the server has none, and drops the stale local rows either way.
fn adopt_batch(
    table: &TableDef,
    record: &AuthoritativeRow,
    local_id: &str,
    stale_document_ids: &FxHashSet<String>,
) -> Result<WriteBatch, StorageError> {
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
    Ok(match &record.row {
        Some(row) => WriteBatch {
            doc_writes: vec![DocWrite::decode(
                table,
                local_id,
                row,
                record.received_time,
            )?],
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

fn validate_pull_merge_change(
    change: &crate::types::RemoteMergeChange,
) -> Result<(), StorageError> {
    if change.epoch < 0 {
        return Err(StorageError::Unsatisfiable(
            "remote pull merge epoch must be nonnegative".to_owned(),
        ));
    }
    if let Some(checkpoint) = &change.checkpoint {
        if checkpoint.bytes.is_empty()
            || Sha256Hex::decode(&checkpoint.hash).is_none()
            || checkpoint
                .through_cursor
                .as_deref()
                .is_some_and(str::is_empty)
            || hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash
        {
            return Err(StorageError::Unsatisfiable(
                "remote checkpoint is invalid".to_owned(),
            ));
        }
    }
    // The effects one hosted commit applied share its cursor and travel together; only the
    // checkpoint's cursor is a boundary the first effect must stand past.
    let folded = change
        .checkpoint
        .as_ref()
        .and_then(|checkpoint| checkpoint.through_cursor.as_deref());
    let mut previous: Option<&str> = None;
    let mut effect_ids = FxHashSet::default();
    for effect in &change.effects {
        if effect.effect_id.is_empty()
            || effect.cursor.is_empty()
            || effect.payload.is_empty()
            || Sha256Hex::decode(&effect.hash).is_none()
            || hex(&Sha256::digest(&effect.payload)) != effect.hash
            || !effect_ids.insert(effect.effect_id.as_str())
            || folded.is_some_and(|cursor| effect.cursor.as_str() <= cursor)
            || previous.is_some_and(|cursor| effect.cursor.as_str() < cursor)
        {
            return Err(StorageError::Unsatisfiable(
                "remote pull contains an invalid causal effect page".to_owned(),
            ));
        }
        previous = Some(effect.cursor.as_str());
    }
    if change
        .accepted_cursor
        .as_deref()
        .is_some_and(|cursor| cursor.is_empty() || previous.is_some_and(|last| last > cursor))
    {
        return Err(StorageError::Unsatisfiable(
            "remote pull accepted cursor does not cover its causal page".to_owned(),
        ));
    }
    pull_groups_in_scope(change)
}

/// Every group a pulled checkpoint or tail carries names the change's epoch and lineage; one
/// naming another epoch would stand on a generation this manifest is not, and one naming another
/// lineage was authored for another field.
fn pull_groups_in_scope(change: &crate::types::RemoteMergeChange) -> Result<(), StorageError> {
    let epoch = change.epoch.to_string();
    let malformed =
        || StorageError::Unsatisfiable("remote pull carries a malformed group".to_owned());
    let checkpoint = change
        .checkpoint
        .as_ref()
        .map(|checkpoint| merge::checkpoint::Checkpoint::decode(&checkpoint.bytes))
        .transpose()
        .map_err(|_| malformed())?;
    let effects = change
        .effects
        .iter()
        .map(|effect| merge::Update::decode(&effect.payload))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| malformed())?;
    let frames = checkpoint
        .iter()
        .flat_map(|checkpoint| checkpoint.frames().iter().copied())
        .chain(effects.iter().flat_map(merge::Update::frames));
    for frame in frames {
        let group = merge::decode_group(frame).map_err(|_| malformed())?;
        if group.epoch != epoch {
            return Err(StorageError::Inadmissible(merge::Refusal::ForeignEpoch));
        }
        if group.lineage != change.lineage {
            return Err(StorageError::Inadmissible(merge::Refusal::ForeignField));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct PullEpoch {
    new: bool,
    previous: i64,
    replaced: bool,
    held_changed: bool,
}

// Observation only moves forward; a page planned before a later one landed still carries
// effects that are imported by identity, so it is never dropped, only its cursor is. Returns
// whether the manifest's accepted cursor moved.
fn advance_accepted_cursor(
    manifest: &mut crate::types::MergeFieldManifest,
    accepted: Option<&str>,
    last_effect: Option<&str>,
) -> Result<bool, StorageError> {
    let Some(cursor) = accepted else {
        return Ok(false);
    };
    if cursor.is_empty() || last_effect.is_some_and(|previous| previous > cursor) {
        return Err(StorageError::Unsatisfiable(
            "remote merge accepted cursor does not cover its checkpoint and effects".to_owned(),
        ));
    }
    if manifest
        .accepted_cursor
        .as_deref()
        .is_none_or(|previous| previous < cursor)
    {
        manifest.accepted_cursor = Some(cursor.to_owned());
        return Ok(true);
    }
    Ok(false)
}

impl Txn<'_> {
    fn write_projection_head(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
        existing: Option<&RowHead>,
        current_rev_id: String,
    ) -> Result<(), StorageError> {
        let head = RowHead {
            current_rev_id,
            server_base: Some(record.plain_hash.clone()),
            server_row: record.row.clone(),
            current_node_id: record.current_node_id.clone(),
            current_root_id: record.current_root_id.clone(),
            local_document_id: local_id.to_owned(),
            projection_hash: record.projection_hash.clone(),
            server_document_id: record.server_document_id.clone(),
            table: record.table.clone(),
            updated_time: record.received_time,
            logical_clock: record.clock(existing),
        };
        self.remote_doc_write(&head, existing)?;
        self.origin_remote_projection_write(&head)
    }

    // A dirty local edit under an adopted authoritative row is archived as a retained revision so
    // the server can settle it; its pending mark clears with it.
    fn archive_dirty_projection(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
        dirty: LocalEditBase,
        reroots: &mut Vec<crate::types::RetainedRevision>,
    ) -> Result<(), StorageError> {
        self.materialize_dirty_head_for_row(&record.table, local_id)?;
        let base_root_id = dirty.root_id.or_else(|| record.current_root_id.clone());
        if let Some(archived_rev_id) = self.archive_current_rev(
            &record.table,
            local_id,
            ArchivedRev {
                base_root_id,
                base_node_id: dirty.node_id,
                ..ArchivedRev::default()
            },
            record.received_time,
        )? {
            reroots.push(crate::types::RetainedRevision {
                table: record.table.clone(),
                local_document_id: local_id.to_owned(),
                archived_rev_id,
                server_rev_id: None,
            });
        }
        self.clear_pending_row(&record.table, local_id)
    }

    // The local row a pulled merge change lands on, and whether that row is being deleted
    // locally. A field the schema does not declare is skipped; a row the server never projected
    // cannot receive one.
    fn pull_target(
        &self,
        change: &crate::types::RemoteMergeChange,
        now_ms: i64,
    ) -> Result<Option<(String, bool)>, StorageError> {
        let definition = self.store().def(&change.table)?;
        let Some(field) = definition
            .merge_fields
            .iter()
            .find(|field| field.field == change.field)
        else {
            return Ok(None);
        };
        if field.kind != change.kind {
            return Err(StorageError::Unsatisfiable(format!(
                "remote pull changed merge kind for {}.{}",
                change.table, change.field
            )));
        }
        let local_id = self
            .projection_map_remote_id(&change.table, &change.document_id, None, now_ms)?
            .local_id;
        let local_row = self.doc_read(&change.table, &local_id)?;
        let pending_delete = local_row.is_none()
            && self
                .read_dirty_head(&change.table, &local_id)?
                .is_some_and(|head| head.change.op == RowChangeOp::Delete);
        if self.remote_doc_read(&change.table, &local_id)?.is_none()
            || (local_row.is_none() && !pending_delete)
        {
            return Err(StorageError::Unsatisfiable(format!(
                "remote pull merge field {}.{} has no authoritative projection",
                change.table, change.document_id
            )));
        }
        Ok(Some((local_id, pending_delete)))
    }

    // The manifest a pull page lands on: the existing one carried forward, or a fresh one for a
    // field this replica has never seen. A page older than the local epoch is ignored, and an
    // epoch cannot be replaced under local effects still waiting to settle.
    fn pull_manifest(
        &self,
        change: &crate::types::RemoteMergeChange,
        local_id: &str,
    ) -> Result<
        Option<(
            crate::types::MergeFieldManifest,
            crate::field::MergeField,
            PullEpoch,
        )>,
        StorageError,
    > {
        let existing =
            self.merge_manifest_read(&FieldAt::new(&change.table, local_id, &change.field))?;
        if let Some(existing) = &existing {
            if existing.kind != change.kind {
                return Err(StorageError::Unsatisfiable(
                    "remote pull changed merge manifest kind".to_owned(),
                ));
            }
            if existing.epoch > change.epoch {
                return Ok(None);
            }
            if existing.epoch < change.epoch && self.merge_repository_has_pending(existing)? {
                return Err(StorageError::Unsatisfiable(
                    "remote pull cannot replace an epoch with pending local effects".to_owned(),
                ));
            }
        }
        let epoch = PullEpoch {
            new: existing.is_none(),
            previous: existing.as_ref().map_or(change.epoch, |value| value.epoch),
            replaced: existing
                .as_ref()
                .is_some_and(|value| value.epoch != change.epoch),
            held_changed: false,
        };
        let materialized = existing
            .as_ref()
            .filter(|value| value.epoch == change.epoch)
            .map(|value| self.merge_field_current(value).map(|(field, _)| field))
            .transpose()?
            .unwrap_or_else(|| crate::field::MergeField::default().scoped(change.lineage));
        let mut manifest = existing.unwrap_or(crate::types::MergeFieldManifest {
            table: change.table.clone(),
            row_id: local_id.to_owned(),
            field: change.field.clone(),
            kind: change.kind,
            epoch: change.epoch,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
            held: !change.lazy,
        });
        // A disclosed page carries the field's history at its epoch, however short: from here on
        // this replica holds the field. A lazy page never changes what a replica holds.
        let held_changed = !change.lazy && !manifest.held;
        manifest.held |= !change.lazy;
        let epoch = PullEpoch {
            held_changed,
            ..epoch
        };
        if epoch.replaced {
            manifest.epoch = change.epoch;
            manifest.frontier.clear();
            manifest.accepted_frontier.clear();
            manifest.accepted_cursor = None;
            manifest.checkpoint = None;
        }
        Ok(Some((manifest, materialized, epoch)))
    }

    fn pull_lineage(
        &self,
        change: &crate::types::RemoteMergeChange,
        local_id: &str,
        epoch: PullEpoch,
        manifest_epoch: i64,
    ) -> Result<(), StorageError> {
        let scope = if epoch.new {
            self.merge_lineage_ensure(&FieldAt::new(&change.table, local_id, &change.field))?
        } else {
            self.merge_lineage_transition(
                &FieldAt::new(&change.table, local_id, &change.field),
                epoch.previous,
                manifest_epoch,
            )?
        };
        if i64::try_from(scope.epoch).ok() != Some(manifest_epoch) {
            return Err(StorageError::Unsatisfiable(
                "remote merge lineage epoch does not match its manifest".to_owned(),
            ));
        }
        Ok(())
    }

    // A checkpoint the manifest does not already reference replaces the materialized field, and
    // the journal records the replacement as a baseline for a new field or a restore otherwise.
    fn admit_pull_checkpoint(
        &self,
        change: &crate::types::RemoteMergeChange,
        local_id: &str,
        now_ms: i64,
        manifest: &mut crate::types::MergeFieldManifest,
        materialized: &mut crate::field::MergeField,
        epoch: PullEpoch,
    ) -> Result<bool, StorageError> {
        let Some(checkpoint) = &change.checkpoint else {
            return Ok(false);
        };
        let checkpoint = crate::types::MergeCheckpoint {
            table: change.table.clone(),
            row_id: local_id.to_owned(),
            field: change.field.clone(),
            kind: change.kind,
            epoch: change.epoch,
            hash: checkpoint.hash.clone(),
            through_cursor: checkpoint.through_cursor.clone(),
            bytes: checkpoint.bytes.clone(),
            created_time: now_ms,
        };
        self.merge_checkpoint_write(&checkpoint)?;
        let reference = crate::types::MergeCheckpointRef {
            hash: checkpoint.hash.clone(),
            through_cursor: checkpoint.through_cursor.clone(),
        };
        if manifest.checkpoint.as_ref() == Some(&reference) {
            return Ok(false);
        }
        let before = materialized.fork();
        materialized.admit_checkpoint(manifest.kind, &checkpoint.bytes)?;
        manifest.checkpoint = Some(reference);
        if !epoch.new {
            manifest.advance()?;
        }
        manifest.frontier = materialized.frontier();
        manifest.accepted_frontier =
            materialized.frontier_without(&self.merge_pending_group_ids(manifest)?);
        self.merge_manifest_write(manifest)?;
        let origin = if epoch.new {
            merge::change::ChangeOrigin::Baseline(merge::change::BaselineOrigin {
                tag: merge::change::BaselineTag::Baseline,
            })
        } else {
            merge::change::ChangeOrigin::Restore(merge::change::RestoreOrigin {
                tag: merge::change::RestoreTag::Restore,
                previous_epoch: epoch.previous.to_string(),
                epoch: change.epoch.to_string(),
            })
        };
        let journal = crate::field::MergeChangeVersion::derive(
            &before,
            materialized,
            change.kind,
            change.epoch,
            manifest.version,
            origin,
        )?;
        if !journal.items.is_empty() {
            self.merge_change_version_write(
                &FieldAt::new(&change.table, local_id, &change.field),
                change.kind,
                &journal,
            )?;
        }
        Ok(true)
    }

    /// Imports the admitted effects of a page into the field; whether any wrote an import group.
    fn import_pull_effects(
        &self,
        field: MergeChangeField<'_>,
        change: &crate::types::RemoteMergeChange,
        admit_effect: &[bool],
        manifest: &mut crate::types::MergeFieldManifest,
        materialized: &mut crate::field::MergeField,
        pending: &std::collections::HashSet<String>,
    ) -> Result<bool, StorageError> {
        let mut wrote_import_group = false;
        for effect in change
            .effects
            .iter()
            .zip(admit_effect)
            .filter_map(|(e, admit)| admit.then_some(e))
        {
            wrote_import_group |=
                self.merge_import_update_changes(field, manifest, materialized, &effect.payload)?;
        }
        if wrote_import_group {
            manifest.accepted_frontier = materialized.frontier_without(pending);
            manifest.frontier = materialized.frontier();
            self.merge_manifest_write(manifest)?;
        }
        Ok(wrote_import_group)
    }

    // Each effect is written at its server cursor; the ones already applied locally are this
    // replica's own settled effects and are not imported again.
    fn write_pull_effects<'a>(
        &self,
        change: &'a crate::types::RemoteMergeChange,
        local_id: &str,
        now_ms: i64,
        previous_cursor: &mut Option<&'a str>,
    ) -> Result<Vec<bool>, StorageError> {
        let mut admit = Vec::with_capacity(change.effects.len());
        for effect in &change.effects {
            if effect.cursor.is_empty()
                || previous_cursor.is_some_and(|previous| effect.cursor.as_str() < previous)
            {
                return Err(StorageError::Unsatisfiable(
                    "remote merge effects are not ordered by append cursor".to_owned(),
                ));
            }
            let at = FieldAt::new(&change.table, local_id, &change.field);
            for actor_id in crate::field::update_actors(&effect.payload)? {
                self.merge_actor_bind(&at, change.epoch, &actor_id)?;
            }
            let already_applied =
                self.merge_remote_effect_write(change, local_id, effect, now_ms)?;
            admit.push(!already_applied);
            *previous_cursor = Some(effect.cursor.as_str());
        }
        Ok(admit)
    }

    pub(super) fn write_push_envelope(
        &self,
        options: &CommitOptions,
        result: &CommitResult,
    ) -> Result<(), StorageError> {
        let Some(push) = options.push() else {
            return Ok(());
        };
        let envelope_json = push.json.as_str();
        let now_ms = push.now_ms;
        let mutation_id = push.mutation_id.as_str();
        let mut envelope: serde_json::Value =
            serde_json::from_str(envelope_json).map_err(|error| StorageError::Decode {
                expected: "push envelope JSON",
                index: 0,
                got: error.to_string(),
            })?;
        let object = envelope
            .as_object_mut()
            .ok_or_else(|| StorageError::Decode {
                expected: "push envelope object",
                index: 0,
                got: envelope_json.chars().take(32).collect(),
            })?;
        if object.get("mutationId").and_then(serde_json::Value::as_str) != Some(mutation_id) {
            return Err(StorageError::Unsatisfiable(
                "push envelope mutation id does not match commit".to_owned(),
            ));
        }
        object.insert(
            "commitSeq".to_owned(),
            serde_json::Value::from(result.commit_seq),
        );
        if !object.get("merge").is_some_and(serde_json::Value::is_array) {
            return Err(StorageError::Decode {
                expected: "push envelope merge array",
                index: 0,
                got: "missing merge".to_owned(),
            });
        }
        object.insert(
            "merge".to_owned(),
            merge_effect_reference_encode(&result.merge_ops),
        );
        for checkpoint in json_array_values_mut(&mut envelope, "revisionCheckpoints")? {
            self.revision_checkpoint_blob_write(mutation_id, checkpoint)?;
        }
        let envelope_json =
            serde_json::to_string(&envelope).map_err(|error| StorageError::Decode {
                expected: "encoded push envelope",
                index: 0,
                got: error.to_string(),
            })?;
        self.driver.execute(
            sql::replication::WRITE_REMOTE_CURSOR,
            vec![
                text_value(self.identity_key),
                text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}")),
                Value::from_i64(result.commit_seq),
                text_value(&envelope_json),
                Value::from_i64(now_ms),
            ],
        )?;
        self.origin_write(
            OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            envelope_json.as_bytes(),
        )
    }

    pub(super) fn revision_checkpoint_blob_write(
        &self,
        mutation_id: &str,
        checkpoint: &mut serde_json::Value,
    ) -> Result<(), StorageError> {
        let ordinal = checkpoint
            .get("ordinal")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| json_decode("revision checkpoint ordinal"))?;
        for snapshot in json_array_values_mut(checkpoint, "snapshots")? {
            let snapshot = snapshot
                .as_object_mut()
                .ok_or_else(|| json_decode("revision checkpoint snapshot"))?;
            let field = json_map_str(snapshot, "field", "revision checkpoint field")?;
            let hash = json_map_str(snapshot, "hash", "revision checkpoint hash")?;
            let bytes = json_bytes(snapshot.get("bytes"), "revision checkpoint bytes")?;
            if hex(&Sha256::digest(&bytes)) != hash {
                return Err(StorageError::Unsatisfiable(
                    "revision checkpoint hash does not match its bytes".to_owned(),
                ));
            }
            let blob_key = format!("revision-checkpoint/{mutation_id}/{ordinal}/{field}/{hash}");
            self.driver.execute(
                sql::ledger::WRITE_BLOB,
                vec![
                    text_value(self.identity_key),
                    text_value(&blob_key),
                    Value::Blob(bytes),
                ],
            )?;
            snapshot.remove("bytes");
            snapshot.insert("blobKey".to_owned(), serde_json::Value::String(blob_key));
        }
        Ok(())
    }

    pub(super) fn hydrate_push_envelope(
        &self,
        envelope_json: &str,
    ) -> Result<String, StorageError> {
        let mut envelope =
            serde_json::from_str::<serde_json::Value>(envelope_json).map_err(|error| {
                StorageError::Decode {
                    expected: "queued push envelope JSON",
                    index: 0,
                    got: error.to_string(),
                }
            })?;
        for effect in json_array_values_mut(&mut envelope, "merge")? {
            let effect = effect.as_object_mut().ok_or_else(|| StorageError::Decode {
                expected: "queued push merge effect",
                index: 0,
                got: "non-object effect".to_owned(),
            })?;
            let payload = self.merge_effect_payload_read(effect)?;
            effect.insert(
                "payload".to_owned(),
                serde_json::json!({ "$bytes": base64::engine::general_purpose::STANDARD.encode(payload) }),
            );
        }
        for checkpoint in json_array_values_mut(&mut envelope, "revisionCheckpoints")? {
            for snapshot in json_array_values_mut(checkpoint, "snapshots")? {
                let snapshot = snapshot
                    .as_object_mut()
                    .ok_or_else(|| json_decode("queued revision checkpoint snapshot"))?;
                let bytes = self.revision_checkpoint_blob_read(snapshot)?;
                snapshot.insert(
                    "bytes".to_owned(),
                    serde_json::json!({ "$bytes": base64::engine::general_purpose::STANDARD.encode(bytes) }),
                );
                snapshot.remove("blobKey");
            }
        }
        serde_json::to_string(&envelope).map_err(|error| StorageError::Decode {
            expected: "hydrated push envelope JSON",
            index: 0,
            got: error.to_string(),
        })
    }

    pub(super) fn revision_checkpoint_blob_read(
        &self,
        snapshot: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<Vec<u8>, StorageError> {
        if snapshot.contains_key("bytes") {
            return Err(StorageError::Unsatisfiable(
                "queued revision checkpoint retained snapshot bytes".to_owned(),
            ));
        }
        let blob_key = json_map_str(snapshot, "blobKey", "queued revision checkpoint blobKey")?;
        let expected_hash = json_map_str(snapshot, "hash", "queued revision checkpoint hash")?;
        let bytes = self
            .driver
            .run_row(
                sql::ledger::READ_BLOB,
                vec![text_value(self.identity_key), text_value(blob_key)],
                |row| Ok(row.blob(0)?.to_vec()),
            )?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("queued revision checkpoint blob is absent".to_owned())
            })?;
        if hex(&Sha256::digest(&bytes)) != expected_hash {
            return Err(StorageError::Unsatisfiable(
                "queued revision checkpoint blob hash does not match its reference".to_owned(),
            ));
        }
        Ok(bytes)
    }

    pub(super) fn remote_settlement_write(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        let commit_seq = self.remote_push_commit_seq(settlement)?;
        let projection = match &settlement.outcome {
            RemoteSettlementOutcome::Applied {
                ids,
                schedules,
                projections,
                merge,
            } => {
                self.remote_push_apply(settlement, commit_seq, ids, schedules, projections, merge)?
            }
            RemoteSettlementOutcome::Rejected {
                rejection,
                schedules,
                targets,
                projections,
            } => {
                self.driver.execute(
                    sql::ledger::REJECT_MUTATION,
                    vec![
                        text_value(MutationStatus::Rejected.as_str().to_owned()),
                        text_value(rejection.code().to_owned()),
                        text_value(self.identity_key),
                        text_value(&settlement.mutation_id),
                        text_value(MutationStatus::Committed.as_str().to_owned()),
                    ],
                )?;
                self.remote_push_reject(settlement, commit_seq, schedules, targets, projections)?
            }
        };
        Ok(RemoteSettlementWriteResult { projection })
    }

    pub(super) fn remote_push_commit_seq(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<i64, StorageError> {
        let watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{}", settlement.mutation_id);
        let commit_seq = self
            .driver
            .run_row(
                sql::replication::READ_REMOTE_COMMIT_SEQ,
                vec![text_value(self.identity_key), text_value(watermark)],
                |row| row.int(0),
            )?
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
        commit_seq: i64,
        ids: &[crate::types::RemoteIdMapping],
        schedules: &[crate::types::RemoteScheduleMapping],
        projections: &[AuthoritativeRow],
        merge: &[crate::types::MergeRemoteWrite],
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        self.schedule_remote_complete(schedules, settlement.now_ms)?;
        for mapping in ids {
            self.projection_map_remote_id(
                &mapping.table,
                &mapping.server_document_id,
                Some(&mapping.local_document_id),
                settlement.now_ms,
            )?;
        }
        for projection in projections
            .iter()
            .filter(|projection| projection.row.is_none())
        {
            let mapping = self.projection_map_remote_id(
                &projection.table,
                &projection.server_document_id,
                projection.local_document_id.as_deref(),
                settlement.now_ms,
            )?;
            let confirmed_own_delete = self
                .read_dirty_head(&projection.table, &mapping.local_id)?
                .is_some_and(|head| {
                    head.updated_commit_seq == settlement.expected_commit_seq
                        && head.change.op == RowChangeOp::Delete
                });
            if confirmed_own_delete {
                self.driver.execute(
                    sql::merge_state::DELETE_LOCAL_FIELDS_ROW,
                    vec![
                        text_value(self.identity_key),
                        text_value(&projection.table),
                        text_value(mapping.local_id),
                    ],
                )?;
            }
        }
        let projection = self.remote_settle_applied(projections, settlement.expected_commit_seq)?;
        self.remote_push_complete(&settlement.mutation_id, merge, commit_seq)?;
        Ok(projection)
    }

    pub(super) fn remote_push_reject(
        &self,
        settlement: &RemoteSettlementWrite,
        commit_seq: i64,
        schedules: &[String],
        targets: &[crate::types::RemoteRowTarget],
        projections: &[AuthoritativeRow],
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        for job_id in schedules {
            self.schedule_fail(job_id, settlement.now_ms)?;
        }
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        for target in targets {
            let (reroot, commit) = self.remote_settle_rejected_dirty(
                &target.table,
                &target.local_document_id,
                target.server_rev_id.as_deref(),
                target.retain,
                settlement.expected_commit_seq,
                settlement.now_ms,
            )?;
            reroots.extend(reroot);
            committed.extend(commit);
        }
        self.merge_reject_envelope(&settlement.mutation_id)?;
        let authoritative =
            self.remote_settle_applied(projections, settlement.expected_commit_seq)?;
        committed.extend(authoritative.committed);
        reroots.extend(authoritative.reroots);
        self.remote_push_complete(&settlement.mutation_id, &[], commit_seq)?;
        Ok(AuthoritativeApplyResult { committed, reroots })
    }

    pub(super) fn remote_push_complete(
        &self,
        op_id: &str,
        merge: &[crate::types::MergeRemoteWrite],
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        let push_watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{op_id}");
        let revision_blob_keys = self
            .driver
            .run_row(
                sql::replication::READ_REMOTE_CURSOR,
                vec![text_value(self.identity_key), text_value(&push_watermark)],
                |row| row.optional_text(0),
            )?
            .flatten()
            .map(|json| revision_checkpoint_blob_keys(&json))
            .transpose()?;
        for write in merge {
            self.merge_effect_settle(write)?;
        }
        self.driver.execute(
            sql::replication::DELETE_REMOTE_CURSOR,
            vec![text_value(self.identity_key), text_value(push_watermark)],
        )?;
        for blob_key in revision_blob_keys.unwrap_or_default() {
            self.driver.execute(
                sql::ledger::DELETE_BLOB,
                vec![text_value(self.identity_key), text_value(blob_key)],
            )?;
        }
        self.origin_delete(OriginKind::PushEnvelope, op_id.as_bytes())?;
        self.origin_delete(OriginKind::Mutation, op_id.as_bytes())?;
        for write in merge {
            self.origin_delete(
                OriginKind::MergeEffect,
                &origin_key(&[
                    commit_seq.to_be_bytes().as_slice(),
                    write.table.as_bytes(),
                    write.id.as_bytes(),
                    write.field.as_bytes(),
                    write.effect_id.as_bytes(),
                ]),
            )?;
        }
        Ok(())
    }

    // The settlement says the deployment applied this replica's own effect and nothing more:
    // where it sits in the field's log, and what other authors appended around it, is learned
    // from a pull. Acceptance changes no held group, only which of them are still pending, so the
    // field carries over from the version before and only the frontiers are recomputed.
    fn merge_effect_settle(
        &self,
        write: &crate::types::MergeRemoteWrite,
    ) -> Result<(), StorageError> {
        let mut manifest = self
            .merge_manifest_read(&FieldAt::new(&write.table, &write.id, &write.field))?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "settled merge field is missing: {}.{}:{}",
                    write.table, write.field, write.id
                ))
            })?;
        if manifest.kind != write.kind {
            return Err(StorageError::Unsatisfiable(
                "settled merge effect changed its field kind".to_owned(),
            ));
        }
        self.merge_effect_accept(
            &FieldAt::new(&write.table, &write.id, &write.field),
            manifest.epoch,
            &write.effect_id,
            &write.hash,
        )?;
        let (hydrated, bytes) = self.merge_field_current(&manifest)?;
        manifest.advance()?;
        manifest.accepted_frontier =
            hydrated.frontier_without(&self.merge_pending_group_ids(&manifest)?);
        manifest.frontier = hydrated.frontier();
        self.merge_manifest_write(&manifest)?;
        self.hydrated_field_stage(&manifest, hydrated, bytes)?;
        Ok(())
    }

    pub(super) fn remote_settle_rejected_dirty(
        &self,
        table: &str,
        local_id: &str,
        server_rev_id: Option<&str>,
        retain: bool,
        expected_commit_seq: i64,
        now_ms: i64,
    ) -> Result<(Option<crate::types::RetainedRevision>, Option<CommitResult>), StorageError> {
        Ident::decode(table)?;
        if self
            .read_dirty_head(table, local_id)?
            .is_some_and(|head| head.updated_commit_seq != expected_commit_seq)
        {
            return Ok((None, None));
        }
        let Some(dirty) = self.read_pending_local_edit(table, local_id)? else {
            return Ok((None, None));
        };
        let projection = self.remote_doc_read(table, local_id)?;
        let accepted_row = projection
            .as_ref()
            .and_then(|state| state.server_row.clone());
        let current_root_id = projection
            .as_ref()
            .and_then(|state| state.current_root_id.clone());
        let base_root_id = dirty.root_id.or_else(|| current_root_id.clone());
        let base_node_id = dirty.node_id;
        let reroot = if retain {
            self.materialize_dirty_head_for_row(table, local_id)?;
            self.archive_current_rev(
                table,
                local_id,
                ArchivedRev {
                    server_rev_id: server_rev_id.map(str::to_owned),
                    base_root_id,
                    base_node_id,
                    ..ArchivedRev::default()
                },
                now_ms,
            )?
            .map(|archived_rev_id| crate::types::RetainedRevision {
                table: table.to_owned(),
                local_document_id: local_id.to_owned(),
                archived_rev_id,
                server_rev_id: server_rev_id.map(str::to_owned),
            })
        } else {
            None
        };
        let batch = match accepted_row.as_ref() {
            Some(row) => WriteBatch {
                doc_writes: vec![DocWrite::decode(
                    self.store().def(table)?.as_ref(),
                    local_id,
                    row,
                    now_ms,
                )?],
                ..WriteBatch::default()
            },
            None => WriteBatch {
                deletes: vec![DeleteIn {
                    table: table.to_owned(),
                    id: local_id.to_owned(),
                }],
                ..WriteBatch::default()
            },
        };
        let restored = self.commit(
            &batch,
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        if accepted_row.is_some() {
            self.clear_current_rev(table, local_id)?;
        } else {
            self.rev_delete_current(table, local_id)?;
            self.origin_delete(
                OriginKind::RemoteProjection,
                &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            )?;
        }
        self.clear_pending_row(table, local_id)?;
        Ok((reroot, Some(restored)))
    }

    pub(super) fn merge_reject_envelope(&self, mutation_id: &str) -> Result<(), StorageError> {
        let payload = self
            .driver
            .run_row(
                sql::replication::READ_REMOTE_CURSOR,
                vec![
                    text_value(self.identity_key),
                    text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}")),
                ],
                |row| row.optional_text(0),
            )?
            .flatten()
            .ok_or_else(|| {
                StorageError::Unsatisfiable("rejected push envelope is missing".to_owned())
            })?;
        let envelope = serde_json::from_str::<serde_json::Value>(&payload)
            .map_err(|error| json_decode(&error.to_string()))?;
        let mut changed = FxHashSet::default();
        for reference in envelope
            .get("merge")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let table = json_str(reference, "table")?;
            let row_id = json_str(reference, "rowId")?;
            let field = json_str(reference, "field")?;
            let effect_id = json_str(reference, "effectId")?;
            let hash = json_str(reference, "hash")?;
            let manifest = self
                .merge_manifest_read(&FieldAt::new(table, row_id, field))?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("rejected merge field is missing".to_owned())
                })?;
            let effect = self
                .merge_effect_read(&FieldAt::new(table, row_id, field), effect_id)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("rejected merge effect is missing".to_owned())
                })?;
            if effect.hash != hash {
                return Err(StorageError::Unsatisfiable(
                    "rejected merge effect hash does not match its queued reference".to_owned(),
                ));
            }
            self.merge_reject_descendants(&FieldAt::new(table, row_id, field), effect_id)?;
            changed.insert((table.to_owned(), row_id.to_owned(), field.to_owned()));
            match effect.status {
                crate::types::MergeEffectStatus::Pending => {
                    // The rejected counter can never be held, so a group naming it as its
                    // predecessor would break the actor chain; the field's writer starts a
                    // fresh actor instead of reusing a counter the deployment has seen.
                    self.merge_writer_rotate(&FieldAt::new(table, row_id, field), manifest.epoch)?;
                    self.driver.execute(
                        sql::merge_state::REJECT_EFFECT,
                        vec![
                            text_value(self.identity_key),
                            text_value(table),
                            text_value(row_id),
                            text_value(field),
                            Value::from_i64(manifest.epoch),
                            text_value(effect_id),
                        ],
                    )?;
                    changed.insert((table.to_owned(), row_id.to_owned(), field.to_owned()));
                }
                crate::types::MergeEffectStatus::Rejected => {}
                crate::types::MergeEffectStatus::Accepted
                | crate::types::MergeEffectStatus::Applied => {
                    return Err(StorageError::Unsatisfiable(
                        "rejected merge effect was already accepted".to_owned(),
                    ));
                }
            }
        }
        for (table, row_id, field) in changed {
            let mut manifest = self
                .merge_manifest_read(&FieldAt::new(&table, &row_id, &field))?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("rejected merge manifest is missing".to_owned())
                })?;
            manifest.advance()?;
            let (accepted, _) = self.merge_repository_hydrate_accepted(&manifest)?;
            let (hydrated, bytes) = self.merge_repository_hydrate(&manifest)?;
            manifest.accepted_frontier = accepted.frontier();
            manifest.frontier = hydrated.frontier();
            self.merge_manifest_write(&manifest)?;
            self.store().hydrated_field_cache.lock().insert(
                merge_hydrated_field_key(&manifest),
                hydrated,
                bytes,
            );
        }
        Ok(())
    }

    pub(super) fn remote_doc_page_write(
        &self,
        records: &[AuthoritativeRow],
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        let mut archived_current_local_ids = FxHashSet::default();
        for record in records {
            let mapping = self.projection_map_remote_id(
                &record.table,
                &record.server_document_id,
                record.local_document_id.as_deref(),
                record.received_time,
            )?;
            let local_id = mapping.local_id;
            let stale_document_ids = mapping.stale_document_ids;
            for stale_id in &stale_document_ids {
                self.detach_stale_projection_document(record, stale_id, &mut reroots)?;
            }
            let existing = self.remote_doc_read(&record.table, &local_id)?;
            let dirty_current = self.read_pending_local_edit(&record.table, &local_id)?;
            let remote_matches_dirty_base = dirty_current.as_ref().is_some_and(|dirty| {
                dirty.projection_hash.as_deref() == Some(record.plain_hash.as_str())
            });
            let order = if remote_matches_dirty_base {
                RecordOrder::Stale
            } else {
                record.order(existing.as_ref())
            };
            let order = if matches!(order, RecordOrder::Known)
                && record.row.is_some()
                && self.doc_read(&record.table, &local_id)?.is_none()
            {
                RecordOrder::Adopt
            } else {
                order
            };
            match order {
                RecordOrder::Stale => {}
                RecordOrder::Known => {
                    let current_rev_id = existing
                        .as_ref()
                        .map_or_else(|| "main".to_owned(), |state| state.current_rev_id.clone());
                    self.write_projection_head(
                        record,
                        &local_id,
                        existing.as_ref(),
                        current_rev_id,
                    )?;
                    self.clear_current_rev(&record.table, &local_id)?;
                }
                RecordOrder::Adopt => {
                    if let Some(dirty) = dirty_current
                        .filter(|_| archived_current_local_ids.insert(local_id.clone()))
                    {
                        self.archive_dirty_projection(record, &local_id, dirty, &mut reroots)?;
                    }
                    let table = self.store().def(&record.table)?;
                    committed.push(self.commit(
                        &adopt_batch(&table, record, &local_id, &stale_document_ids)?,
                        &CommitOptions {
                            source: CommitSource::Remote,
                            ..CommitOptions::default()
                        },
                    )?);
                    let mut previous = existing.as_ref();
                    if record.row.is_none() {
                        self.rev_delete_current(&record.table, &local_id)?;
                        previous = None;
                    }
                    self.write_projection_head(record, &local_id, previous, "main".to_owned())?;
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
        Ok(AuthoritativeApplyResult { committed, reroots })
    }

    /// Writes a subscription's membership as `members`, deleting and writing only the members
    /// that left or entered, against the committed membership the store keeps resident. Answers
    /// the members that entered, and deletes the projections of rows no result keeps.
    pub(super) fn membership_snapshot_write(
        &self,
        subscription: &str,
        members: &[RemoteMember],
        disclosure: &ResultDisclosure<'_>,
        now_ms: i64,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<(usize, Vec<RemoteMember>), StorageError> {
        let ResultDisclosure {
            retained,
            released,
            replacing_result_key,
        } = disclosure;
        let current = members.iter().cloned().collect::<FxHashSet<_>>();
        if current.len() != members.len() {
            return Err(StorageError::Unsatisfiable(
                "remote pull membership contains a duplicate row".to_owned(),
            ));
        }
        let previous = self.membership_read(subscription)?;
        let mut entered = current
            .iter()
            .filter(|member| !previous.contains(*member))
            .cloned()
            .collect::<Vec<_>>();
        entered.sort();
        for member in &entered {
            self.store().def(&member.table)?;
        }
        let mut exited = previous
            .iter()
            .filter(|member| !current.contains(*member))
            .cloned()
            .collect::<Vec<_>>();
        exited.sort();
        if entered.is_empty() && exited.is_empty() && released.is_empty() {
            return Ok((0, entered));
        }

        self.remote_subscription_state_digest_move(subscription, &entered, &exited)?;
        for member in &exited {
            self.driver.execute(
                sql::projections::DELETE_MEMBERSHIP,
                vec![
                    text_value(self.identity_key),
                    text_value(subscription),
                    text_value(&member.table),
                    text_value(&member.server_document_id),
                ],
            )?;
            self.origin_delete(
                OriginKind::RemoteMembership,
                &origin_key(&[
                    subscription.as_bytes(),
                    member.table.as_bytes(),
                    member.server_document_id.as_bytes(),
                ]),
            )?;
        }
        for chunk in entered.chunks(256) {
            let mut params = Vec::with_capacity(chunk.len() * 4);
            for member in chunk {
                params.extend([
                    text_value(self.identity_key),
                    text_value(subscription),
                    text_value(&member.table),
                    text_value(&member.server_document_id),
                ]);
            }
            self.driver
                .execute(&sql::projections::write_memberships(chunk.len()), params)?;
        }
        self.origin_remote_memberships_write(subscription, &entered)?;
        let current = Arc::new(current);
        self.subscription_state_write(self.membership_cache_key(subscription), &mut |state| {
            state.members = Some(Arc::clone(&current));
        });

        let mut projection_deleted = 0;
        let mut exited = exited.into_iter().collect::<FxHashSet<_>>();
        exited.extend(released.iter().cloned());
        let result_edges = if exited.is_empty() {
            FxHashSet::default()
        } else {
            self.result_edges_read(*replacing_result_key)?
        };
        for exited in &exited {
            if retained.contains(exited)
                || self.membership_row_has_edge(exited)?
                || result_edges.contains(exited)
            {
                continue;
            }
            if self.membership_projection_delete(exited, now_ms, projection)? {
                projection_deleted += 1;
            }
        }
        Ok((projection_deleted, entered))
    }

    fn membership_cache_key(&self, subscription: &str) -> (i64, String, String) {
        (
            self.driver.generation(),
            self.identity_key.read(),
            subscription.to_owned(),
        )
    }

    /// A subscription's committed membership: resident once read, read whole the first time.
    fn membership_read(
        &self,
        subscription: &str,
    ) -> Result<Arc<FxHashSet<RemoteMember>>, StorageError> {
        let key = self.membership_cache_key(subscription);
        if let Some(members) = self
            .store()
            .remote_state_cache
            .lock()
            .get(&key)
            .and_then(|state| state.members.as_ref())
        {
            return Ok(Arc::clone(members));
        }
        let mut members = FxHashSet::default();
        self.driver.run_rows(
            sql::projections::READ_MEMBERSHIP,
            vec![text_value(self.identity_key), text_value(subscription)],
            |row| {
                members.insert(RemoteMember {
                    table: row.text(0)?,
                    server_document_id: row.text(1)?,
                });
                Ok(())
            },
        )?;
        let members = Arc::new(members);
        self.subscription_state_write(key, &mut |state| state.members = Some(Arc::clone(&members)));
        Ok(members)
    }

    fn subscription_state_write(
        &self,
        key: (i64, String, String),
        write: &mut dyn FnMut(&mut SubscriptionState),
    ) {
        let mut cache = self.store().remote_state_cache.lock();
        if let Some(state) = cache.get_mut(&key) {
            write(state);
        } else {
            let mut state = SubscriptionState::default();
            write(&mut state);
            cache.insert(key, state);
        }
    }

    /// Forgets every resident membership, after a write that changed memberships wholesale.
    pub(super) fn membership_cache_clear(&self) {
        self.store().remote_state_cache.lock().clear();
    }

    pub(super) fn membership_row_has_edge(
        &self,
        member: &RemoteMember,
    ) -> Result<bool, StorageError> {
        Ok(self
            .driver
            .run_row(
                sql::projections::MEMBERSHIP_HAS_ROW,
                vec![
                    text_value(self.identity_key),
                    text_value(&member.table),
                    text_value(&member.server_document_id),
                ],
                |_| Ok(()),
            )?
            .is_some())
    }

    pub(super) fn remote_subscription_state_hash(
        &self,
        subscription: &str,
    ) -> Result<Vec<u8>, StorageError> {
        let cache_key = (
            self.driver.generation(),
            self.identity_key.read(),
            subscription.to_owned(),
        );
        if let Some(cached) = self
            .store()
            .remote_state_cache
            .lock()
            .get(&cache_key)
            .and_then(|state| state.digest)
        {
            return Ok(cached.finish());
        }
        let mut members = Vec::new();
        self.driver.run_rows(
            sql::projections::READ_MEMBERSHIP,
            vec![text_value(self.identity_key), text_value(subscription)],
            |row| {
                members.push(RemoteMember {
                    table: row.text(0)?,
                    server_document_id: row.text(1)?,
                });
                Ok(())
            },
        )?;
        let digest = self.remote_members_projection_digest(
            members,
            &format!("remote subscription {subscription}"),
        )?;
        self.subscription_state_write(cache_key, &mut |state| state.digest = Some(digest));
        Ok(digest.finish())
    }

    /// Moves a resident subscription digest by the members that entered and left, each by its
    /// projection head, before the membership changes: the digest is an xor, so a member leaves
    /// it as it entered. A member with no single head leaves the digest to be derived again.
    fn remote_subscription_state_digest_move(
        &self,
        subscription: &str,
        entered: &[RemoteMember],
        exited: &[RemoteMember],
    ) -> Result<(), StorageError> {
        let key = (
            self.driver.generation(),
            self.identity_key.read(),
            subscription.to_owned(),
        );
        let Some(mut digest) = self
            .store()
            .remote_state_cache
            .lock()
            .get_mut(&key)
            .and_then(|state| state.digest.take())
        else {
            return Ok(());
        };
        let owner = format!("remote subscription {subscription}");
        let mut moved = SubscriptionStateDigest::default();
        for member in entered.iter().chain(exited) {
            let held = self.remote_table_projection_digest_write(
                &member.table,
                std::slice::from_ref(member),
                &owner,
                &mut moved,
            );
            if matches!(held, Err(StorageError::IncompatibleStore(_))) {
                return Ok(());
            }
            held?;
        }
        for (target, source) in digest.xor.iter_mut().zip(moved.xor) {
            *target ^= source;
        }
        digest.count = (digest.count + entered.len() as u64).saturating_sub(exited.len() as u64);
        self.subscription_state_write(key, &mut |state| state.digest = Some(digest));
        Ok(())
    }

    pub(super) fn remote_subscription_state_cache_invalidate(&self, subscription: &str) {
        let generation = self.driver.generation();
        let identity = self.identity_key.read();
        if let Some(state) = self.store().remote_state_cache.lock().get_mut(&(
            generation,
            identity,
            subscription.to_owned(),
        )) {
            state.digest = None;
        }
    }

    pub(super) fn remote_subscription_state_cache_clear(&self) {
        for state in self.store().remote_state_cache.lock().values_mut() {
            state.digest = None;
        }
    }

    pub(super) fn remote_result_projection_hash(
        &self,
        result: &ResultEntry,
    ) -> Result<Vec<u8>, StorageError> {
        let members = result_disclosed_rows_from_paths(&result.paths)?
            .into_iter()
            .collect::<Vec<_>>();
        Ok(self
            .remote_members_projection_digest(members, &format!("retained result {}", result.key))?
            .finish())
    }

    pub(super) fn remote_members_projection_digest(
        &self,
        mut members: Vec<RemoteMember>,
        owner: &str,
    ) -> Result<SubscriptionStateDigest, StorageError> {
        members.sort_by(|left, right| {
            (&left.table, &left.server_document_id).cmp(&(&right.table, &right.server_document_id))
        });
        let mut digest = SubscriptionStateDigest::default();
        let mut table_start = 0;
        while table_start < members.len() {
            let table = members[table_start].table.clone();
            let table_end = members[table_start..]
                .iter()
                .position(|member| member.table != table)
                .map_or(members.len(), |offset| table_start + offset);
            let table_members = &members[table_start..table_end];
            self.remote_table_projection_digest_write(&table, table_members, owner, &mut digest)?;
            table_start = table_end;
        }
        Ok(digest)
    }

    // One indexed seek per member: turso 0.7 answers an `IN` list on a composite index by
    // seeking its prefix and filtering every row of the table against the list.
    pub(super) fn remote_table_projection_digest_write(
        &self,
        table: &str,
        members: &[RemoteMember],
        owner: &str,
        digest: &mut SubscriptionStateDigest,
    ) -> Result<(), StorageError> {
        for member in members {
            let mut found = 0;
            self.driver.run_rows(
                sql::projections::READ_PROJECTION_HEAD_BY_SERVER,
                vec![
                    text_value(self.identity_key),
                    text_value(table),
                    text_value(&member.server_document_id),
                ],
                |row| {
                    let projection = RowHead::decode(row)?;
                    digest.write(&remote_member_projection_hash(&projection));
                    digest.count += 1;
                    found += 1;
                    Ok(())
                },
            )?;
            match found {
                0 => {
                    return Err(StorageError::IncompatibleStore(format!(
                        "{owner} references missing projection {table}:{}",
                        member.server_document_id
                    )))
                }
                1 => {}
                _ => {
                    return Err(StorageError::IncompatibleStore(format!(
                        "{owner} references an ambiguous projection in table {table}"
                    )))
                }
            }
        }
        Ok(())
    }

    pub(super) fn remote_doc_id_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        self.driver.run_row(
            sql::projections::READ_PROJECTION_BY_SERVER,
            vec![
                text_value(self.identity_key),
                text_value(table),
                text_value(server_document_id),
            ],
            |row| row.text(0),
        )
    }

    pub(super) fn membership_projection_delete(
        &self,
        member: &RemoteMember,
        now_ms: i64,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<bool, StorageError> {
        let Some(local_id) = self.remote_doc_id_read(&member.table, &member.server_document_id)?
        else {
            return Ok(false);
        };
        if let Some(dirty) = self.read_pending_local_edit(&member.table, &local_id)? {
            self.materialize_dirty_head_for_row(&member.table, &local_id)?;
            if let Some(archived_rev_id) = self.archive_current_rev(
                &member.table,
                &local_id,
                ArchivedRev {
                    base_root_id: dirty.root_id,
                    base_node_id: dirty.node_id,
                    ..ArchivedRev::default()
                },
                now_ms,
            )? {
                projection.reroots.push(crate::types::RetainedRevision {
                    table: member.table.clone(),
                    local_document_id: local_id.clone(),
                    archived_rev_id,
                    server_rev_id: None,
                });
            }
            self.clear_pending_row(&member.table, &local_id)?;
        }
        let commit = self.commit(
            &WriteBatch {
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
        self.origin_delete(
            OriginKind::RemoteProjection,
            &origin_key(&[member.table.as_bytes(), local_id.as_bytes()]),
        )?;
        projection.committed.push(commit);
        Ok(true)
    }

    pub(super) fn validate_remote_pull(&self, pull: &RemotePageWrite) -> Result<(), StorageError> {
        let mut members = FxHashSet::default();
        for member in &pull.members {
            self.store().replicated_def(&member.table)?;
            if !members.insert((member.table.as_str(), member.server_document_id.as_str())) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull membership contains a duplicate row".to_owned(),
                ));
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
        let disclosed = result_disclosed_rows(pull.result.as_deref())?;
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

        let mut merge_fields = FxHashSet::default();
        for change in &pull.merge {
            if !members.contains(&(change.table.as_str(), change.document_id.as_str())) {
                return Err(StorageError::Unsatisfiable(format!(
                    "remote pull merge field {}:{} is outside complete membership",
                    change.table, change.document_id
                )));
            }
            validate_pull_merge_change(change)?;
            if !merge_fields.insert((
                change.table.as_str(),
                change.document_id.as_str(),
                change.field.as_str(),
            )) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains a duplicate merge field".to_owned(),
                ));
            }
        }
        let mut blob_keys = FxHashSet::default();
        for blob in &pull.blobs {
            if blob.key.is_empty() || !blob_keys.insert(blob.key.as_str()) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains an invalid or duplicate blob".to_owned(),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn remote_page_write(
        &self,
        pull: &RemotePageWrite,
    ) -> Result<RemotePageWriteResult, StorageError> {
        self.materialize_dirty_heads_in_tx()?;
        let mut projection = self.remote_doc_page_write(&pull.projections)?;

        let owning = pull
            .result
            .as_deref()
            .map(|entry| {
                Ok::<_, StorageError>(ResultEntry {
                    paths: result_paths_encode(&entry.paths, &pull.members)?,
                    ..entry.clone()
                })
            })
            .transpose()?;
        let retained = result_disclosed_rows(owning.as_ref())?;
        let disclosure = match owning.as_ref() {
            Some(entry) => {
                let previous = self
                    .result_read(&entry.key)?
                    .as_ref()
                    .map(|entry| result_disclosed_rows(Some(entry)))
                    .transpose()?
                    .unwrap_or_default();
                ResultDisclosure {
                    released: previous.difference(&retained).cloned().collect(),
                    retained,
                    replacing_result_key: Some(entry.key.as_str()),
                }
            }
            None => ResultDisclosure {
                retained,
                ..ResultDisclosure::default()
            },
        };
        let (projection_deleted, entered) = self.membership_snapshot_write(
            &pull.subscription,
            &pull.members,
            &disclosure,
            pull.received_time,
            &mut projection,
        )?;
        self.remote_page_disclosure_verify(pull, &entered)?;
        let merge = self.remote_pull_merge(&pull.merge, pull.received_time)?;

        for blob in &pull.blobs {
            self.driver.execute(
                sql::ledger::WRITE_BLOB,
                vec![
                    text_value(self.identity_key),
                    text_value(&blob.key),
                    Value::Blob(blob.bytes.clone()),
                ],
            )?;
        }

        let result_changed = match &owning {
            Some(entry) if self.result_write(entry)? => Some(entry.key.clone()),
            _ => None,
        };

        self.driver.execute(
            sql::replication::WRITE_REMOTE_CURSOR,
            vec![
                text_value(self.identity_key),
                text_value(remote_cursor_key_encode(&pull.subscription)),
                Value::from_i64(0),
                pull.cursor.clone().map_or(Value::Null, text_value),
                Value::from_i64(pull.received_time),
            ],
        )?;
        self.origin_remote_cursor_write(
            &pull.subscription,
            pull.cursor.as_deref(),
            pull.result.as_deref().map(|entry| entry.key.as_str()),
            pull.received_time,
        )?;
        Ok(RemotePageWriteResult {
            projection,
            projection_deleted,
            merge,
            result_changed,
        })
    }

    // Every row the page discloses anew must have a live mapping, a projection head, and either a
    // document or a pending local edit: the members that entered and the rows the page carries. A
    // member that stayed was checked when it entered, and a row a membership names keeps its
    // projection, so a page costs what it changed. One prepared point seek per check, not an `IN`
    // list per page: see `remote_table_projection_digest_write`.
    pub(super) fn remote_page_disclosure_verify(
        &self,
        pull: &RemotePageWrite,
        entered: &[RemoteMember],
    ) -> Result<(), StorageError> {
        let disclosed = entered
            .iter()
            .map(|member| (&member.table, &member.server_document_id))
            .chain(
                pull.projections
                    .iter()
                    .map(|record| (&record.table, &record.server_document_id)),
            );
        let mut verified = FxHashSet::default();
        for (table, server_document_id) in disclosed {
            if !verified.insert((table, server_document_id)) {
                continue;
            }
            let desync = || StorageError::Desync {
                table: table.clone(),
                row_id: server_document_id.clone(),
            };
            let Some(local_id) = self.local_id_for_server(table, server_document_id)? else {
                return Err(desync());
            };
            if !self.remote_doc_has(table, &local_id)? {
                return Err(desync());
            }
            if !self.doc_has(table, &local_id)? && !self.row_has_pending_edit(table, &local_id)? {
                return Err(desync());
            }
        }
        Ok(())
    }

    pub(super) fn remote_settle_applied(
        &self,
        projections: &[AuthoritativeRow],
        expected_commit_seq: i64,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let mut applicable = Vec::with_capacity(projections.len());
        for projection in projections {
            self.store().def(&projection.table)?;
            let local_id = self
                .projection_map_remote_id(
                    &projection.table,
                    &projection.server_document_id,
                    projection.local_document_id.as_deref(),
                    projection.received_time,
                )?
                .local_id;
            if self
                .read_dirty_head(&projection.table, &local_id)?
                .is_some_and(|head| head.updated_commit_seq != expected_commit_seq)
            {
                self.remote_doc_base_write(projection, &local_id)?;
                continue;
            }
            if self
                .read_pending_local_edit(&projection.table, &local_id)?
                .is_some()
            {
                self.clear_pending_row(&projection.table, &local_id)?;
            }
            applicable.push(projection.clone());
        }
        self.remote_doc_page_write(&applicable)
    }

    pub(super) fn remote_doc_base_write(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
    ) -> Result<(), StorageError> {
        let existing = self.remote_doc_read(&record.table, local_id)?;
        let logical_clock = record.clock(existing.as_ref());
        let head = RowHead {
            table: record.table.clone(),
            local_document_id: local_id.to_owned(),
            current_rev_id: existing
                .as_ref()
                .map_or_else(|| "main".to_owned(), |state| state.current_rev_id.clone()),
            server_document_id: record.server_document_id.clone(),
            projection_hash: existing.as_ref().map_or_else(
                || record.projection_hash.clone(),
                |state| state.projection_hash.clone(),
            ),
            current_root_id: record.current_root_id.clone(),
            current_node_id: record.current_node_id.clone(),
            server_base: Some(record.plain_hash.clone()),
            server_row: record.row.clone(),
            logical_clock,
            updated_time: record.received_time,
        };
        self.remote_doc_write(&head, existing.as_ref())?;
        self.origin_remote_projection_write(&head)
    }

    pub(super) fn remote_pull_merge(
        &self,
        changes: &[crate::types::RemoteMergeChange],
        now_ms: i64,
    ) -> Result<Vec<RowChange>, StorageError> {
        let mut out = Vec::new();
        for change in changes {
            if let Some(row) = self.remote_pull_merge_change(change, now_ms)? {
                out.push(row);
            }
        }
        Ok(out)
    }

    pub(super) fn remote_pull_merge_change(
        &self,
        change: &crate::types::RemoteMergeChange,
        now_ms: i64,
    ) -> Result<Option<RowChange>, StorageError> {
        let Some((local_id, pending_delete)) = self.pull_target(change, now_ms)? else {
            return Ok(None);
        };
        self.merge_lineage_adopt(change, &local_id)?;
        let Some((mut manifest, mut materialized, epoch)) =
            self.pull_manifest(change, &local_id)?
        else {
            return Ok(None);
        };
        let PullEpoch {
            new: is_new_manifest,
            replaced: replaces_epoch,
            held_changed,
            ..
        } = epoch;
        let checkpoint_wrote_manifest = self.admit_pull_checkpoint(
            change,
            &local_id,
            now_ms,
            &mut manifest,
            &mut materialized,
            epoch,
        )?;
        if !checkpoint_wrote_manifest
            && !change.effects.is_empty()
            && (is_new_manifest || replaces_epoch)
        {
            if replaces_epoch && !is_new_manifest {
                manifest.advance()?;
            }
            self.merge_manifest_write(&manifest)?;
        }
        let checkpoint_cursor = manifest
            .checkpoint
            .as_ref()
            .and_then(|checkpoint| checkpoint.through_cursor.clone());
        let mut previous_cursor = checkpoint_cursor.as_deref();
        let admit_effect =
            self.write_pull_effects(change, &local_id, now_ms, &mut previous_cursor)?;
        let accepted_cursor_changed = advance_accepted_cursor(
            &mut manifest,
            change.accepted_cursor.as_deref(),
            previous_cursor,
        )?;
        // Every own effect this page settled has been marked above, so the pending set is final
        // for the imports that follow.
        let pending = self.merge_pending_group_ids(&manifest)?;
        let field = MergeChangeField {
            table: &change.table,
            row_id: &local_id,
            field: &change.field,
            kind: change.kind,
            epoch: change.epoch,
        };
        let wrote_import_group = self.import_pull_effects(
            field,
            change,
            &admit_effect,
            &mut manifest,
            &mut materialized,
            &pending,
        )?;
        if !wrote_import_group
            && ((!checkpoint_wrote_manifest && (is_new_manifest || replaces_epoch))
                || accepted_cursor_changed
                || held_changed)
        {
            if !is_new_manifest || checkpoint_wrote_manifest {
                manifest.advance()?;
            }
            manifest.accepted_frontier = materialized.frontier_without(&pending);
            manifest.frontier = materialized.frontier();
            self.merge_manifest_write(&manifest)?;
        }
        if is_new_manifest
            && change.checkpoint.is_none()
            && change.effects.is_empty()
            && change.accepted_cursor.is_none()
        {
            self.merge_manifest_write(&manifest)?;
        }
        if is_new_manifest || replaces_epoch {
            self.pull_lineage(change, &local_id, epoch, manifest.epoch)?;
        }
        let bytes = materialized.frame_bytes();
        self.hydrated_field_stage(&manifest, materialized, bytes)?;
        if pending_delete {
            return Ok(None);
        }
        // A page that only placed this replica's own effects at their server cursors, or moved
        // the observed tail, changed nothing a reader can see; reporting it would have every
        // open editor re-read a field that reads the same.
        if !wrote_import_group && !checkpoint_wrote_manifest && !is_new_manifest && !replaces_epoch
        {
            return Ok(None);
        }
        Ok(self
            .doc_read(&change.table, &local_id)?
            .map(|row| RowChange {
                op: RowChangeOp::Write,
                table: change.table.clone(),
                id: local_id,
                row: Some(row),
            }))
    }

    /// `previous` is the head this write replaces, as read by the caller before any of its own
    /// writes to this row; the subscription digest is folded from it rather than re-read.
    pub(super) fn remote_doc_write(
        &self,
        state: &RowHead,
        previous: Option<&RowHead>,
    ) -> Result<(), StorageError> {
        let mut subscriptions = Vec::new();
        self.driver.run_rows(
            sql::projections::READ_MEMBERSHIP_SUBSCRIPTIONS_FOR_ROW,
            vec![
                text_value(self.identity_key),
                text_value(&state.table),
                text_value(&state.server_document_id),
            ],
            |row| {
                subscriptions.push(row.text(0)?);
                Ok(())
            },
        )?;
        self.driver.execute(
            sql::projections::WRITE_PROJECTION,
            vec![
                text_value(self.identity_key),
                text_value(&state.table),
                text_value(&state.local_document_id),
                text_value(&state.current_rev_id),
                text_value(&state.server_document_id),
                text_value(&state.projection_hash),
                state
                    .current_root_id
                    .clone()
                    .map_or(Value::Null, text_value),
                state
                    .current_node_id
                    .clone()
                    .map_or(Value::Null, text_value),
                state.server_base.clone().map_or(Value::Null, text_value),
                state.server_row.clone().map_or(Value::Null, text_value),
                Value::from_i64(state.updated_time),
                Value::from_f64(state.logical_clock),
            ],
        )?;
        if previous.is_none() && !subscriptions.is_empty()
            || previous.is_some_and(|head| head.server_document_id != state.server_document_id)
        {
            self.remote_subscription_state_cache_clear();
        } else if !subscriptions.is_empty() {
            let generation = self.driver.generation();
            let identity = self.identity_key.read();
            let previous_hash = previous.map(remote_member_projection_hash);
            let next_hash = remote_member_projection_hash(state);
            let mut cache = self.store().remote_state_cache.lock();
            for subscription in subscriptions {
                if let Some(digest) = cache
                    .get_mut(&(generation, identity.clone(), subscription))
                    .and_then(|state| state.digest.as_mut())
                {
                    if let Some(previous_hash) = previous_hash.as_ref() {
                        digest.write(previous_hash);
                    }
                    digest.write(&next_hash);
                }
            }
        }
        Ok(())
    }

    pub(super) fn remote_doc_read(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.driver.run_row(
            sql::projections::READ_PROJECTION,
            vec![
                text_value(self.identity_key),
                text_value(table),
                text_value(local_document_id),
            ],
            RowHead::decode,
        )
    }

    pub(super) fn remote_doc_has(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<bool, StorageError> {
        Ok(self
            .driver
            .run_row(
                sql::projections::PROJECTION_HAS,
                vec![
                    text_value(self.identity_key),
                    text_value(table),
                    text_value(local_document_id),
                ],
                |_| Ok(()),
            )?
            .is_some())
    }

    pub(super) fn remote_projection_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.driver.run_row(
            sql::projections::READ_PROJECTION_HEAD_BY_SERVER,
            vec![
                text_value(self.identity_key),
                text_value(table),
                text_value(server_document_id),
            ],
            RowHead::decode,
        )
    }

    /// Whether the store holds one delivered row as delivered: one projection read and, for a
    /// live row whose adopted hash still matches, one document probe.
    pub(super) fn remote_projection_held(&self, held: &HeldRow<'_>) -> Result<bool, StorageError> {
        Ident::decode(held.table)?;
        let Some((document_id, root, base)) = self.driver.run_row(
            sql::projections::READ_PROJECTION_BASE_BY_SERVER,
            vec![
                text_value(self.identity_key),
                text_value(held.table),
                text_value(held.server_document_id),
            ],
            |row| Ok((row.text(0)?, row.optional_text(1)?, row.optional_text(2)?)),
        )?
        else {
            return Ok(false);
        };
        if root.is_some() || base.as_deref() != Some(held.plain_hash) {
            return Ok(false);
        }
        if !held.live {
            return Ok(true);
        }
        self.doc_has(held.table, &document_id)
    }

    pub(super) fn local_id_for_server(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .driver
            .run_row(
                sql::replication::READ_ID_MAPPING_BY_CONVEX_ID,
                vec![
                    text_value(self.identity_key),
                    text_value(table),
                    text_value(server_document_id),
                ],
                |row| {
                    let mapping = crate::types::IdMapping::decode(row)?;
                    if crate::types::LocalDocumentId::decode(table, &mapping.local_id).is_some()
                        && mapping.local_id != server_document_id
                    {
                        Ok(Some(mapping.local_id))
                    } else {
                        Ok(None)
                    }
                },
            )?
            .flatten())
    }

    pub(super) fn projection_map_remote_id(
        &self,
        table: &str,
        server_document_id: &str,
        proposed_local_document_id: Option<&str>,
        now_ms: i64,
    ) -> Result<ProjectionRemoteIdMapping, StorageError> {
        Ident::decode(table)?;
        let (mapped_local_id, mapped_is_deleted) =
            match self.local_id_for_server(table, server_document_id)? {
                Some(local_id) => (Some(local_id), false),
                None => (
                    self.deleted_local_id_for_server(table, server_document_id)?,
                    true,
                ),
            };
        let proposed_local_id = proposed_local_document_id
            .filter(|id| crate::types::LocalDocumentId::decode(table, id).is_some())
            .filter(|id| *id != server_document_id);
        let generated_local_id = remote_doc_id_encode(table, server_document_id);
        let local_id = match (mapped_local_id.as_deref(), proposed_local_id) {
            (Some(mapped), Some(proposed)) if mapped == generated_local_id => proposed.to_owned(),
            (Some(mapped), _) => mapped.to_owned(),
            (None, Some(proposed)) => proposed.to_owned(),
            (None, None) => generated_local_id,
        };
        let mut stale_document_ids = FxHashSet::default();
        if server_document_id != local_id {
            stale_document_ids.insert(server_document_id.to_owned());
        }
        for candidate in [mapped_local_id.as_deref(), proposed_local_document_id]
            .into_iter()
            .flatten()
        {
            if candidate != local_id {
                stale_document_ids.insert(candidate.to_owned());
            }
        }
        for stale_document_id in &stale_document_ids {
            self.merge_lineage_rekey(table, stale_document_id, &local_id)?;
            self.rekey_local_fields(table, stale_document_id, &local_id)?;
            self.driver.execute(
                sql::replication::DELETE_ID_MAPPING,
                vec![
                    text_value(self.identity_key),
                    text_value(table),
                    text_value(stale_document_id),
                ],
            )?;
        }
        let mapping = match mapped_local_id.as_deref() {
            Some(mapped) if mapped == local_id && mapped_is_deleted => IdMappingContent::Deleted {
                convex_id: Some(server_document_id.to_owned()),
            },
            _ => IdMappingContent::Mapped {
                convex_id: server_document_id.to_owned(),
            },
        };
        self.id_write(&IdMapping {
            created_time: now_ms,
            local_id: local_id.clone(),
            mapping,
            table: table.to_owned(),
            updated_time: now_ms,
        })?;
        Ok(ProjectionRemoteIdMapping {
            local_id,
            stale_document_ids,
        })
    }

    pub(super) fn rekey_local_fields(
        &self,
        table: &str,
        from_id: &str,
        to_id: &str,
    ) -> Result<(), StorageError> {
        if from_id == to_id {
            return Ok(());
        }
        self.driver.execute(
            sql::merge_state::REKEY_LOCAL_FIELDS,
            vec![
                text_value(to_id),
                text_value(self.identity_key),
                text_value(table),
                text_value(from_id),
            ],
        )?;
        self.driver.execute(
            sql::merge_state::DELETE_LOCAL_FIELDS_ROW,
            vec![
                text_value(self.identity_key),
                text_value(table),
                text_value(from_id),
            ],
        )
    }

    pub(super) fn deleted_local_id_for_server(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let mut local_id = None;
        self.driver.run_rows(
            sql::replication::READ_DELETED_ID_MAPPINGS_BY_CONVEX_ID,
            vec![
                text_value(self.identity_key),
                text_value(table),
                text_value(server_document_id),
            ],
            |row| {
                let mapping = crate::types::IdMapping::decode(row)?;
                if crate::types::LocalDocumentId::decode(table, &mapping.local_id).is_some()
                    && mapping.local_id != server_document_id
                    && local_id.is_none()
                {
                    local_id = Some(mapping.local_id);
                }
                Ok(())
            },
        )?;
        Ok(local_id)
    }
}

fn remote_doc_id_encode(table: &str, server_document_id: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"embedded:projection-local-id");
    hash.update([0]);
    hash.update(table.as_bytes());
    hash.update([0]);
    hash.update(server_document_id.as_bytes());
    let digest = hash.finalize();
    format!("{table}|{}", hex(&digest[..16]))
}
