use super::{
    blob_at, int_at, lock, origin_encode, origin_hash, origin_key, remote_result_content_hash, sql,
    text_at, text_value, CommitOptions, CommitResult, Digest, DocWrite, EmbeddedStore, FileStore,
    IdMapping, MutationCall, MutationStatus, OriginCursor, OriginKind, OriginPage, OriginRecord,
    PendingUpload, RemoteMember, ResultEntry, RevState, RowHead, ScheduledJob, Sha256,
    StorageError, Value, ORIGIN_FLAGS_NONE, READ_CAP,
};
#[cfg(any(test, feature = "testkit"))]
use super::{origin_payload_references, FxHashSet};

impl EmbeddedStore {
    /// Writes one originated semantic record in the caller's transaction.
    pub(super) fn origin_write_unlocked(
        &self,
        kind: OriginKind,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        self.origin_write_for_identity_unlocked(
            &self.identity_key.clone(),
            kind,
            record_key,
            payload,
        )
    }

    pub(super) fn origin_write_for_identity_unlocked(
        &self,
        identity_key: &str,
        kind: OriginKind,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        self.origin_write_for_generation_identity_unlocked(
            self.driver.generation(),
            identity_key,
            kind,
            record_key,
            payload,
        )
    }

    pub(super) fn origin_write_for_generation_identity_unlocked(
        &self,
        generation: i64,
        identity_key: &str,
        kind: OriginKind,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        let kind = kind as i64;
        let payload_hash = origin_hash(identity_key, kind, record_key, ORIGIN_FLAGS_NONE, payload);
        self.driver.execute(
            sql::bootstrap::WRITE_ORIGIN,
            vec![
                Value::from_i64(generation),
                text_value(identity_key.to_owned()),
                Value::from_i64(kind),
                Value::Blob(record_key.to_vec()),
                Value::from_i64(ORIGIN_FLAGS_NONE),
                Value::Blob(payload.to_vec()),
                Value::Blob(payload_hash),
            ],
        )
    }

    pub(super) fn origin_delete_unlocked(
        &self,
        kind: OriginKind,
        record_key: &[u8],
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::bootstrap::DELETE_ORIGIN,
            vec![
                Value::from_i64(self.driver.generation()),
                text_value(self.identity_key.clone()),
                Value::from_i64(kind as i64),
                Value::Blob(record_key.to_vec()),
            ],
        )
    }

    /// Bounded frozen-ledger read used by the dedicated migration runner.
    pub fn origin_page_read(
        &self,
        generation: i64,
        after: Option<&OriginCursor>,
        page_size: usize,
    ) -> Result<OriginPage, StorageError> {
        if page_size == 0 || page_size > READ_CAP {
            return Err(StorageError::Unsatisfiable(format!(
                "origin page size {page_size} outside 1..={READ_CAP}"
            )));
        }
        let after = after.cloned().unwrap_or_default();
        let mut records = Vec::with_capacity(page_size);
        let _guard = lock(&self.operation_lock);
        let params = vec![
            Value::from_i64(generation),
            text_value(after.identity_key.clone()),
            text_value(after.identity_key.clone()),
            Value::from_i64(after.kind),
            text_value(after.identity_key),
            Value::from_i64(after.kind),
            Value::Blob(after.record_key),
            Value::from_i64(page_size as i64),
        ];
        self.driver
            .run_rows(sql::bootstrap::READ_ORIGIN, params, |row| {
                records.push(OriginRecord {
                    identity_key: text_at(row, 0)?,
                    kind: int_at(row, 1)?,
                    record_key: blob_at(row, 2)?,
                    flags: int_at(row, 3)?,
                    payload: blob_at(row, 4)?,
                    payload_hash: blob_at(row, 5)?,
                });
                Ok(())
            })?;
        for record in &records {
            let expected = origin_hash(
                &record.identity_key,
                record.kind,
                &record.record_key,
                record.flags,
                &record.payload,
            );
            if record.payload_hash != expected {
                return Err(StorageError::IncompatibleStore(
                    "originated record checksum mismatch; the store was preserved".to_owned(),
                ));
            }
        }
        let cursor = records.last().map(|record| OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        });
        Ok(OriginPage { records, cursor })
    }

    pub(super) fn origin_json_write_unlocked(
        &self,
        kind: OriginKind,
        record_key: &[u8],
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let payload = origin_encode(kind, value)?;
        self.origin_write_unlocked(kind, record_key, &payload)
    }

    pub(super) fn origin_json_batch_write_unlocked(
        &self,
        records: &[(OriginKind, Vec<u8>, serde_json::Value)],
    ) -> Result<(), StorageError> {
        const CHUNK_SIZE: usize = 256;
        let generation = self.driver.generation();
        let identity_key = self.identity_key.clone();
        for chunk in records.chunks(CHUNK_SIZE) {
            let mut params = Vec::with_capacity(chunk.len() * 7);
            for (kind, record_key, value) in chunk {
                let payload = origin_encode(*kind, value)?;
                let payload_hash = origin_hash(
                    &identity_key,
                    *kind as i64,
                    record_key,
                    ORIGIN_FLAGS_NONE,
                    &payload,
                );
                params.extend([
                    Value::from_i64(generation),
                    text_value(identity_key.clone()),
                    Value::from_i64(*kind as i64),
                    Value::Blob(record_key.clone()),
                    Value::from_i64(ORIGIN_FLAGS_NONE),
                    Value::Blob(payload),
                    Value::Blob(payload_hash),
                ]);
            }
            self.driver
                .execute(&sql::bootstrap::write_origins(chunk.len()), params)?;
        }
        Ok(())
    }

    pub(super) fn origin_remote_projection_write_unlocked(
        &self,
        head: &RowHead,
    ) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::RemoteProjection,
            &origin_key(&[head.table.as_bytes(), head.local_document_id.as_bytes()]),
            &serde_json::json!({
                "table": head.table,
                "localDocumentId": head.local_document_id,
                "currentRevId": head.current_rev_id,
                "serverDocumentId": head.server_document_id,
                "projectionHash": head.projection_hash,
                "currentRootId": head.current_root_id,
                "currentNodeId": head.current_node_id,
                "serverBase": head.server_base,
                "serverRow": head.server_row,
                "logicalClock": head.logical_clock,
                "updatedTime": head.updated_time,
            }),
        )
    }

    pub(super) fn origin_remote_memberships_write_unlocked(
        &self,
        subscription: &str,
        members: &[RemoteMember],
    ) -> Result<(), StorageError> {
        const CHUNK_SIZE: usize = 256;
        let generation = self.driver.generation();
        let identity_key = self.identity_key.clone();
        let kind = OriginKind::RemoteMembership;
        for chunk in members.chunks(CHUNK_SIZE) {
            let mut params = Vec::with_capacity(chunk.len() * 7);
            for member in chunk {
                let record_key = origin_key(&[
                    subscription.as_bytes(),
                    member.table.as_bytes(),
                    member.server_document_id.as_bytes(),
                ]);
                let value = serde_json::json!({
                    "subscription": subscription,
                    "table": member.table,
                    "serverDocumentId": member.server_document_id,
                    "rangeLower": null,
                    "rangeUpper": null,
                    "rangeOrder": null,
                });
                let payload = origin_encode(kind, &value)?;
                let payload_hash = origin_hash(
                    &identity_key,
                    kind as i64,
                    &record_key,
                    ORIGIN_FLAGS_NONE,
                    &payload,
                );
                params.extend([
                    Value::from_i64(generation),
                    text_value(identity_key.clone()),
                    Value::from_i64(kind as i64),
                    Value::Blob(record_key),
                    Value::from_i64(ORIGIN_FLAGS_NONE),
                    Value::Blob(payload),
                    Value::Blob(payload_hash),
                ]);
            }
            self.driver
                .execute(&sql::bootstrap::write_origins(chunk.len()), params)?;
        }
        Ok(())
    }

    pub(super) fn origin_remote_result_write_unlocked(
        &self,
        entry: &ResultEntry,
    ) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::RemoteResult,
            entry.key.as_bytes(),
            &serde_json::json!({
                "key": entry.key,
                "function": entry.function,
                "args": entry.args,
                "schemaHash": entry.schema_hash,
                "moduleHash": entry.module_hash,
                "skeleton": base64::encode(&entry.skeleton),
                "paths": base64::encode(&entry.paths),
                "skeletonHash": entry.skeleton_hash,
                "clock": entry.clock,
            }),
        )
    }

    pub(super) fn origin_remote_cursor_write_unlocked(
        &self,
        subscription: &str,
        cursor: Option<&str>,
        result_key: Option<&str>,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let state_hash = self.remote_subscription_state_hash_unlocked(subscription)?;
        // A result received before its first cursor is only a cache entry. Its paths may describe
        // null skeleton positions and therefore need not have local projection rows yet. It cannot
        // authorize a carried projection state until a concrete cursor publishes both together.
        let result_key = cursor.and(result_key);
        let result_hash = result_key
            .map(|key| {
                self.result_read_unlocked(key)?
                    .as_ref()
                    .map(remote_result_content_hash)
                    .ok_or_else(|| {
                        StorageError::IncompatibleStore(format!(
                            "retained result {key} is missing; cursor was not written"
                        ))
                    })
            })
            .transpose()?;
        let result_projection_hash = result_key
            .map(|key| {
                let result = self.result_read_unlocked(key)?.ok_or_else(|| {
                    StorageError::IncompatibleStore(format!(
                        "retained result {key} is missing; cursor was not written"
                    ))
                })?;
                self.remote_result_projection_hash_unlocked(&result)
            })
            .transpose()?;
        self.origin_json_write_unlocked(
            OriginKind::RemoteCursor,
            subscription.as_bytes(),
            &serde_json::json!({
                "subscription": subscription,
                "cursor": cursor,
                "resultKey": result_key,
                "resultHash": result_hash.map(base64::encode),
                "resultProjectionHash": result_projection_hash.map(base64::encode),
                "stateHash": base64::encode(state_hash),
                "updatedTime": now_ms,
            }),
        )
    }

    pub(super) fn origin_device_document_write_unlocked(
        &self,
        write: &DocWrite,
    ) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::DeviceDocument,
            &origin_key(&[write.table.as_bytes(), write.id.as_bytes()]),
            &serde_json::json!({
                "table": write.table,
                "id": write.id,
                "data": write.data,
                "columns": write.cols.iter().map(|(name, value)| {
                    serde_json::json!([name, base64::encode(value.encode_key())])
                }).collect::<Vec<_>>(),
                "creationTime": write.creation_time,
            }),
        )
    }

    pub(super) fn origin_local_field_write_unlocked(
        &self,
        table: &str,
        id: &str,
        field: &str,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::LocalField,
            &origin_key(&[table.as_bytes(), id.as_bytes(), field.as_bytes()]),
            &serde_json::json!({
                "table": table,
                "id": id,
                "field": field,
                "value": value,
            }),
        )
    }

    pub(super) fn origin_id_mapping_write_unlocked(
        &self,
        mapping: &IdMapping,
    ) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::IdMapping,
            &origin_key(&[mapping.table.as_bytes(), mapping.local_id.as_bytes()]),
            &serde_json::json!({
                "table": mapping.table,
                "localId": mapping.local_id,
                "state": mapping.mapping.as_str(),
                "convexId": mapping.convex_id(),
                "createdTime": mapping.created_time,
                "updatedTime": mapping.updated_time,
            }),
        )
    }

    pub(super) fn origin_schedule_write_unlocked(
        &self,
        job: &ScheduledJob,
    ) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::Schedule,
            job.job_id.as_bytes(),
            &serde_json::json!({
                "jobId": job.job_id,
                "kind": job.kind.as_str(),
                "name": job.name,
                "args": job.args,
                "dueTime": job.due_time,
                "state": job.state.as_str(),
                "leaseUntil": job.state.lease_until(),
                "createdTime": job.created_time,
                "updatedTime": job.updated_time,
            }),
        )
    }

    pub(super) fn origin_upload_write_unlocked(
        &self,
        upload: &PendingUpload,
    ) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::Upload,
            upload.local_storage_id.as_bytes(),
            &serde_json::json!({
                "localStorageId": upload.local_storage_id,
                "sha256": upload.sha256,
                "size": upload.size,
                "contentType": upload.content_type,
                "lease": upload.lease.as_str(),
                "owner": upload.lease.owner(),
                "leaseUntil": upload.lease.lease_until(),
                "createdTime": upload.created_time,
                "updatedTime": upload.updated_time,
            }),
        )
    }

    pub(super) fn origin_revision_write_unlocked(
        &self,
        state: &RevState,
    ) -> Result<(), StorageError> {
        let snapshot_hash = self.origin_payload_write_unlocked(&state.snapshot)?;
        let archived = state.lifecycle.archived();
        self.origin_json_write_unlocked(
            OriginKind::Revision,
            &origin_key(&[
                state.key.row.table.as_bytes(),
                state.key.row.document_id.as_bytes(),
                state.key.rev_id.as_bytes(),
            ]),
            &serde_json::json!({
                "table": state.key.row.table,
                "id": state.key.row.document_id,
                "revId": state.key.rev_id,
                "frontier": base64::encode(&state.frontier),
                "snapshotHash": base64::encode(snapshot_hash),
                "lifecycle": state.lifecycle.as_str(),
                "parent": archived.map(|value| value.parent.as_str()),
                "serverRevId": archived.and_then(|value| value.server_rev_id.as_deref()),
                "serverRootId": archived.and_then(|value| value.server_root_id.as_deref()),
                "serverNodeId": archived.and_then(|value| value.server_node_id.as_deref()),
                "baseRootId": archived.and_then(|value| value.base_root_id.as_deref()),
                "baseNodeId": archived.and_then(|value| value.base_node_id.as_deref()),
                "updatedTime": state.updated_time,
            }),
        )
    }

    pub(super) fn origin_blob_write_unlocked(&self, input: &FileStore) -> Result<(), StorageError> {
        let bytes_hash = self.origin_payload_write_unlocked(&input.bytes)?;
        self.origin_json_write_unlocked(
            OriginKind::Blob,
            input.metadata.storage_id.as_bytes(),
            &serde_json::json!({
                "storageId": input.metadata.storage_id,
                "sha256": input.metadata.sha256,
                "size": input.metadata.size,
                "contentType": input.metadata.content_type,
                "source": input.metadata.source,
                "createdTime": input.metadata.created_time,
                "updatedTime": input.metadata.updated_time,
                "bytesHash": base64::encode(bytes_hash),
            }),
        )
    }

    pub(super) fn origin_mutation_write_unlocked(
        &self,
        call: &MutationCall,
        status: MutationStatus,
        result: Option<&str>,
        error: Option<&str>,
        commit_seq: Option<i64>,
    ) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::Mutation,
            call.mutation_id.as_bytes(),
            &serde_json::json!({
                "mutationId": call.mutation_id,
                "name": call.name,
                "args": call.args,
                "status": status.as_str(),
                "result": result,
                "error": error,
                "commitSeq": commit_seq,
            }),
        )
    }

    pub(super) fn origin_committed_mutation_write_unlocked(
        &self,
        options: &CommitOptions,
        result: &CommitResult,
    ) -> Result<(), StorageError> {
        let Some(mutation_id) = options.mutation_id() else {
            return Ok(());
        };
        let call = self.mutation_call_unlocked(mutation_id)?.ok_or_else(|| {
            StorageError::Unsatisfiable("committed mutation call missing".to_owned())
        })?;
        self.origin_mutation_write_unlocked(
            &call,
            MutationStatus::Committed,
            options.mutation_result(),
            None,
            Some(result.commit_seq),
        )
    }

    pub(super) fn origin_payload_write_unlocked(
        &self,
        bytes: &[u8],
    ) -> Result<Vec<u8>, StorageError> {
        let hash = Sha256::digest(bytes).to_vec();
        self.driver.execute(
            sql::bootstrap::WRITE_ORIGIN_PAYLOAD,
            vec![Value::Blob(hash.clone()), Value::Blob(bytes.to_vec())],
        )?;
        Ok(hash)
    }

    /// Counts immutable originated payloads for reachability-cleanup tests.
    #[cfg(any(test, feature = "testkit"))]
    pub fn origin_payload_count_debug_read(&self) -> Result<i64, StorageError> {
        let _guard = lock(&self.operation_lock);
        Ok(self
            .driver
            .run_row(
                "SELECT COUNT(*) FROM __embedded_origin_payload",
                Vec::new(),
                |row| int_at(row, 0),
            )?
            .unwrap_or(0))
    }

    /// Validates every content-addressed payload referenced by the active originated ledger and
    /// returns the number of distinct references.
    #[cfg(any(test, feature = "testkit"))]
    pub fn origin_payload_references_debug_validate(&self) -> Result<usize, StorageError> {
        let _guard = lock(&self.operation_lock);
        let generation = self.driver.generation();
        let mut cursor = OriginCursor::default();
        let mut references = FxHashSet::default();
        loop {
            let page = self.origin_page_read_unlocked(generation, &cursor, 512)?;
            if page.is_empty() {
                break;
            }
            for record in &page {
                for hash in origin_payload_references(record.kind, record.flags, &record.payload)? {
                    self.origin_payload_read_unlocked(&hash)?.ok_or_else(|| {
                        StorageError::IncompatibleStore(
                            "originated payload reference is missing".to_owned(),
                        )
                    })?;
                    references.insert(hash);
                }
            }
            cursor = page
                .last()
                .map_or_else(OriginCursor::default, |record| OriginCursor {
                    identity_key: record.identity_key.clone(),
                    kind: record.kind,
                    record_key: record.record_key.clone(),
                });
        }
        Ok(references.len())
    }

    /// Corrupts one immutable payload row without changing its content address.
    #[cfg(any(test, feature = "testkit"))]
    pub fn origin_payload_corrupt_debug_write(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            "UPDATE __embedded_origin_payload SET bytes = X'00' \
             WHERE rowid = (SELECT rowid FROM __embedded_origin_payload LIMIT 1)",
            Vec::new(),
        )
    }

    /// Replaces one originated payload while keeping its checksum internally consistent. This is
    /// intentionally testkit-only: candidate tests use it to prove cross-record dependency guards
    /// reject semantically inconsistent, individually valid records.
    #[cfg(any(test, feature = "testkit"))]
    pub fn origin_payload_debug_write(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let record = self
            .origin_record_read_unlocked(generation, identity_key, kind, record_key)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("originated record is missing".to_owned())
            })?;
        let payload_hash = origin_hash(identity_key, kind, record_key, record.flags, payload);
        self.driver.execute(
            "UPDATE __embedded_origin SET payload = ?, payload_hash = ? \
             WHERE generation = ? AND identity_key = ? AND kind = ? AND record_key = ?",
            vec![
                Value::Blob(payload.to_vec()),
                Value::Blob(payload_hash),
                Value::from_i64(generation),
                text_value(identity_key.to_owned()),
                Value::from_i64(kind),
                Value::Blob(record_key.to_vec()),
            ],
        )
    }
}
