use super::{
    merge_effect_id, merge_hydrated_field_key, merge_repository_intent, merge_update_intent,
    merge_wire_op, EmbeddedStore, FieldAt, FxHashMap, FxHashSet, InitialMergeValue,
    MergeAuthorField, MergeField, MergeWriterReservation, StorageError, Txn, WriteBatch,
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
        rows: &super::batch::BatchRows<'_>,
    ) -> Result<FxHashMap<(String, String, String), value::Value>, StorageError> {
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
            // A row this batch writes seeds its field through its own insert, never a write.
            if matches!(op.operation, crate::types::MergeOperation::Value { .. }) {
                continue;
            }
            if let Some(write) = rows.write(&op.row.table, &op.row.document_id) {
                if let Some(value) = crate::data::Data::value_at(&write.data, &op.field)? {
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
                let Some(value) = crate::data::Data::value_at(&write.data, &field.field)? else {
                    continue;
                };
                let plan = rows
                    .plan(&write.table, &write.id, &field.field)
                    .map(<[u8]>::to_vec);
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
        values: Vec<InitialMergeValue>,
        commit_seq: i64,
    ) -> Result<Vec<crate::types::MergeWireOp>, StorageError> {
        let mut out = Vec::with_capacity(values.len());
        for (ordinal, value) in values.into_iter().enumerate() {
            let intent = crate::types::MergeRepositoryIntentKind::Initializer {
                value: value.value,
                plan: value.plan,
            };
            let (effect, manifest, doc, _) = self.merge_repository_intent_apply(
                crate::types::MergeRepositoryIntent {
                    ordinal,
                    table: value.table,
                    row_id: value.row_id,
                    field: value.field,
                    kind: value.kind,
                    intent,
                    created_time: commit_seq,
                },
                None,
            )?;
            self.merge_rendered_write(&manifest, &doc)?;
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
    ) -> Result<Option<value::Value>, StorageError> {
        let Some(row) = self.doc_read(table, id)? else {
            return Ok(None);
        };
        crate::data::Data::value_at(&row, field)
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
            if group != reservation.group() {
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
        ops: Vec<crate::types::MergeOp>,
        commit_seq: i64,
        seeds: &FxHashMap<(String, String, String), value::Value>,
        ordinal_offset: usize,
        assigned: &mut Vec<crate::types::AssignedId>,
    ) -> Result<Vec<crate::types::MergeWireOp>, StorageError> {
        let mut out = Vec::with_capacity(ops.len());
        let mut consumed_seeds = FxHashSet::default();
        for (ordinal, op) in ops.into_iter().enumerate() {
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
            let crate::types::MergeOperation::Value { group, .. } = &op.operation;
            let reservation = self.merge_plan_reservation(&at, kind, group.as_deref())?;
            // A plan is seeded only where the field has none yet, as a field a schema change made
            // collaborative: its reads located the seed's scalars.
            let seed = if kind == crate::types::MergeFieldKind::Doc {
                None
            } else {
                seeds.get(&key).filter(|_| consumed_seeds.insert(key))
            };
            let seed = seed.cloned();
            let crate::types::MergeOp {
                row,
                field,
                operation,
                ..
            } = op;
            let intent = match seed {
                None => crate::types::MergeRepositoryIntentKind::Operation(operation),
                Some(seed) => {
                    crate::types::MergeRepositoryIntentKind::SeededOperation { operation, seed }
                }
            };
            let (table, id) = (&row.table, &row.document_id);
            let (effect, manifest, doc, ids) = self.merge_repository_intent_apply(
                crate::types::MergeRepositoryIntent {
                    ordinal: ordinal_offset + ordinal,
                    table: table.clone(),
                    row_id: id.clone(),
                    field: field.clone(),
                    kind,
                    intent,
                    created_time: commit_seq,
                },
                Some(&reservation),
            )?;
            // The apply took the field out of the cache to extend it; hand it back at the version
            // it now holds, or the next read, page, or settlement hydrates the whole history.
            self.hydrated_field_stage(&manifest, doc)?;
            assigned.extend(
                ids.into_iter()
                    .map(|(path, item)| crate::types::AssignedId {
                        table: table.clone(),
                        row_id: id.clone(),
                        field: field.clone(),
                        path,
                        id: item,
                    }),
            );
            // A write that leaves the field as it found it authors nothing.
            if let Some(effect) = effect {
                out.push(merge_wire_op(effect)?);
            }
        }
        Ok(out)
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
        request: crate::types::MergeRepositoryIntent,
        reservation: Option<&MergeWriterReservation>,
    ) -> Result<Applied, StorageError> {
        let manifest = self.merge_intent_manifest(&request)?;
        let cache_key = merge_hydrated_field_key(&manifest);
        let doc = self
            .store()
            .resident_fields
            .lock()
            .remove(&cache_key)
            .map_or_else(|| self.merge_repository_hydrate(&manifest), Ok)?;
        // A plan authors under its reservation; an initializer authors as the seed actor.
        let actor = reservation.map_or(crate::field::SEED_ACTOR, |reservation| reservation.actor);
        let mut doc = doc;
        let definition = self.store().def(&request.table)?;
        let shape = definition
            .merge_fields
            .iter()
            .find(|candidate| candidate.field == request.field)
            .and_then(|field| field.shape.as_ref());
        // Once authored, a write's group travels as the bytes it is: the deployment admits it as
        // it stands and never authors it again.
        let written = written(&request);
        let intent = if written {
            merge_update_intent()
        } else {
            merge_repository_intent(&request.intent)
        };
        let crate::types::MergeRepositoryIntent {
            ordinal,
            table,
            row_id,
            field,
            kind,
            intent: requested,
            created_time,
        } = request;
        let authored = crate::field::apply_repository_intent(
            &mut doc,
            kind,
            shape,
            actor,
            reservation.map(|value| value.counter),
            requested,
        )?;
        self.store().resident_fields.lock().write(&cache_key);
        let Some(authored) = authored else {
            return Ok((None, manifest, doc, Vec::new()));
        };
        let crate::field::Authored {
            frame: payload,
            assigned,
        } = authored;
        if payload.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "merge repository intent produced an empty update".to_owned(),
            ));
        }
        let hash = crate::types::payload_digest(&payload);
        let at = FieldAt::new(&table, &row_id, &field);
        if written {
            self.merge_member_check(&at, &payload)?;
        }
        // The group names its writer and counter, so its digest tells this effect from every
        // other replica's at the same commit and place.
        let effect_id = merge_effect_id(created_time, ordinal, &at, &hash);
        let effect = crate::types::MergeEffectRecord {
            effect_id,
            table,
            row_id,
            field,
            kind,
            hash,
            payload,
            intent: Some(intent),
            status: crate::types::MergeEffectStatus::Pending,
            append_cursor: None,
            created_time,
        };
        let next_manifest = self.merge_intent_publish(manifest, &effect, reservation)?;
        Ok((Some(effect), next_manifest, doc, assigned))
    }

    fn merge_intent_manifest(
        &self,
        request: &crate::types::MergeRepositoryIntent,
    ) -> Result<crate::types::MergeFieldManifest, StorageError> {
        crate::types::MergeRepositoryIntent::decode(request)?;
        let manifest = self.ensure_merge_manifest(request)?;
        require_held(&manifest)?;
        Ok(manifest)
    }

    fn merge_intent_publish(
        &self,
        manifest: crate::types::MergeFieldManifest,
        effect: &crate::types::MergeEffectRecord,
        reservation: Option<&MergeWriterReservation>,
    ) -> Result<crate::types::MergeFieldManifest, StorageError> {
        self.merge_effect_append(effect)?;
        // A plan authors under its reservation; an initializer authors as the seed actor, which
        // no writer is.
        if let Some(reservation) = reservation {
            self.merge_writer_state_persist(&effect.at(), reservation.actor, reservation.counter)?;
        }
        let mut next_manifest = manifest;
        next_manifest.advance()?;
        self.merge_manifest_write(&next_manifest)?;
        Ok(next_manifest)
    }
}

/// An intent applied: the effect it recorded, if it changed the field, the manifest it left, the
/// field it extended, and the `_id` each item it inserted was assigned, by its place in the value.
type Applied = (
    Option<crate::types::MergeEffectRecord>,
    crate::types::MergeFieldManifest,
    MergeField,
    Vec<(Vec<crate::types::PathStep>, String)>,
);

/// Whether `request` is a mutation's write, which the device authors once.
const fn written(request: &crate::types::MergeRepositoryIntent) -> bool {
    matches!(
        request.intent,
        crate::types::MergeRepositoryIntentKind::Operation(_)
            | crate::types::MergeRepositoryIntentKind::SeededOperation { .. }
    )
}
