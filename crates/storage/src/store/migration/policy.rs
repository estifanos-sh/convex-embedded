//! Queued-mutation policy phases and per-record disposition.
#![allow(clippy::wildcard_imports)]

use crate::store::*;

#[derive(Default)]
struct QueuePolicyCursor {
    origin: OriginCursor,
    /// Next derived association within `origin` to write. `None` means the origin itself is fully
    /// processed and the following page starts after it.
    association_offset: Option<usize>,
}

const QUEUE_POLICY_PAGE_SIZE: usize = 256;
const QUEUE_POLICY_MAX_REQUEST_BYTES: usize = 256 * 1024;

impl EmbeddedStore {
    #[allow(clippy::too_many_arguments)]
    pub fn migration_record_disposition_write(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
        migration_id: &str,
        reason: &str,
        discard: bool,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        self.transaction_unlocked(|| {
            self.migration_record_disposition_write_unlocked(
                generation,
                identity_key,
                kind,
                record_key,
                migration_id,
                reason,
                discard,
            )
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn migration_record_disposition_write_unlocked(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
        migration_id: &str,
        reason: &str,
        discard: bool,
    ) -> Result<(), StorageError> {
        let record = self
            .origin_record_read_unlocked(generation, identity_key, kind, record_key)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("originated record is missing".to_owned())
            })?;
        if record.flags != ORIGIN_FLAGS_NONE {
            return Err(StorageError::Unsatisfiable(
                "originated record already has a disposition".to_owned(),
            ));
        }
        let flags = if discard {
            ORIGIN_FLAG_DISCARDED
        } else {
            ORIGIN_FLAG_QUARANTINED
        };
        OriginKind::try_from(kind).map_err(|unknown| {
            StorageError::IncompatibleStore(format!("unknown originated record kind {unknown}"))
        })?;
        let payload = serde_json::to_vec(&serde_json::json!({
            "migrationId": migration_id,
            "reason": reason,
            "priorPayload": if discard {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(base64::encode(&record.payload))
            },
            "priorPayloadHash": base64::encode(&record.payload_hash),
        }))
        .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let payload_hash = origin_hash(identity_key, kind, record_key, flags, &payload);
        self.driver.execute(
            sql::bootstrap::WRITE_ORIGIN,
            vec![
                Value::from_i64(generation),
                text_value(identity_key.to_owned()),
                Value::from_i64(kind),
                Value::Blob(record_key.to_vec()),
                Value::from_i64(flags),
                Value::Blob(payload),
                Value::Blob(payload_hash),
            ],
        )
    }

    /// Advances one bounded page of the durable queued-mutation policy.
    ///
    /// JavaScript first contributes validator-derived causal thresholds in bounded pages, then
    /// marks collection complete. Storage persists those thresholds as temporary candidate origin
    /// records and advances association, disposition, and cleanup phases with a durable cursor.
    /// Every transaction writes at most 256 threshold or association records. Association fanout
    /// within one envelope has its own durable offset, so even an unusually large mutation cannot
    /// create an unbounded write transaction.
    pub fn migration_queue_policy_write(
        &self,
        generation: i64,
        policy_json: &str,
    ) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        if policy_json.len() > QUEUE_POLICY_MAX_REQUEST_BYTES {
            return Err(StorageError::Unsatisfiable(
                "candidate queue policy request exceeds the bounded input size".to_owned(),
            ));
        }
        let policy: serde_json::Value =
            serde_json::from_str(policy_json).map_err(|error| StorageError::Decode {
                expected: "candidate queue policy JSON",
                index: 0,
                got: error.to_string(),
            })?;
        let threshold_values = policy
            .get("thresholds")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| json_decode("candidate queue policy thresholds"))?;
        if threshold_values.len() > QUEUE_POLICY_PAGE_SIZE {
            return Err(StorageError::Unsatisfiable(format!(
                "candidate queue policy accepts at most {QUEUE_POLICY_PAGE_SIZE} thresholds per call"
            )));
        }
        let thresholds = threshold_values
            .iter()
            .map(|entry| {
                Ok((
                    json_str(entry, "identityKey")?.to_owned(),
                    json_i64(entry, "commitSeq")?,
                ))
            })
            .collect::<Result<BTreeMap<_, _>, StorageError>>()?;
        let collect_complete = policy
            .get("collectComplete")
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| json_decode("candidate queue policy collection state"))?;
        let collection_cursor = policy
            .get("cursor")
            .filter(|cursor| !cursor.is_null())
            .map(|cursor| -> Result<OriginCursor, StorageError> {
                Ok(OriginCursor {
                    identity_key: json_str(cursor, "identityKey")?.to_owned(),
                    kind: json_i64(cursor, "kind")?,
                    record_key: decode_base64_field(cursor, "recordKey")?,
                })
            })
            .transpose()?;
        let state = self
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY)?
            .and_then(|value| String::from_utf8(value).ok())
            .unwrap_or_else(|| "collecting".to_owned());
        if state == "complete" {
            return Ok(true);
        }
        if state == "collecting" {
            return self.transaction_unlocked(|| {
                for (identity, commit_seq) in &thresholds {
                    self.queue_policy_threshold_write_unlocked(generation, identity, *commit_seq)?;
                }
                if let Some(cursor) = &collection_cursor {
                    self.queue_policy_cursor_write_unlocked(cursor, None)?;
                }
                if !collect_complete {
                    return Ok(false);
                }
                let has_threshold = self.driver.run_row(
                    sql::bootstrap::HAS_ORIGIN_KIND,
                    vec![
                        Value::from_i64(generation),
                        Value::from_i64(OriginKind::CandidatePolicy as i64),
                    ],
                    |_| Ok(()),
                )?;
                let complete = has_threshold.is_none();
                self.write_bootstrap_unlocked(
                    sql::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY,
                    if complete { b"complete" } else { b"associate" },
                )?;
                Ok(complete)
            });
        }
        if !thresholds.is_empty() || collection_cursor.is_some() {
            return Err(StorageError::IncompatibleStore(
                "candidate queue policy received collection data after collection completed"
                    .to_owned(),
            ));
        }

        match state.as_str() {
            "associate" => self.queue_policy_association_page_unlocked(generation),
            "apply" => self.queue_policy_apply_page_unlocked(generation),
            "cleanup" => self.queue_policy_cleanup_page_unlocked(generation),
            other => Err(StorageError::IncompatibleStore(format!(
                "candidate queue policy phase is invalid: {other}"
            ))),
        }
    }

    /// Read the durable queue-policy phase and validator-collection cursor.
    pub fn migration_queue_policy_state_read(
        &self,
        generation: i64,
    ) -> Result<String, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        let state = self
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY)?
            .and_then(|value| String::from_utf8(value).ok())
            .unwrap_or_else(|| "collecting".to_owned());
        let cursor = self.queue_policy_cursor_read_unlocked()?;
        serde_json::to_string(&serde_json::json!({
            "done": state == "complete",
            "state": state,
            "cursor": (cursor.origin != OriginCursor::default())
                .then(|| origin_cursor_json(&cursor.origin)),
        }))
        .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
    }

    fn queue_policy_threshold_write_unlocked(
        &self,
        generation: i64,
        identity: &str,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        let key = origin_key(&[b"threshold"]);
        let previous = self
            .origin_record_read_unlocked(
                generation,
                identity,
                OriginKind::CandidatePolicy as i64,
                &key,
            )?
            .map(|record| -> Result<i64, StorageError> {
                let value: serde_json::Value = serde_json::from_slice(&record.payload)
                    .map_err(|error| json_decode(&error.to_string()))?;
                json_i64(&value, "commitSeq")
            })
            .transpose()?;
        let commit_seq = previous.map_or(commit_seq, |previous| previous.min(commit_seq));
        let payload = serde_json::to_vec(&serde_json::json!({ "commitSeq": commit_seq }))
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.origin_write_for_generation_identity_unlocked(
            generation,
            identity,
            OriginKind::CandidatePolicy,
            &key,
            &payload,
        )
    }

    fn queue_policy_threshold_read_unlocked(
        &self,
        generation: i64,
        identity: &str,
    ) -> Result<Option<i64>, StorageError> {
        self.origin_record_read_unlocked(
            generation,
            identity,
            OriginKind::CandidatePolicy as i64,
            &origin_key(&[b"threshold"]),
        )?
        .map(|record| {
            let value: serde_json::Value = serde_json::from_slice(&record.payload)
                .map_err(|error| json_decode(&error.to_string()))?;
            json_i64(&value, "commitSeq")
        })
        .transpose()
    }

    fn queue_policy_marker_write_unlocked(
        &self,
        generation: i64,
        identity: &str,
        parts: &[&[u8]],
    ) -> Result<(), StorageError> {
        self.origin_write_for_generation_identity_unlocked(
            generation,
            identity,
            OriginKind::CandidatePolicy,
            &origin_key(parts),
            b"{}",
        )
    }

    fn queue_policy_marker_has_unlocked(
        &self,
        generation: i64,
        identity: &str,
        parts: &[&[u8]],
    ) -> Result<bool, StorageError> {
        Ok(self
            .origin_record_read_unlocked(
                generation,
                identity,
                OriginKind::CandidatePolicy as i64,
                &origin_key(parts),
            )?
            .is_some())
    }

    fn queue_policy_cursor_read_unlocked(&self) -> Result<QueuePolicyCursor, StorageError> {
        self.bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_QUEUE_POLICY_CURSOR_KEY)?
            .map(|bytes| {
                let value: serde_json::Value = serde_json::from_slice(&bytes)
                    .map_err(|error| json_decode(&error.to_string()))?;
                let association_offset = value
                    .get("associationOffset")
                    .map(|offset| {
                        offset
                            .as_u64()
                            .and_then(|offset| usize::try_from(offset).ok())
                            .ok_or_else(|| json_decode("associationOffset"))
                    })
                    .transpose()?;
                Ok(QueuePolicyCursor {
                    origin: OriginCursor {
                        identity_key: json_str(&value, "identityKey")?.to_owned(),
                        kind: json_i64(&value, "kind")?,
                        record_key: decode_base64_field(&value, "recordKey")?,
                    },
                    association_offset,
                })
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn queue_policy_cursor_write_unlocked(
        &self,
        cursor: &OriginCursor,
        association_offset: Option<usize>,
    ) -> Result<(), StorageError> {
        let mut value = origin_cursor_json(cursor);
        if let Some(offset) = association_offset {
            value
                .as_object_mut()
                .expect("origin cursor JSON is an object")
                .insert("associationOffset".to_owned(), serde_json::json!(offset));
        }
        let encoded = serde_json::to_vec(&value)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_QUEUE_POLICY_CURSOR_KEY, &encoded)
    }

    fn queue_policy_phase_write_unlocked(&self, phase: &str) -> Result<(), StorageError> {
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(
                sql::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY,
                phase.as_bytes(),
            )?;
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(
                    sql::bootstrap::CANDIDATE_QUEUE_POLICY_CURSOR_KEY.to_owned(),
                )],
            )
        })
    }

    fn queue_policy_association_page_unlocked(
        &self,
        generation: i64,
    ) -> Result<bool, StorageError> {
        let cursor = self.queue_policy_cursor_read_unlocked()?;
        if let Some(offset) = cursor.association_offset {
            let record = self
                .origin_record_read_unlocked(
                    generation,
                    &cursor.origin.identity_key,
                    cursor.origin.kind,
                    &cursor.origin.record_key,
                )?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "candidate queue association record disappeared".to_owned(),
                    )
                })?;
            return self
                .queue_policy_association_record_write_unlocked(generation, &record, offset);
        }
        let page =
            self.origin_page_read_unlocked(generation, &cursor.origin, QUEUE_POLICY_PAGE_SIZE)?;
        let Some(next) = page.last().map(|record| OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        }) else {
            self.queue_policy_phase_write_unlocked("apply")?;
            return Ok(false);
        };
        for record in page.iter().filter(|record| {
            record.flags == ORIGIN_FLAGS_NONE && record.kind == OriginKind::PushEnvelope as i64
        }) {
            let Some(threshold) =
                self.queue_policy_threshold_read_unlocked(generation, &record.identity_key)?
            else {
                continue;
            };
            let value: serde_json::Value = serde_json::from_slice(&record.payload)
                .map_err(|error| json_decode(&error.to_string()))?;
            if json_i64(&value, "commitSeq")? >= threshold {
                return self.queue_policy_association_record_write_unlocked(generation, record, 0);
            }
        }
        self.transaction_unlocked(|| self.queue_policy_cursor_write_unlocked(&next, None))?;
        Ok(false)
    }

    fn queue_policy_association_record_write_unlocked(
        &self,
        generation: i64,
        record: &OriginRecord,
        offset: usize,
    ) -> Result<bool, StorageError> {
        let value: serde_json::Value = serde_json::from_slice(&record.payload)
            .map_err(|error| json_decode(&error.to_string()))?;
        let origin = OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        };
        self.transaction_unlocked(|| {
            let mut ordinal = 0_usize;
            let mut written = 0_usize;
            let mut write = |parts: &[&[u8]]| -> Result<(), StorageError> {
                if ordinal >= offset && written < QUEUE_POLICY_PAGE_SIZE {
                    self.queue_policy_marker_write_unlocked(
                        generation,
                        &record.identity_key,
                        parts,
                    )?;
                    written += 1;
                }
                ordinal = ordinal.saturating_add(1);
                Ok(())
            };
            for entry in json_array_values(&value, "localSchedules")? {
                let id = entry
                    .as_str()
                    .ok_or_else(|| json_decode("localSchedules"))?;
                write(&[b"schedule", id.as_bytes()])?;
            }
            for entry in json_array_values(&value, "localInserts")? {
                let id = entry.as_str().ok_or_else(|| json_decode("localInserts"))?;
                write(&[b"local", id.as_bytes()])?;
            }
            for field in ["afterImages", "crdt", "revisionCheckpoints"] {
                for item in json_array_values(&value, field)? {
                    if let (Some(table), Some(id)) = (
                        item.get("table").and_then(serde_json::Value::as_str),
                        item.get("rowId").and_then(serde_json::Value::as_str),
                    ) {
                        write(&[b"row", table.as_bytes(), id.as_bytes()])?;
                        if id.starts_with("local:") {
                            write(&[b"local", id.as_bytes()])?;
                        }
                    }
                }
            }
            if offset > ordinal {
                return Err(StorageError::IncompatibleStore(
                    "candidate queue association offset exceeds its envelope".to_owned(),
                ));
            }
            let next = offset.saturating_add(written);
            self.queue_policy_cursor_write_unlocked(&origin, (next < ordinal).then_some(next))
        })?;
        Ok(false)
    }

    fn queue_policy_apply_page_unlocked(&self, generation: i64) -> Result<bool, StorageError> {
        let cursor = self.queue_policy_cursor_read_unlocked()?;
        let page =
            self.origin_page_read_unlocked(generation, &cursor.origin, QUEUE_POLICY_PAGE_SIZE)?;
        let Some(next) = page.last().map(|record| OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        }) else {
            self.queue_policy_phase_write_unlocked("cleanup")?;
            return Ok(false);
        };
        self.transaction_unlocked(|| {
            for record in page
                .iter()
                .filter(|record| record.flags == ORIGIN_FLAGS_NONE)
            {
                let Some(threshold) =
                    self.queue_policy_threshold_read_unlocked(generation, &record.identity_key)?
                else {
                    continue;
                };
                let kind = OriginKind::try_from(record.kind).map_err(|unknown| {
                    StorageError::IncompatibleStore(format!(
                        "unknown originated record kind {unknown}"
                    ))
                })?;
                let value = || -> Result<serde_json::Value, StorageError> {
                    serde_json::from_slice(&record.payload)
                        .map_err(|error| json_decode(&error.to_string()))
                };
                let selected = match kind {
                    OriginKind::PushEnvelope | OriginKind::CrdtEffect => {
                        json_i64(&value()?, "commitSeq")? >= threshold
                    }
                    OriginKind::Schedule => {
                        let value = value()?;
                        self.queue_policy_marker_has_unlocked(
                            generation,
                            &record.identity_key,
                            &[b"schedule", json_str(&value, "jobId")?.as_bytes()],
                        )?
                    }
                    OriginKind::IdMapping | OriginKind::LocalField => {
                        let value = value()?;
                        let field = if kind == OriginKind::IdMapping {
                            "localId"
                        } else {
                            "id"
                        };
                        self.queue_policy_marker_has_unlocked(
                            generation,
                            &record.identity_key,
                            &[b"local", json_str(&value, field)?.as_bytes()],
                        )?
                    }
                    OriginKind::Revision => {
                        let value = value()?;
                        self.queue_policy_marker_has_unlocked(
                            generation,
                            &record.identity_key,
                            &[
                                b"row",
                                json_str(&value, "table")?.as_bytes(),
                                json_str(&value, "id")?.as_bytes(),
                            ],
                        )?
                    }
                    _ => false,
                };
                if selected {
                    self.migration_record_disposition_write_unlocked(
                        generation,
                        &record.identity_key,
                        record.kind,
                        &record.record_key,
                        "__embedded_queue_contract__",
                        "queued mutation depends on state rejected by the target contract",
                        false,
                    )?;
                }
            }
            self.queue_policy_cursor_write_unlocked(&next, None)
        })?;
        Ok(false)
    }

    fn queue_policy_cleanup_page_unlocked(&self, generation: i64) -> Result<bool, StorageError> {
        let deleted = self.transaction_unlocked(|| {
            self.driver.execute(
                sql::bootstrap::DELETE_ORIGIN_KIND_PAGE,
                vec![
                    Value::from_i64(generation),
                    Value::from_i64(OriginKind::CandidatePolicy as i64),
                ],
            )?;
            Ok(self.driver.changes())
        })?;
        if deleted != 0 {
            return Ok(false);
        }
        self.queue_policy_phase_write_unlocked("complete")?;
        Ok(true)
    }

    pub(super) fn ensure_candidate_unlocked(&self, generation: i64) -> Result<(), StorageError> {
        let active_generation = self
            .bootstrap_i64_read_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })?;
        if self
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_DELETE_STATE_KEY)?
            .as_deref()
            == Some(b"authorized")
        {
            return Err(StorageError::Unsatisfiable(
                "candidate generation is authorized only for deletion".to_owned(),
            ));
        }
        if self.bootstrap_i64_read_unlocked(sql::bootstrap::CANDIDATE_GENERATION_KEY)?
            == Some(generation)
            && self.bootstrap_i64_read_unlocked(sql::bootstrap::CANDIDATE_SOURCE_KEY)?
                == Some(active_generation)
        {
            return Ok(());
        }
        Err(StorageError::Unsatisfiable(
            "candidate generation is not owned by the active generation".to_owned(),
        ))
    }

    pub(in crate::store) fn origin_record_read_unlocked(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
    ) -> Result<Option<OriginRecord>, StorageError> {
        self.driver.run_row(
            sql::bootstrap::READ_ORIGIN_ONE,
            vec![
                Value::from_i64(generation),
                text_value(identity_key.to_owned()),
                Value::from_i64(kind),
                Value::Blob(record_key.to_vec()),
            ],
            |row| {
                Ok(OriginRecord {
                    identity_key: text_at(row, 0)?,
                    kind: int_at(row, 1)?,
                    record_key: blob_at(row, 2)?,
                    flags: int_at(row, 3)?,
                    payload: blob_at(row, 4)?,
                    payload_hash: blob_at(row, 5)?,
                })
            },
        )
    }
}
