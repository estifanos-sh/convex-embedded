use super::{
    hex, origin_key, push_decode, push_encode, ArchivedRev, AuthoritativeApplyResult,
    AuthoritativeRow, CommitOptions, CommitResult, CommitSource, DeleteIn, Digest, DocWrite,
    EmbeddedStore, FieldAt, FxHashSet, IdMapping, IdMappingContent, Ident, OriginKind,
    ProjectionRemoteIdMapping, RemoteMember, RemotePageWrite, RemotePageWriteResult,
    RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult, ResultEntry,
    RowChangeOp, RowHead, Sha256, StorageError, TableDef, Txn, WriteBatch,
    REMOTE_PUSH_ENVELOPE_PREFIX,
};
use crate::keyspace::memberships::Range;
use crate::keyspace::remote::Watermark;
use crate::push::{Image, Push};
use crate::types::{FieldKey, QueuedPush, RowKey};
use std::borrow::Cow;

use value::Value;

use crate::types::{HeldRow, RecordOrder};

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
    merge: &'a [crate::types::MergeRemoteWrite],
    refused: &'a [crate::types::EffectId],
    revisions: &'a [crate::types::RemoteRevisionMapping],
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
                merge,
                ..
            } => {
                for target in dropped {
                    self.replicated_def(&target.table)?;
                }
                self.validate_remote_push_applied(ids, schedules, projections, merge)?;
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
        let mut effect_ids: FxHashSet<(&str, &str, &str, &crate::types::EffectId)> =
            FxHashSet::default();
        for write in merge {
            self.replicated_def(&write.table)?;
            if write.id.is_empty()
                || write.field.is_empty()
                || write.payload.is_empty()
                || !effect_ids.insert((
                    write.table.as_str(),
                    write.id.as_str(),
                    write.field.as_str(),
                    &write.effect_id,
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
pub(super) fn adopt_batch(
    table: &TableDef,
    record: &AuthoritativeRow,
    row: Option<Value>,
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
    Ok(match row {
        Some(row) => WriteBatch {
            doc_writes: vec![DocWrite::listed(
                table,
                local_id,
                match row {
                    Value::Object(fields) => fields,
                    _ => {
                        return Err(StorageError::Decode {
                            expected: "remote projection object",
                            index: 0,
                            got: "another value".to_owned(),
                        })
                    }
                },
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

/// The id of the effect a queued push references.
fn queued_effect_id(
    reference: &crate::push::Effect,
) -> Result<&crate::types::EffectId, StorageError> {
    reference.effect_id.as_slice().try_into().map_err(|_| {
        StorageError::IncompatibleStore("queued merge effect id is malformed".to_owned())
    })
}

fn validate_pull_merge_change(
    change: &crate::types::RemoteMergeChange,
) -> Result<(), StorageError> {
    if let Some(checkpoint) = &change.checkpoint {
        if checkpoint.size == 0 || checkpoint.through_cursor.is_some_and(|cursor| cursor <= 0) {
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
        .and_then(|checkpoint| checkpoint.through_cursor);
    let mut previous: Option<i64> = None;
    let mut effect_ids = FxHashSet::default();
    for effect in &change.effects {
        if effect.cursor <= 0
            || effect.payload.is_empty()
            || crate::types::payload_digest(&effect.payload) != effect.hash
            || !effect_ids.insert(effect.effect_id)
            || folded.is_some_and(|cursor| effect.cursor <= cursor)
            || previous.is_some_and(|cursor| effect.cursor < cursor)
        {
            return Err(StorageError::Unsatisfiable(
                "remote pull contains an invalid causal effect page".to_owned(),
            ));
        }
        previous = Some(effect.cursor);
    }
    if change
        .accepted_cursor
        .is_some_and(|cursor| cursor <= 0 || previous.is_some_and(|last| last > cursor))
    {
        return Err(StorageError::Unsatisfiable(
            "remote pull accepted cursor does not cover its causal page".to_owned(),
        ));
    }
    Ok(())
}

/// A pulled checkpoint's bytes, read from its staging: they must be the bytes its hash names,
/// and a state image names its lineage once for every group it holds, so one naming another
/// lineage was authored for another field.
fn pull_image_check(
    change: &crate::types::RemoteMergeChange,
    checkpoint: &crate::types::RemoteMergeCheckpoint,
    size: usize,
    hash: crate::types::Digest,
    image: Result<merge::image::Image, merge::WireError>,
) -> Result<merge::image::Image, StorageError> {
    if size != checkpoint.size || hash != checkpoint.hash {
        return Err(StorageError::Unsatisfiable(
            "remote checkpoint is invalid".to_owned(),
        ));
    }
    let image = image.map_err(|_| malformed())?;
    if image.lineage != change.lineage {
        return Err(StorageError::Inadmissible(merge::Refusal::ForeignField));
    }
    Ok(image)
}

/// One pulled update's frames, each beside the group it decodes to.
type Frames<'a> = Vec<(&'a [u8], std::sync::Arc<merge::protocol::Group>)>;

#[cold]
#[inline(never)]
fn malformed() -> StorageError {
    StorageError::Unsatisfiable("remote pull carries a malformed group".to_owned())
}

/// Each pulled effect's frames, each with the group it carries: decoded once, here, and carried to
/// where the effect's actors are bound and its groups admitted. Every group names the change's
/// lineage; one naming another was authored for another field.
fn pulled_groups(
    change: &crate::types::RemoteMergeChange,
) -> Result<Vec<Frames<'_>>, StorageError> {
    change
        .effects
        .iter()
        .map(|effect| {
            merge::Update::decode(&effect.payload)
                .map_err(|_| malformed())?
                .frames()
                .into_iter()
                .map(|frame| {
                    let group = merge::decode_group(frame).map_err(|_| malformed())?;
                    if group.lineage != change.lineage {
                        return Err(StorageError::Inadmissible(merge::Refusal::ForeignField));
                    }
                    Ok((frame, std::sync::Arc::new(group)))
                })
                .collect()
        })
        .collect()
}

/// What a pull page found of the field it lands on: whether this replica had no manifest for it,
/// and whether the page moved it from a lazy manifest to holding its history.
#[derive(Clone, Copy)]
struct PullState {
    new: bool,
    held_changed: bool,
}

// Observation only moves forward; a page planned before a later one landed still carries
// effects that are imported by identity, so it is never dropped, only its cursor is. Returns
// whether the manifest's accepted cursor moved.
fn advance_accepted_cursor(
    manifest: &mut crate::types::MergeFieldManifest,
    accepted: Option<i64>,
    last_effect: Option<i64>,
) -> Result<bool, StorageError> {
    let Some(cursor) = accepted else {
        return Ok(false);
    };
    if cursor <= 0 || last_effect.is_some_and(|previous| previous > cursor) {
        return Err(StorageError::Unsatisfiable(
            "remote merge accepted cursor does not cover its checkpoint and effects".to_owned(),
        ));
    }
    if manifest
        .accepted_cursor
        .is_none_or(|previous| previous < cursor)
    {
        manifest.accepted_cursor = Some(cursor);
        return Ok(true);
    }
    Ok(false)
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
            current_node_id: record.current_node_id.clone(),
            current_root_id: record.current_root_id.clone(),
            local_document_id: local_id.to_owned(),
            projection_hash: record.projection_hash,
            server_document_id: record.server_document_id.clone(),
            table: record.table.clone(),
            updated_time: record.received_time,
            logical_clock: record.clock(existing),
        }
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
            .projection_map_remote_id(&change.table, &change.document_id, None, now_ms, None)?
            .local_id;
        let held = self.doc_has(&change.table, &local_id)?;
        let pending_delete = !held
            && self
                .read_dirty_head(&change.table, &local_id)?
                .is_some_and(|head| head.change.op == RowChangeOp::Delete);
        if self.remote_doc_read(&change.table, &local_id)?.is_none() || (!held && !pending_delete) {
            return Err(StorageError::Unsatisfiable(format!(
                "remote pull merge field {}.{} has no authoritative projection",
                change.table, change.document_id
            )));
        }
        Ok(Some((local_id, pending_delete)))
    }

    // The manifest a pull page lands on: the existing one carried forward, or a fresh one for a
    // field this replica has never seen.
    fn pull_manifest(
        &self,
        change: &crate::types::RemoteMergeChange,
        local_id: &str,
    ) -> Result<
        (
            crate::types::MergeFieldManifest,
            crate::field::MergeField,
            PullState,
        ),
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
        }
        let new = existing.is_none();
        let materialized = existing
            .as_ref()
            .map(|value| self.merge_field_current(value))
            .transpose()?
            .unwrap_or_else(|| crate::field::MergeField::default().scoped(change.lineage));
        let mut manifest = existing.unwrap_or(crate::types::MergeFieldManifest {
            table: change.table.clone(),
            row_id: local_id.to_owned(),
            field: change.field.clone(),
            kind: change.kind,
            version: 1,
            accepted_cursor: None,
            checkpoint: None,
            held: !change.lazy,
        });
        // A disclosed page carries the field's history, however short: from here on
        // this replica holds the field. A lazy page never changes what a replica holds.
        let held_changed = !change.lazy && !manifest.held;
        manifest.held |= !change.lazy;
        Ok((manifest, materialized, PullState { new, held_changed }))
    }

    fn pull_lineage(
        &self,
        change: &crate::types::RemoteMergeChange,
        local_id: &str,
    ) -> Result<(), StorageError> {
        self.merge_lineage_ensure(&FieldAt::new(&change.table, local_id, &change.field))?;
        Ok(())
    }

    // A checkpoint the manifest does not already reference replaces the materialized field.
    fn admit_pull_checkpoint(
        &self,
        change: &crate::types::RemoteMergeChange,
        local_id: &str,
        state: PullState,
        now_ms: i64,
        manifest: &mut crate::types::MergeFieldManifest,
        materialized: &mut crate::field::MergeField,
    ) -> Result<bool, StorageError> {
        let Some(pulled) = &change.checkpoint else {
            return Ok(false);
        };
        let reference = crate::types::MergeCheckpointRef {
            hash: pulled.hash,
            through_cursor: pulled.through_cursor,
        };
        // The checkpoint the field already stands on was written when it was first pulled.
        if manifest.checkpoint.as_ref() == Some(&reference) {
            self.image_discard(&pulled.staged)?;
            return Ok(false);
        }
        // The staged chunks are read a chunk at a time into the image they spell and hashed as
        // they are read; nothing is admitted until the hash names exactly those bytes, and a
        // failure rolls the page write back. The checkpoint names the chunks where they lie.
        let mut hash = <sha2::Sha256 as sha2::Digest>::new();
        let mut size = 0usize;
        let image = self.merge_image_read(&pulled.staged, &mut |chunk| {
            sha2::Digest::update(&mut hash, chunk);
            size += chunk.len();
        })?;
        let image = pull_image_check(
            change,
            pulled,
            size,
            sha2::Digest::finalize(hash).into(),
            image,
        )?;
        materialized.admit_image(manifest.kind, image, size)?;
        let written = self.merge_checkpoint_write(
            &FieldAt::new(&change.table, local_id, &change.field),
            &crate::keyspace::merge::CheckpointHead {
                kind: change.kind,
                hash: pulled.hash,
                through_cursor: pulled.through_cursor,
                size: pulled.size,
                created_time: now_ms,
                image: pulled.staged,
            },
        )?;
        if !written {
            self.image_discard(&pulled.staged)?;
        }
        self.merge_checkpoint_learn(&manifest.at(), materialized)?;
        manifest.checkpoint = Some(reference);
        if !state.new {
            manifest.advance()?;
        }
        self.merge_manifest_write(manifest)?;
        Ok(true)
    }

    /// Imports the admitted effects of a page into the field; whether any wrote an import group.
    fn import_pull_effects(
        &self,
        change: &crate::types::RemoteMergeChange,
        groups: &[Frames<'_>],
        admit_effect: &[bool],
        manifest: &mut crate::types::MergeFieldManifest,
        materialized: &mut crate::field::MergeField,
    ) -> Result<bool, StorageError> {
        let mut wrote_import_group = false;
        let mut learned = false;
        for (effect, frames) in change
            .effects
            .iter()
            .zip(groups)
            .zip(admit_effect)
            .filter_map(|(effect, admit)| admit.then_some(effect))
        {
            if let Some(bytes) = &effect.learned {
                materialized.learn_encoded(manifest.kind, bytes)?;
                learned = true;
            }
            wrote_import_group |= Self::merge_import_update(manifest, materialized, frames)?;
        }
        if learned {
            self.merge_checkpoint_learn(&manifest.at(), materialized)?;
        }
        if wrote_import_group {
            self.merge_manifest_write(manifest)?;
        }
        Ok(wrote_import_group)
    }

    /// Admits each group of one update's `frames` the field does not already hold, advancing its
    /// version once per group; whether any was admitted.
    fn merge_import_update(
        manifest: &mut crate::types::MergeFieldManifest,
        materialized: &mut crate::field::MergeField,
        frames: &[(&[u8], std::sync::Arc<merge::protocol::Group>)],
    ) -> Result<bool, StorageError> {
        let mut admitted = false;
        let positions: merge::hash::HashMap<merge::GroupId, usize> = frames
            .iter()
            .enumerate()
            .map(|(at, (_, group))| (group.id, at))
            .collect();
        for (at, (frame, group)) in frames.iter().enumerate() {
            // A group this replica already holds — its own, echoed back at its server cursor —
            // changes nothing it materializes, so it moves no version and wakes no reader.
            if materialized.holds_group(group, frame)? {
                continue;
            }
            materialized.admit_group(
                manifest.kind,
                group,
                frame,
                merge::engine::Later::new(&positions, at),
            )?;
            manifest.advance()?;
            admitted = true;
        }
        Ok(admitted)
    }

    // Each effect is written at its server cursor; the ones already applied locally are this
    // replica's own settled effects and are not imported again.
    fn write_pull_effects(
        &self,
        change: &crate::types::RemoteMergeChange,
        groups: &[Frames<'_>],
        local_id: &str,
        now_ms: i64,
        previous_cursor: &mut Option<i64>,
    ) -> Result<Vec<bool>, StorageError> {
        let mut admit = Vec::with_capacity(change.effects.len());
        // The page's own effects were checked in cursor order; the first must also stand past the
        // checkpoint the field already holds.
        if change
            .effects
            .first()
            .is_some_and(|effect| previous_cursor.is_some_and(|previous| effect.cursor < previous))
        {
            return Err(StorageError::Unsatisfiable(
                "remote merge effects are not ordered by append cursor".to_owned(),
            ));
        }
        let at = FieldAt::new(&change.table, local_id, &change.field);
        self.merge_actors_bind(
            &at,
            groups.iter().flatten().map(|(_, group)| group.id.actor()),
        )?;
        for effect in &change.effects {
            let already_applied =
                self.merge_remote_effect_write(change, local_id, effect, now_ms)?;
            admit.push(!already_applied);
            *previous_cursor = Some(effect.cursor);
        }
        Ok(admit)
    }

    #[inline(never)]
    pub(super) fn write_push_envelope(
        &self,
        options: &CommitOptions,
        result: &CommitResult,
    ) -> Result<(), StorageError> {
        let Some(push) = options.push() else {
            return Ok(());
        };
        let mutation_id = push.mutation_id.as_str();
        let mut record = push.record.clone();
        if record.mutation_id != mutation_id {
            return Err(StorageError::Unsatisfiable(
                "push envelope mutation id does not match commit".to_owned(),
            ));
        }
        record.commit_seq = result.commit_seq;
        record.merge = self.merge_effect_references(&result.merge_ops)?;
        // The first replay of a mutation is its own, and the logical fingerprint is the hash of the
        // record as queued, before it names any replay: a later replay rotates the one and keeps
        // the other.
        record.replay_id.clear();
        record.logical_fingerprint.clear();
        record.logical_fingerprint = hex(&Sha256::digest(push_encode(&record)));
        mutation_id.clone_into(&mut record.replay_id);
        let encoded = push_encode(&record);
        self.watermark_write(
            &format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}"),
            result.commit_seq,
            Some(&encoded),
            push.now_ms,
        )?;
        self.origin_record_put(
            mutation_id.as_bytes(),
            &crate::types::Origin::PushEnvelope(encoded),
        )
    }

    /// The queued references to `ops`, each to a field this replica holds.
    #[inline(never)]
    fn merge_effect_references(
        &self,
        ops: &[crate::types::MergeWireOp],
    ) -> Result<Vec<crate::push::Effect>, StorageError> {
        let mut references = Vec::with_capacity(ops.len());
        for op in ops {
            if self
                .merge_manifest_read(&FieldAt::new(&op.table, &op.row_id, &op.field))?
                .is_none()
            {
                return Err(unmanifested_effect());
            }
            references.push(crate::push::Effect {
                table: op.table.clone(),
                row_id: op.row_id.clone(),
                field: op.field.clone(),
                effect_id: op.effect_id.to_vec(),
            });
        }
        Ok(references)
    }

    /// The push `mutation_id` queued, as the store holds it.
    pub(super) fn queued_push(&self, mutation_id: &str) -> Result<Option<Push>, StorageError> {
        self.watermark_read(&format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}"))?
            .and_then(|row| row.envelope)
            .map(|bytes| push_decode(&bytes))
            .transpose()
    }

    /// A queued push with the bytes and record of each merge effect it references.
    pub(super) fn hydrate_push_envelope(&self, bytes: &[u8]) -> Result<QueuedPush, StorageError> {
        let push = push_decode(bytes)?;
        let effects = push
            .merge
            .iter()
            .map(|effect| {
                self.merge_effect_row_read(
                    &FieldAt::new(&effect.table, &effect.row_id, &effect.field),
                    queued_effect_id(effect)?,
                )?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(format!(
                        "queued merge effect id is absent from the effect repository: {}.{}:{}",
                        effect.table, effect.field, effect.row_id
                    ))
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(QueuedPush { push, effects })
    }

    pub(super) fn remote_settlement_write(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        let commit_seq = self.remote_push_commit_seq(settlement)?;
        let mut projection = match &settlement.outcome {
            RemoteSettlementOutcome::Applied {
                ids,
                dropped,
                schedules,
                projections,
                merge,
                refused,
                revisions,
                ..
            } => self.remote_push_apply(
                settlement,
                commit_seq,
                &Applied {
                    ids,
                    dropped,
                    schedules,
                    projections,
                    merge,
                    refused,
                    revisions,
                },
            )?,
            RemoteSettlementOutcome::Rejected {
                rejection,
                data,
                schedules,
                targets,
                projections,
            } => {
                let identity = self.identity_key.read();
                let error = rejection.record();
                self.driver.keys(&mut |keys| {
                    keys.mutation_reject(&identity, &settlement.mutation_id, &error, data.as_ref())
                })?;
                self.remote_push_reject(settlement, commit_seq, schedules, targets, projections)?
            }
        };
        projection.committed.extend(self.rev_settle(
            commit_seq,
            &settlement.outcome,
            settlement.now_ms,
        )?);
        Ok(RemoteSettlementWriteResult { projection })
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
        commit_seq: i64,
        applied: &Applied<'_>,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let Applied {
            ids,
            dropped,
            schedules,
            projections,
            merge,
            refused,
            revisions,
        } = *applied;
        self.schedule_remote_complete(schedules, settlement.now_ms)?;
        let retained = self.remote_push_refuse(settlement, refused)?;
        // A row this mutation inserted that the deployment's run did not make leaves the device
        // before the mutation settles, as a rejected write's row does.
        let mut dropped_rows = Vec::new();
        for target in dropped {
            let (_, removed) = self.remote_settle_rejected_dirty(
                &settlement.mutation_id,
                target,
                settlement.expected_commit_seq,
                settlement.now_ms,
            )?;
            dropped_rows.extend(removed);
        }
        dropped_rows.extend(self.rev_unmade(settlement, revisions)?);
        let committed_at = match &settlement.outcome {
            RemoteSettlementOutcome::Applied { committed_at, .. } => *committed_at,
            RemoteSettlementOutcome::Rejected { .. } => None,
        };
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
        projection.committed.extend(dropped_rows);
        projection.committed.extend(self.rev_list_retained(
            &settlement.mutation_id,
            &retained,
            settlement.now_ms,
        )?);
        projection.reroots.extend(retained);
        self.remote_push_complete(&settlement.mutation_id, merge, commit_seq)?;
        Ok(projection)
    }

    /// Keeps each group the deployment's run did not take as a refused write is kept: its row's
    /// after-image is archived first, while it still renders the group, and the group is then
    /// held `Rejected` with its bytes.
    fn remote_push_refuse(
        &self,
        settlement: &RemoteSettlementWrite,
        refused: &[crate::types::EffectId],
    ) -> Result<Vec<crate::types::RetainedRevision>, StorageError> {
        if refused.is_empty() {
            return Ok(Vec::new());
        }
        let only = refused.iter().collect::<FxHashSet<_>>();
        let push = self.queued_push(&settlement.mutation_id)?.ok_or_else(|| {
            StorageError::Unsatisfiable("settled push envelope is missing".to_owned())
        })?;
        let mut rows = Vec::new();
        let mut seen = FxHashSet::default();
        for reference in &push.merge {
            if !only.contains(queued_effect_id(reference)?) {
                continue;
            }
            let row = (reference.table.as_str(), reference.row_id.as_str());
            if seen.insert(row) {
                rows.push(row);
            }
        }
        let mut retained = Vec::new();
        for (table, row_id) in rows {
            retained.extend(self.archive_after_image(
                &settlement.mutation_id,
                table,
                row_id,
                settlement.now_ms,
            )?);
        }
        self.merge_reject_envelope(&settlement.mutation_id, Some(&only))?;
        Ok(retained)
    }

    #[inline(never)]
    pub(super) fn remote_push_reject(
        &self,
        settlement: &RemoteSettlementWrite,
        commit_seq: i64,
        schedules: &[String],
        targets: &[crate::types::RemoteRowTarget],
        projections: &[AuthoritativeRow],
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let error = match &settlement.outcome {
            RemoteSettlementOutcome::Rejected { rejection, .. } => rejection.record(),
            RemoteSettlementOutcome::Applied { .. } => String::new(),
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
            )?;
            reroots.extend(reroot);
            committed.extend(commit);
        }
        committed.extend(self.rev_list_retained(
            &settlement.mutation_id,
            &reroots,
            settlement.now_ms,
        )?);
        self.merge_reject_envelope(&settlement.mutation_id, None)?;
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
        if !merge.is_empty() {
            let push = self.queued_push(op_id)?.ok_or_else(|| {
                StorageError::Unsatisfiable("settled push envelope is missing".to_owned())
            })?;
            let referenced: FxHashSet<&[u8]> = push
                .merge
                .iter()
                .map(|reference| reference.effect_id.as_slice())
                .collect();
            for write in merge {
                if !referenced.contains(write.effect_id.as_slice()) {
                    return Err(StorageError::Unsatisfiable(
                        "settled merge effect is not in its push envelope".to_owned(),
                    ));
                }
                self.merge_effect_settle(write)?;
            }
        }
        self.watermark_delete(&push_watermark)?;
        self.origin_delete(OriginKind::PushEnvelope, op_id.as_bytes())?;
        for write in merge {
            self.origin_delete(
                OriginKind::MergeEffect,
                &origin_key(&[
                    commit_seq.to_be_bytes().as_slice(),
                    write.table.as_bytes(),
                    write.id.as_bytes(),
                    write.field.as_bytes(),
                    write.effect_id.as_slice(),
                ]),
            )?;
        }
        Ok(())
    }

    // The settlement says the deployment applied this replica's own effect and nothing more:
    // where it sits in the field's log, and what other authors appended around it, is learned
    // from a pull. Acceptance changes no held group, only which of them are still pending, so the
    // field, its manifest and its version stand as they were.
    fn merge_effect_settle(
        &self,
        write: &crate::types::MergeRemoteWrite,
    ) -> Result<(), StorageError> {
        let at = FieldAt::new(&write.table, &write.id, &write.field);
        let manifest = self.merge_manifest_read(&at)?.ok_or_else(|| {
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
        self.merge_effect_accept(&at, &write.effect_id, &write.hash)
    }

    pub(super) fn remote_settle_rejected_dirty(
        &self,
        mutation_id: &str,
        target: &crate::types::RemoteRowTarget,
        expected_commit_seq: i64,
        now_ms: i64,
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
                self.archive_after_image(mutation_id, table, local_id, now_ms)?
            } else {
                None
            };
            return Ok((reroot, None));
        }
        let Some(dirty) = self.read_pending_local_edit(table, local_id)? else {
            return Ok((None, None));
        };
        let projection = self.remote_doc_read(table, local_id)?;
        let accepted_row = if projection.is_some() {
            self.origin_accepted_row(table, local_id)?
        } else {
            None
        };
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
                Some(mutation_id),
                ArchivedRev {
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
            })
        } else {
            None
        };
        let restored = self.adopt_accepted_row(table, local_id, accepted_row, now_ms)?;
        Ok((reroot, Some(restored)))
    }

    /// Writes the row as the deployment last answered it over whatever the device wrote: its
    /// accepted value, or its deletion when the deployment holds none.
    fn adopt_accepted_row(
        &self,
        table: &str,
        local_id: &str,
        accepted_row: Option<Value>,
        now_ms: i64,
    ) -> Result<CommitResult, StorageError> {
        let accepted = accepted_row.is_some();
        let batch = match accepted_row {
            Some(row) => WriteBatch {
                doc_writes: vec![DocWrite::listed(
                    self.store().def(table)?.as_ref(),
                    local_id,
                    crate::data::Data::fields(row)?,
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
        if accepted {
            self.clear_current_rev(table, local_id)?;
        } else {
            self.rev_delete_current(table, local_id)?;
            self.origin_delete(
                OriginKind::RemoteProjection,
                &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            )?;
        }
        self.clear_pending_row(table, local_id)?;
        Ok(restored)
    }

    /// Archive the row as the rejected push `mutation_id` left it, read from its queued
    /// after-image, without touching the row's current rev.
    #[cold]
    #[inline(never)]
    fn archive_after_image(
        &self,
        mutation_id: &str,
        table: &str,
        local_id: &str,
        now_ms: i64,
    ) -> Result<Option<crate::types::RetainedRevision>, StorageError> {
        let push = self.queued_push(mutation_id)?.ok_or_else(|| {
            StorageError::Unsatisfiable("rejected push envelope is missing".to_owned())
        })?;
        let Some(image) = push.after_images.into_iter().find(|image| {
            let (Image::Value {
                table: named,
                row_id,
                ..
            }
            | Image::Deleted {
                table: named,
                row_id,
            }) = image;
            named == table && row_id == local_id
        }) else {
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
            crate::field::projection_to_state(&key, Some(def.as_ref()), row.as_ref(), now_ms)?;
        let archived_rev_id = crate::field::refused_rev_id(mutation_id, table, local_id);
        self.rev_checkpoint_write(
            &crate::types::RevState {
                key: crate::types::RevKey {
                    rev_id: archived_rev_id.clone(),
                    row: key,
                },
                lifecycle: crate::types::RevLifecycle::Archived(ArchivedRev {
                    parent: "main".to_owned(),
                    ..ArchivedRev::default()
                }),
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

    /// Marks the envelope's groups `Rejected`: every one, or only those `only` names.
    pub(super) fn merge_reject_envelope(
        &self,
        mutation_id: &str,
        only: Option<&FxHashSet<&crate::types::EffectId>>,
    ) -> Result<(), StorageError> {
        let push = self.queued_push(mutation_id)?.ok_or_else(|| {
            StorageError::Unsatisfiable("rejected push envelope is missing".to_owned())
        })?;
        let mut changed = FxHashSet::default();
        for reference in &push.merge {
            let table = reference.table.as_str();
            let row_id = reference.row_id.as_str();
            let field = reference.field.as_str();
            let effect_id = queued_effect_id(reference)?;
            if only.is_some_and(|only| !only.contains(effect_id)) {
                continue;
            }
            if self
                .merge_manifest_read(&FieldAt::new(table, row_id, field))?
                .is_none()
            {
                return Err(StorageError::Unsatisfiable(
                    "rejected merge field is missing".to_owned(),
                ));
            }
            let effect = self
                .merge_effect_row_read(&FieldAt::new(table, row_id, field), effect_id)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("rejected merge effect is missing".to_owned())
                })?;
            self.merge_reject_descendants(&FieldAt::new(table, row_id, field), &effect.payload)?;
            changed.insert((table.to_owned(), row_id.to_owned(), field.to_owned()));
            match effect.status {
                crate::types::MergeEffectStatus::Pending => {
                    // The rejected counter can never be held, so a group naming it as its
                    // predecessor would break the actor chain; the field's writer starts a
                    // fresh actor instead of reusing a counter the deployment has seen.
                    self.merge_writer_rotate(&FieldAt::new(table, row_id, field))?;
                    self.merge_effect_status_write(
                        &FieldAt::new(table, row_id, field),
                        effect_id,
                        crate::types::MergeEffectStatus::Rejected,
                        None,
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
            let hydrated = self.merge_repository_hydrate(&manifest)?;
            self.merge_manifest_write(&manifest)?;
            self.hydrated_field_stage(&manifest, hydrated)?;
        }
        Ok(())
    }

    /// Writes each of `records`: a record the caller hands over is moved into the store's write,
    /// and one it lends is copied once, where the store must own the row.
    pub(super) fn remote_doc_page_write(
        &self,
        records: Vec<Cow<'_, AuthoritativeRow>>,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        for mut record in records {
            if record.table == super::revision::REVISIONS {
                self.rev_pulled(&mut record)?;
            }
            let mapping = self.projection_map_remote_id(
                &record.table,
                &record.server_document_id,
                record.local_document_id.as_deref(),
                record.received_time,
                record.logical_clock,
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
            if self
                .read_pending_local_edit(&record.table, &local_id)?
                .is_some()
            {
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
                        &record,
                        &local_id,
                        existing.as_ref(),
                        current_rev_id,
                    )?;
                    self.clear_current_rev(&record.table, &local_id)?;
                }
                RecordOrder::Adopt => {
                    let table = self.store().def(&record.table)?;
                    // The head and the origin record the row leaves are made before the row moves
                    // into the commit, and written after it as before: all of it is one store
                    // transaction, the page's, so their order inside it changes nothing durable.
                    let deleted = record.row.is_none();
                    let previous = if deleted { None } else { existing.as_ref() };
                    let head =
                        Self::projection_head(&record, &local_id, previous, "main".to_owned());
                    let origin =
                        crate::types::Origin::projection_payload(&head, record.row.as_ref());
                    let row = record.to_mut().row.take();
                    committed.push(self.commit(
                        &adopt_batch(&table, &record, row, &local_id, &stale_document_ids)?,
                        &CommitOptions {
                            source: CommitSource::Remote,
                            ..CommitOptions::default()
                        },
                    )?);
                    if deleted {
                        self.rev_delete_current(&record.table, &local_id)?;
                    }
                    self.remote_doc_write(&head)?;
                    self.origin_remote_projection_payload_write(&head, origin)?;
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
            replacing,
        } = disclosure;
        // The incoming members and the stored ones, both in (table, id) order, are walked side
        // by side: what either holds alone entered or exited, and nothing stays resident.
        let mut incoming = members.iter().collect::<Vec<_>>();
        incoming.sort_unstable();
        if incoming.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(StorageError::Unsatisfiable(
                "remote pull membership contains a duplicate row".to_owned(),
            ));
        }
        let identity = self.identity_key.read();
        let mut stored = self
            .driver
            .keys(&mut |keys| keys.memberships(&identity, subscription))?;
        stored.sort_unstable();
        let (mut entered, mut exited) = (Vec::new(), Vec::new());
        let (mut new, mut old) = (
            incoming.into_iter().peekable(),
            stored.into_iter().peekable(),
        );
        loop {
            match (new.peek(), old.peek()) {
                (Some(&member), Some(held)) => match member.cmp(held) {
                    std::cmp::Ordering::Less => {
                        entered.push(member.clone());
                        new.next();
                    }
                    std::cmp::Ordering::Greater => exited.extend(old.next()),
                    std::cmp::Ordering::Equal => {
                        new.next();
                        old.next();
                    }
                },
                (Some(&member), None) => {
                    entered.push(member.clone());
                    new.next();
                }
                (None, Some(_)) => exited.extend(old.next()),
                (None, None) => break,
            }
        }
        for member in &entered {
            self.store().def(&member.table)?;
        }
        if entered.is_empty() && exited.is_empty() && released.is_empty() {
            return Ok((0, entered));
        }

        for member in &exited {
            self.driver.keys(&mut |keys| {
                keys.membership_delete(&identity, subscription, member);
                Ok(())
            })?;
            self.origin_delete(
                OriginKind::RemoteMembership,
                &origin_key(&[
                    subscription.as_bytes(),
                    member.table.as_bytes(),
                    member.server_document_id.as_bytes(),
                ]),
            )?;
        }
        self.driver.keys(&mut |keys| {
            for member in &entered {
                keys.membership_write(&identity, subscription, member, Range::default());
            }
            Ok(())
        })?;
        self.origin_remote_memberships_write(subscription, &entered)?;

        let mut projection_deleted = 0;
        let mut exited = exited.into_iter().collect::<FxHashSet<_>>();
        exited.extend(released.iter().cloned());
        for exited in &exited {
            if retained.contains(exited)
                || self.membership_row_has_edge(exited)?
                || self.result_member_disclosed(exited, replacing)?
            {
                continue;
            }
            if self.membership_projection_delete(exited, now_ms, projection)? {
                projection_deleted += 1;
            }
        }
        Ok((projection_deleted, entered))
    }

    pub(super) fn membership_row_has_edge(
        &self,
        member: &RemoteMember,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        Ok(!self
            .driver
            .keys(&mut |keys| {
                keys.membership_row_subscriptions(
                    &identity,
                    &member.table,
                    &member.server_document_id,
                    1,
                )
            })?
            .is_empty())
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
            let Some(at) = projection.logical_clock.and_then(Self::settled_at) else {
                continue;
            };
            self.driver.keys(&mut |keys| {
                keys.settled_write(
                    &identity,
                    at,
                    &projection.table,
                    &projection.server_document_id,
                );
                Ok(())
            })?;
        }
        Ok(())
    }

    /// A deployment time in milliseconds as the key a settled row is ordered by: its bits, which
    /// order as the times do for every time at or after zero, so no two distinct times share one.
    fn settled_at(at: f64) -> Option<i64> {
        at.is_finite().then(|| at.max(0.0).to_bits().cast_signed())
    }

    /// Releases the settled rows written before `through`, the deployment time every held page
    /// has answered at or after: one a held query lists, or the device's own pending write
    /// still holds, stays; every other leaves the device. A release reads at most `limit` of
    /// them; whether any wait still is returned beside what it changed.
    pub(super) fn remote_settled_release(
        &self,
        through: f64,
        limit: usize,
        now_ms: i64,
    ) -> Result<(AuthoritativeApplyResult, bool), StorageError> {
        let mut projection = AuthoritativeApplyResult {
            committed: Vec::new(),
            reroots: Vec::new(),
        };
        let identity = self.identity_key.read();
        let Some(through) = Self::settled_at(through) else {
            return Ok((projection, true));
        };
        let due = self
            .driver
            .keys(&mut |keys| keys.settled_through(&identity, through, limit))?;
        for (at, table, hosted) in &due {
            self.driver.keys(&mut |keys| {
                keys.settled_delete(&identity, *at, table, hosted);
                Ok(())
            })?;
            let member = RemoteMember {
                table: table.clone(),
                server_document_id: hosted.clone(),
            };
            if self.membership_row_has_edge(&member)?
                || self.result_member_disclosed(&member, &[])?
            {
                continue;
            }
            let pending = match self.local_id_for_server(table, hosted)? {
                Some(local_id) => self.row_has_pending_edit(table, &local_id)?,
                None => false,
            };
            if !pending {
                self.membership_projection_delete(&member, now_ms, &mut projection)?;
            }
        }
        let remaining = self.driver.keys(&mut |keys| keys.settled_any(&identity))?;
        Ok((projection, remaining))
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
                None,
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
        mut dropped: Vec<(String, String)>,
        whole: bool,
    ) -> Result<RemotePageWriteResult, StorageError> {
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
            // live, is an answer read before that delete.
            if held.live
                && self
                    .local_id_for_server(&record.table, &record.server_document_id)?
                    .is_none()
                && self
                    .deleted_local_id_for_server(&record.table, &record.server_document_id)?
                    .is_some()
            {
                return Ok(RemotePageWriteResult {
                    projection: AuthoritativeApplyResult {
                        committed: Vec::new(),
                        reroots: Vec::new(),
                    },
                    projection_deleted: 0,
                    merge: Vec::new(),
                    result_changed: None,
                    stale: true,
                    files: Vec::new(),
                    downloads: false,
                });
            }
            fresh.push(Cow::Owned(record));
        }
        let mut projection = self.remote_doc_page_write(fresh)?;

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
        let (projection_deleted, entered) = self.membership_snapshot_write(
            &pull.subscription,
            &pull.members,
            &disclosure,
            pull.received_time,
            &mut projection,
        )?;
        let unmapped = self.remote_page_disclosure_verify(&carried, &entered)?;
        if !unmapped.is_empty() {
            self.remote_page_adopt(&carried, kept, &unmapped, &mut projection)?;
        }
        let merge = self.remote_pull_merge(&pull.merge, pull.received_time)?;

        let (files, downloads) =
            self.remote_files_write(&pull.subscription, &pull.files, pull.received_time)?;

        let result_changed = self.remote_results_write(results, &dropped)?;

        Ok(RemotePageWriteResult {
            projection,
            projection_deleted,
            merge,
            result_changed,
            stale: false,
            files,
            downloads,
        })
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
            if let Some(stored) = self.result_part_read(key, position)? {
                replacing.push(stored.part());
                previous.extend(stored.disclosed());
            }
        }

        let released = previous.difference(&retained).cloned().collect();
        Ok(PartsDisclosure {
            replacing,
            retained,
            released,
        })
    }

    /// Writes the result parts a page write lands and deletes those it drops; the key of a result
    /// that changed.
    fn remote_results_write(
        &self,
        results: &[ResultEntry],
        dropped: &[(String, String)],
    ) -> Result<Option<String>, StorageError> {
        let mut changed = None;
        for entry in results {
            if self.result_write(entry)? {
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

    /// Adopts again each disclosed row the store holds under a mapping it lost, from the row the
    /// page carries, as one the device does not hold yet; one the page does not carry stays a
    /// desync.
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
        let adopted = self.remote_doc_page_write(adopting)?;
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
    // document or a pending local edit: the members that entered and the rows the page carries. A
    // member that stayed was checked when it entered, and a row a membership names keeps its
    // projection, so a page costs what it changed. One prepared point seek per check, not an `IN`
    // list per page. The disclosed rows with no live mapping are returned for the caller to adopt.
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
                unmapped.push(RemoteMember {
                    table: table.clone(),
                    server_document_id: server_document_id.clone(),
                });
                continue;
            };
            if !self.remote_doc_has(table, &local_id)? {
                return Err(desync("projection head"));
            }
            if !self.doc_has(table, &local_id)? && !self.row_has_pending_edit(table, &local_id)? {
                return Err(desync("document or pending edit"));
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
        for projection in projections {
            self.store().def(&projection.table)?;
            let local_id = self
                .projection_map_remote_id(
                    &projection.table,
                    &projection.server_document_id,
                    projection.local_document_id.as_deref(),
                    projection.received_time,
                    projection.logical_clock,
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
            self.remote_doc_page_write(applicable.into_iter().map(Cow::Borrowed).collect())?;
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
            projection_hash: existing
                .as_ref()
                .map_or(record.projection_hash, |state| state.projection_hash),
            current_root_id: record.current_root_id.clone(),
            current_node_id: record.current_node_id.clone(),
            server_base: Some(record.plain_hash.clone()),
            logical_clock,
            updated_time: record.received_time,
        };
        self.remote_doc_write(&head)?;
        self.origin_remote_projection_write(&head, record.row.as_ref())
    }

    // A page write's merge phase, kept out of line so the write stays under the size gate's
    // function bound.
    #[inline(never)]
    pub(super) fn remote_pull_merge(
        &self,
        changes: &[crate::types::RemoteMergeChange],
        now_ms: i64,
    ) -> Result<Vec<FieldKey>, StorageError> {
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
    ) -> Result<Option<FieldKey>, StorageError> {
        let groups = pulled_groups(change)?;
        let Some((local_id, pending_delete)) = self.pull_target(change, now_ms)? else {
            return Ok(None);
        };
        self.merge_lineage_adopt(change, &local_id)?;
        let (mut manifest, mut materialized, state) = self.pull_manifest(change, &local_id)?;
        let PullState {
            new: is_new_manifest,
            held_changed,
        } = state;
        let checkpoint_wrote_manifest = self.admit_pull_checkpoint(
            change,
            &local_id,
            state,
            now_ms,
            &mut manifest,
            &mut materialized,
        )?;
        if !checkpoint_wrote_manifest && !change.effects.is_empty() && is_new_manifest {
            self.merge_manifest_write(&manifest)?;
        }
        let mut previous_cursor = manifest
            .checkpoint
            .as_ref()
            .and_then(|checkpoint| checkpoint.through_cursor);
        let admit_effect =
            self.write_pull_effects(change, &groups, &local_id, now_ms, &mut previous_cursor)?;
        let accepted_cursor_changed =
            advance_accepted_cursor(&mut manifest, change.accepted_cursor, previous_cursor)?;
        let wrote_import_group = self.import_pull_effects(
            change,
            &groups,
            &admit_effect,
            &mut manifest,
            &mut materialized,
        )?;
        if !wrote_import_group
            && ((!checkpoint_wrote_manifest && is_new_manifest)
                || accepted_cursor_changed
                || held_changed)
        {
            if !is_new_manifest || checkpoint_wrote_manifest {
                manifest.advance()?;
            }
            self.merge_manifest_write(&manifest)?;
        }
        if is_new_manifest
            && change.checkpoint.is_none()
            && change.effects.is_empty()
            && change.accepted_cursor.is_none()
        {
            self.merge_manifest_write(&manifest)?;
        }
        if is_new_manifest {
            self.pull_lineage(change, &local_id)?;
        }
        self.hydrated_field_stage(&manifest, materialized)?;
        if pending_delete {
            return Ok(None);
        }
        // A page that only placed this replica's own effects at their server cursors, or moved
        // the observed tail, changed nothing a reader can see; reporting it would have every
        // open editor re-read a field that reads the same.
        if !wrote_import_group && !checkpoint_wrote_manifest && !is_new_manifest {
            return Ok(None);
        }
        Ok(Some(FieldKey {
            row: RowKey {
                table: change.table.clone(),
                document_id: local_id,
            },
            field: change.field.clone(),
        }))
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
        Ok(self
            .driver
            .keys(&mut |keys| keys.projections_by_server(&identity, table, server_document_id))?
            .into_iter()
            .next())
    }

    /// Whether the store holds one delivered row as delivered: one projection read and, for a
    /// live row whose adopted hash still matches, one document probe.
    pub(super) fn remote_projection_held(&self, held: &HeldRow<'_>) -> Result<bool, StorageError> {
        Ident::decode(held.table)?;
        let Some((document_id, root, base)) = self
            .remote_projection_read(held.table, held.server_document_id)?
            .map(|head| {
                (
                    head.local_document_id,
                    head.current_root_id,
                    head.server_base,
                )
            })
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
        let identity = self.identity_key.read();
        Ok(self
            .driver
            .keys(&mut |keys| keys.id_mapping_by_convex(&identity, table, server_document_id))?
            .filter(|mapping| {
                crate::types::LocalDocumentId::decode(table, &mapping.local_id).is_some()
                    && mapping.local_id != server_document_id
            })
            .map(|mapping| mapping.local_id))
    }

    pub(super) fn projection_map_remote_id(
        &self,
        table: &str,
        server_document_id: &str,
        proposed_local_document_id: Option<&str>,
        now_ms: i64,
        at: Option<f64>,
    ) -> Result<ProjectionRemoteIdMapping, StorageError> {
        Ident::decode(table)?;
        if let Some(at) = at {
            self.hosted_length_note(table, server_document_id.len(), at)?;
        }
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
            (None, None) => generated_local_id.clone(),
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
        self.id_write(&IdMapping {
            created_time: now_ms,
            local_id: local_id.clone(),
            mapping,
            table: table.to_owned(),
            updated_time: now_ms,
        })?;
        // A row adopted under its generated id, or a reference localized to it as an alias, may
        // still name it: a push binds it to the same hosted id after the row takes another.
        if mapped_local_id.as_deref() == Some(generated_local_id.as_str())
            && local_id != generated_local_id
        {
            self.id_write(&IdMapping {
                created_time: now_ms,
                local_id: generated_local_id,
                mapping: IdMappingContent::Deleted {
                    convex_id: Some(server_document_id.to_owned()),
                },
                table: table.to_owned(),
                updated_time: now_ms,
            })?;
        }
        Ok(ProjectionRemoteIdMapping {
            local_id,
            stale_document_ids,
        })
    }

    pub(super) fn deleted_local_id_for_server(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let identity = self.identity_key.read();
        Ok(self
            .driver
            .keys(&mut |keys| {
                keys.id_mappings_deleted_by_convex(&identity, table, server_document_id)
            })?
            .into_iter()
            .find(|mapping| {
                crate::types::LocalDocumentId::decode(table, &mapping.local_id).is_some()
                    && mapping.local_id != server_document_id
            })
            .map(|mapping| mapping.local_id))
    }
}

pub(super) fn remote_doc_id_encode(table: &str, server_document_id: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"embedded:projection-local-id");
    hash.update([0]);
    hash.update(table.as_bytes());
    hash.update([0]);
    hash.update(server_document_id.as_bytes());
    let digest = hash.finalize();
    format!("{table}|{}", hex(&digest[..16]))
}

impl Txn<'_> {
    pub(super) fn watermark_write(
        &self,
        watermark: &str,
        commit_seq: i64,
        envelope: Option<&[u8]>,
        updated_time: i64,
    ) -> Result<(), StorageError> {
        self.watermark_write_for_identity(
            &self.identity_key.read(),
            watermark,
            commit_seq,
            envelope,
            updated_time,
        )
    }

    #[inline(never)]
    pub(super) fn watermark_write_for_identity(
        &self,
        identity: &str,
        watermark: &str,
        commit_seq: i64,
        envelope: Option<&[u8]>,
        updated_time: i64,
    ) -> Result<(), StorageError> {
        let row = Watermark {
            commit_seq,
            envelope: envelope.map(<[u8]>::to_vec),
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

#[cold]
#[inline(never)]
fn unmanifested_effect() -> StorageError {
    StorageError::Unsatisfiable("queued merge effect has no manifest".to_owned())
}
