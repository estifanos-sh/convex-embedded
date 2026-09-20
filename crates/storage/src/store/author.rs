use super::{
    direct_merge_effect_id, hex, is_fresh_id, lock, merge_effect_id_for_intent,
    merge_hydrated_field_key, merge_intent_needs_writer, merge_repository_intent_json,
    merge_root_kind, merge_wire_op, parse_json_row, read_json_path,
    validate_merge_repository_intent, validate_merge_repository_key, Digest, EmbeddedStore,
    FxHashMap, FxHashSet, InitialMergeValue, MergeAuthorField, MergeDraftAuthority, MergeField,
    MergeGroupDraft, MergeOperation, MergeWriterReservation, Sha256, StorageError, WriteBatch,
};
#[cfg(any(test, feature = "testkit"))]
use super::{MergeGroupPublication, MergeGroupRequest, MergePublishedGroup};

impl EmbeddedStore {
    pub fn merge_field_intent_write(
        &self,
        table: &str,
        id: &str,
        field: &str,
        kind: crate::types::MergeFieldKind,
        op: &MergeOperation,
        now_ms: i64,
    ) -> Result<Vec<u8>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let replica_id = self.ensure_replica_id_unlocked()?;
        let seed = if self
            .merge_manifest_read_unlocked(table, id, field)?
            .is_none()
        {
            self.read_plain_field_value_unlocked(table, id, field)?
        } else {
            None
        };
        let intent = (kind != crate::types::MergeFieldKind::Doc)
            .then_some(seed)
            .flatten()
            .map_or_else(
                || crate::types::MergeRepositoryIntentKind::Operation(op.clone()),
                |seed| crate::types::MergeRepositoryIntentKind::SeededOperation {
                    operation: op.clone(),
                    seed,
                },
            );
        let request = crate::types::MergeRepositoryIntent {
            effect_id: direct_merge_effect_id(now_ms, table, id, field, &intent)?,
            actor_id: hex(&replica_id),
            table: table.to_owned(),
            row_id: id.to_owned(),
            field: field.to_owned(),
            kind,
            intent,
            created_time: now_ms,
        };
        let reservation = merge_intent_needs_writer(&request.intent)
            .then(|| self.merge_writer_reserve_unlocked(&request))
            .transpose()?;
        Self::merge_publish_fault_inject_unlocked();
        let (effect, manifest, doc, bytes) = self.transaction_unlocked(|| {
            self.merge_repository_intent_apply_unlocked(&request, reservation.as_ref())
        })?;
        lock(&self.hydrated_field_cache).insert(merge_hydrated_field_key(&manifest), doc, bytes);
        let effect = effect.ok_or_else(|| {
            StorageError::Unsatisfiable(
                "merge repository intent produced an empty update".to_owned(),
            )
        })?;
        Ok(effect.payload)
    }

    pub(super) fn pre_capture_merge_seeds_unlocked(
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
                .merge_manifest_read_unlocked(&op.row.table, &op.row.document_id, &op.field)?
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

    pub(super) fn initial_merge_values_unlocked(
        &self,
        batch: &WriteBatch,
    ) -> Result<Vec<InitialMergeValue>, StorageError> {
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
            for field in &self.def(&write.table)?.merge_fields {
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

    pub(super) fn capture_initial_merge_wire_ops_unlocked(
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
                .merge_repository_intent_apply_unlocked(
                    &crate::types::MergeRepositoryIntent {
                        effect_id: merge_effect_id_for_intent(
                            commit_seq,
                            ordinal,
                            &value.table,
                            &value.row_id,
                            &value.field,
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

    pub(super) fn merge_kind_unlocked(
        &self,
        table: &str,
        field: &str,
    ) -> Result<Option<crate::types::MergeFieldKind>, StorageError> {
        Ok(self
            .def(table)?
            .merge_fields
            .iter()
            .find(|declared| declared.field == field)
            .map(|declared| declared.kind))
    }

    pub(super) fn capture_merge_wire_ops_unlocked(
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
            let Some(kind) = self.merge_kind_unlocked(table, &op.field)? else {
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
            let (effect, manifest, doc, bytes) = self.merge_repository_intent_apply_unlocked(
                &crate::types::MergeRepositoryIntent {
                    effect_id: merge_effect_id_for_intent(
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
            )?;
            // The apply took the field out of the cache to extend it; hand it back at the version
            // it now holds, or the next read, page, or settlement hydrates the whole history.
            self.hydrated_field_stage_unlocked(&manifest, doc, bytes);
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
    pub(crate) fn merge_group_begin(
        &self,
        request: MergeGroupRequest,
    ) -> Result<MergeGroupDraft, StorageError> {
        self.validate_merge_group_request(&request)?;
        let _guard = lock(&self.operation_lock);
        self.merge_group_begin_unlocked(request)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn validate_merge_group_request(
        &self,
        request: &MergeGroupRequest,
    ) -> Result<(), StorageError> {
        validate_merge_repository_key(&request.table, &request.row_id, &request.field)?;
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

    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn merge_group_begin_unlocked(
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
        let mut draft = self.merge_field_author_open_unlocked(field)?;
        let authority = draft.authority.as_mut().ok_or_else(|| {
            StorageError::Unsatisfiable("merge draft capsule has no store authority".to_owned())
        })?;
        authority.publication = Some(publication);
        Ok(draft)
    }

    pub(super) fn merge_field_author_open_unlocked(
        &self,
        field: MergeAuthorField,
    ) -> Result<MergeGroupDraft, StorageError> {
        let reservation = self.merge_writer_reserve_field_unlocked(
            &field.table,
            &field.row_id,
            &field.field,
            field.kind,
        )?;
        self.merge_field_author_open_reserved_unlocked(field, &reservation, true)
    }

    pub(super) fn merge_field_author_open_reserved_unlocked(
        &self,
        field: MergeAuthorField,
        reservation: &MergeWriterReservation,
        retain_capsule: bool,
    ) -> Result<MergeGroupDraft, StorageError> {
        let manifest = self
            .merge_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
            .ok_or_else(|| {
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
            self.merge_field_current_read_unlocked(&manifest, |doc| {
                let view = if retain_capsule {
                    merge::GroupAuthorView::from_observation(
                        merge_root_kind(field.kind),
                        &doc.author_observation(field.kind)?,
                    )
                    .map_err(StorageError::from)?
                } else {
                    merge::GroupAuthorView::from_source(
                        merge_root_kind(field.kind),
                        doc.author_source(),
                    )
                };
                let epoch = doc.authoring_epoch(reservation_epoch)?;
                Ok((view, epoch, doc.author_context(field.kind, epoch)?))
            })?;
        let actor = crate::field::actor_id_bytes(&reservation.actor_id).ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT writer reservation actor is invalid".to_owned())
        })?;
        let author = merge::GroupAuthor::new(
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
                store_instance: self.instance,
                generation: self.driver.generation(),
            }),
            author,
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn merge_group_publish(
        &self,
        draft: MergeGroupDraft,
    ) -> Result<MergePublishedGroup, StorageError> {
        let MergeGroupDraft { authority, author } = draft;
        let MergeDraftAuthority {
            field,
            publication,
            epoch,
            store_instance,
            generation,
        } = authority.ok_or_else(|| {
            StorageError::Unsatisfiable("merge draft capsule has no store authority".to_owned())
        })?;
        let publication = publication.ok_or_else(|| {
            StorageError::Unsatisfiable(
                "encoded merge author drafts cannot publish outside a mutation".to_owned(),
            )
        })?;
        let authored = author.finish().map_err(StorageError::from)?;
        let frame = authored.frame().to_vec();
        let group_id = authored.group_id;
        #[cfg(any(test, feature = "testkit"))]
        let operation_ids = authored.operation_ids;
        let _guard = lock(&self.operation_lock);
        Self::merge_publish_fault_inject_unlocked();
        let (manifest, doc, bytes) = self.transaction_unlocked(|| {
            if store_instance != self.instance || generation != self.driver.generation() {
                return Err(StorageError::Unsatisfiable(
                    "merge group draft belongs to another store generation".to_owned(),
                ));
            }
            let manifest = self
                .merge_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "merge group publication has no manifest".to_owned(),
                    )
                })?;
            if manifest.kind != field.kind || manifest.epoch != epoch {
                return Err(StorageError::Unsatisfiable(
                    "merge group publication no longer matches its field epoch".to_owned(),
                ));
            }
            let cache_key = merge_hydrated_field_key(&manifest);
            let (mut doc, prior_bytes) = lock(&self.hydrated_field_cache)
                .get_mut_with_bytes(&cache_key)
                .map_or_else(
                    || self.merge_repository_hydrate_unlocked(&manifest),
                    |(cached, bytes)| Ok((cached.fork(), bytes)),
                )?;
            let before = doc.fork();
            doc.admit(&frame)?;
            let effect = crate::types::MergeEffectRecord {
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
                status: crate::types::MergeEffectStatus::Pending,
                append_cursor: None,
                created_time: publication.created_time,
            };
            self.merge_effect_append_unlocked(&effect)?;
            let mut next_manifest = manifest;
            next_manifest.advance()?;
            next_manifest.frontier = doc.frontier();
            self.merge_manifest_write_unlocked(&next_manifest)?;
            let change = crate::field::MergeChangeVersion::derive(
                &before,
                &doc,
                field.kind,
                next_manifest.epoch,
                next_manifest.version,
                crate::field::update_change_origin(&frame, merge::change::OriginSource::Authoring)?,
            )?;
            self.merge_change_version_write_unlocked(
                &field.table,
                &field.row_id,
                &field.field,
                field.kind,
                &change,
            )?;
            Ok((next_manifest, doc, prior_bytes.saturating_add(frame.len())))
        })?;
        lock(&self.hydrated_field_cache).insert(merge_hydrated_field_key(&manifest), doc, bytes);
        Ok(MergePublishedGroup {
            group_id,
            #[cfg(any(test, feature = "testkit"))]
            operation_ids,
        })
    }

    pub fn merge_field_author_open(
        &self,
        request: crate::field::MergeFieldAuthorRequest,
    ) -> Result<crate::field::MergeFieldDraft, StorageError> {
        let field = self.merge_author_field(request)?;
        let _guard = lock(&self.operation_lock);
        let scope = self.transaction_unlocked(|| {
            self.merge_lineage_ensure_unlocked(&field.table, &field.row_id, &field.field)
        })?;
        let inner = self.merge_field_author_open_unlocked(field)?;
        if i64::try_from(scope.epoch).ok()
            != inner.authority.as_ref().map(|authority| authority.epoch)
        {
            return Err(StorageError::Unsatisfiable(
                "merge field lineage epoch changed during reservation".to_owned(),
            ));
        }
        crate::field::MergeFieldDraft::new(scope, inner)
    }

    pub fn merge_field_author_execute(
        &self,
        request: crate::field::MergeFieldAuthorRequest,
        plan: crate::field::MergeAuthorPlan,
    ) -> Result<crate::field::MergeAuthorExecution, StorageError> {
        let field = self.merge_author_field(request)?;
        let _guard = lock(&self.operation_lock);
        let (result, encoded) = self.transaction_unlocked(|| {
            let scope =
                self.merge_lineage_ensure_unlocked(&field.table, &field.row_id, &field.field)?;
            let reservation = self.merge_writer_reserve_field_in_transaction_unlocked(
                &field.table,
                &field.row_id,
                &field.field,
                field.kind,
            )?;
            let inner =
                self.merge_field_author_open_reserved_unlocked(field, &reservation, false)?;
            if i64::try_from(scope.epoch).ok()
                != inner.authority.as_ref().map(|authority| authority.epoch)
            {
                return Err(StorageError::Unsatisfiable(
                    "merge field lineage epoch changed during reservation".to_owned(),
                ));
            }
            let mut draft = crate::field::MergeFieldDraft::for_execution(scope, inner);
            let result = draft.execute_plan(plan)?;
            let (scope, inner) = draft.into_parts();
            let MergeGroupDraft {
                authority, author, ..
            } = inner;
            let MergeDraftAuthority {
                field,
                epoch,
                store_instance,
                generation,
                ..
            } = authority.ok_or_else(|| {
                StorageError::Unsatisfiable("merge draft capsule has no store authority".to_owned())
            })?;
            if store_instance != self.instance || generation != self.driver.generation() {
                return Err(StorageError::Unsatisfiable(
                    "merge group draft belongs to another store generation".to_owned(),
                ));
            }
            let manifest = self
                .merge_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("merge group encoding has no manifest".to_owned())
                })?;
            if manifest.kind != field.kind || manifest.epoch != epoch {
                return Err(StorageError::Unsatisfiable(
                    "merge group encoding no longer matches its field epoch".to_owned(),
                ));
            }
            let authored = author.finish().map_err(StorageError::from)?;
            let encoded = crate::field::MergeEncodedGroup::new(
                crate::field::group_token(scope, &authored.group_id)?,
                authored.frame().to_vec(),
            );
            Ok((result, encoded))
        })?;
        let group_id = encoded.group_id.clone();
        let update = encoded.into_update();
        Ok(crate::field::MergeAuthorExecution {
            group_id,
            result,
            update,
        })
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
        validate_merge_repository_key(&field.table, &field.row_id, &field.field)?;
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

    pub fn merge_field_author_encode(
        &self,
        draft: crate::field::MergeFieldDraft,
    ) -> Result<crate::field::MergeEncodedGroup, StorageError> {
        let (scope, inner) = draft.into_parts();
        let MergeGroupDraft { authority, author } = inner;
        let MergeDraftAuthority {
            field,
            epoch,
            store_instance,
            generation,
            ..
        } = authority.ok_or_else(|| {
            StorageError::Unsatisfiable("merge draft capsule has no store authority".to_owned())
        })?;
        let authored = author.finish().map_err(StorageError::from)?;
        let _guard = lock(&self.operation_lock);
        if store_instance != self.instance || generation != self.driver.generation() {
            return Err(StorageError::Unsatisfiable(
                "merge group draft belongs to another store generation".to_owned(),
            ));
        }
        let manifest = self
            .merge_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("merge group encoding has no manifest".to_owned())
            })?;
        if manifest.kind != field.kind || manifest.epoch != epoch {
            return Err(StorageError::Unsatisfiable(
                "merge group encoding no longer matches its field epoch".to_owned(),
            ));
        }
        Ok(crate::field::MergeEncodedGroup::new(
            crate::field::group_token(scope, &authored.group_id)?,
            authored.frame().to_vec(),
        ))
    }

    pub fn merge_field_author_validate(
        &self,
        draft: crate::field::MergeFieldDraft,
        encoded: crate::field::MergeEncodedGroup,
    ) -> Result<crate::field::MergeEncodedGroup, StorageError> {
        let (scope, inner) = draft.into_parts();
        let MergeGroupDraft { authority, author } = inner;
        let MergeDraftAuthority {
            field,
            epoch,
            store_instance,
            generation,
            ..
        } = authority.ok_or_else(|| {
            StorageError::Unsatisfiable("merge draft capsule has no store authority".to_owned())
        })?;
        let (group_token, frame) = encoded.into_parts();
        if merge::token::group_token_key(&group_token.bytes) != group_token.key {
            return Err(StorageError::Unsatisfiable(
                "merge encoded group token is forged".to_owned(),
            ));
        }
        let token = merge::token::decode_group_token(&group_token.bytes)
            .map_err(StorageError::Unsatisfiable)?;
        let expected_group_token = crate::field::group_token(scope, author.group_id())?;
        if group_token != expected_group_token
            || token.field_lineage_key != scope.lineage_key
            || token.epoch != scope.epoch
        {
            return Err(StorageError::Unsatisfiable(
                "merge encoded group does not match its reserved scope".to_owned(),
            ));
        }
        let authored = author.validate_frame(&frame).map_err(StorageError::from)?;
        let _guard = lock(&self.operation_lock);
        if store_instance != self.instance || generation != self.driver.generation() {
            return Err(StorageError::Unsatisfiable(
                "merge group draft belongs to another store generation".to_owned(),
            ));
        }
        let manifest = self
            .merge_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("merge group validation has no manifest".to_owned())
            })?;
        if manifest.kind != field.kind || manifest.epoch != epoch {
            return Err(StorageError::Unsatisfiable(
                "merge group validation no longer matches its field epoch".to_owned(),
            ));
        }
        Ok(crate::field::MergeEncodedGroup::new(
            crate::field::group_token(scope, &authored.group_id)?,
            authored.frame().to_vec(),
        ))
    }

    pub fn merge_repository_intent_apply(
        &self,
        request: &crate::types::MergeRepositoryIntent,
    ) -> Result<Option<crate::types::MergeEffectRecord>, StorageError> {
        validate_merge_repository_intent(request)?;
        let _guard = lock(&self.operation_lock);
        let reservation = merge_intent_needs_writer(&request.intent)
            .then(|| self.merge_writer_reserve_unlocked(request))
            .transpose()?;
        Self::merge_publish_fault_inject_unlocked();
        let (effect, manifest, doc, bytes) = self.transaction_unlocked(|| {
            self.merge_repository_intent_apply_unlocked(request, reservation.as_ref())
        })?;
        lock(&self.hydrated_field_cache).insert(merge_hydrated_field_key(&manifest), doc, bytes);
        Ok(effect)
    }

    pub(super) fn merge_repository_intent_apply_unlocked(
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
        validate_merge_repository_intent(request)?;
        let manifest = self.ensure_merge_manifest_unlocked(request)?;
        require_held(&manifest)?;
        if reservation.is_some_and(|reservation| reservation.epoch != manifest.epoch) {
            return Err(StorageError::Unsatisfiable(
                "merge writer reservation epoch changed before publication".to_owned(),
            ));
        }
        let change_baseline_active = self.merge_change_baseline_active_unlocked(
            &request.table,
            &request.row_id,
            &request.field,
        )?;
        let cache_key = merge_hydrated_field_key(&manifest);
        let (doc, prior_bytes) = lock(&self.hydrated_field_cache)
            .remove(&cache_key)
            .map_or_else(|| self.merge_repository_hydrate_unlocked(&manifest), Ok)?;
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
        self.merge_effect_append_unlocked(&effect)?;
        let mut next_manifest = manifest;
        next_manifest.advance()?;
        next_manifest.frontier = doc.frontier();
        self.merge_manifest_write_unlocked(&next_manifest)?;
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
        self.merge_change_version_write_unlocked(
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
