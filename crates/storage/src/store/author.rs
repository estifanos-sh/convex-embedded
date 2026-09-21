use super::{
    hex, merge_effect_id_for_intent, merge_hydrated_field_key, merge_repository_intent_json,
    merge_wire_op, parse_json_row, read_json_path, Digest, EmbeddedStore, FieldAt, FxHashMap,
    FxHashSet, InitialMergeValue, MergeAuthorField, MergeDraftAuthority, MergeField,
    MergeGroupDraft, MergeWriterReservation, Sha256, StorageError, Txn, WriteBatch,
};
#[cfg(any(test, feature = "testkit"))]
use super::{MergeGroupPublication, MergeGroupRequest};

impl EmbeddedStore {
    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn validate_merge_group_request(
        &self,
        request: &MergeGroupRequest,
    ) -> Result<(), StorageError> {
        FieldAt::decode(&request.at())?;
        if request.effect_id.is_empty()
            || crate::field::actor_id_bytes(&request.actor_id).is_none()
            || request.actor_id == crate::field::SEED_ACTOR_ID
            || request.created_time < 0
        {
            return Err(StorageError::Unsatisfiable(
                "merge group request metadata is invalid".to_owned(),
            ));
        }
        let definition = self.def(&request.table)?;
        if definition
            .merge_fields
            .iter()
            .find(|field| field.field == request.field)
            .is_none_or(|field| field.kind != request.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "merge group request does not match the field schema".to_owned(),
            ));
        }
        Ok(())
    }

    pub(super) fn merge_author_field(
        &self,
        request: crate::field::MergeFieldAuthorRequest,
    ) -> Result<MergeAuthorField, StorageError> {
        let field = MergeAuthorField {
            table: request.table,
            row_id: request.row_id,
            field: request.field,
            kind: request.kind,
        };
        FieldAt::decode(&field.at())?;
        let definition = self.def(&field.table)?;
        if definition
            .merge_fields
            .iter()
            .find(|candidate| candidate.field == field.field)
            .is_none_or(|candidate| candidate.kind != field.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "merge field author does not match the field schema".to_owned(),
            ));
        }
        Ok(field)
    }
}

/// The field before `request` applies, as its change is derived: what an update known ahead
/// will read of it, or the whole engine when the intent authors its update on the way in.
fn change_before(
    doc: &MergeField,
    request: &crate::types::MergeRepositoryIntent,
) -> Result<crate::field::ChangeBefore, StorageError> {
    match &request.intent {
        crate::types::MergeRepositoryIntentKind::Operation(
            crate::types::MergeOperation::FieldMerge { update },
        ) => Ok(crate::field::ChangeBefore::Kept(
            doc.change_baseline(request.kind, update)?,
        )),
        _ => Ok(crate::field::ChangeBefore::Whole(Box::new(
            doc.engine_snapshot(request.kind)?,
        ))),
    }
}

/// A group is authored against the field's history; a replica that has only a disclosed
/// manifest would author against the empty field and stand its group on a lineage it has never
/// seen.
fn require_held(manifest: &crate::types::MergeFieldManifest) -> Result<(), StorageError> {
    if manifest.held {
        return Ok(());
    }
    Err(StorageError::Unsatisfiable(
        "CRDT field history is not held by this replica yet".to_owned(),
    ))
}

impl Txn<'_> {
    pub(super) fn pre_capture_merge_seeds(
        &self,
        batch: &WriteBatch,
    ) -> Result<FxHashMap<(String, String, String), serde_json::Value>, StorageError> {
        let mut seeds = FxHashMap::default();
        for op in &batch.merge_ops {
            let key = (
                op.row.table.clone(),
                op.row.document_id.clone(),
                op.field.clone(),
            );
            if seeds.contains_key(&key) {
                continue;
            }
            if self
                .merge_manifest_read(&FieldAt::new(&op.row.table, &op.row.document_id, &op.field))?
                .is_some()
            {
                continue;
            }
            if let Some(seed) = &op.seed {
                seeds.insert(key, seed.clone());
                continue;
            }
            if let Some(value) =
                self.read_plain_field_value(&op.row.table, &op.row.document_id, &op.field)?
            {
                seeds.insert(key, value);
                continue;
            }
            if let Some(write) = batch
                .doc_writes
                .iter()
                .find(|write| write.table == op.row.table && write.id == op.row.document_id)
            {
                let row =
                    serde_json::from_str::<serde_json::Value>(&write.data).map_err(|error| {
                        StorageError::Decode {
                            expected: "merge seed document JSON",
                            index: 0,
                            got: error.to_string(),
                        }
                    })?;
                if let Some(value) = read_json_path(&row, &op.field) {
                    seeds.insert(key, value.clone());
                }
            }
        }
        Ok(seeds)
    }

    pub(super) fn initial_merge_values(
        &self,
        batch: &WriteBatch,
    ) -> Result<Vec<InitialMergeValue>, StorageError> {
        let mut values = Vec::new();
        for write in &batch.doc_writes {
            if !batch
                .fresh_ids
                .iter()
                .any(|row| row.is(&write.table, &write.id))
            {
                continue;
            }
            let row = serde_json::from_str::<serde_json::Value>(&write.data).map_err(|error| {
                StorageError::Decode {
                    expected: "fresh document JSON",
                    index: 0,
                    got: error.to_string(),
                }
            })?;
            for field in &self.store().def(&write.table)?.merge_fields {
                if batch.merge_ops.iter().any(|op| {
                    op.row.table == write.table
                        && op.row.document_id == write.id
                        && op.field == field.field
                }) {
                    continue;
                }
                let Some(value) = read_json_path(&row, &field.field) else {
                    continue;
                };
                values.push(InitialMergeValue {
                    table: write.table.clone(),
                    row_id: write.id.clone(),
                    field: field.field.clone(),
                    kind: field.kind,
                    value: value.clone(),
                });
            }
        }
        Ok(values)
    }

    pub(super) fn capture_initial_merge_wire_ops(
        &self,
        values: &[InitialMergeValue],
        commit_seq: i64,
    ) -> Result<Vec<crate::types::MergeWireOp>, StorageError> {
        let mut out = Vec::with_capacity(values.len());
        for (ordinal, value) in values.iter().enumerate() {
            let intent = crate::types::MergeRepositoryIntentKind::Initializer {
                value: value.value.clone(),
            };
            let effect = self
                .merge_repository_intent_apply(
                    &crate::types::MergeRepositoryIntent {
                        effect_id: merge_effect_id_for_intent(
                            commit_seq,
                            ordinal,
                            &value.at(),
                            &intent,
                        )?,
                        actor_id: crate::field::SEED_ACTOR_ID.to_owned(),
                        table: value.table.clone(),
                        row_id: value.row_id.clone(),
                        field: value.field.clone(),
                        kind: value.kind,
                        intent,
                        created_time: commit_seq,
                    },
                    None,
                )?
                .0;
            if let Some(effect) = effect {
                out.push(merge_wire_op(effect)?);
            }
        }
        Ok(out)
    }

    pub(super) fn read_plain_field_value(
        &self,
        table: &str,
        id: &str,
        field: &str,
    ) -> Result<Option<serde_json::Value>, StorageError> {
        let Some(row_json) = self.doc_read(table, id)? else {
            return Ok(None);
        };
        let value = parse_json_row(&row_json)?;
        Ok(read_json_path(&value, field).cloned())
    }

    pub(super) fn merge_kind(
        &self,
        table: &str,
        field: &str,
    ) -> Result<Option<crate::types::MergeFieldKind>, StorageError> {
        Ok(self
            .store()
            .def(table)?
            .merge_fields
            .iter()
            .find(|declared| declared.field == field)
            .map(|declared| declared.kind))
    }

    pub(super) fn capture_merge_wire_ops(
        &self,
        batch: &WriteBatch,
        replica_id: [u8; 16],
        commit_seq: i64,
        seeds: &FxHashMap<(String, String, String), serde_json::Value>,
        ordinal_offset: usize,
    ) -> Result<Vec<crate::types::MergeWireOp>, StorageError> {
        let mut out = Vec::with_capacity(batch.merge_ops.len());
        let mut consumed_seeds = FxHashSet::default();
        for (ordinal, op) in batch.merge_ops.iter().enumerate() {
            let table = &op.row.table;
            let id = &op.row.document_id;
            let Some(kind) = self.merge_kind(table, &op.field)? else {
                return Err(StorageError::Unsatisfiable(format!(
                    "merge op targets undeclared field {table}.{}",
                    op.field
                )));
            };
            let key = (table.clone(), id.clone(), op.field.clone());
            let seed = (kind != crate::types::MergeFieldKind::Doc && consumed_seeds.insert(key))
                .then(|| seeds.get(&(table.clone(), id.clone(), op.field.clone())))
                .flatten();
            let intent = seed.map_or_else(
                || crate::types::MergeRepositoryIntentKind::Operation(op.operation.clone()),
                |seed| crate::types::MergeRepositoryIntentKind::SeededOperation {
                    operation: op.operation.clone(),
                    seed: seed.clone(),
                },
            );
            let (effect, manifest, doc, bytes) = self.merge_repository_intent_apply(
                &crate::types::MergeRepositoryIntent {
                    effect_id: merge_effect_id_for_intent(
                        commit_seq,
                        ordinal_offset + ordinal,
                        &FieldAt::new(table, id, &op.field),
                        &intent,
                    )?,
                    actor_id: hex(&replica_id),
                    table: table.clone(),
                    row_id: id.clone(),
                    field: op.field.clone(),
                    kind,
                    intent,
                    created_time: commit_seq,
                },
                None,
            )?;
            // The apply took the field out of the cache to extend it; hand it back at the version
            // it now holds, or the next read, page, or settlement hydrates the whole history.
            self.hydrated_field_stage(&manifest, doc, bytes);
            let effect = effect.ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "merge repository intent produced an empty update".to_owned(),
                )
            })?;
            out.push(merge_wire_op(effect)?);
        }
        Ok(out)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn merge_group_begin(
        &self,
        request: MergeGroupRequest,
    ) -> Result<MergeGroupDraft, StorageError> {
        let field = MergeAuthorField {
            table: request.table,
            row_id: request.row_id,
            field: request.field,
            kind: request.kind,
        };
        let publication = MergeGroupPublication {
            effect_id: request.effect_id,
            actor_id: request.actor_id,
            created_time: request.created_time,
        };
        let mut draft = self.merge_field_author_open(field)?;
        let authority = draft.authority.as_mut().ok_or_else(|| {
            StorageError::Unsatisfiable("merge draft capsule has no store authority".to_owned())
        })?;
        authority.publication = Some(publication);
        Ok(draft)
    }

    /// The authority a draft was opened with, still valid: this store generation, and a manifest
    /// whose kind and epoch are the ones the draft saw.
    pub(super) fn merge_draft_authority(
        &self,
        authority: Option<MergeDraftAuthority>,
        step: &str,
    ) -> Result<MergeDraftAuthority, StorageError> {
        let authority = authority.ok_or_else(|| {
            StorageError::Unsatisfiable("merge draft capsule has no store authority".to_owned())
        })?;
        if authority.store_instance != self.store().instance
            || authority.generation != self.driver.generation()
        {
            return Err(StorageError::Unsatisfiable(
                "merge group draft belongs to another store generation".to_owned(),
            ));
        }
        let manifest = self
            .merge_manifest_read(&authority.field.at())?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!("merge group {step} has no manifest"))
            })?;
        if manifest.kind != authority.field.kind || manifest.epoch != authority.epoch {
            return Err(StorageError::Unsatisfiable(format!(
                "merge group {step} no longer matches its field epoch"
            )));
        }
        Ok(authority)
    }

    pub(super) fn merge_field_author_open(
        &self,
        field: MergeAuthorField,
    ) -> Result<MergeGroupDraft, StorageError> {
        let reservation = self.merge_writer_reserve_field(&field.at(), field.kind)?;
        self.merge_field_author_open_reserved(field, &reservation, true)
    }

    pub(super) fn merge_field_author_open_reserved(
        &self,
        field: MergeAuthorField,
        reservation: &MergeWriterReservation,
        retain_capsule: bool,
    ) -> Result<MergeGroupDraft, StorageError> {
        let manifest = self.merge_manifest_read(&field.at())?.ok_or_else(|| {
            StorageError::Unsatisfiable("merge group reservation has no manifest".to_owned())
        })?;
        require_held(&manifest)?;
        if manifest.epoch != reservation.epoch {
            return Err(StorageError::Unsatisfiable(
                "merge writer reservation epoch changed before authoring".to_owned(),
            ));
        }
        let reservation_epoch = u64::try_from(reservation.epoch).map_err(|_| {
            StorageError::Unsatisfiable("CRDT manifest epoch is invalid".to_owned())
        })?;
        // The execution path reads the cached field in place: a capsule needs the field rendered
        // whole, an execution only what the plan touches, container by container.
        let (view, epoch, (context_root, context)) =
            self.merge_field_current_read(&manifest, |doc| {
                let view = if retain_capsule {
                    merge::AuthorView::decode(
                        field.kind.root(),
                        &doc.author_observation(field.kind)?,
                    )
                    .map_err(StorageError::from)?
                } else {
                    merge::AuthorView::new(field.kind.root(), doc.author_source())
                };
                let epoch = doc.authoring_epoch(reservation_epoch)?;
                Ok((view, epoch, doc.author_context(field.kind, epoch)?))
            })?;
        let actor = crate::field::actor_id_bytes(&reservation.actor_id).ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT writer reservation actor is invalid".to_owned())
        })?;
        let author = merge::Author::new(
            merge::GroupHeader {
                actor,
                counter: reservation.counter,
                epoch,
                context_root,
                context,
            },
            view,
        )
        .map_err(StorageError::from)?;
        Ok(MergeGroupDraft {
            authority: Some(MergeDraftAuthority {
                field,
                #[cfg(any(test, feature = "testkit"))]
                publication: None,
                epoch: reservation.epoch,
                store_instance: self.store().instance,
                generation: self.driver.generation(),
            }),
            author,
        })
    }

    pub(super) fn merge_repository_intent_apply(
        &self,
        request: &crate::types::MergeRepositoryIntent,
        reservation: Option<&MergeWriterReservation>,
    ) -> Result<
        (
            Option<crate::types::MergeEffectRecord>,
            crate::types::MergeFieldManifest,
            MergeField,
            usize,
        ),
        StorageError,
    > {
        crate::types::MergeRepositoryIntent::decode(request)?;
        let manifest = self.ensure_merge_manifest(request)?;
        require_held(&manifest)?;
        if reservation.is_some_and(|reservation| reservation.epoch != manifest.epoch) {
            return Err(StorageError::Unsatisfiable(
                "merge writer reservation epoch changed before publication".to_owned(),
            ));
        }
        let change_baseline_active = self.merge_change_baseline_active(&request.at())?;
        let cache_key = merge_hydrated_field_key(&manifest);
        let (doc, prior_bytes) = self
            .store()
            .hydrated_field_cache
            .lock()
            .remove(&cache_key)
            .map_or_else(|| self.merge_repository_hydrate(&manifest), Ok)?;
        let before = change_baseline_active
            .then(|| change_before(&doc, request))
            .transpose()?;
        let author_actor_id =
            reservation.map_or(request.actor_id.as_str(), |value| value.actor_id.as_str());
        let effect_actor_id = match &request.intent {
            crate::types::MergeRepositoryIntentKind::Operation(
                crate::types::MergeOperation::FieldMerge { update },
            ) => crate::field::update_actor(update)?,
            _ => request.actor_id.clone(),
        };
        let mut doc = doc;
        let payload = crate::field::apply_repository_intent(
            &mut doc,
            request.kind,
            author_actor_id,
            u64::try_from(manifest.epoch).map_err(|_| {
                StorageError::Unsatisfiable("merge manifest epoch is invalid".to_owned())
            })?,
            reservation.map(|value| value.counter),
            &request.intent,
        )?;
        let Some(payload) = payload else {
            return Ok((None, manifest, doc, prior_bytes));
        };
        if payload.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "merge repository intent produced an empty update".to_owned(),
            ));
        }
        let effect = crate::types::MergeEffectRecord {
            effect_id: request.effect_id.clone(),
            actor_id: Some(effect_actor_id),
            table: request.table.clone(),
            row_id: request.row_id.clone(),
            field: request.field.clone(),
            kind: request.kind,
            epoch: manifest.epoch,
            hash: hex(&Sha256::digest(&payload)),
            payload,
            intent: Some(merge_repository_intent_json(&request.intent)?),
            status: crate::types::MergeEffectStatus::Pending,
            append_cursor: None,
            created_time: request.created_time,
        };
        self.merge_effect_append(&effect)?;
        let mut next_manifest = manifest;
        next_manifest.advance()?;
        next_manifest.frontier = doc.frontier();
        self.merge_manifest_write(&next_manifest)?;
        let change = before.map_or_else(
            || {
                crate::field::MergeChangeVersion::deferred(
                    next_manifest.epoch,
                    next_manifest.version,
                )
            },
            |before| {
                crate::field::MergeChangeVersion::derive_delivery(
                    &before,
                    &doc,
                    &effect.payload,
                    request.kind,
                    next_manifest.epoch,
                    next_manifest.version,
                    crate::field::update_change_origin(
                        &effect.payload,
                        merge::change::OriginSource::Authoring,
                    )?,
                )
            },
        )?;
        self.merge_change_version_write(&request.at(), request.kind, &change)?;
        let bytes = prior_bytes.saturating_add(effect.payload.len());
        Ok((Some(effect), next_manifest, doc, bytes))
    }
}
