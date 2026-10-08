use super::{
    hex, merge_effect_id_for_intent, merge_hydrated_field_key, merge_repository_intent_json,
    merge_wire_op, parse_json_row, read_json_path, EmbeddedStore, FieldAt, FxHashMap, FxHashSet,
    InitialMergeValue, MergeAuthorField, MergeDraftAuthority, MergeField, MergeGroupDraft,
    MergeWriterReservation, StorageError, Txn, WriteBatch,
};

impl EmbeddedStore {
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

/// A group is authored against the field's history; a replica that has only a disclosed
/// manifest would author against the empty field and stand its group on a lineage it has never
/// seen.
fn require_held(manifest: &crate::types::MergeFieldManifest) -> Result<(), StorageError> {
    if manifest.held {
        return Ok(());
    }
    Err(StorageError::FieldPending(format!(
        "{}.{} of {}",
        manifest.table, manifest.field, manifest.row_id
    )))
}

impl Txn<'_> {
    #[inline(never)]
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
            // A row this batch writes seeds its field through its own insert, never a plan.
            if matches!(op.operation, crate::types::MergeOperation::Plan { .. }) {
                continue;
            }
            if let Some(write) = batch
                .doc_writes
                .iter()
                .find(|write| write.table == op.row.table && write.id == op.row.document_id)
            {
                if let Some(value) = crate::data::Data::json_path(&write.data, &op.field)? {
                    seeds.insert(key, value);
                }
            }
        }
        Ok(seeds)
    }

    #[inline(never)]
    pub(super) fn initial_merge_values(
        &self,
        batch: &WriteBatch,
        rows: &super::batch::BatchRows<'_>,
    ) -> Result<Vec<InitialMergeValue>, StorageError> {
        let mut values = Vec::new();
        for write in &batch.doc_writes {
            if !rows.fresh(&write.table, &write.id) {
                continue;
            }
            for field in &self.store().def(&write.table)?.merge_fields {
                if rows.seeded(&write.table, &write.id, &field.field) {
                    continue;
                }
                let Some(value) = crate::data::Data::json_path(&write.data, &field.field)? else {
                    continue;
                };
                let plan = batch
                    .merge_seeds
                    .iter()
                    .find(|seed| {
                        seed.row.table == write.table
                            && seed.row.document_id == write.id
                            && seed.field == field.field
                    })
                    .map(|seed| seed.plan.clone());
                values.push(InitialMergeValue {
                    table: write.table.clone(),
                    row_id: write.id.clone(),
                    field: field.field.clone(),
                    kind: field.kind,
                    value,
                    plan,
                });
            }
        }
        Ok(values)
    }

    #[inline(never)]
    pub(super) fn capture_initial_merge_wire_ops(
        &self,
        values: &[InitialMergeValue],
        commit_seq: i64,
    ) -> Result<Vec<crate::types::MergeWireOp>, StorageError> {
        let mut out = Vec::with_capacity(values.len());
        for (ordinal, value) in values.iter().enumerate() {
            let intent = crate::types::MergeRepositoryIntentKind::Initializer {
                value: value.value.clone(),
                plan: value.plan.clone(),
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

    /// The writer reservation a plan commits under: nothing is authored into a row this store
    /// deleted, and the mutation handed out identities in the group its field's writer would
    /// author next, so a writer that moved since would author other identities. Kept out of
    /// line so the commit path stays one bounded body.
    #[inline(never)]
    fn merge_plan_reservation(
        &self,
        at: &FieldAt<'_>,
        kind: crate::types::MergeFieldKind,
        group: Option<&[u8]>,
    ) -> Result<super::MergeWriterReservation, StorageError> {
        if self.merge_row_deleted(at)? {
            return Err(StorageError::Inadmissible(merge::Refusal::TargetNotLive));
        }
        self.merge_lineage_ensure(at)?;
        let reservation = self.merge_writer_reserve_field(at, kind)?;
        if let Some(group) = group {
            if group != reservation.group()?.as_slice() {
                return Err(StorageError::Unsatisfiable(
                    "the field's writer moved since the mutation named its edits".to_owned(),
                ));
            }
        }
        Ok(reservation)
    }

    #[inline(never)]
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
            let at = FieldAt::new(table, id, &op.field);
            let plan = matches!(op.operation, crate::types::MergeOperation::Plan { .. });
            // An authored update already carries its field's history; seeding it would stand a
            // second origin beside it. A plan is seeded only where the field has none yet, as a
            // field a schema change made collaborative: its reads located the seed's scalars.
            let authored = matches!(
                op.operation,
                crate::types::MergeOperation::FieldMerge { .. }
            );
            let reservation = if plan {
                let group = match &op.operation {
                    crate::types::MergeOperation::Plan { group, .. } => group.as_deref(),
                    crate::types::MergeOperation::FieldMerge { .. } => None,
                };
                Some(self.merge_plan_reservation(&at, kind, group)?)
            } else {
                None
            };
            let seed = (kind != crate::types::MergeFieldKind::Doc
                && !authored
                && consumed_seeds.insert(key))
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
                        &at,
                        &intent,
                    )?,
                    actor_id: reservation
                        .as_ref()
                        .map_or_else(|| hex(&replica_id), |value| value.actor_id.clone()),
                    table: table.clone(),
                    row_id: id.clone(),
                    field: op.field.clone(),
                    kind,
                    intent,
                    created_time: commit_seq,
                },
                reservation.as_ref(),
            )?;
            // The apply took the field out of the cache to extend it; hand it back at the version
            // it now holds, or the next read, page, or settlement hydrates the whole history.
            self.hydrated_field_stage(&manifest, doc, bytes)?;
            let effect = effect.ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "merge repository intent produced an empty update".to_owned(),
                )
            })?;
            out.push(merge_wire_op(effect)?);
        }
        Ok(out)
    }

    /// The authority a draft was opened with, still valid: this store generation, and a manifest
    /// whose kind is the one the draft saw.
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
        if manifest.kind != authority.field.kind {
            return Err(StorageError::Unsatisfiable(format!(
                "merge group {step} no longer matches its field"
            )));
        }
        Ok(authority)
    }

    pub(super) fn merge_field_author_open_reserved(
        &self,
        field: MergeAuthorField,
        reservation: &MergeWriterReservation,
    ) -> Result<MergeGroupDraft, StorageError> {
        let manifest = self.merge_manifest_read(&field.at())?.ok_or_else(|| {
            StorageError::Unsatisfiable("merge group reservation has no manifest".to_owned())
        })?;
        require_held(&manifest)?;
        let actor = crate::field::actor_id_bytes(&reservation.actor_id).ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT writer reservation actor is invalid".to_owned())
        })?;
        let (source, lineage, (context_root, witness)) =
            self.merge_field_current_read(&manifest, |doc| {
                Ok((
                    doc.author_source(),
                    doc.lineage(),
                    doc.author_context(field.kind, &actor)?,
                ))
            })?;
        let author = merge::Author::new(
            merge::GroupHeader {
                lineage,
                actor,
                counter: reservation.counter,
                context_root,
                witness,
            },
            field.kind.root(),
            source,
        )
        .map_err(StorageError::from)?;
        Ok(MergeGroupDraft {
            authority: Some(MergeDraftAuthority {
                field,
                store_instance: self.store().instance,
                generation: self.driver.generation(),
            }),
            author,
        })
    }

    /// A set field's members are held to the member validator its schema declares, on every
    /// path an update reaches the field by.
    pub(super) fn merge_member_check(
        &self,
        at: &FieldAt<'_>,
        update: &[u8],
    ) -> Result<(), StorageError> {
        let definition = self.store().def(at.table)?;
        let member = definition
            .merge_fields
            .iter()
            .find(|candidate| candidate.field == at.field)
            .and_then(|field| field.member.as_ref());
        member.map_or(Ok(()), |member| {
            crate::field::MemberSchema::new(member).check(update)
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
        let manifest = self.merge_intent_manifest(request)?;
        let cache_key = merge_hydrated_field_key(&manifest);
        let (doc, prior_bytes) = self
            .store()
            .hydrated_field_cache
            .lock()
            .remove(&cache_key)
            .map_or_else(|| self.merge_repository_hydrate(&manifest), Ok)?;
        let author_actor_id =
            reservation.map_or(request.actor_id.as_str(), |value| value.actor_id.as_str());
        let effect_actor_id = self.merge_effect_actor(request)?;
        let mut doc = doc;
        let payload = crate::field::apply_repository_intent(
            &mut doc,
            request.kind,
            author_actor_id,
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
        let hash = crate::types::payload_digest(&payload);
        let intent = if plan_of(request).is_some() {
            // Once authored, a plan's group travels as the bytes it is: the deployment admits it
            // as it stands and never authors it again.
            self.merge_member_check(&request.at(), &payload)?;
            serde_json::json!({ "op": "merge", "updateHash": hash })
        } else {
            merge_repository_intent_json(&request.intent)?
        };
        let effect = crate::types::MergeEffectRecord {
            effect_id: request.effect_id.clone(),
            actor_id: Some(effect_actor_id),
            table: request.table.clone(),
            row_id: request.row_id.clone(),
            field: request.field.clone(),
            kind: request.kind,
            hash,
            payload,
            intent: Some(intent),
            status: crate::types::MergeEffectStatus::Pending,
            append_cursor: None,
            created_time: request.created_time,
        };
        let next_manifest = self.merge_intent_publish(manifest, &effect, reservation)?;
        let bytes = prior_bytes.saturating_add(effect.payload.len());
        Ok((Some(effect), next_manifest, doc, bytes))
    }

    fn merge_intent_manifest(
        &self,
        request: &crate::types::MergeRepositoryIntent,
    ) -> Result<crate::types::MergeFieldManifest, StorageError> {
        crate::types::MergeRepositoryIntent::decode(request)?;
        if let crate::types::MergeRepositoryIntentKind::Operation(
            crate::types::MergeOperation::FieldMerge { update },
        ) = &request.intent
        {
            self.merge_member_check(&request.at(), update)?;
        }
        let manifest = self.ensure_merge_manifest(request)?;
        require_held(&manifest)?;
        Ok(manifest)
    }

    fn merge_effect_actor(
        &self,
        request: &crate::types::MergeRepositoryIntent,
    ) -> Result<String, StorageError> {
        let crate::types::MergeRepositoryIntentKind::Operation(
            crate::types::MergeOperation::FieldMerge { update },
        ) = &request.intent
        else {
            return Ok(request.actor_id.clone());
        };
        let actor_id = crate::field::update_actor(update)?;
        // An actor writes exactly one field, and a group's bytes name its actor but
        // not its field: a group whose actor this store minted for another field was authored
        // there.
        self.merge_actor_bind(&request.at(), &actor_id)?;
        Ok(actor_id)
    }

    fn merge_intent_publish(
        &self,
        manifest: crate::types::MergeFieldManifest,
        effect: &crate::types::MergeEffectRecord,
        reservation: Option<&MergeWriterReservation>,
    ) -> Result<crate::types::MergeFieldManifest, StorageError> {
        self.merge_effect_append(effect)?;
        // A plan authors under its reservation, which names the writer and counter; an update
        // authored elsewhere names them only in its bytes.
        let written = match reservation {
            Some(reservation) => Some((reservation.actor_id.clone(), reservation.counter)),
            None => merge::decode_group(&effect.payload)
                .ok()
                .and_then(|group| Some((group.actor_id, group.counter.parse::<u64>().ok()?))),
        };
        if let Some((actor, counter)) = written {
            self.merge_writer_state_persist(&effect.at(), &actor, counter)?;
        }
        let mut next_manifest = manifest;
        next_manifest.advance()?;
        self.merge_manifest_write(&next_manifest)?;
        Ok(next_manifest)
    }
}

fn plan_of(request: &crate::types::MergeRepositoryIntent) -> Option<&str> {
    match &request.intent {
        crate::types::MergeRepositoryIntentKind::Operation(
            crate::types::MergeOperation::Plan { plan, .. },
        )
        | crate::types::MergeRepositoryIntentKind::SeededOperation {
            operation: crate::types::MergeOperation::Plan { plan, .. },
            ..
        } => Some(plan),
        _ => None,
    }
}
