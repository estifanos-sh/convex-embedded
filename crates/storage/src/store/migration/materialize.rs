//! Replay of the frozen originated ledger into a candidate generation.
#![allow(clippy::wildcard_imports)]

use crate::store::*;

impl EmbeddedStore {
    pub(super) fn materialize_candidate_step_unlocked(
        &self,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let materialized = self
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY)?
            .as_deref()
            == Some(b"complete");
        if materialized {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        let cursor = self
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY)?
            .map(|bytes| -> Result<OriginCursor, StorageError> {
                let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate materialization cursor is corrupt: {error}"
                    ))
                })?;
                Ok(OriginCursor {
                    identity_key: json_str(&value, "identityKey")?.to_owned(),
                    kind: json_i64(&value, "kind")?,
                    record_key: decode_base64_field(&value, "recordKey")?,
                })
            })
            .transpose()?
            .unwrap_or_default();
        let page = self.origin_page_read_unlocked(generation, &cursor, 512)?;
        if page.is_empty() {
            self.transaction_unlocked(|| {
                self.write_bootstrap_unlocked(
                    sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
                    b"complete",
                )?;
                self.driver.execute(
                    sql::bootstrap::DELETE_BOOTSTRAP,
                    vec![text_value(
                        sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY.to_owned(),
                    )],
                )
            })?;
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        let next = page
            .last()
            .map(|record| OriginCursor {
                identity_key: record.identity_key.clone(),
                kind: record.kind,
                record_key: record.record_key.clone(),
            })
            .expect("non-empty materialization page");
        let encoded = serde_json::to_vec(&origin_cursor_json(&next))
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        *lock(&self.candidate_seed_source) = self.candidate_source_schema_unlocked(generation)?;
        let written = self.transaction_unlocked(|| {
            for record in &page {
                self.materialize_checked_origin_record_unlocked(record)?;
            }
            self.write_bootstrap_unlocked(
                sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
                b"running",
            )?;
            self.write_bootstrap_unlocked(
                sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY,
                &encoded,
            )
        });
        *lock(&self.candidate_seed_source) = None;
        written?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    /// The schema the generation this candidate was created from publishes, read while the
    /// candidate generation is bound.
    fn candidate_source_schema_unlocked(
        &self,
        generation: i64,
    ) -> Result<Option<Arc<StoreSchema>>, StorageError> {
        let Some(source) =
            self.bootstrap_i64_read_unlocked(sql::bootstrap::CANDIDATE_SOURCE_KEY)?
        else {
            return Ok(None);
        };
        if source == generation {
            return Ok(None);
        }
        self.driver.generation_write(source);
        let schema = self.stored_schema_manifest_unlocked();
        self.driver.generation_write(generation);
        Ok(schema?.map(Arc::new))
    }

    /// The CRDT field paths this materialization must leave in the durable row instead of stripping.
    ///
    /// A field the target declares CRDT, the source generation declared plain, and the candidate
    /// repository holds no causal state for is a seeded conversion in progress: the envelope's
    /// after-image carries the plain value and nothing else does. Leaving it lands the row in the
    /// state a row predating the change already occupies, which `crdt_forked_field_unlocked` reads
    /// as the seed for the first local edit. Stripping it instead loses the value outright.
    pub(in crate::store) fn candidate_seed_keep_unlocked(
        &self,
        table: &TableDef,
        row_id: &str,
    ) -> Result<Vec<String>, StorageError> {
        if table.placement != TablePlacement::Replicated || table.crdt_fields.is_empty() {
            return Ok(Vec::new());
        }
        let Some(source) = lock(&self.candidate_seed_source).clone() else {
            return Ok(Vec::new());
        };
        let Some(source_table) = source.tables.iter().find(|def| def.name == table.name) else {
            return Ok(Vec::new());
        };
        let mut keep = Vec::new();
        for field in &table.crdt_fields {
            let declared_plain = !source_table
                .crdt_fields
                .iter()
                .any(|def| def.field == field.field)
                && !source_table
                    .local_fields
                    .iter()
                    .any(|def| def.field == field.field);
            if declared_plain
                && self
                    .crdt_manifest_read_unlocked(&table.name, row_id, &field.field)?
                    .is_none()
            {
                keep.push(field.field.clone());
            }
        }
        Ok(keep)
    }

    pub(in crate::store) fn origin_page_read_unlocked(
        &self,
        generation: i64,
        after: &OriginCursor,
        page_size: usize,
    ) -> Result<Vec<OriginRecord>, StorageError> {
        let mut records = Vec::with_capacity(page_size);
        self.driver.run_rows(
            sql::bootstrap::READ_ORIGIN,
            vec![
                Value::from_i64(generation),
                text_value(after.identity_key.clone()),
                text_value(after.identity_key.clone()),
                Value::from_i64(after.kind),
                text_value(after.identity_key.clone()),
                Value::from_i64(after.kind),
                Value::Blob(after.record_key.clone()),
                Value::from_i64(page_size as i64),
            ],
            |row| {
                records.push(OriginRecord {
                    identity_key: text_at(row, 0)?,
                    kind: int_at(row, 1)?,
                    record_key: blob_at(row, 2)?,
                    flags: int_at(row, 3)?,
                    payload: blob_at(row, 4)?,
                    payload_hash: blob_at(row, 5)?,
                });
                Ok(())
            },
        )?;
        Ok(records)
    }

    fn materialize_checked_origin_record_unlocked(
        &self,
        record: &OriginRecord,
    ) -> Result<(), StorageError> {
        let expected = origin_hash(
            &record.identity_key,
            record.kind,
            &record.record_key,
            record.flags,
            &record.payload,
        );
        if expected != record.payload_hash {
            return Err(StorageError::IncompatibleStore(
                "originated record checksum mismatch; candidate was not activated".to_owned(),
            ));
        }
        if record.flags & (ORIGIN_FLAG_QUARANTINED | ORIGIN_FLAG_DISCARDED) != 0 {
            origin_disposition_decode(record)?;
            return Ok(());
        }
        let (kind, value) = origin_decode(record.kind, &record.payload)?;
        let previous_identity = self.identity_key.clone();
        self.identity_key.write(record.identity_key.clone());
        let materialized = self.materialize_origin_record_unlocked(kind, record, &value);
        self.identity_key.write(previous_identity);
        materialized
    }

    #[allow(clippy::too_many_lines)]
    fn materialize_origin_record_unlocked(
        &self,
        kind: OriginKind,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        match kind {
            OriginKind::Identity => {
                let selector = std::str::from_utf8(&record.record_key).map_err(|error| {
                    StorageError::Decode {
                        expected: "identity selector key",
                        index: 0,
                        got: error.to_string(),
                    }
                })?;
                self.write_meta_for_identity_unlocked(
                    selector,
                    IDENTITY_STATE_META,
                    std::str::from_utf8(&record.payload).map_err(|error| StorageError::Decode {
                        expected: "identity state JSON",
                        index: 0,
                        got: error.to_string(),
                    })?,
                )
            }
            OriginKind::DeviceDocument => {
                let table_name = json_str(value, "table")?;
                let table = self.runtime(table_name)?;
                if table.def.placement != TablePlacement::Device {
                    return Err(StorageError::Unsatisfiable(format!(
                        "originated device document targets non-device table {table_name}"
                    )));
                }
                let data = json_str(value, "data")?;
                let object =
                    serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(data)
                        .map_err(|error| json_decode(&error.to_string()))?;
                let columns = crate::crdt::extract_cols(&table.def, &object)?;
                self.doc_write_unlocked(
                    &DocWrite {
                        table: table_name.to_owned(),
                        id: json_str(value, "id")?.to_owned(),
                        data: data.to_owned(),
                        cols: columns,
                        creation_time: json_f64(value, "creationTime")?,
                    },
                    &table,
                    false,
                )
            }
            OriginKind::LocalField => {
                let table_name = json_str(value, "table")?;
                let field = json_str(value, "field")?;
                let table = lock(&self.tables).get(table_name).cloned();
                // A local overlay is authoritative device state, but it is only a projection when
                // the target still declares that exact replicated field. Keep incompatible
                // origins dormant in the generation instead of making a removed table or field
                // impossible to open. A later release can declare the field again and reclaim it.
                let Some(table) = table else {
                    return Ok(());
                };
                if table.def.placement != TablePlacement::Replicated
                    || !table
                        .def
                        .local_fields
                        .iter()
                        .any(|candidate| candidate.field == field)
                {
                    return Ok(());
                }
                self.driver.execute(
                    sql::crdt_state::write_local_field(),
                    vec![
                        text_value(record.identity_key.clone()),
                        text_value(table_name.to_owned()),
                        text_value(json_str(value, "id")?.to_owned()),
                        text_value(field.to_owned()),
                        text_value(
                            serde_json::to_string(json_value(value, "value")?)
                                .map_err(|error| json_decode(&error.to_string()))?,
                        ),
                        Value::from_f64(0.0),
                    ],
                )
            }
            OriginKind::Mutation => self.materialize_mutation_unlocked(record, value),
            OriginKind::PushEnvelope => {
                let commit_seq = json_i64(value, "commitSeq")?;
                self.commit_seq_note_unlocked(commit_seq);
                let mutation_id = json_str(value, "mutationId")?;
                let mutation_time = value
                    .get("mutationTime")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                let local_inserts = value
                    .get("localInserts")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<FxHashSet<_>>();
                for after_image in value
                    .get("afterImages")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let table_name = json_str(after_image, "table")?;
                    let document_id = json_str(after_image, "rowId")?;
                    let Some(table) = lock(&self.tables).get(table_name).cloned() else {
                        continue;
                    };
                    if table.def.placement != TablePlacement::Replicated {
                        continue;
                    }
                    let content = json_str(after_image, "content")?;
                    let op = match content {
                        "value" => {
                            let data = json_value(after_image, "value")?;
                            let object = data
                                .as_object()
                                .ok_or_else(|| json_decode("push after-image value"))?;
                            let Ok(cols) = crate::crdt::extract_cols(&table.def, object) else {
                                continue;
                            };
                            let doc_write = DocWrite {
                                table: table_name.to_owned(),
                                id: document_id.to_owned(),
                                data: serde_json::to_string(data)
                                    .map_err(|error| json_decode(&error.to_string()))?,
                                cols,
                                creation_time: after_image
                                    .get("creationTime")
                                    .and_then(serde_json::Value::as_f64)
                                    .unwrap_or(0.0),
                            };
                            self.doc_write_unlocked(&doc_write, &table, false)?;
                            RowChangeOp::Write
                        }
                        "deleted" => RowChangeOp::Delete,
                        other => {
                            return Err(StorageError::Decode {
                                expected: "push after-image content",
                                index: 0,
                                got: other.to_owned(),
                            });
                        }
                    };
                    self.write_dirty_head_unlocked(
                        &RowKey {
                            table: table_name.to_owned(),
                            document_id: document_id.to_owned(),
                        },
                        op,
                        commit_seq,
                        mutation_time as i64,
                        mutation_time,
                        local_inserts.contains(document_id),
                    )?;
                }
                self.driver.execute(
                    sql::replication::write_remote_cursor(),
                    vec![
                        text_value(record.identity_key.clone()),
                        text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}")),
                        Value::from_i64(commit_seq),
                        text_value(
                            std::str::from_utf8(&record.payload)
                                .map_err(|error| json_decode(&error.to_string()))?
                                .to_owned(),
                        ),
                        Value::from_i64(json_optional_i64(value, "nowMs")?.unwrap_or(0)),
                    ],
                )
            }
            OriginKind::Schedule => {
                let job = ScheduledJob {
                    job_id: json_str(value, "jobId")?.to_owned(),
                    kind: crate::types::ScheduledFunctionKind::parse(json_str(value, "kind")?)
                        .ok_or_else(|| json_decode("scheduled function kind"))?,
                    name: json_str(value, "name")?.to_owned(),
                    args: json_str(value, "args")?.to_owned(),
                    due_time: json_i64(value, "dueTime")?,
                    state: ScheduledState::decode(
                        json_str(value, "state")?,
                        json_optional_i64(value, "leaseUntil")?,
                    )
                    .ok_or_else(|| json_decode("scheduled state"))?,
                    created_time: json_i64(value, "createdTime")?,
                    updated_time: json_i64(value, "updatedTime")?,
                };
                self.schedule_write_unlocked(&job)
            }
            OriginKind::Upload => {
                let lease = UploadLease::decode(
                    json_str(value, "lease")?,
                    json_optional_str(value, "owner")?.map(str::to_owned),
                    json_optional_i64(value, "leaseUntil")?,
                )
                .ok_or_else(|| json_decode("upload lease"))?;
                self.upload_write_unlocked(&PendingUpload {
                    local_storage_id: json_str(value, "localStorageId")?.to_owned(),
                    sha256: json_str(value, "sha256")?.to_owned(),
                    size: json_i64(value, "size")?,
                    content_type: json_optional_str(value, "contentType")?.map(str::to_owned),
                    lease,
                    created_time: json_i64(value, "createdTime")?,
                    updated_time: json_i64(value, "updatedTime")?,
                })
            }
            OriginKind::Blob => self.materialize_blob_unlocked(record, value),
            OriginKind::Revision => self.materialize_revision_unlocked(record, value),
            OriginKind::CrdtEffect => Ok(()),
            OriginKind::IdMapping => {
                let convex_id = json_optional_str(value, "convexId")?.map(str::to_owned);
                let mapping = IdMappingContent::decode(json_str(value, "state")?, convex_id)
                    .ok_or_else(|| json_decode("id mapping state"))?;
                self.id_write_unlocked(&IdMapping {
                    table: json_str(value, "table")?.to_owned(),
                    local_id: json_str(value, "localId")?.to_owned(),
                    mapping,
                    created_time: json_i64(value, "createdTime")?,
                    updated_time: json_i64(value, "updatedTime")?,
                })
            }
            OriginKind::RemoteProjection => {
                let table_name = json_str(value, "table")?;
                let local_id = json_str(value, "localDocumentId")?;
                let server_id = json_str(value, "serverDocumentId")?;
                let definition = self.replicated_def(table_name)?;
                let table = self.runtime(table_name)?;
                let head = RowHead {
                    table: table_name.to_owned(),
                    local_document_id: local_id.to_owned(),
                    current_rev_id: json_str(value, "currentRevId")?.to_owned(),
                    server_document_id: server_id.to_owned(),
                    projection_hash: json_str(value, "projectionHash")?.to_owned(),
                    current_root_id: json_optional_str(value, "currentRootId")?.map(str::to_owned),
                    current_node_id: json_optional_str(value, "currentNodeId")?.map(str::to_owned),
                    server_base: json_optional_str(value, "serverBase")?.map(str::to_owned),
                    server_row: json_optional_str(value, "serverRow")?.map(str::to_owned),
                    logical_clock: json_f64(value, "logicalClock")?,
                    updated_time: json_i64(value, "updatedTime")?,
                };
                if self
                    .read_dirty_head_unlocked(table_name, local_id)?
                    .is_none()
                {
                    if let Some(row) = head.server_row.as_deref() {
                        let write =
                            remote_doc_encode(&definition, local_id, row, head.updated_time)?;
                        self.doc_write_unlocked(&write, &table, false)?;
                    }
                }
                self.remote_doc_write_unlocked(&head)
            }
            OriginKind::RemoteMembership => {
                let table_name = json_str(value, "table")?;
                let server_id = json_str(value, "serverDocumentId")?;
                self.replicated_def(table_name)?;
                if self
                    .remote_doc_id_read_unlocked(table_name, server_id)?
                    .is_none()
                {
                    return Err(StorageError::IncompatibleStore(format!(
                        "remote membership {table_name}:{server_id} has no carried projection"
                    )));
                }
                self.driver.execute(
                    sql::projections::write_membership(),
                    vec![
                        text_value(record.identity_key.clone()),
                        text_value(json_str(value, "subscription")?.to_owned()),
                        text_value(table_name.to_owned()),
                        text_value(server_id.to_owned()),
                        json_optional_str(value, "rangeLower")?
                            .map_or(Value::Null, |item| text_value(item.to_owned())),
                        json_optional_str(value, "rangeUpper")?
                            .map_or(Value::Null, |item| text_value(item.to_owned())),
                        json_optional_str(value, "rangeOrder")?
                            .map_or(Value::Null, |item| text_value(item.to_owned())),
                    ],
                )?;
                self.remote_subscription_state_cache_invalidate_unlocked(json_str(
                    value,
                    "subscription",
                )?);
                Ok(())
            }
            OriginKind::RemoteResult => self
                .result_write_unlocked(&ResultEntry {
                    key: json_str(value, "key")?.to_owned(),
                    function: json_str(value, "function")?.to_owned(),
                    args: json_str(value, "args")?.to_owned(),
                    schema_hash: json_str(value, "schemaHash")?.to_owned(),
                    module_hash: json_str(value, "moduleHash")?.to_owned(),
                    skeleton: decode_base64_field(value, "skeleton")?,
                    paths: decode_base64_field(value, "paths")?,
                    skeleton_hash: json_str(value, "skeletonHash")?.to_owned(),
                    clock: json_f64(value, "clock")?,
                })
                .map(|_| ()),
            OriginKind::RemoteCursor => {
                let subscription = json_str(value, "subscription")?;
                let expected = decode_base64_field(value, "stateHash")?;
                let actual = self.remote_subscription_state_hash_unlocked(subscription)?;
                if expected != actual {
                    return Err(StorageError::IncompatibleStore(format!(
                        "carried pull cursor for {subscription} does not match its projections and membership"
                    )));
                }
                let result_key = json_optional_str(value, "resultKey")?;
                let result_hash = json_optional_str(value, "resultHash")?;
                let result_projection_hash = json_optional_str(value, "resultProjectionHash")?;
                if result_key.is_some() != result_hash.is_some()
                    || result_key.is_some() != result_projection_hash.is_some()
                {
                    return Err(StorageError::IncompatibleStore(format!(
                        "carried pull cursor for {subscription} has an incomplete retained-result dependency"
                    )));
                }
                if let (Some(result_key), Some(expected), Some(expected_projection)) =
                    (result_key, result_hash, result_projection_hash)
                {
                    let result = self.result_read_unlocked(result_key)?.ok_or_else(|| {
                        StorageError::IncompatibleStore(format!(
                            "carried pull cursor for {subscription} is missing retained result {result_key}"
                        ))
                    })?;
                    let expected = base64::decode(expected).map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "carried pull cursor for {subscription} has an invalid retained-result hash: {error}"
                        ))
                    })?;
                    if expected != remote_result_content_hash(&result) {
                        return Err(StorageError::IncompatibleStore(format!(
                            "carried pull cursor for {subscription} does not match retained result {result_key}"
                        )));
                    }
                    let expected_projection = base64::decode(expected_projection)
                        .map_err(|error| {
                            StorageError::IncompatibleStore(format!(
                                "carried pull cursor for {subscription} has an invalid result projection hash: {error}"
                            ))
                        })?;
                    if expected_projection
                        != self.remote_result_projection_hash_unlocked(&result)?
                    {
                        return Err(StorageError::IncompatibleStore(format!(
                            "carried pull cursor for {subscription} does not match the retained result projections"
                        )));
                    }
                }
                self.driver.execute(
                    sql::replication::write_remote_cursor(),
                    vec![
                        text_value(record.identity_key.clone()),
                        text_value(remote_cursor_key_encode(subscription)),
                        Value::from_i64(0),
                        json_optional_str(value, "cursor")?
                            .map_or(Value::Null, |cursor| text_value(cursor.to_owned())),
                        Value::from_i64(json_i64(value, "updatedTime")?),
                    ],
                )
            }
            OriginKind::CandidatePolicy => Err(StorageError::IncompatibleStore(
                "candidate queue policy metadata reached materialization".to_owned(),
            )),
        }
    }

    pub(in crate::store) fn origin_payload_read_unlocked(
        &self,
        hash: &[u8],
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let bytes = self.driver.run_row(
            sql::bootstrap::READ_ORIGIN_PAYLOAD,
            vec![Value::Blob(hash.to_vec())],
            |row| blob_at(row, 0),
        )?;
        if bytes
            .as_ref()
            .is_some_and(|bytes| Sha256::digest(bytes).as_slice() != hash)
        {
            return Err(StorageError::IncompatibleStore(
                "originated payload checksum mismatch; the store was preserved".to_owned(),
            ));
        }
        Ok(bytes)
    }

    fn materialize_mutation_unlocked(
        &self,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let mutation_id = json_str(value, "mutationId")?;
        let name = json_str(value, "name")?;
        let args = json_str(value, "args")?;
        let status = json_str(value, "status")?;
        match status {
            "accepted" => self.driver.execute(
                sql::ledger::write_mutation(),
                vec![
                    text_value(record.identity_key.clone()),
                    text_value(mutation_id.to_owned()),
                    text_value(name.to_owned()),
                    text_value(args.to_owned()),
                    text_value(status.to_owned()),
                ],
            ),
            "committed" => {
                let commit_seq = json_i64(value, "commitSeq")?;
                self.commit_seq_note_unlocked(commit_seq);
                self.driver.execute(
                    sql::ledger::write_committed_mutation_ok(),
                    vec![
                        text_value(record.identity_key.clone()),
                        text_value(mutation_id.to_owned()),
                        text_value(name.to_owned()),
                        text_value(args.to_owned()),
                        text_value(status.to_owned()),
                        json_optional_str(value, "result")?
                            .map_or(Value::Null, |result| text_value(result.to_owned())),
                        Value::from_i64(commit_seq),
                    ],
                )
            }
            "failed" => self.driver.execute(
                sql::ledger::write_failed_mutation(),
                vec![
                    text_value(record.identity_key.clone()),
                    text_value(mutation_id.to_owned()),
                    text_value(name.to_owned()),
                    text_value(args.to_owned()),
                    text_value(status.to_owned()),
                    Value::Null,
                    json_optional_str(value, "error")?
                        .map_or(Value::Null, |error| text_value(error.to_owned())),
                    Value::Null,
                ],
            ),
            _ => Err(json_decode("mutation status")),
        }
    }

    fn materialize_blob_unlocked(
        &self,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let storage_id = json_str(value, "storageId")?;
        let bytes_hash = decode_base64_field(value, "bytesHash")?;
        let bytes = self
            .origin_payload_read_unlocked(&bytes_hash)?
            .ok_or_else(|| json_decode("blob payload"))?;
        self.driver.execute(
            sql::ledger::write_blob(),
            vec![
                text_value(record.identity_key.clone()),
                text_value(storage_id.to_owned()),
                Value::Blob(bytes),
            ],
        )?;
        self.file_meta_write_unlocked(&FileMetadata {
            storage_id: storage_id.to_owned(),
            sha256: json_str(value, "sha256")?.to_owned(),
            size: json_i64(value, "size")?,
            content_type: json_optional_str(value, "contentType")?.map(str::to_owned),
            source: json_optional_str(value, "source")?.map(str::to_owned),
            created_time: json_i64(value, "createdTime")?,
            updated_time: json_i64(value, "updatedTime")?,
        })
    }

    fn materialize_revision_unlocked(
        &self,
        _record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let snapshot_hash = decode_base64_field(value, "snapshotHash")?;
        let snapshot = self
            .origin_payload_read_unlocked(&snapshot_hash)?
            .ok_or_else(|| json_decode("revision snapshot payload"))?;
        let lifecycle = crate::types::RevLifecycle::decode(
            json_str(value, "lifecycle")?,
            json_optional_str(value, "parent")?.map(str::to_owned),
            json_optional_str(value, "serverRevId")?.map(str::to_owned),
            json_optional_str(value, "serverRootId")?.map(str::to_owned),
            json_optional_str(value, "serverNodeId")?.map(str::to_owned),
            json_optional_str(value, "baseRootId")?.map(str::to_owned),
            json_optional_str(value, "baseNodeId")?.map(str::to_owned),
        )
        .ok_or_else(|| json_decode("revision lifecycle"))?;
        self.rev_checkpoint_write_unlocked(
            &RevState {
                key: RevKey {
                    row: RowKey {
                        table: json_str(value, "table")?.to_owned(),
                        document_id: json_str(value, "id")?.to_owned(),
                    },
                    rev_id: json_str(value, "revId")?.to_owned(),
                },
                frontier: decode_base64_field(value, "frontier")?,
                snapshot,
                lifecycle,
                updated_time: json_i64(value, "updatedTime")?,
            },
            json_i64(value, "updatedTime")?,
        )
    }
}
