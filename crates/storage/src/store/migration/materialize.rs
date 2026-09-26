use crate::keyspace::documents::{Doc, Stored};
use crate::sql;
use crate::store::{
    decode_base64_field, json_decode, json_f64, json_i64, json_optional_i64, json_optional_str,
    json_str, json_value, millis, origin_cursor_json, origin_decode, origin_disposition_decode,
    origin_hash, remote_cursor_key_encode, remote_result_content_hash, text_value, Arc, Digest,
    DocWrite, FieldAt, FileMetadata, FxHashSet, IdMapping, IdMappingContent, MigrationStep,
    OriginCursor, OriginKind, OriginRecord, PendingUpload, ResultEntry, RevKey, RevState,
    RowChangeOp, RowHead, RowKey, ScheduledJob, ScheduledState, Sha256, StorageError, StoreSchema,
    TableDef, TablePlacement, Txn, UploadLease, Value, IDENTITY_STATE_META, ORIGIN_FLAG_DISCARDED,
    ORIGIN_FLAG_QUARANTINED, REMOTE_PUSH_ENVELOPE_PREFIX,
};
use base64::Engine as _;

/// A page of a source generation's device documents: its table, identity, rows, and the codec
/// the generation wrote them under.
type DevicePage = (String, String, Vec<Stored>, crate::data::Data);

impl Txn<'_> {
    pub(crate) fn materialize_candidate_step(
        &self,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        match self
            .bootstrap_read(sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY)?
            .as_deref()
        {
            Some(b"complete") => {
                return Ok(MigrationStep {
                    done: true,
                    records: 0,
                })
            }
            Some(b"devices") => return self.materialize_devices_step(),
            _ => {}
        }
        let cursor = self
            .bootstrap_read(sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY)?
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
        let page = self.origin_page_read(generation, &cursor, 512)?;
        if page.is_empty() {
            self.atomic(|| {
                self.write_bootstrap(sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY, b"devices")?;
                self.driver.execute(
                    sql::bootstrap::DELETE_BOOTSTRAP,
                    vec![text_value(
                        sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY.to_owned(),
                    )],
                )
            })?;
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        }
        let Some(last) = page.last() else {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        };
        let next = OriginCursor {
            identity_key: last.identity_key.clone(),
            kind: last.kind,
            record_key: last.record_key.clone(),
        };
        let encoded = serde_json::to_vec(&origin_cursor_json(&next))
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        *self.store().candidate_seed_source.lock() = self.candidate_source_schema(generation)?;
        let written = self.atomic(|| {
            for record in &page {
                self.materialize_checked_origin_record(record)?;
            }
            self.write_bootstrap(sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY, b"running")?;
            self.write_bootstrap(sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY, &encoded)
        });
        *self.store().candidate_seed_source.lock() = None;
        written?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    fn candidate_source_schema(
        &self,
        generation: i64,
    ) -> Result<Option<Arc<StoreSchema>>, StorageError> {
        let Some(source) = self.bootstrap_i64_read(sql::bootstrap::CANDIDATE_SOURCE_KEY)? else {
            return Ok(None);
        };
        if source == generation {
            return Ok(None);
        }
        self.driver.generation_write(source);
        let schema = self.stored_schema_manifest();
        self.driver.generation_write(generation);
        Ok(schema?.map(Arc::new))
    }

    pub(in crate::store) fn candidate_seed_keep(
        &self,
        table: &TableDef,
        row_id: &str,
    ) -> Result<Vec<String>, StorageError> {
        if table.placement != TablePlacement::Replicated || table.merge_fields.is_empty() {
            return Ok(Vec::new());
        }
        let Some(source) = self.store().candidate_seed_source.lock().clone() else {
            return Ok(Vec::new());
        };
        let Some(source_table) = source.tables.iter().find(|def| def.name == table.name) else {
            return Ok(Vec::new());
        };
        let mut keep = Vec::new();
        for field in &table.merge_fields {
            let declared_plain = !source_table
                .merge_fields
                .iter()
                .any(|def| def.field == field.field)
                && !source_table
                    .local_fields
                    .iter()
                    .any(|def| def.field == field.field);
            if declared_plain
                && self
                    .merge_manifest_read(&FieldAt::new(&table.name, row_id, &field.field))?
                    .is_none()
            {
                keep.push(field.field.clone());
            }
        }
        Ok(keep)
    }

    pub(in crate::store) fn origin_page_read(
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
                text_value(&after.identity_key),
                text_value(&after.identity_key),
                Value::from_i64(after.kind),
                text_value(&after.identity_key),
                Value::from_i64(after.kind),
                Value::Blob(after.record_key.clone()),
                Value::from_i64(sql::page_limit(page_size)?),
            ],
            |row| {
                records.push(OriginRecord {
                    identity_key: row.text(0)?,
                    kind: row.int(1)?,
                    record_key: row.blob(2)?.to_vec(),
                    flags: row.int(3)?,
                    payload: row.blob(4)?.to_vec(),
                    payload_hash: row.blob(5)?.to_vec(),
                });
                Ok(())
            },
        )?;
        Ok(records)
    }

    fn materialize_checked_origin_record(&self, record: &OriginRecord) -> Result<(), StorageError> {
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
        let previous_identity = self.identity_key.read();
        self.identity_key.write(record.identity_key.clone());
        let materialized = self.materialize_origin_record(kind, record, &value);
        self.identity_key.write(previous_identity);
        materialized
    }

    fn materialize_origin_record(
        &self,
        kind: OriginKind,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        match kind {
            OriginKind::Identity => self.materialize_identity(record),
            OriginKind::LocalField => self.materialize_local_field(record, value),
            OriginKind::Mutation => self.materialize_mutation(record, value),
            OriginKind::PushEnvelope => self.materialize_push_envelope(record, value),
            OriginKind::Schedule => self.materialize_schedule(value),
            OriginKind::Upload => self.materialize_upload(value),
            OriginKind::Blob => self.materialize_blob(record, value),
            OriginKind::Revision => self.materialize_revision(record, value),
            OriginKind::MergeEffect => Ok(()),
            OriginKind::IdMapping => self.materialize_id_mapping(value),
            OriginKind::RemoteProjection => self.materialize_remote_projection(value),
            OriginKind::RemoteMembership => self.materialize_remote_membership(record, value),
            OriginKind::RemoteResult => self.materialize_remote_result(value),
            OriginKind::RemoteCursor => self.materialize_remote_cursor(record, value),
            OriginKind::CandidatePolicy => Err(StorageError::IncompatibleStore(
                "candidate queue policy metadata reached materialization".to_owned(),
            )),
        }
    }

    fn materialize_identity(&self, record: &OriginRecord) -> Result<(), StorageError> {
        let selector =
            std::str::from_utf8(&record.record_key).map_err(|error| StorageError::Decode {
                expected: "identity selector key",
                index: 0,
                got: error.to_string(),
            })?;
        self.write_meta_for_identity(
            selector,
            IDENTITY_STATE_META,
            std::str::from_utf8(&record.payload).map_err(|error| StorageError::Decode {
                expected: "identity state JSON",
                index: 0,
                got: error.to_string(),
            })?,
        )
    }

    /// Copies one page of the source generation's device documents into the candidate, table by
    /// table in name order; answers `done` once every device table is copied. A device row is
    /// kept once, in its generation's documents, so the source generation is its only copy.
    fn materialize_devices_step(&self) -> Result<MigrationStep, StorageError> {
        let generation = self.driver.generation();
        let source = self.devices_source(generation)?;
        let cursor = self
            .bootstrap_read(sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY)?
            .map(|bytes| DeviceCursor::decode(&bytes))
            .transpose()?;
        let Some((table, identity, rows, data)) =
            self.devices_page_read(source, cursor.as_ref())?
        else {
            self.atomic(|| {
                self.write_bootstrap(sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY, b"complete")?;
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
        };
        let records = rows.len();
        let entered = cursor
            .as_ref()
            .is_none_or(|cursor| cursor.table != table || cursor.identity != identity);
        let next = DeviceCursor {
            after: rows.last().map(|row| row.key.clone()),
            table: table.clone(),
            identity: identity.clone(),
        };
        self.atomic(|| {
            if source == generation && entered {
                self.driver.keys(|keys| {
                    keys.documents_unindex(generation, &table, &identity);
                    Ok(())
                })?;
            }
            let previous_identity = self.identity_key.read();
            self.identity_key.write(identity.clone());
            let written = rows
                .iter()
                .try_for_each(|row| self.materialize_device_row(&table, &data, row));
            self.identity_key.write(previous_identity);
            written?;
            self.write_bootstrap(
                sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY,
                &next.encode(),
            )
        })?;
        Ok(MigrationStep {
            done: false,
            records,
        })
    }

    /// The generation whose device documents materialization copies: the source's, or, once the
    /// setup ran and finalization reset the candidate, the candidate's own, which hold the
    /// setup's writes and are laid out again in place under the target.
    fn devices_source(&self, generation: i64) -> Result<i64, StorageError> {
        let setup_ran = self
            .bootstrap_read(sql::bootstrap::CANDIDATE_SETUP_STATE_KEY)?
            .as_deref()
            == Some(b"complete");
        let finalizing = self
            .bootstrap_read(sql::bootstrap::CANDIDATE_FINALIZE_STATE_KEY)?
            .as_deref()
            == Some(b"running");
        if setup_ran && finalizing {
            return Ok(generation);
        }
        self.bootstrap_i64_read(sql::bootstrap::CANDIDATE_SOURCE_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate has no source generation; the active store was preserved".to_owned(),
                )
            })
    }

    /// The next page of the source generation's device documents past `cursor`, with their table
    /// and identity; `None` once no device table has rows left.
    fn devices_page_read(
        &self,
        source: i64,
        cursor: Option<&DeviceCursor>,
    ) -> Result<Option<DevicePage>, StorageError> {
        let bound = self.driver.generation();
        self.driver.generation_write(source);
        let schema = self.stored_schema_manifest();
        self.driver.generation_write(bound);
        let schema = schema?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "the source generation has no stored schema manifest".to_owned(),
            )
        })?;
        let mut tables: Vec<&str> = schema
            .tables
            .iter()
            .filter(|table| table.placement == TablePlacement::Device)
            .map(|table| table.name.as_str())
            .collect();
        tables.sort_unstable();
        for table in tables {
            let after = match cursor {
                Some(cursor) if table < cursor.table.as_str() => continue,
                Some(cursor) if table == cursor.table => cursor.after.as_deref(),
                _ => None,
            };
            let page = self
                .driver
                .keys(|keys| keys.documents_rows(source, table, after, DEVICE_PAGE))?;
            if let Some((identity, rows)) = page {
                let def = schema.tables.iter().find(|def| def.name == table);
                let data = def.map(crate::data::Data::of).unwrap_or_default();
                return Ok(Some((table.to_owned(), identity, rows, data)));
            }
        }
        Ok(None)
    }

    /// Copies a source document, read under the codec of the generation that wrote it.
    fn materialize_device_row(
        &self,
        table_name: &str,
        source: &crate::data::Data,
        row: &Stored,
    ) -> Result<(), StorageError> {
        let table = self.store().runtime(table_name)?;
        if table.def.placement != TablePlacement::Device {
            return Err(StorageError::Unsatisfiable(format!(
                "a device document targets non-device table {table_name}"
            )));
        }
        let fields = source.decode(&row.doc.data)?;
        let columns = crate::data::Data::cols(&table.def, &fields)?;
        let entries = Doc {
            creation_time: row.doc.creation_time,
            data: Vec::new(),
            cols: table.key_cols(&columns),
        };
        self.doc_write(
            &DocWrite {
                table: table_name.to_owned(),
                id: row.id.clone(),
                data: crate::Value::Object(fields).encode(),
                cols: columns,
                creation_time: row.doc.creation_time,
            },
            &table,
            false,
        )?;
        // The partition's entries were dropped as materialization entered it, so the write,
        // which skips entries whose keys it leaves unchanged, may not have written them.
        self.documents(&table, |documents| {
            documents.index(&row.id, &entries);
            Ok(())
        })
    }

    fn materialize_local_field(
        &self,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let table_name = json_str(value, "table")?;
        let field = json_str(value, "field")?;
        let table = self.store().tables.lock().get(table_name).cloned();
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
            sql::merge_state::WRITE_LOCAL_FIELD,
            vec![
                text_value(&record.identity_key),
                text_value(table_name),
                text_value(json_str(value, "id")?.to_owned()),
                text_value(field),
                text_value(
                    serde_json::to_string(json_value(value, "value")?)
                        .map_err(|error| json_decode(&error.to_string()))?,
                ),
                Value::from_f64(0.0),
            ],
        )
    }

    fn materialize_push_envelope(
        &self,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let commit_seq = json_i64(value, "commitSeq")?;
        self.commit_seq_note(commit_seq);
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
            let Some(table) = self.store().tables.lock().get(table_name).cloned() else {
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
                    let Ok(cols) = crate::field::extract_cols(&table.def, object) else {
                        continue;
                    };
                    let doc_write = DocWrite {
                        table: table_name.to_owned(),
                        id: document_id.to_owned(),
                        data: crate::json::decode(data.clone())?.encode(),
                        cols,
                        creation_time: after_image
                            .get("creationTime")
                            .and_then(serde_json::Value::as_f64)
                            .unwrap_or(0.0),
                    };
                    self.doc_write(&doc_write, &table, false)?;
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
            self.write_dirty_head(
                &RowKey {
                    table: table_name.to_owned(),
                    document_id: document_id.to_owned(),
                },
                op,
                commit_seq,
                millis(mutation_time),
                mutation_time,
                local_inserts.contains(document_id),
            )?;
        }
        self.driver.execute(
            sql::replication::WRITE_REMOTE_CURSOR,
            vec![
                text_value(&record.identity_key),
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

    fn materialize_schedule(&self, value: &serde_json::Value) -> Result<(), StorageError> {
        let job = ScheduledJob {
            job_id: json_str(value, "jobId")?.to_owned(),
            kind: crate::types::ScheduledFunctionKind::decode(json_str(value, "kind")?)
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
        self.schedule_write(&job)
    }

    fn materialize_upload(&self, value: &serde_json::Value) -> Result<(), StorageError> {
        let lease = UploadLease::decode(
            json_str(value, "lease")?,
            json_optional_str(value, "owner")?.map(str::to_owned),
            json_optional_i64(value, "leaseUntil")?,
        )
        .ok_or_else(|| json_decode("upload lease"))?;
        self.upload_write(&PendingUpload {
            local_storage_id: json_str(value, "localStorageId")?.to_owned(),
            sha256: json_str(value, "sha256")?.to_owned(),
            size: json_i64(value, "size")?,
            content_type: json_optional_str(value, "contentType")?.map(str::to_owned),
            lease,
            created_time: json_i64(value, "createdTime")?,
            updated_time: json_i64(value, "updatedTime")?,
        })
    }

    fn materialize_id_mapping(&self, value: &serde_json::Value) -> Result<(), StorageError> {
        let convex_id = json_optional_str(value, "convexId")?.map(str::to_owned);
        let mapping = IdMappingContent::decode(json_str(value, "state")?, convex_id)
            .ok_or_else(|| json_decode("id mapping state"))?;
        self.id_write(&IdMapping {
            table: json_str(value, "table")?.to_owned(),
            local_id: json_str(value, "localId")?.to_owned(),
            mapping,
            created_time: json_i64(value, "createdTime")?,
            updated_time: json_i64(value, "updatedTime")?,
        })
    }

    fn materialize_remote_projection(&self, value: &serde_json::Value) -> Result<(), StorageError> {
        let table_name = json_str(value, "table")?;
        let local_id = json_str(value, "localDocumentId")?;
        let server_id = json_str(value, "serverDocumentId")?;
        let definition = self.store().replicated_def(table_name)?;
        let table = self.store().runtime(table_name)?;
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
        if self.read_dirty_head(table_name, local_id)?.is_none() {
            if let Some(row) = head.server_row.as_deref() {
                let write = DocWrite::decode(&definition, local_id, row, head.updated_time)?;
                self.doc_write(&write, &table, false)?;
            }
        }
        let previous = self.remote_doc_read(table_name, local_id)?;
        self.remote_doc_write(&head, previous.as_ref())
    }

    fn materialize_remote_membership(
        &self,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let table_name = json_str(value, "table")?;
        let server_id = json_str(value, "serverDocumentId")?;
        self.store().replicated_def(table_name)?;
        if self.remote_doc_id_read(table_name, server_id)?.is_none() {
            return Err(StorageError::IncompatibleStore(format!(
                "remote membership {table_name}:{server_id} has no carried projection"
            )));
        }
        self.driver.execute(
            sql::projections::WRITE_MEMBERSHIP,
            vec![
                text_value(&record.identity_key),
                text_value(json_str(value, "subscription")?.to_owned()),
                text_value(table_name),
                text_value(server_id),
                json_optional_str(value, "rangeLower")?.map_or(Value::Null, text_value),
                json_optional_str(value, "rangeUpper")?.map_or(Value::Null, text_value),
                json_optional_str(value, "rangeOrder")?.map_or(Value::Null, text_value),
            ],
        )?;
        self.remote_subscription_state_cache_invalidate(json_str(value, "subscription")?);
        Ok(())
    }

    fn materialize_remote_result(&self, value: &serde_json::Value) -> Result<(), StorageError> {
        self.result_write(&ResultEntry {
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
        .map(|_| ())
    }

    fn materialize_remote_cursor(
        &self,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let subscription = json_str(value, "subscription")?;
        let expected = decode_base64_field(value, "stateHash")?;
        let actual = self.remote_subscription_state_hash(subscription)?;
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
            let result = self.result_read(result_key)?.ok_or_else(|| {
                StorageError::IncompatibleStore(format!(
                    "carried pull cursor for {subscription} is missing retained result {result_key}"
                ))
            })?;
            let expected = base64::engine::general_purpose::STANDARD.decode(expected).map_err(|error| {
                StorageError::IncompatibleStore(format!(
                    "carried pull cursor for {subscription} has an invalid retained-result hash: {error}"
                ))
            })?;
            if expected != remote_result_content_hash(&result) {
                return Err(StorageError::IncompatibleStore(format!(
                    "carried pull cursor for {subscription} does not match retained result {result_key}"
                )));
            }
            let expected_projection = base64::engine::general_purpose::STANDARD.decode(expected_projection)
                .map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "carried pull cursor for {subscription} has an invalid result projection hash: {error}"
                    ))
                })?;
            if expected_projection != self.remote_result_projection_hash(&result)? {
                return Err(StorageError::IncompatibleStore(format!(
                    "carried pull cursor for {subscription} does not match the retained result projections"
                )));
            }
        }
        self.driver.execute(
            sql::replication::WRITE_REMOTE_CURSOR,
            vec![
                text_value(&record.identity_key),
                text_value(remote_cursor_key_encode(subscription)),
                Value::from_i64(0),
                json_optional_str(value, "cursor")?.map_or(Value::Null, text_value),
                Value::from_i64(json_i64(value, "updatedTime")?),
            ],
        )
    }

    pub(in crate::store) fn origin_payload_read(
        &self,
        hash: &[u8],
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let bytes = self.driver.run_row(
            sql::bootstrap::READ_ORIGIN_PAYLOAD,
            vec![Value::Blob(hash.to_vec())],
            |row| Ok(row.blob(0)?.to_vec()),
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

    fn materialize_mutation(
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
                sql::ledger::WRITE_MUTATION,
                vec![
                    text_value(&record.identity_key),
                    text_value(mutation_id),
                    text_value(name),
                    text_value(args),
                    text_value(status),
                ],
            ),
            "committed" => {
                let commit_seq = json_i64(value, "commitSeq")?;
                self.commit_seq_note(commit_seq);
                self.driver.execute(
                    sql::ledger::WRITE_COMMITTED_MUTATION_OK,
                    vec![
                        text_value(&record.identity_key),
                        text_value(mutation_id),
                        text_value(name),
                        text_value(args),
                        text_value(status),
                        json_optional_str(value, "result")?.map_or(Value::Null, text_value),
                        Value::from_i64(commit_seq),
                    ],
                )
            }
            "failed" => self.driver.execute(
                sql::ledger::WRITE_FAILED_MUTATION,
                vec![
                    text_value(&record.identity_key),
                    text_value(mutation_id),
                    text_value(name),
                    text_value(args),
                    text_value(status),
                    Value::Null,
                    json_optional_str(value, "error")?.map_or(Value::Null, text_value),
                    Value::Null,
                ],
            ),
            _ => Err(json_decode("mutation status")),
        }
    }

    fn materialize_blob(
        &self,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let storage_id = json_str(value, "storageId")?;
        let bytes_hash = decode_base64_field(value, "bytesHash")?;
        let bytes = self
            .origin_payload_read(&bytes_hash)?
            .ok_or_else(|| json_decode("blob payload"))?;
        self.driver.execute(
            sql::ledger::WRITE_BLOB,
            vec![
                text_value(&record.identity_key),
                text_value(storage_id),
                Value::Blob(bytes),
            ],
        )?;
        self.file_meta_write(&FileMetadata {
            storage_id: storage_id.to_owned(),
            sha256: json_str(value, "sha256")?.to_owned(),
            size: json_i64(value, "size")?,
            content_type: json_optional_str(value, "contentType")?.map(str::to_owned),
            source: json_optional_str(value, "source")?.map(str::to_owned),
            created_time: json_i64(value, "createdTime")?,
            updated_time: json_i64(value, "updatedTime")?,
        })
    }

    fn materialize_revision(
        &self,
        _record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let snapshot_hash = decode_base64_field(value, "snapshotHash")?;
        let snapshot = self
            .origin_payload_read(&snapshot_hash)?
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
        self.rev_checkpoint_write(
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

/// Device documents a materialization copies per step.
const DEVICE_PAGE: usize = 512;

/// Where the device copy resumes: the table and identity partition it is in, and the key of the
/// last document it copied there.
struct DeviceCursor {
    table: String,
    identity: String,
    after: Option<Vec<u8>>,
}

impl DeviceCursor {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for field in [self.table.as_bytes(), self.identity.as_bytes()] {
            out.extend_from_slice(&u32::try_from(field.len()).unwrap_or(u32::MAX).to_le_bytes());
            out.extend_from_slice(field);
        }
        if let Some(after) = &self.after {
            out.extend_from_slice(after);
        }
        out
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let corrupt = || {
            StorageError::IncompatibleStore("candidate device copy cursor is corrupt".to_owned())
        };
        let mut rest = bytes;
        let mut text = || -> Result<String, StorageError> {
            let size = rest
                .get(..4)
                .and_then(|size| size.try_into().ok())
                .map(u32::from_le_bytes)
                .ok_or_else(corrupt)? as usize;
            let field = rest.get(4..4 + size).ok_or_else(corrupt)?;
            let field = String::from_utf8(field.to_vec()).map_err(|_| corrupt())?;
            rest = &rest[4 + size..];
            Ok(field)
        };
        let table = text()?;
        let identity = text()?;
        Ok(Self {
            table,
            identity,
            after: (!rest.is_empty()).then(|| rest.to_vec()),
        })
    }
}
