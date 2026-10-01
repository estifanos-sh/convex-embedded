use crate::keyspace::record::{Record, Values};
use crate::store::{
    json_array_values, json_decode, json_i64, origin_hash, origin_key, OriginCursor, OriginKind,
    OriginRecord, StorageError, Txn, ORIGIN_FLAGS_NONE, ORIGIN_FLAG_DISCARDED,
    ORIGIN_FLAG_QUARANTINED,
};
use crate::types::{Origin, OriginDisposition};

/// Where a candidate queue policy pass resumes: the originated record it reached, and how many of
/// that record's associations it already marked.
#[cfg_attr(
    not(feature = "testkit"),
    expect(
        unreachable_pub,
        reason = "reached from tests/ through the testkit feature"
    )
)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueuePolicyCursor {
    pub origin: OriginCursor,
    pub association_offset: Option<usize>,
}

#[cfg_attr(
    not(feature = "testkit"),
    expect(
        unreachable_pub,
        reason = "reached from tests/ through the testkit feature"
    )
)]
impl QueuePolicyCursor {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = self.origin.encode();
        bytes.extend(
            Record::default()
                .opt_int(
                    self.association_offset
                        .map(|offset| i64::try_from(offset).unwrap_or(i64::MAX)),
                )
                .into_bytes(),
        );
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let origin = OriginCursor::read(&mut values)?;
        let association_offset = values
            .opt_int()?
            .map(|offset| usize::try_from(offset).map_err(|_| json_decode("associationOffset")))
            .transpose()?;
        values.end()?;
        Ok(Self {
            origin,
            association_offset,
        })
    }
}

pub(crate) const QUEUE_POLICY_PAGE_SIZE: usize = 256;
pub(crate) const QUEUE_POLICY_MAX_REQUEST_BYTES: usize = 256 * 1024;

/// Why a migration set one originated record aside, and whether its payload is discarded.
#[derive(Clone, Copy)]
pub(crate) struct Disposition<'a> {
    pub(crate) migration_id: &'a str,
    pub(crate) reason: &'a str,
    pub(crate) discard: bool,
}

impl Txn<'_> {
    pub(crate) fn migration_record_disposition_write(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
        disposition: Disposition<'_>,
    ) -> Result<(), StorageError> {
        let Disposition {
            migration_id,
            reason,
            discard,
        } = disposition;
        let record = self
            .origin_record_read(generation, identity_key, kind, record_key)?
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
        OriginKind::decode(kind)?;
        let payload = OriginDisposition {
            migration_id: migration_id.to_owned(),
            reason: reason.to_owned(),
            prior_payload: (!discard).then_some(record.payload),
            prior_payload_hash: record.payload_hash,
        }
        .encode();
        let payload_hash = origin_hash(identity_key, kind, record_key, flags, &payload);
        self.origin_record_write(
            generation,
            &OriginRecord {
                identity_key: identity_key.to_owned(),
                kind,
                record_key: record_key.to_vec(),
                flags,
                payload,
                payload_hash,
            },
        )
    }

    pub(crate) fn queue_policy_threshold_write(
        &self,
        generation: i64,
        identity: &str,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        let key = origin_key(&[b"threshold"]);
        let previous = self
            .origin_record_read(
                generation,
                identity,
                OriginKind::CandidatePolicy as i64,
                &key,
            )?
            .map(|record| threshold_decode(&record))
            .transpose()?;
        let commit_seq = previous.map_or(commit_seq, |previous| previous.min(commit_seq));
        self.origin_write_for_generation_identity(
            generation,
            identity,
            OriginKind::CandidatePolicy,
            &key,
            &Origin::Threshold(commit_seq).encode(),
        )
    }

    fn queue_policy_threshold_read(
        &self,
        generation: i64,
        identity: &str,
    ) -> Result<Option<i64>, StorageError> {
        self.origin_record_read(
            generation,
            identity,
            OriginKind::CandidatePolicy as i64,
            &origin_key(&[b"threshold"]),
        )?
        .map(|record| threshold_decode(&record))
        .transpose()
    }

    fn queue_policy_marker_write(
        &self,
        generation: i64,
        identity: &str,
        parts: &[&[u8]],
    ) -> Result<(), StorageError> {
        self.origin_write_for_generation_identity(
            generation,
            identity,
            OriginKind::CandidatePolicy,
            &origin_key(parts),
            &Origin::Marker.encode(),
        )
    }

    fn queue_policy_marker_has(
        &self,
        generation: i64,
        identity: &str,
        parts: &[&[u8]],
    ) -> Result<bool, StorageError> {
        Ok(self
            .origin_record_read(
                generation,
                identity,
                OriginKind::CandidatePolicy as i64,
                &origin_key(parts),
            )?
            .is_some())
    }

    pub(crate) fn queue_policy_cursor_read(&self) -> Result<QueuePolicyCursor, StorageError> {
        self.bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_QUEUE_POLICY_CURSOR_KEY)?
            .map(|bytes| QueuePolicyCursor::decode(&bytes))
            .transpose()
            .map(Option::unwrap_or_default)
    }

    pub(crate) fn queue_policy_cursor_write(
        &self,
        cursor: &OriginCursor,
        association_offset: Option<usize>,
    ) -> Result<(), StorageError> {
        self.write_bootstrap(
            crate::keyspace::bootstrap::CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
            &QueuePolicyCursor {
                origin: cursor.clone(),
                association_offset,
            }
            .encode(),
        )
    }

    fn queue_policy_phase_write(&self, phase: &str) -> Result<(), StorageError> {
        self.atomic(|| {
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY,
                phase.as_bytes(),
            )?;
            self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_QUEUE_POLICY_CURSOR_KEY)
        })
    }

    pub(crate) fn queue_policy_association_page(
        &self,
        generation: i64,
    ) -> Result<bool, StorageError> {
        let cursor = self.queue_policy_cursor_read()?;
        if let Some(offset) = cursor.association_offset {
            let record = self
                .origin_record_read(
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
            return self.queue_policy_association_record_write(generation, &record, offset);
        }
        let page = self.origin_page_read(generation, &cursor.origin, QUEUE_POLICY_PAGE_SIZE)?;
        let Some(next) = page.last().map(|record| OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        }) else {
            self.queue_policy_phase_write("apply")?;
            return Ok(false);
        };
        for record in page.iter().filter(|record| {
            record.flags == ORIGIN_FLAGS_NONE && record.kind == OriginKind::PushEnvelope as i64
        }) {
            let Some(threshold) =
                self.queue_policy_threshold_read(generation, &record.identity_key)?
            else {
                continue;
            };
            if json_i64(&envelope_decode(record)?, "commitSeq")? >= threshold {
                return self.queue_policy_association_record_write(generation, record, 0);
            }
        }
        self.atomic(|| self.queue_policy_cursor_write(&next, None))?;
        Ok(false)
    }

    fn queue_policy_association_record_write(
        &self,
        generation: i64,
        record: &OriginRecord,
        offset: usize,
    ) -> Result<bool, StorageError> {
        let value = envelope_decode(record)?;
        let origin = OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        };
        self.atomic(|| {
            let mut ordinal = 0_usize;
            let mut written = 0_usize;
            let mut write = |parts: &[&[u8]]| -> Result<(), StorageError> {
                if ordinal >= offset && written < QUEUE_POLICY_PAGE_SIZE {
                    self.queue_policy_marker_write(generation, &record.identity_key, parts)?;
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
            for field in ["afterImages", "merge", "revisionCheckpoints"] {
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
            self.queue_policy_cursor_write(&origin, (next < ordinal).then_some(next))
        })?;
        Ok(false)
    }

    pub(crate) fn queue_policy_apply_page(&self, generation: i64) -> Result<bool, StorageError> {
        let cursor = self.queue_policy_cursor_read()?;
        let page = self.origin_page_read(generation, &cursor.origin, QUEUE_POLICY_PAGE_SIZE)?;
        let Some(next) = page.last().map(|record| OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        }) else {
            self.queue_policy_phase_write("cleanup")?;
            return Ok(false);
        };
        self.atomic(|| {
            for record in page
                .iter()
                .filter(|record| record.flags == ORIGIN_FLAGS_NONE)
            {
                let Some(threshold) =
                    self.queue_policy_threshold_read(generation, &record.identity_key)?
                else {
                    continue;
                };
                let local = |id: &str| {
                    self.queue_policy_marker_has(
                        generation,
                        &record.identity_key,
                        &[b"local", id.as_bytes()],
                    )
                };
                let selected = match Origin::decode(record.kind, &record.payload)? {
                    Origin::PushEnvelope(envelope) => {
                        json_i64(&envelope_json(&envelope)?, "commitSeq")? >= threshold
                    }
                    Origin::MergeEffect { commit_seq } => commit_seq >= threshold,
                    Origin::Schedule(job) => self.queue_policy_marker_has(
                        generation,
                        &record.identity_key,
                        &[b"schedule", job.job_id.as_bytes()],
                    )?,
                    Origin::IdMapping(mapping) => local(&mapping.local_id)?,
                    Origin::LocalField { id, .. } => local(&id)?,
                    _ => false,
                };
                if selected {
                    self.migration_record_disposition_write(
                        generation,
                        &record.identity_key,
                        record.kind,
                        &record.record_key,
                        Disposition {
                            migration_id: "__embedded_queue_contract__",
                            reason:
                                "queued mutation depends on state rejected by the target contract",
                            discard: false,
                        },
                    )?;
                }
            }
            self.queue_policy_cursor_write(&next, None)
        })?;
        Ok(false)
    }

    pub(crate) fn queue_policy_cleanup_page(&self, generation: i64) -> Result<bool, StorageError> {
        let deleted = self.atomic(|| {
            self.driver.keys(&mut |keys| {
                keys.origin_delete_page(generation, Some(OriginKind::CandidatePolicy as i64), 256)
            })
        })?;
        if deleted != 0 {
            return Ok(false);
        }
        self.queue_policy_phase_write("complete")?;
        Ok(true)
    }

    pub(crate) fn ensure_candidate(&self, generation: i64) -> Result<(), StorageError> {
        let active_generation = self
            .bootstrap_i64_read(crate::keyspace::bootstrap::ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })?;
        if self
            .bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_DELETE_STATE_KEY)?
            .as_deref()
            == Some(b"authorized")
        {
            return Err(StorageError::Unsatisfiable(
                "candidate generation is authorized only for deletion".to_owned(),
            ));
        }
        if self.bootstrap_i64_read(crate::keyspace::bootstrap::CANDIDATE_GENERATION_KEY)?
            == Some(generation)
            && self.bootstrap_i64_read(crate::keyspace::bootstrap::CANDIDATE_SOURCE_KEY)?
                == Some(active_generation)
        {
            return Ok(());
        }
        Err(StorageError::Unsatisfiable(
            "candidate generation is not owned by the active generation".to_owned(),
        ))
    }

    pub(in crate::store) fn origin_record_read(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
    ) -> Result<Option<OriginRecord>, StorageError> {
        self.driver
            .keys(&mut |keys| keys.origin_read(generation, identity_key, kind, record_key))
    }
}

fn threshold_decode(record: &OriginRecord) -> Result<i64, StorageError> {
    match Origin::decode(record.kind, &record.payload)? {
        Origin::Threshold(commit_seq) => Ok(commit_seq),
        _ => Err(json_decode("candidate queue policy threshold")),
    }
}

fn envelope_json(envelope: &str) -> Result<serde_json::Value, StorageError> {
    serde_json::from_str(envelope).map_err(|error| json_decode(&error.to_string()))
}

/// The queued push a record holds, as the sync message it is.
fn envelope_decode(record: &OriginRecord) -> Result<serde_json::Value, StorageError> {
    match Origin::decode(record.kind, &record.payload)? {
        Origin::PushEnvelope(envelope) => envelope_json(&envelope),
        _ => Err(json_decode("push envelope")),
    }
}
