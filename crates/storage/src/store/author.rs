use super::{
    hex, merge_effect_id_for_intent, merge_hydrated_field_key, merge_repository_intent_json,
    merge_wire_op, parse_json_row, read_json_path, Digest, EmbeddedStore, FieldAt, FxHashMap,
    FxHashSet, InitialMergeValue, MergeAuthorField, MergeDraftAuthority, MergeField,
    MergeGroupDraft, MergeWriterReservation, Sha256, StorageError, Txn, WriteBatch,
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

/// The field before `request` applies, as its change is derived: what an update known ahead
/// will read of it, or the whole engine when the intent authors its update on the way in.
fn change_before(
    doc: &MergeField,
    request: &crate::types::MergeRepositoryIntent,
) -> Result<merge::engine::ChangeBaseline, StorageError> {
    match &request.intent {
        crate::types::MergeRepositoryIntentKind::Operation(
            crate::types::MergeOperation::FieldMerge { update },
        ) => doc.change_baseline(request.kind, update),
        _ => doc.change_baseline_whole(request.kind),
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
                values.push(InitialMergeValue {
                    table: write.table.clone(),
                    row_id: write.id.clone(),
                    field: field.field.clone(),
                    kind: field.kind,
                    value,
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
                out.push(merge_wire_op(
                    effect,
                    self.merge_paged(&value.table, &value.field)?,
                )?);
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

    pub(super) fn merge_paged(&self, table: &str, field: &str) -> Result<bool, StorageError> {
        Ok(self
            .store()
            .def(table)?
            .merge_fields
            .iter()
            .find(|declared| declared.field == field)
            .is_some_and(|declared| declared.paged))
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
        let reservation = self.merge_writer_reserve_field_in_transaction(at, kind)?;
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
            out.push(merge_wire_op(effect, self.merge_paged(table, &op.field)?)?);
        }
        Ok(out)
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

    pub(super) fn merge_field_author_open_reserved(
        &self,
        field: MergeAuthorField,
        reservation: &MergeWriterReservation,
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
        let (source, epoch, lineage, (context_root, context)) =
            self.merge_field_current_read(&manifest, |doc| {
                let epoch = doc.authoring_epoch(reservation_epoch)?;
                Ok((
                    doc.author_source(),
                    epoch,
                    doc.lineage(),
                    doc.author_context(field.kind, epoch)?,
                ))
            })?;
        let actor = crate::field::actor_id_bytes(&reservation.actor_id).ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT writer reservation actor is invalid".to_owned())
        })?;
        let author = merge::Author::new(
            merge::GroupHeader {
                lineage,
                actor,
                counter: reservation.counter,
                epoch,
                context_root,
                context,
            },
            field.kind.root(),
            source,
        )
        .map_err(StorageError::from)?;
        Ok(MergeGroupDraft {
            authority: Some(MergeDraftAuthority {
                field,
                epoch: reservation.epoch,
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
        let manifest = self.merge_intent_manifest(request, reservation)?;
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
        let plan = plan_of(request);
        if let Some(plan) = plan {
            self.merge_plan_bases_hold(&manifest, &doc, request, plan)?;
        }
        let author_actor_id =
            reservation.map_or(request.actor_id.as_str(), |value| value.actor_id.as_str());
        let effect_actor_id = self.merge_effect_actor(request, manifest.epoch)?;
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
        let hash = hex(&Sha256::digest(&payload));
        let intent = if plan.is_some() {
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
            epoch: manifest.epoch,
            hash,
            payload,
            intent: Some(intent),
            status: crate::types::MergeEffectStatus::Pending,
            append_cursor: None,
            created_time: request.created_time,
        };
        let next_manifest =
            self.merge_intent_publish(request, manifest, &doc, before.as_ref(), &effect)?;
        let bytes = prior_bytes.saturating_add(effect.payload.len());
        Ok((Some(effect), next_manifest, doc, bytes))
    }

    /// Every conflict a plan resolves still has the maximal contributions it read.
    fn merge_plan_bases_hold(
        &self,
        manifest: &crate::types::MergeFieldManifest,
        doc: &MergeField,
        request: &crate::types::MergeRepositoryIntent,
        plan: &str,
    ) -> Result<(), StorageError> {
        let bases = crate::field::MergeAuthorPlan::from_json(plan)?.bases(request.kind.root())?;
        if bases.is_empty() {
            return Ok(());
        }
        let scope = self.merge_lineage_ensure(&request.at())?;
        let reader = crate::field::MergeMaterializedReader::new(
            doc,
            request.kind,
            scope,
            manifest.version,
            self.merge_materialized_cursor_key()?,
        );
        bases.iter().try_for_each(|basis| {
            reader.basis_holds(&basis.address, basis.kind, &basis.slot, &basis.basis)
        })
    }

    fn merge_intent_manifest(
        &self,
        request: &crate::types::MergeRepositoryIntent,
        reservation: Option<&MergeWriterReservation>,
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
        if reservation.is_some_and(|reservation| reservation.epoch != manifest.epoch) {
            return Err(StorageError::Unsatisfiable(
                "merge writer reservation epoch changed before publication".to_owned(),
            ));
        }
        Ok(manifest)
    }

    fn merge_effect_actor(
        &self,
        request: &crate::types::MergeRepositoryIntent,
        epoch: i64,
    ) -> Result<String, StorageError> {
        let crate::types::MergeRepositoryIntentKind::Operation(
            crate::types::MergeOperation::FieldMerge { update },
        ) = &request.intent
        else {
            return Ok(request.actor_id.clone());
        };
        let actor_id = crate::field::update_actor(update)?;
        // An actor writes exactly one field at one epoch, and a group's bytes name its actor but
        // not its field: a group whose actor this store minted for another field was authored
        // there.
        self.merge_actor_bind(&request.at(), epoch, &actor_id)?;
        Ok(actor_id)
    }

    fn merge_intent_publish(
        &self,
        request: &crate::types::MergeRepositoryIntent,
        manifest: crate::types::MergeFieldManifest,
        doc: &MergeField,
        before: Option<&merge::engine::ChangeBaseline>,
        effect: &crate::types::MergeEffectRecord,
    ) -> Result<crate::types::MergeFieldManifest, StorageError> {
        self.merge_effect_append(effect)?;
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
                    before,
                    doc,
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
