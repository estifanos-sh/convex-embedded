#[cfg(any(test, feature = "testkit"))]
use super::FAIL_NEXT_CRDT_PUBLISH;
use super::{
    blob_at, crdt_checkpoint_content_matches, crdt_checkpoint_fold_advances,
    crdt_hydrated_field_key, crdt_hydration_effects, hex, int_at, json_decode, lock,
    optional_text_at, parse_json_row, read_json_path, sql, text_at, text_value,
    validate_crdt_checkpoint, validate_crdt_effect, validate_crdt_manifest,
    validate_crdt_repository_key, wall_ms, CrdtField, CrdtOp, Digest, EmbeddedStore, Sha256,
    StorageError, Value, CRDT_MATERIALIZED_CURSOR_KEY, READ_CAP, REPOSITORY_HYDRATE_MAX_BYTES,
};
use turso_core::Row;

impl EmbeddedStore {
    pub fn crdt_field_value(
        &self,
        table: &str,
        id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
    ) -> Result<Option<crate::types::CrdtProjectedValue>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.crdt_repository_value_unlocked(table, id, field, kind)
            .map(|value| value.map(crate::types::CrdtProjectedValue::from_json))
    }

    pub fn crdt_manifest_write(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        if self.transaction_unlocked(|| self.crdt_manifest_write_unlocked(manifest))? {
            lock(&self.hydrated_field_cache).remove_field(
                &manifest.table,
                &manifest.row_id,
                &manifest.field,
            );
        }
        Ok(())
    }

    pub(super) fn crdt_manifest_write_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<bool, StorageError> {
        validate_crdt_manifest(manifest)?;
        if let Some(existing) =
            self.crdt_manifest_read_unlocked(&manifest.table, &manifest.row_id, &manifest.field)?
        {
            if existing == *manifest {
                return Ok(false);
            }
            if manifest.version <= existing.version {
                return Err(StorageError::Unsatisfiable(
                    "CRDT manifest version must advance when its contents change".to_owned(),
                ));
            }
        }
        if let Some(reference) = &manifest.checkpoint {
            let checkpoint = self
                .crdt_checkpoint_read_unlocked(
                    &manifest.table,
                    &manifest.row_id,
                    &manifest.field,
                    manifest.epoch,
                )?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "CRDT manifest references a missing checkpoint".to_owned(),
                    )
                })?;
            if checkpoint.kind != manifest.kind
                || checkpoint.hash != reference.hash
                || checkpoint.through_cursor != reference.through_cursor
            {
                return Err(StorageError::Unsatisfiable(
                    "CRDT manifest checkpoint reference does not match its epoch and kind"
                        .to_owned(),
                ));
            }
        }
        self.driver.execute(
            sql::crdt_state::write_crdt_manifest(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(manifest.table.clone()),
                text_value(manifest.row_id.clone()),
                text_value(manifest.field.clone()),
                text_value(manifest.kind.as_wire().to_owned()),
                Value::from_i64(manifest.epoch),
                Value::from_i64(manifest.version),
                Value::Blob(manifest.frontier.clone()),
                Value::Blob(manifest.accepted_frontier.clone()),
                manifest
                    .accepted_cursor
                    .as_ref()
                    .map_or(Value::Null, |cursor| text_value(cursor.clone())),
                manifest
                    .checkpoint
                    .as_ref()
                    .map_or(Value::Null, |reference| text_value(reference.hash.clone())),
                manifest
                    .checkpoint
                    .as_ref()
                    .map_or(Value::Null, |reference| {
                        reference
                            .through_cursor
                            .as_ref()
                            .map_or(Value::Null, |cursor| text_value(cursor.clone()))
                    }),
                Value::from_i64(wall_ms()? as i64),
            ],
        )?;
        Ok(true)
    }

    pub fn crdt_manifest_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<crate::types::CrdtFieldManifest>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.crdt_manifest_read_unlocked(table, row_id, field)
    }

    pub(super) fn crdt_manifest_read_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<crate::types::CrdtFieldManifest>, StorageError> {
        self.driver.run_row(
            sql::crdt_state::read_crdt_manifest(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(row_id.to_owned()),
                text_value(field.to_owned()),
            ],
            |row| crdt_manifest_from_row(table, row_id, field, 0, row),
        )
    }

    /// Every manifest for one table's requested rows in one statement, keyed by row then field.
    /// Materializing a page consults this instead of reading a manifest per row and field. Manifests
    /// for fields outside `fields` are skipped before decoding, so a disclosed read never pays for
    /// the fields it will not materialise.
    pub(super) fn crdt_manifests_page_read_unlocked(
        &self,
        table: &str,
        row_ids: &[String],
        fields: &[crate::types::CrdtFieldDef],
    ) -> Result<super::CrdtManifestIndex, StorageError> {
        let selected: super::FxHashSet<&str> =
            fields.iter().map(|field| field.field.as_str()).collect();
        let mut manifests = super::CrdtManifestIndex::default();
        for chunk in row_ids.chunks(super::PAGE_READ_BATCH_IDS) {
            let mut params = vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
            ];
            params.extend(chunk.iter().map(|id| text_value(id.clone())));
            self.driver.run_rows(
                &sql::crdt_state::read_page_crdt_manifests(chunk.len()),
                params,
                |row| {
                    let row_id = text_at(row, 0)?;
                    let field = text_at(row, 1)?;
                    if !selected.contains(field.as_str()) {
                        return Ok(());
                    }
                    let manifest = crdt_manifest_from_row(table, &row_id, &field, 2, row)?;
                    manifests.entry(row_id).or_default().insert(field, manifest);
                    Ok(())
                },
            )?;
        }
        Ok(manifests)
    }

    pub(super) fn crdt_manifest_delete_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::crdt_state::delete_crdt_manifest(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(row_id.to_owned()),
                text_value(field.to_owned()),
            ],
        )
    }

    pub fn crdt_checkpoint_write(
        &self,
        checkpoint: &crate::types::CrdtCheckpoint,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        if self.transaction_unlocked(|| self.crdt_checkpoint_write_unlocked(checkpoint))? {
            lock(&self.hydrated_field_cache).remove_field(
                &checkpoint.table,
                &checkpoint.row_id,
                &checkpoint.field,
            );
        }
        Ok(())
    }

    pub(super) fn crdt_checkpoint_write_unlocked(
        &self,
        checkpoint: &crate::types::CrdtCheckpoint,
    ) -> Result<bool, StorageError> {
        validate_crdt_checkpoint(checkpoint)?;
        if let Some(existing) = self.crdt_checkpoint_read_unlocked(
            &checkpoint.table,
            &checkpoint.row_id,
            &checkpoint.field,
            checkpoint.epoch,
        )? {
            if crdt_checkpoint_content_matches(&existing, checkpoint) {
                return Ok(false);
            }
            if existing.kind != checkpoint.kind {
                return Err(StorageError::Unsatisfiable(
                    "CRDT checkpoint kind is immutable within one epoch".to_owned(),
                ));
            }
            if !crdt_checkpoint_fold_advances(
                existing.through_cursor.as_deref(),
                checkpoint.through_cursor.as_deref(),
            ) {
                return Err(StorageError::Unsatisfiable(
                    "CRDT checkpoint epoch is immutable unless its fold advances".to_owned(),
                ));
            }
        }
        if let Some(manifest) = self.crdt_manifest_read_unlocked(
            &checkpoint.table,
            &checkpoint.row_id,
            &checkpoint.field,
        )? {
            if manifest.epoch == checkpoint.epoch {
                if manifest.kind != checkpoint.kind {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT checkpoint kind does not match its manifest epoch".to_owned(),
                    ));
                }
                if let Some(reference) = manifest.checkpoint {
                    if (reference.hash != checkpoint.hash
                        || reference.through_cursor != checkpoint.through_cursor)
                        && !crdt_checkpoint_fold_advances(
                            reference.through_cursor.as_deref(),
                            checkpoint.through_cursor.as_deref(),
                        )
                    {
                        return Err(StorageError::Unsatisfiable(
                            "CRDT checkpoint would invalidate its manifest reference".to_owned(),
                        ));
                    }
                }
            }
        }
        self.driver.execute(
            sql::crdt_state::write_crdt_checkpoint(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(checkpoint.table.clone()),
                text_value(checkpoint.row_id.clone()),
                text_value(checkpoint.field.clone()),
                Value::from_i64(checkpoint.epoch),
                text_value(checkpoint.kind.as_wire().to_owned()),
                text_value(checkpoint.hash.clone()),
                checkpoint
                    .through_cursor
                    .as_ref()
                    .map_or(Value::Null, |cursor| text_value(cursor.clone())),
                Value::Blob(checkpoint.bytes.clone()),
                Value::from_i64(checkpoint.created_time),
            ],
        )?;
        Ok(true)
    }

    pub fn crdt_checkpoint_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<Option<crate::types::CrdtCheckpoint>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.crdt_checkpoint_read_unlocked(table, row_id, field, epoch)
    }

    pub(super) fn crdt_checkpoint_read_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<Option<crate::types::CrdtCheckpoint>, StorageError> {
        if epoch < 0 {
            return Err(StorageError::Unsatisfiable(
                "CRDT checkpoint epoch cannot be negative".to_owned(),
            ));
        }
        self.driver.run_row(
            sql::crdt_state::read_crdt_checkpoint(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(row_id.to_owned()),
                text_value(field.to_owned()),
                Value::from_i64(epoch),
            ],
            |row| {
                let checkpoint = crate::types::CrdtCheckpoint {
                    table: table.to_owned(),
                    row_id: row_id.to_owned(),
                    field: field.to_owned(),
                    kind: crate::types::CrdtFieldKind::parse_wire(&text_at(row, 0)?)
                        .ok_or_else(|| json_decode("CRDT checkpoint kind"))?,
                    epoch,
                    hash: text_at(row, 1)?,
                    through_cursor: optional_text_at(row, 2)?,
                    bytes: blob_at(row, 3)?,
                    created_time: int_at(row, 4)?,
                };
                validate_crdt_checkpoint(&checkpoint)?;
                Ok(checkpoint)
            },
        )
    }

    pub fn crdt_materialize_read(
        &self,
        table: &str,
        row_id: &str,
        ops: &[CrdtOp],
    ) -> Result<Vec<crate::types::CrdtMaterialization>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let definition = self.def(table)?;
        let replica_id = self.crdt_fork_replica_unlocked()?;
        let mut values = Vec::with_capacity(definition.crdt_fields.len());
        for field in &definition.crdt_fields {
            let Some(doc) =
                self.crdt_forked_field_unlocked(table, row_id, field, ops, &replica_id)?
            else {
                continue;
            };
            let bytes = doc.checkpoint_bytes();
            values.push(crate::types::CrdtMaterialization {
                field: field.field.clone(),
                kind: field.kind,
                hash: hex(&Sha256::digest(&bytes)),
                bytes,
            });
        }
        Ok(values)
    }

    pub fn crdt_value_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        ops: &[CrdtOp],
    ) -> Result<Option<crate::types::CrdtProjectedValue>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let definition = self.def(table)?;
        let Some(definition) = definition
            .crdt_fields
            .iter()
            .find(|candidate| candidate.field == field)
        else {
            return Err(StorageError::Unsatisfiable(format!(
                "{table}.{field} is not a CRDT field"
            )));
        };
        let replica_id = self.crdt_fork_replica_unlocked()?;
        self.crdt_forked_field_unlocked(table, row_id, definition, ops, &replica_id)?
            .map(|doc| {
                crate::crdt::crdt_doc_value(&doc, definition.kind)
                    .map(crate::types::CrdtProjectedValue::from_json)
            })
            .transpose()
    }

    pub fn crdt_observation_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<crate::types::CrdtObservation>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let definition = self.def(table)?;
        let Some(definition) = definition
            .crdt_fields
            .iter()
            .find(|candidate| candidate.field == field)
        else {
            return Err(StorageError::Unsatisfiable(format!(
                "{table}.{field} is not a CRDT field"
            )));
        };
        let manifest = self.crdt_manifest_read_unlocked(table, row_id, field)?;
        let replica_id = self.crdt_fork_replica_unlocked()?;
        self.crdt_forked_field_unlocked(table, row_id, definition, &[], &replica_id)?
            .map(|doc| {
                Ok(crate::types::CrdtObservation {
                    kind: definition.kind,
                    epoch: manifest.as_ref().map_or(0, |value| value.epoch),
                    version: manifest.as_ref().map_or(0, |value| value.version),
                    observation: doc.observation(definition.kind)?,
                })
            })
            .transpose()
    }

    pub fn crdt_change_page_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::CrdtChangePage, StorageError> {
        validate_crdt_repository_key(table, row_id, field)?;
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.crdt_change_page_read_unlocked(table, row_id, field, limit, cursor)
        })
    }

    pub fn crdt_tokenized_change_page_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::CrdtTokenizedChangePage, StorageError> {
        validate_crdt_repository_key(table, row_id, field)?;
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.crdt_tokenized_change_page_read_unlocked(table, row_id, field, limit, cursor)
        })
    }

    pub fn crdt_materialized_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        request: crate::CrdtMaterializedReadRequest,
    ) -> Result<Option<crate::CrdtMaterializedReadResult>, StorageError> {
        validate_crdt_repository_key(table, row_id, field)?;
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            let definition = self.def(table)?;
            let definition = definition
                .crdt_fields
                .iter()
                .find(|candidate| candidate.field == field)
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(format!("{table}.{field} is not a CRDT field"))
                })?;
            let manifest =
                if let Some(manifest) = self.crdt_manifest_read_unlocked(table, row_id, field)? {
                    manifest
                } else {
                    if definition.optional {
                        return Ok(None);
                    }
                    let Some(stored) = self.doc_data_read_unlocked(table, row_id)? else {
                        return Ok(None);
                    };
                    let row = parse_json_row(&stored)?;
                    if read_json_path(&row, field).is_some() {
                        return Ok(None);
                    }
                    self.crdt_lineage_ensure_unlocked(table, row_id, field)?;
                    self.ensure_crdt_manifest_for_unlocked(table, row_id, field, definition.kind)?
                };
            if manifest.kind != definition.kind {
                return Err(StorageError::Unsatisfiable(
                    "CRDT field kind does not match its manifest".to_owned(),
                ));
            }
            let scope = self
                .crdt_lineage_scope_unlocked(table, row_id, field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "CRDT materialized read has no durable lineage".to_owned(),
                    )
                })?;
            if i64::try_from(scope.epoch).ok() != Some(manifest.epoch) {
                return Err(StorageError::Unsatisfiable(
                    "CRDT lineage epoch does not match its manifest".to_owned(),
                ));
            }
            let cursor_key = self.crdt_materialized_cursor_key_unlocked()?;
            let cache_key = crdt_hydrated_field_key(&manifest);
            if let Some(result) =
                lock(&self.hydrated_field_cache)
                    .get_mut(&cache_key)
                    .map(|cached| {
                        crate::crdt::CrdtMaterializedReader::new(
                            cached,
                            definition.kind,
                            scope,
                            manifest.version,
                            cursor_key,
                        )
                        .execute(request.clone())
                    })
            {
                return result.map(Some);
            }
            let (doc, bytes) = self.crdt_repository_hydrate_unlocked(&manifest)?;
            lock(&self.hydrated_field_cache).insert(cache_key, doc.fork(), bytes);
            crate::crdt::CrdtMaterializedReader::new(
                &doc,
                definition.kind,
                scope,
                manifest.version,
                cursor_key,
            )
            .execute(request)
            .map(Some)
        })
    }

    pub(super) fn crdt_materialized_cursor_key_unlocked(&self) -> Result<[u8; 32], StorageError> {
        if let Some(bytes) = self.bootstrap_read_unlocked(CRDT_MATERIALIZED_CURSOR_KEY)? {
            return bytes.try_into().map_err(|_| {
                StorageError::IncompatibleStore(
                    "materialized CRDT cursor key has invalid width".to_owned(),
                )
            });
        }
        let mut key = [0; 32];
        key[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        key[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        self.write_bootstrap_unlocked(CRDT_MATERIALIZED_CURSOR_KEY, &key)?;
        Ok(key)
    }

    pub(super) fn crdt_forked_field_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &crate::types::CrdtFieldDef,
        ops: &[CrdtOp],
        replica_id: &str,
    ) -> Result<Option<CrdtField>, StorageError> {
        let field_ops = ops.iter().filter(|op| {
            op.row.table == table && op.row.document_id == row_id && op.field == field.field
        });
        let manifest = self.crdt_manifest_read_unlocked(table, row_id, &field.field)?;
        if manifest
            .as_ref()
            .is_some_and(|manifest| manifest.kind != field.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT field kind does not match its manifest".to_owned(),
            ));
        }
        let doc = match manifest.as_ref() {
            Some(manifest) => {
                let cache_key = crdt_hydrated_field_key(manifest);
                lock(&self.hydrated_field_cache)
                    .get_mut(&cache_key)
                    .map_or_else(
                        || {
                            self.crdt_repository_hydrate_unlocked(manifest)
                                .map(|(doc, _)| doc)
                        },
                        |cached| Ok(cached.fork()),
                    )?
            }
            None => CrdtField::default(),
        };
        let mut doc = doc;
        let mut wrote = manifest.is_some();
        for op in field_ops {
            let intent = if !wrote && field.kind != crate::types::CrdtFieldKind::Doc {
                let seed = match &op.seed {
                    Some(seed) => Some(seed.clone()),
                    None => self.read_plain_field_value_unlocked(table, row_id, &field.field)?,
                };
                seed.map_or_else(
                    || crate::types::CrdtRepositoryIntentKind::Operation(op.operation.clone()),
                    |seed| crate::types::CrdtRepositoryIntentKind::SeededOperation {
                        operation: op.operation.clone(),
                        seed,
                    },
                )
            } else {
                crate::types::CrdtRepositoryIntentKind::Operation(op.operation.clone())
            };
            let _ = crate::crdt::apply_repository_intent(
                &mut doc,
                field.kind,
                replica_id,
                manifest.as_ref().map_or(0, |value| value.epoch) as u64,
                None,
                &intent,
            )?;
            wrote = true;
        }
        Ok(wrote.then_some(doc))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_hydrated_cache_clear_for_testkit(&self) {
        lock(&self.hydrated_field_cache).clear();
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_hydrated_cache_len_for_testkit(&self) -> usize {
        lock(&self.hydrated_field_cache).len()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_hydrations_for_testkit(&self) -> usize {
        self.hydrations.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_read_transaction_for_testkit(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| Ok(()))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_read_metadata_for_testkit(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.crdt_fork_replica_unlocked()?;
            self.crdt_materialized_cursor_key_unlocked()?;
            Ok(())
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_forked_field_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<CrdtField>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            let definition = self.def(table)?;
            let definition = definition
                .crdt_fields
                .iter()
                .find(|candidate| candidate.field == field)
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(format!("{table}.{field} is not a CRDT field"))
                })?;
            let replica_id = self.crdt_fork_replica_unlocked()?;
            self.crdt_forked_field_unlocked(table, row_id, definition, &[], &replica_id)
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn crdt_field_hydrate(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        max_effects: usize,
        max_bytes: usize,
    ) -> Result<Option<CrdtField>, StorageError> {
        if max_effects == 0 || max_effects > READ_CAP || max_bytes == 0 {
            return Err(StorageError::Unsatisfiable(
                "CRDT hydration bounds must be positive and within the repository page limit"
                    .to_owned(),
            ));
        }
        let Some(manifest) = self.crdt_manifest_read(table, row_id, field)? else {
            return Ok(None);
        };
        let cache_key = crate::crdt::HydratedFieldKey {
            table: table.to_owned(),
            row_id: row_id.to_owned(),
            field: field.to_owned(),
            version: manifest.version,
        };
        if let Some(doc) = lock(&self.hydrated_field_cache).get_mut(&cache_key) {
            return Ok(Some(doc.fork()));
        }
        let checkpoint = match &manifest.checkpoint {
            Some(reference) => {
                let checkpoint = self
                    .crdt_checkpoint_read(table, row_id, field, manifest.epoch)?
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "CRDT manifest references a missing checkpoint".to_owned(),
                        )
                    })?;
                if checkpoint.kind != manifest.kind
                    || checkpoint.hash != reference.hash
                    || checkpoint.through_cursor != reference.through_cursor
                {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT checkpoint no longer matches its manifest reference".to_owned(),
                    ));
                }
                Some(checkpoint)
            }
            None => None,
        };
        let effects = self.crdt_effect_page_read_after(
            table,
            row_id,
            field,
            manifest.epoch,
            None,
            max_effects,
        )?;
        if !effects.is_done {
            return Err(StorageError::Unsatisfiable(
                "CRDT hydration exceeds its effect bound".to_owned(),
            ));
        }
        let hydration_effects = crdt_hydration_effects(checkpoint.as_ref(), effects.entries)?;
        let bytes = checkpoint.as_ref().map_or(0, |value| value.bytes.len())
            + hydration_effects
                .iter()
                .map(|effect| effect.payload.len())
                .sum::<usize>();
        let doc = crate::crdt::hydrate_field(
            &manifest,
            checkpoint.as_ref(),
            &hydration_effects,
            max_effects,
            max_bytes,
        )?;
        lock(&self.hydrated_field_cache).insert(cache_key, doc.fork(), bytes);
        Ok(Some(doc))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn crdt_publish_fault_inject_unlocked() {
        if FAIL_NEXT_CRDT_PUBLISH.replace(false) {
            crate::driver::fail_next_commit();
        }
    }

    #[cfg(not(any(test, feature = "testkit")))]
    pub(super) fn crdt_publish_fault_inject_unlocked() {}

    pub fn crdt_field_has_pending(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<bool, StorageError> {
        let Some(manifest) = self.crdt_manifest_read(table, row_id, field)? else {
            return Ok(false);
        };
        self.crdt_repository_has_pending_unlocked(&manifest)
    }

    pub fn crdt_field_visibility_encode(
        &self,
        request: crate::crdt::CrdtFieldAuthorRequest,
        target_group: &crate::crdt::CrdtToken,
        visible: bool,
    ) -> Result<crate::crdt::CrdtVisibilityGroup, StorageError> {
        let field = self.crdt_author_field(request)?;
        let _guard = lock(&self.operation_lock);
        let scope = self.transaction_unlocked(|| {
            self.crdt_lineage_ensure_unlocked(&field.table, &field.row_id, &field.field)
        })?;
        let reservation = self.crdt_writer_reserve_field_unlocked(
            &field.table,
            &field.row_id,
            &field.field,
            field.kind,
        )?;
        let manifest = self
            .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "CRDT visibility reservation has no manifest".to_owned(),
                )
            })?;
        if manifest.epoch != reservation.epoch
            || i64::try_from(scope.epoch).ok() != Some(manifest.epoch)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT visibility reservation no longer matches its field epoch".to_owned(),
            ));
        }
        if merge::token::group_token_key(&target_group.bytes) != target_group.key {
            return Err(StorageError::Unsatisfiable(
                "CRDT visibility target token is forged".to_owned(),
            ));
        }
        let decoded = merge::token::decode_group_token(&target_group.bytes)
            .map_err(StorageError::Unsatisfiable)?;
        if decoded.field_lineage_key != scope.lineage_key || decoded.epoch != scope.epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT visibility target belongs to another field scope".to_owned(),
            ));
        }
        let target = decoded.group_id().map_err(StorageError::Unsatisfiable)?;
        let (doc, _) = self.crdt_repository_hydrate_unlocked(&manifest)?;
        doc.with_materialized_engine(field.kind, |engine| {
            if engine.contains_ordinary_group(&target) {
                Ok(())
            } else {
                Err(StorageError::Unsatisfiable(
                    "CRDT visibility target is not a prior ordinary group".to_owned(),
                ))
            }
        })?;
        let actor = crate::crdt::actor_id_bytes(&reservation.actor_id).ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT writer reservation actor is invalid".to_owned())
        })?;
        let epoch = doc.authoring_epoch(scope.epoch)?;
        let (context_root, context) = doc.author_context(field.kind, epoch)?;
        let authored = merge::author_visibility_group(
            &merge::GroupHeader {
                actor,
                counter: reservation.counter,
                epoch,
                context_root,
                context,
            },
            &target,
            visible,
        )
        .map_err(StorageError::from)?;
        doc.validate_group(field.kind, authored.frame())?;
        let operation_id = authored.operation_ids.first().ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT visibility group is empty".to_owned())
        })?;
        Ok(crate::crdt::CrdtVisibilityGroup::new(
            crate::crdt::group_token(scope, &authored.group_id)?,
            crate::crdt::operation_token(scope, operation_id)?,
            authored.frame().to_vec(),
        ))
    }

    pub(super) fn ensure_crdt_manifest_unlocked(
        &self,
        request: &crate::types::CrdtRepositoryIntent,
    ) -> Result<crate::types::CrdtFieldManifest, StorageError> {
        self.ensure_crdt_manifest_for_unlocked(
            &request.table,
            &request.row_id,
            &request.field,
            request.kind,
        )
    }

    pub(super) fn ensure_crdt_manifest_for_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
    ) -> Result<crate::types::CrdtFieldManifest, StorageError> {
        if let Some(manifest) = self.crdt_manifest_read_unlocked(table, row_id, field)? {
            if manifest.kind != kind {
                return Err(StorageError::Unsatisfiable(
                    "CRDT repository request kind does not match its manifest".to_owned(),
                ));
            }
            Ok(manifest)
        } else {
            let manifest = crate::types::CrdtFieldManifest {
                table: table.to_owned(),
                row_id: row_id.to_owned(),
                field: field.to_owned(),
                kind,
                epoch: self
                    .crdt_lineage_epoch_unlocked(table, row_id, field)?
                    .unwrap_or(0),
                version: 1,
                frontier: Vec::new(),
                accepted_frontier: Vec::new(),
                accepted_cursor: None,
                checkpoint: None,
            };
            self.crdt_manifest_write_unlocked(&manifest)?;
            Ok(manifest)
        }
    }

    pub(super) fn crdt_effects_for_manifest_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<Vec<crate::types::CrdtEffectRecord>, StorageError> {
        let mut effects = Vec::new();
        self.driver.run_rows(
            sql::crdt_state::read_crdt_effects(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(manifest.table.clone()),
                text_value(manifest.row_id.clone()),
                text_value(manifest.field.clone()),
                Value::from_i64(manifest.epoch),
                Value::from_i64(i64::MIN),
                Value::from_i64(i64::MIN),
                text_value(String::new()),
                Value::from_i64(i64::try_from(READ_CAP.saturating_add(1)).unwrap_or(i64::MAX)),
            ],
            |row| {
                if effects.len() == READ_CAP {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT repository hydration exceeds its effect bound".to_owned(),
                    ));
                }
                let kind = crate::types::CrdtFieldKind::parse_wire(&text_at(row, 2)?)
                    .ok_or_else(|| json_decode("CRDT effect kind"))?;
                let status = crate::types::CrdtEffectStatus::parse_wire(&text_at(row, 5)?)
                    .ok_or_else(|| json_decode("CRDT effect status"))?;
                let effect = crate::types::CrdtEffectRecord {
                    effect_id: text_at(row, 0)?,
                    actor_id: optional_text_at(row, 1)?,
                    table: manifest.table.clone(),
                    row_id: manifest.row_id.clone(),
                    field: manifest.field.clone(),
                    kind,
                    epoch: manifest.epoch,
                    hash: text_at(row, 3)?,
                    intent: optional_text_at(row, 4)?
                        .map(|intent| {
                            serde_json::from_str(&intent).map_err(|error| StorageError::Decode {
                                expected: "CRDT effect intent JSON",
                                index: 4,
                                got: error.to_string(),
                            })
                        })
                        .transpose()?,
                    status,
                    append_cursor: optional_text_at(row, 6)?,
                    payload: blob_at(row, 7)?,
                    created_time: int_at(row, 8)?,
                };
                validate_crdt_effect(&effect)?;
                effects.push(effect);
                Ok(())
            },
        )?;
        Ok(effects)
    }

    pub(super) fn crdt_repository_hydrate_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<(CrdtField, usize), StorageError> {
        self.crdt_repository_hydrate_filtered_unlocked(manifest, true, false)
    }

    /// The field as this store holds it at `manifest`'s version, pending effects included: the
    /// cached hydration when one exists, one hydration otherwise. Hydrating is linear in the
    /// field's history, so the paths that run on every page and every settlement read it here
    /// and hand their result back to the cache instead of hydrating again.
    ///
    /// The cached field carries its materialized engine: a fork clones the engine with the
    /// groups, so the paths that author or observe against the fork start from the current
    /// state instead of replaying the history, and the commit that admits the next group
    /// extends the engine rather than rebuilding it.
    pub(super) fn crdt_field_current_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<(CrdtField, usize), StorageError> {
        let key = crdt_hydrated_field_key(manifest);
        if let Some((doc, bytes)) = lock(&self.hydrated_field_cache).get_mut_with_bytes(&key) {
            doc.materialize(manifest.kind)?;
            return Ok((doc.fork(), bytes));
        }
        let (doc, bytes) = self.crdt_repository_hydrate_unlocked(manifest)?;
        doc.materialize(manifest.kind)?;
        lock(&self.hydrated_field_cache).insert(key, doc.fork(), bytes);
        Ok((doc, bytes))
    }

    /// The groups this replica authored that the deployment has not accepted yet. Excluding them
    /// from the held groups' frontier gives the accepted frontier without a second hydration.
    pub(super) fn crdt_pending_group_ids_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<std::collections::HashSet<String>, StorageError> {
        self.crdt_effects_for_manifest_unlocked(manifest)?
            .into_iter()
            .filter(|effect| effect.status == crate::types::CrdtEffectStatus::Pending)
            .map(|effect| {
                merge::decode_group(&effect.payload)
                    .map(|group| group.id)
                    .map_err(|error| {
                        StorageError::Unsatisfiable(format!(
                            "pending CRDT effect is not a canonical group: {error:?}"
                        ))
                    })
            })
            .collect()
    }

    pub(super) fn crdt_repository_hydrate_accepted_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<(CrdtField, usize), StorageError> {
        self.crdt_repository_hydrate_filtered_unlocked(manifest, false, false)
    }

    pub(super) fn crdt_repository_hydrate_refusal_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<(CrdtField, usize), StorageError> {
        self.crdt_repository_hydrate_filtered_unlocked(manifest, true, true)
    }

    pub(super) fn crdt_repository_hydrate_filtered_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
        include_pending: bool,
        include_rejected: bool,
    ) -> Result<(CrdtField, usize), StorageError> {
        self.hydrations
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let checkpoint = match &manifest.checkpoint {
            Some(reference) => {
                let checkpoint = self
                    .crdt_checkpoint_read_unlocked(
                        &manifest.table,
                        &manifest.row_id,
                        &manifest.field,
                        manifest.epoch,
                    )?
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "CRDT manifest references a missing checkpoint".to_owned(),
                        )
                    })?;
                if checkpoint.kind != manifest.kind
                    || checkpoint.hash != reference.hash
                    || checkpoint.through_cursor != reference.through_cursor
                {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT checkpoint no longer matches its manifest reference".to_owned(),
                    ));
                }
                Some(checkpoint)
            }
            None => None,
        };
        let mut effects = self.crdt_effects_for_manifest_unlocked(manifest)?;
        if !include_pending {
            effects.retain(|effect| {
                matches!(
                    effect.status,
                    crate::types::CrdtEffectStatus::Applied
                        | crate::types::CrdtEffectStatus::Accepted
                )
            });
        } else if include_rejected {
            for effect in &mut effects {
                if effect.status == crate::types::CrdtEffectStatus::Rejected {
                    effect.status = crate::types::CrdtEffectStatus::Pending;
                }
            }
        }
        let bytes = checkpoint.as_ref().map_or(0, |value| value.bytes.len())
            + effects
                .iter()
                .map(|effect| effect.payload.len())
                .sum::<usize>();
        let effects = crdt_hydration_effects(checkpoint.as_ref(), effects)?;
        let doc = crate::crdt::hydrate_field(
            manifest,
            checkpoint.as_ref(),
            &effects,
            READ_CAP,
            REPOSITORY_HYDRATE_MAX_BYTES,
        )?;
        Ok((doc, bytes))
    }

    pub(super) fn crdt_repository_has_pending_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<bool, StorageError> {
        self.driver
            .run_row(
                sql::crdt_state::has_crdt_pending(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(manifest.table.clone()),
                    text_value(manifest.row_id.clone()),
                    text_value(manifest.field.clone()),
                    Value::from_i64(manifest.epoch),
                ],
                |_| Ok(true),
            )
            .map(|pending| pending.unwrap_or(false))
    }

    pub(super) fn crdt_repository_value_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
    ) -> Result<Option<serde_json::Value>, StorageError> {
        let Some(manifest) = self.crdt_manifest_read_unlocked(table, row_id, field)? else {
            return Ok(None);
        };
        self.crdt_repository_value_for_manifest_unlocked(&manifest, kind)
    }

    pub(super) fn crdt_repository_value_for_manifest_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
        kind: crate::types::CrdtFieldKind,
    ) -> Result<Option<serde_json::Value>, StorageError> {
        if manifest.kind != kind {
            return Err(StorageError::Unsatisfiable(
                "CRDT field kind does not match its manifest".to_owned(),
            ));
        }
        let key = crdt_hydrated_field_key(manifest);
        if let Some(doc) = lock(&self.hydrated_field_cache).get_mut(&key) {
            return crate::crdt::crdt_doc_value(doc, kind).map(Some);
        }
        let (doc, bytes) = self.crdt_repository_hydrate_unlocked(manifest)?;
        let value = crate::crdt::crdt_doc_value(&doc, kind)?;
        lock(&self.hydrated_field_cache).insert(key, doc, bytes);
        Ok(Some(value))
    }
}

/// Decodes one manifest row. `base` is the offset of the manifest's `kind` column, so the shared
/// shape serves both the single-row read and the page read that prefixes `document_id` and `field`.
fn crdt_manifest_from_row(
    table: &str,
    row_id: &str,
    field: &str,
    base: usize,
    row: &Row,
) -> Result<crate::types::CrdtFieldManifest, StorageError> {
    let kind = crate::types::CrdtFieldKind::parse_wire(&text_at(row, base)?)
        .ok_or_else(|| json_decode("CRDT manifest kind"))?;
    let epoch = int_at(row, base + 1)?;
    let version = int_at(row, base + 2)?;
    let checkpoint_hash = optional_text_at(row, base + 6)?;
    let checkpoint_cursor = optional_text_at(row, base + 7)?;
    let checkpoint = match (checkpoint_hash, checkpoint_cursor) {
        (None, None) => None,
        (Some(hash), cursor) => Some(crate::types::CrdtCheckpointRef {
            hash,
            through_cursor: cursor,
        }),
        (None, Some(_)) => {
            return Err(StorageError::Decode {
                expected: "CRDT manifest checkpoint hash",
                index: base + 7,
                got: "cursor without hash".to_owned(),
            });
        }
    };
    let manifest = crate::types::CrdtFieldManifest {
        table: table.to_owned(),
        row_id: row_id.to_owned(),
        field: field.to_owned(),
        kind,
        epoch,
        version,
        frontier: blob_at(row, base + 3)?,
        accepted_frontier: blob_at(row, base + 4)?,
        accepted_cursor: optional_text_at(row, base + 5)?,
        checkpoint,
    };
    validate_crdt_manifest(&manifest)?;
    Ok(manifest)
}
