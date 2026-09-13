use super::{
    crdt_effect_id_for_intent, crdt_hydrated_field_key, crdt_intent_needs_writer,
    crdt_repository_intent_json, crdt_root_kind, crdt_wire_op, direct_crdt_effect_id, hex,
    is_fresh_id, lock, parse_json_row, read_json_path, validate_crdt_repository_intent,
    validate_crdt_repository_key, CrdtAuthorField, CrdtDraftAuthority, CrdtField, CrdtGroupDraft,
    CrdtOperation, CrdtWriterReservation, Digest, EmbeddedStore, FxHashMap, FxHashSet,
    InitialCrdtValue, Sha256, StorageError, WriteBatch,
};
#[cfg(any(test, feature = "testkit"))]
use super::{CrdtGroupPublication, CrdtGroupRequest, CrdtPublishedGroup};

impl EmbeddedStore {
    /// Apply one local CRDT intent and return its immutable causal bytes.
    pub fn crdt_field_intent_write(
        &self,
        table: &str,
        id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
        op: &CrdtOperation,
        now_ms: i64,
    ) -> Result<Vec<u8>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let replica_id = self.ensure_replica_id_unlocked()?;
        let seed = if self
            .crdt_manifest_read_unlocked(table, id, field)?
            .is_none()
        {
            self.read_plain_field_value_unlocked(table, id, field)?
        } else {
            None
        };
        self.crdt_field_intent_write_unlocked(
            table,
            id,
            field,
            kind,
            op,
            replica_id,
            now_ms,
            seed.as_ref(),
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the parameters are the complete identity and causal state of one CRDT field write"
    )]
    pub(super) fn crdt_field_intent_write_unlocked(
        &self,
        table: &str,
        id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
        op: &CrdtOperation,
        replica_id: [u8; 16],
        now_ms: i64,
        seed: Option<&serde_json::Value>,
    ) -> Result<Vec<u8>, StorageError> {
        let intent = (kind != crate::types::CrdtFieldKind::Doc)
            .then_some(seed)
            .flatten()
            .map_or_else(
                || crate::types::CrdtRepositoryIntentKind::Operation(op.clone()),
                |seed| crate::types::CrdtRepositoryIntentKind::SeededOperation {
                    operation: op.clone(),
                    seed: seed.clone(),
                },
            );
        let request = crate::types::CrdtRepositoryIntent {
            effect_id: direct_crdt_effect_id(now_ms, table, id, field, &intent)?,
            actor_id: hex(&replica_id),
            table: table.to_owned(),
            row_id: id.to_owned(),
            field: field.to_owned(),
            kind,
            intent,
            created_time: now_ms,
        };
        let reservation = crdt_intent_needs_writer(&request.intent)
            .then(|| self.crdt_writer_reserve_unlocked(&request))
            .transpose()?;
        Self::crdt_publish_fault_inject_unlocked();
        let (effect, manifest, doc, bytes) = self.transaction_unlocked(|| {
            self.crdt_repository_intent_apply_unlocked(&request, reservation.as_ref())
        })?;
        lock(&self.hydrated_field_cache).insert(crdt_hydrated_field_key(&manifest), doc, bytes);
        // This path carries an operation, and an operation the caller asked for that contributes
        // nothing — an empty splice — is the caller's own no-op rather than a write to report.
        let effect = effect.ok_or_else(|| {
            StorageError::Unsatisfiable(
                "CRDT repository intent produced an empty update".to_owned(),
            )
        })?;
        Ok(effect.payload)
    }

    /// The runtime supplies the pre-operation value for each authored operation. The durable read
    /// is retained for direct storage callers that do not carry a seed.
    pub(super) fn pre_capture_crdt_seeds_unlocked(
        &self,
        batch: &WriteBatch,
    ) -> Result<FxHashMap<(String, String, String), serde_json::Value>, StorageError> {
        let mut seeds = FxHashMap::default();
        for op in &batch.crdt_ops {
            let key = (
                op.row.table.clone(),
                op.row.document_id.clone(),
                op.field.clone(),
            );
            if seeds.contains_key(&key) {
                continue;
            }
            if self
                .crdt_manifest_read_unlocked(&op.row.table, &op.row.document_id, &op.field)?
                .is_some()
            {
                continue;
            }
            if let Some(seed) = &op.seed {
                seeds.insert(key, seed.clone());
                continue;
            }
            if let Some(value) =
                self.read_plain_field_value_unlocked(&op.row.table, &op.row.document_id, &op.field)?
            {
                seeds.insert(key, value);
                continue;
            }
            // A row created in this same batch has no PRE-batch durable value; its staged
            // document carries the only initial value the seed can come from.
            if let Some(write) = batch
                .doc_writes
                .iter()
                .find(|write| write.table == op.row.table && write.id == op.row.document_id)
            {
                let row =
                    serde_json::from_str::<serde_json::Value>(&write.data).map_err(|error| {
                        StorageError::Decode {
                            expected: "CRDT seed document JSON",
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

    pub(super) fn initial_crdt_values_unlocked(
        &self,
        batch: &WriteBatch,
    ) -> Result<Vec<InitialCrdtValue>, StorageError> {
        let mut values = Vec::new();
        for write in &batch.doc_writes {
            if !is_fresh_id(&batch.fresh_ids, &write.table, &write.id) {
                continue;
            }
            let row = serde_json::from_str::<serde_json::Value>(&write.data).map_err(|error| {
                StorageError::Decode {
                    expected: "fresh document JSON",
                    index: 0,
                    got: error.to_string(),
                }
            })?;
            for field in &self.def(&write.table)?.crdt_fields {
                if batch.crdt_ops.iter().any(|op| {
                    op.row.table == write.table
                        && op.row.document_id == write.id
                        && op.field == field.field
                }) {
                    continue;
                }
                let Some(value) = read_json_path(&row, &field.field) else {
                    continue;
                };
                values.push(InitialCrdtValue {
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

    pub(super) fn capture_initial_crdt_wire_ops_unlocked(
        &self,
        values: &[InitialCrdtValue],
        commit_seq: i64,
    ) -> Result<Vec<crate::types::CrdtWireOp>, StorageError> {
        let mut out = Vec::with_capacity(values.len());
        for (ordinal, value) in values.iter().enumerate() {
            let intent = crate::types::CrdtRepositoryIntentKind::Initializer {
                value: value.value.clone(),
            };
            let effect = self
                .crdt_repository_intent_apply_unlocked(
                    &crate::types::CrdtRepositoryIntent {
                        effect_id: crdt_effect_id_for_intent(
                            commit_seq,
                            ordinal,
                            &value.table,
                            &value.row_id,
                            &value.field,
                            &intent,
                        )?,
                        actor_id: crate::crdt::SEED_ACTOR_ID.to_owned(),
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
            // A seed that is already the kind's empty value authors nothing, so the field's
            // manifest is the whole of this initializer and the push carries no wire op for it.
            if let Some(effect) = effect {
                out.push(crdt_wire_op(effect)?);
            }
        }
        Ok(out)
    }

    /// Read the row's current plain value for a (possibly nested) field from the durable
    /// `doc__<table>.data` column, used to deterministically seed a CRDT field's first Doc op.
    pub(super) fn read_plain_field_value_unlocked(
        &self,
        table: &str,
        id: &str,
        field: &str,
    ) -> Result<Option<serde_json::Value>, StorageError> {
        let Some(row_json) = self.doc_read_unlocked(table, id)? else {
            return Ok(None);
        };
        let value = parse_json_row(&row_json)?;
        Ok(read_json_path(&value, field).cloned())
    }

    /// Resolve a declared CRDT field's kind from the table schema, or `None` when the field is not a
    /// collaborative field.
    pub(super) fn crdt_kind_unlocked(
        &self,
        table: &str,
        field: &str,
    ) -> Result<Option<crate::types::CrdtFieldKind>, StorageError> {
        Ok(self
            .def(table)?
            .crdt_fields
            .iter()
            .find(|declared| declared.field == field)
            .map(|declared| declared.kind))
    }

    /// Apply this batch's CRDT intents to their per-field docs and collect the update deltas the
    /// push carries. Runs inside the commit transaction so a field's Doc state and its
    /// wire delta commit atomically with the row.
    pub(super) fn capture_crdt_wire_ops_unlocked(
        &self,
        batch: &WriteBatch,
        replica_id: [u8; 16],
        commit_seq: i64,
        seeds: &FxHashMap<(String, String, String), serde_json::Value>,
        ordinal_offset: usize,
    ) -> Result<Vec<crate::types::CrdtWireOp>, StorageError> {
        let mut out = Vec::with_capacity(batch.crdt_ops.len());
        let mut consumed_seeds = FxHashSet::default();
        for (ordinal, op) in batch.crdt_ops.iter().enumerate() {
            let table = &op.row.table;
            let id = &op.row.document_id;
            let Some(kind) = self.crdt_kind_unlocked(table, &op.field)? else {
                return Err(StorageError::Unsatisfiable(format!(
                    "crdt op targets undeclared field {table}.{}",
                    op.field
                )));
            };
            let key = (table.clone(), id.clone(), op.field.clone());
            let seed = (kind != crate::types::CrdtFieldKind::Doc && consumed_seeds.insert(key))
                .then(|| seeds.get(&(table.clone(), id.clone(), op.field.clone())))
                .flatten();
            let intent = seed.map_or_else(
                || crate::types::CrdtRepositoryIntentKind::Operation(op.operation.clone()),
                |seed| crate::types::CrdtRepositoryIntentKind::SeededOperation {
                    operation: op.operation.clone(),
                    seed: seed.clone(),
                },
            );
            let effect = self
                .crdt_repository_intent_apply_unlocked(
                    &crate::types::CrdtRepositoryIntent {
                        effect_id: crdt_effect_id_for_intent(
                            commit_seq,
                            ordinal_offset + ordinal,
                            table,
                            id,
                            &op.field,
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
                )?
                .0
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "CRDT repository intent produced an empty update".to_owned(),
                    )
                })?;
            out.push(crdt_wire_op(effect)?);
        }
        Ok(out)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_group_begin(
        &self,
        request: CrdtGroupRequest,
    ) -> Result<CrdtGroupDraft, StorageError> {
        self.validate_crdt_group_request(&request)?;
        let _guard = lock(&self.operation_lock);
        self.crdt_group_begin_unlocked(request)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn validate_crdt_group_request(
        &self,
        request: &CrdtGroupRequest,
    ) -> Result<(), StorageError> {
        validate_crdt_repository_key(&request.table, &request.row_id, &request.field)?;
        if request.effect_id.is_empty()
            || crate::crdt::actor_id_bytes(&request.actor_id).is_none()
            || request.actor_id == crate::crdt::SEED_ACTOR_ID
            || request.created_time < 0
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT group request metadata is invalid".to_owned(),
            ));
        }
        let definition = self.def(&request.table)?;
        if definition
            .crdt_fields
            .iter()
            .find(|field| field.field == request.field)
            .is_none_or(|field| field.kind != request.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT group request does not match the field schema".to_owned(),
            ));
        }
        Ok(())
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn crdt_group_begin_unlocked(
        &self,
        request: CrdtGroupRequest,
    ) -> Result<CrdtGroupDraft, StorageError> {
        let field = CrdtAuthorField {
            table: request.table,
            row_id: request.row_id,
            field: request.field,
            kind: request.kind,
        };
        let publication = CrdtGroupPublication {
            effect_id: request.effect_id,
            actor_id: request.actor_id,
            created_time: request.created_time,
        };
        let mut draft = self.crdt_field_author_open_unlocked(field)?;
        draft
            .authority
            .as_mut()
            .expect("field author open retains store authority")
            .publication = Some(publication);
        Ok(draft)
    }

    pub(super) fn crdt_field_author_open_unlocked(
        &self,
        field: CrdtAuthorField,
    ) -> Result<CrdtGroupDraft, StorageError> {
        let reservation = self.crdt_writer_reserve_field_unlocked(
            &field.table,
            &field.row_id,
            &field.field,
            field.kind,
        )?;
        self.crdt_field_author_open_reserved_unlocked(field, &reservation, true)
    }

    pub(super) fn crdt_field_author_open_reserved_unlocked(
        &self,
        field: CrdtAuthorField,
        reservation: &CrdtWriterReservation,
        retain_capsule: bool,
    ) -> Result<CrdtGroupDraft, StorageError> {
        let manifest = self
            .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT group reservation has no manifest".to_owned())
            })?;
        if manifest.epoch != reservation.epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT writer reservation epoch changed before authoring".to_owned(),
            ));
        }
        let (doc, _) = self.crdt_repository_hydrate_unlocked(&manifest)?;
        let observation = doc.author_observation(field.kind)?;
        let view = if retain_capsule {
            merge::GroupAuthorView::from_observation(crdt_root_kind(field.kind), &observation)
        } else {
            merge::GroupAuthorView::from_execution_observation(
                crdt_root_kind(field.kind),
                &observation,
            )
        }
        .map_err(StorageError::from)?;
        let actor = crate::crdt::actor_id_bytes(&reservation.actor_id).ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT writer reservation actor is invalid".to_owned())
        })?;
        let author = merge::GroupAuthor::new(
            merge::GroupHeader {
                actor,
                counter: reservation.counter,
                epoch: doc.authoring_epoch(u64::try_from(reservation.epoch).map_err(|_| {
                    StorageError::Unsatisfiable("CRDT manifest epoch is invalid".to_owned())
                })?)?,
                context_root: doc.author_context_root(field.kind),
            },
            view,
        )
        .map_err(StorageError::from)?;
        Ok(CrdtGroupDraft {
            authority: Some(CrdtDraftAuthority {
                field,
                #[cfg(any(test, feature = "testkit"))]
                publication: None,
                epoch: reservation.epoch,
                store_instance: self.instance,
                generation: self.driver.generation(),
            }),
            author,
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_group_publish(
        &self,
        draft: CrdtGroupDraft,
    ) -> Result<CrdtPublishedGroup, StorageError> {
        let CrdtGroupDraft { authority, author } = draft;
        let CrdtDraftAuthority {
            field,
            publication,
            epoch,
            store_instance,
            generation,
        } = authority.ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT draft capsule has no store authority".to_owned())
        })?;
        let publication = publication.ok_or_else(|| {
            StorageError::Unsatisfiable(
                "encoded CRDT author drafts cannot publish outside a mutation".to_owned(),
            )
        })?;
        let authored = author.finish().map_err(StorageError::from)?;
        let frame = authored.frame().to_vec();
        let group_id = authored.group_id;
        #[cfg(any(test, feature = "testkit"))]
        let operation_ids = authored.operation_ids;
        let _guard = lock(&self.operation_lock);
        Self::crdt_publish_fault_inject_unlocked();
        let (manifest, doc, bytes) = self.transaction_unlocked(|| {
            if store_instance != self.instance || generation != self.driver.generation() {
                return Err(StorageError::Unsatisfiable(
                    "CRDT group draft belongs to another store generation".to_owned(),
                ));
            }
            let manifest = self
                .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("CRDT group publication has no manifest".to_owned())
                })?;
            if manifest.kind != field.kind || manifest.epoch != epoch {
                return Err(StorageError::Unsatisfiable(
                    "CRDT group publication no longer matches its field epoch".to_owned(),
                ));
            }
            let cache_key = crdt_hydrated_field_key(&manifest);
            let (mut doc, prior_bytes) = lock(&self.hydrated_field_cache)
                .get_mut_with_bytes(&cache_key)
                .map_or_else(
                    || self.crdt_repository_hydrate_unlocked(&manifest),
                    |(cached, bytes)| Ok((cached.fork(), bytes)),
                )?;
            let before = doc.fork();
            doc.admit(&frame)?;
            let effect = crate::types::CrdtEffectRecord {
                effect_id: publication.effect_id.clone(),
                actor_id: Some(publication.actor_id.clone()),
                table: field.table.clone(),
                row_id: field.row_id.clone(),
                field: field.field.clone(),
                kind: field.kind,
                epoch,
                payload: frame.clone(),
                hash: hex(&Sha256::digest(&frame)),
                intent: Some(serde_json::json!({ "op": "group" })),
                status: crate::types::CrdtEffectStatus::Pending,
                append_cursor: None,
                created_time: publication.created_time,
            };
            self.crdt_effect_append_unlocked(&effect)?;
            let mut next_manifest = manifest;
            next_manifest.version = next_manifest.version.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
            })?;
            next_manifest.frontier = doc.frontier();
            self.crdt_manifest_write_unlocked(&next_manifest)?;
            let change = crate::crdt::CrdtChangeVersion::derive(
                &before,
                &doc,
                field.kind,
                next_manifest.epoch,
                next_manifest.version,
                crate::crdt::update_change_origin(&frame, merge::change::OriginSource::Authoring)?,
            )?;
            self.crdt_change_version_write_unlocked(
                &field.table,
                &field.row_id,
                &field.field,
                field.kind,
                &change,
            )?;
            Ok((next_manifest, doc, prior_bytes.saturating_add(frame.len())))
        })?;
        lock(&self.hydrated_field_cache).insert(crdt_hydrated_field_key(&manifest), doc, bytes);
        Ok(CrdtPublishedGroup {
            group_id,
            #[cfg(any(test, feature = "testkit"))]
            operation_ids,
        })
    }

    pub fn crdt_field_author_open(
        &self,
        request: crate::crdt::CrdtFieldAuthorRequest,
    ) -> Result<crate::crdt::CrdtFieldDraft, StorageError> {
        let field = self.crdt_author_field(request)?;
        let _guard = lock(&self.operation_lock);
        let scope = self.transaction_unlocked(|| {
            self.crdt_lineage_ensure_unlocked(&field.table, &field.row_id, &field.field)
        })?;
        let inner = self.crdt_field_author_open_unlocked(field)?;
        if i64::try_from(scope.epoch).ok()
            != inner.authority.as_ref().map(|authority| authority.epoch)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT field lineage epoch changed during reservation".to_owned(),
            ));
        }
        crate::crdt::CrdtFieldDraft::new(scope, inner)
    }

    pub fn crdt_field_author_execute(
        &self,
        request: crate::crdt::CrdtFieldAuthorRequest,
        plan: crate::crdt::CrdtAuthorPlan,
    ) -> Result<crate::crdt::CrdtAuthorExecution, StorageError> {
        let field = self.crdt_author_field(request)?;
        let _guard = lock(&self.operation_lock);
        let (result, encoded) = self.transaction_unlocked(|| {
            let scope =
                self.crdt_lineage_ensure_unlocked(&field.table, &field.row_id, &field.field)?;
            let reservation = self.crdt_writer_reserve_field_in_transaction_unlocked(
                &field.table,
                &field.row_id,
                &field.field,
                field.kind,
            )?;
            let inner =
                self.crdt_field_author_open_reserved_unlocked(field, &reservation, false)?;
            if i64::try_from(scope.epoch).ok()
                != inner.authority.as_ref().map(|authority| authority.epoch)
            {
                return Err(StorageError::Unsatisfiable(
                    "CRDT field lineage epoch changed during reservation".to_owned(),
                ));
            }
            let mut draft = crate::crdt::CrdtFieldDraft::for_execution(scope, inner);
            let result = draft.execute_plan(plan)?;
            let (scope, inner) = draft.into_parts();
            let CrdtGroupDraft {
                authority, author, ..
            } = inner;
            let CrdtDraftAuthority {
                field,
                epoch,
                store_instance,
                generation,
                ..
            } = authority.ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT draft capsule has no store authority".to_owned())
            })?;
            if store_instance != self.instance || generation != self.driver.generation() {
                return Err(StorageError::Unsatisfiable(
                    "CRDT group draft belongs to another store generation".to_owned(),
                ));
            }
            let manifest = self
                .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("CRDT group encoding has no manifest".to_owned())
                })?;
            if manifest.kind != field.kind || manifest.epoch != epoch {
                return Err(StorageError::Unsatisfiable(
                    "CRDT group encoding no longer matches its field epoch".to_owned(),
                ));
            }
            let authored = author.finish().map_err(StorageError::from)?;
            let encoded = crate::crdt::CrdtEncodedGroup::new(
                crate::crdt::group_token(scope, &authored.group_id)?,
                authored.frame().to_vec(),
            );
            Ok((result, encoded))
        })?;
        let group_id = encoded.group_id.clone();
        let update = encoded.into_update();
        Ok(crate::crdt::CrdtAuthorExecution {
            group_id,
            result,
            update,
        })
    }

    pub(super) fn crdt_author_field(
        &self,
        request: crate::crdt::CrdtFieldAuthorRequest,
    ) -> Result<CrdtAuthorField, StorageError> {
        let field = CrdtAuthorField {
            table: request.table,
            row_id: request.row_id,
            field: request.field,
            kind: request.kind,
        };
        validate_crdt_repository_key(&field.table, &field.row_id, &field.field)?;
        let definition = self.def(&field.table)?;
        if definition
            .crdt_fields
            .iter()
            .find(|candidate| candidate.field == field.field)
            .is_none_or(|candidate| candidate.kind != field.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT field author does not match the field schema".to_owned(),
            ));
        }
        Ok(field)
    }

    pub fn crdt_field_author_encode(
        &self,
        draft: crate::crdt::CrdtFieldDraft,
    ) -> Result<crate::crdt::CrdtEncodedGroup, StorageError> {
        let (scope, inner) = draft.into_parts();
        let CrdtGroupDraft { authority, author } = inner;
        let CrdtDraftAuthority {
            field,
            epoch,
            store_instance,
            generation,
            ..
        } = authority.ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT draft capsule has no store authority".to_owned())
        })?;
        let authored = author.finish().map_err(StorageError::from)?;
        let _guard = lock(&self.operation_lock);
        if store_instance != self.instance || generation != self.driver.generation() {
            return Err(StorageError::Unsatisfiable(
                "CRDT group draft belongs to another store generation".to_owned(),
            ));
        }
        let manifest = self
            .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT group encoding has no manifest".to_owned())
            })?;
        if manifest.kind != field.kind || manifest.epoch != epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT group encoding no longer matches its field epoch".to_owned(),
            ));
        }
        Ok(crate::crdt::CrdtEncodedGroup::new(
            crate::crdt::group_token(scope, &authored.group_id)?,
            authored.frame().to_vec(),
        ))
    }

    pub fn crdt_field_author_validate(
        &self,
        draft: crate::crdt::CrdtFieldDraft,
        encoded: crate::crdt::CrdtEncodedGroup,
    ) -> Result<crate::crdt::CrdtEncodedGroup, StorageError> {
        let (scope, inner) = draft.into_parts();
        let CrdtGroupDraft { authority, author } = inner;
        let CrdtDraftAuthority {
            field,
            epoch,
            store_instance,
            generation,
            ..
        } = authority.ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT draft capsule has no store authority".to_owned())
        })?;
        let (group_token, frame) = encoded.into_parts();
        if merge::token::group_token_key(&group_token.bytes) != group_token.key {
            return Err(StorageError::Unsatisfiable(
                "CRDT encoded group token is forged".to_owned(),
            ));
        }
        let token = merge::token::decode_group_token(&group_token.bytes)
            .map_err(|error| StorageError::Unsatisfiable(error.clone()))?;
        let expected_group_token = crate::crdt::group_token(scope, author.group_id())?;
        if group_token != expected_group_token
            || token.field_lineage_key != scope.lineage_key
            || token.epoch != scope.epoch
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT encoded group does not match its reserved scope".to_owned(),
            ));
        }
        let authored = author.validate_frame(&frame).map_err(StorageError::from)?;
        let _guard = lock(&self.operation_lock);
        if store_instance != self.instance || generation != self.driver.generation() {
            return Err(StorageError::Unsatisfiable(
                "CRDT group draft belongs to another store generation".to_owned(),
            ));
        }
        let manifest = self
            .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT group validation has no manifest".to_owned())
            })?;
        if manifest.kind != field.kind || manifest.epoch != epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT group validation no longer matches its field epoch".to_owned(),
            ));
        }
        Ok(crate::crdt::CrdtEncodedGroup::new(
            crate::crdt::group_token(scope, &authored.group_id)?,
            authored.frame().to_vec(),
        ))
    }

    /// Apply exactly one canonical intent through the immutable repository.
    ///
    /// The effect is `None` when the intent authored no operations. The manifest is still written,
    /// because the field is collaborative from that point on; there is simply no group to record.
    pub fn crdt_repository_intent_apply(
        &self,
        request: &crate::types::CrdtRepositoryIntent,
    ) -> Result<Option<crate::types::CrdtEffectRecord>, StorageError> {
        validate_crdt_repository_intent(request)?;
        let _guard = lock(&self.operation_lock);
        let reservation = crdt_intent_needs_writer(&request.intent)
            .then(|| self.crdt_writer_reserve_unlocked(request))
            .transpose()?;
        Self::crdt_publish_fault_inject_unlocked();
        let (effect, manifest, doc, bytes) = self.transaction_unlocked(|| {
            self.crdt_repository_intent_apply_unlocked(request, reservation.as_ref())
        })?;
        lock(&self.hydrated_field_cache).insert(crdt_hydrated_field_key(&manifest), doc, bytes);
        Ok(effect)
    }

    pub(super) fn crdt_repository_intent_apply_unlocked(
        &self,
        request: &crate::types::CrdtRepositoryIntent,
        reservation: Option<&CrdtWriterReservation>,
    ) -> Result<
        (
            Option<crate::types::CrdtEffectRecord>,
            crate::types::CrdtFieldManifest,
            CrdtField,
            usize,
        ),
        StorageError,
    > {
        validate_crdt_repository_intent(request)?;
        let manifest = self.ensure_crdt_manifest_unlocked(request)?;
        if reservation.is_some_and(|reservation| reservation.epoch != manifest.epoch) {
            return Err(StorageError::Unsatisfiable(
                "CRDT writer reservation epoch changed before publication".to_owned(),
            ));
        }
        let change_baseline_active = self.crdt_change_baseline_active_unlocked(
            &request.table,
            &request.row_id,
            &request.field,
        )?;
        let cache_key = crdt_hydrated_field_key(&manifest);
        let (doc, prior_bytes) = lock(&self.hydrated_field_cache)
            .remove(&cache_key)
            .map_or_else(|| self.crdt_repository_hydrate_unlocked(&manifest), Ok)?;
        let before = change_baseline_active.then(|| doc.fork());
        let author_actor_id =
            reservation.map_or(request.actor_id.as_str(), |value| value.actor_id.as_str());
        let effect_actor_id = match &request.intent {
            crate::types::CrdtRepositoryIntentKind::Operation(
                crate::types::CrdtOperation::MergeApply { update },
            ) => crate::crdt::update_actor(update)?,
            _ => request.actor_id.clone(),
        };
        let mut doc = doc;
        let payload = crate::crdt::apply_repository_intent(
            &mut doc,
            request.kind,
            author_actor_id,
            u64::try_from(manifest.epoch).map_err(|_| {
                StorageError::Unsatisfiable("CRDT manifest epoch is invalid".to_owned())
            })?,
            reservation.map(|value| value.counter),
            &request.intent,
        )?;
        // Nothing was authored, so there is no effect and the manifest describes the same state it
        // did before. Advancing its version would invalidate every hydration cached against it and
        // claim a transition that did not happen.
        let Some(payload) = payload else {
            return Ok((None, manifest, doc, prior_bytes));
        };
        if payload.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "CRDT repository intent produced an empty update".to_owned(),
            ));
        }
        let effect = crate::types::CrdtEffectRecord {
            effect_id: request.effect_id.clone(),
            actor_id: Some(effect_actor_id),
            table: request.table.clone(),
            row_id: request.row_id.clone(),
            field: request.field.clone(),
            kind: request.kind,
            epoch: manifest.epoch,
            hash: hex(&Sha256::digest(&payload)),
            payload,
            intent: Some(crdt_repository_intent_json(&request.intent)?),
            status: crate::types::CrdtEffectStatus::Pending,
            append_cursor: None,
            created_time: request.created_time,
        };
        self.crdt_effect_append_unlocked(&effect)?;
        let mut next_manifest = manifest;
        next_manifest.version = next_manifest.version.checked_add(1).ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
        })?;
        next_manifest.frontier = doc.frontier();
        self.crdt_manifest_write_unlocked(&next_manifest)?;
        let change = before.map_or_else(
            || crate::crdt::CrdtChangeVersion::deferred(next_manifest.epoch, next_manifest.version),
            |before| {
                crate::crdt::CrdtChangeVersion::derive(
                    &before,
                    &doc,
                    request.kind,
                    next_manifest.epoch,
                    next_manifest.version,
                    crate::crdt::update_change_origin(
                        &effect.payload,
                        merge::change::OriginSource::Authoring,
                    )?,
                )
            },
        )?;
        self.crdt_change_version_write_unlocked(
            &request.table,
            &request.row_id,
            &request.field,
            request.kind,
            &change,
        )?;
        let bytes = prior_bytes.saturating_add(effect.payload.len());
        Ok((Some(effect), next_manifest, doc, bytes))
    }
}
