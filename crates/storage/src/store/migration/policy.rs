use std::collections::BTreeMap;

use super::target::Target;
use crate::keyspace::bootstrap::{DeleteState, PolicyState, CANDIDATE_QUEUE_POLICY_STATE_KEY};
use crate::keyspace::record::{Record, Values};
use crate::push::{Image, Push};
use crate::store::{
    json_decode, origin_hash, origin_key, push_decode, record_mutation, MigrationStep,
    OriginCursor, OriginKind, OriginRecord, StorageError, Txn, ORIGIN_FLAGS_NONE,
    ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED,
};
use crate::types::{Origin, OriginDisposition};

/// Where a candidate queue policy pass resumes: the originated record it reached, and how many of
/// that record's associations it already marked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct QueuePolicyCursor {
    pub origin: OriginCursor,
    pub association_offset: Option<usize>,
}

impl QueuePolicyCursor {
    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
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

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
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

/// A marker's kinds: a job a rejected mutation scheduled, and a row it inserted.
const SCHEDULE: &[u8] = b"schedule";
const LOCAL: &[u8] = b"local";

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
            Origin::Threshold(commit_seq).encode(),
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
            Origin::Marker.encode(),
        )
    }

    /// Takes out of the candidate what a marker names a rejected queue depends on: a scheduled
    /// job its mutation scheduled, or the id mapping of a row it inserted.
    fn queue_policy_forget(
        &self,
        generation: i64,
        identity: &str,
        marker: &[u8],
    ) -> Result<(), StorageError> {
        let mut reader = value::Reader::new(marker);
        let mut parts = Vec::new();
        while !reader.rest().is_empty() {
            parts.push(reader.text().map_err(crate::data::refused)?);
        }
        let bound = self.driver.generation();
        self.driver.generation_write(generation);
        let forgot = self.driver.keys(&mut |keys| match parts.as_slice() {
            [kind, id] if kind.as_bytes() == SCHEDULE => keys.schedule_delete(identity, id),
            [kind, table, id] if kind.as_bytes() == LOCAL => {
                keys.id_mapping_delete(identity, table, id)
            }
            _ => Ok(()),
        });
        self.driver.generation_write(bound);
        forgot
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

    fn queue_policy_phase_write(&self, phase: PolicyState) -> Result<(), StorageError> {
        self.atomic(|| {
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY,
                phase.bytes(),
            )?;
            self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_QUEUE_POLICY_CURSOR_KEY)
        })
    }

    /// One bounded step of the queue policy for the candidate `generation`, `done` once every
    /// queued mutation is classified: those `target` cannot accept are cut at the first
    /// incompatible one per identity, with what each depends on.
    pub(crate) fn queue_policy_step(
        &self,
        target: &Target,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        self.ensure_candidate(generation)?;
        let state = match self.bootstrap_read(CANDIDATE_QUEUE_POLICY_STATE_KEY)? {
            None => PolicyState::Collecting,
            Some(bytes) => PolicyState::decode(&bytes).ok_or_else(|| phase_invalid(&bytes))?,
        };
        let done = match state {
            PolicyState::Complete => true,
            PolicyState::Collecting => return self.queue_policy_collect_page(target, generation),
            PolicyState::Associate => self.queue_policy_association_page(generation)?,
            PolicyState::Apply => self.queue_policy_apply_page(generation)?,
            PolicyState::Cleanup => self.queue_policy_cleanup_page(generation)?,
        };
        Ok(MigrationStep { done, records: 0 })
    }

    /// One page of the queued pushes, each identity's first one `target` refuses recorded as its
    /// threshold; past the last page, the pass moves on to the association of what the cut
    /// pushes depend on, or completes when nothing is cut.
    fn queue_policy_collect_page(
        &self,
        target: &Target,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let cursor = self.queue_policy_cursor_read()?;
        let page = self.origin_page_read(generation, &cursor.origin, QUEUE_POLICY_PAGE_SIZE)?;
        let mut thresholds = BTreeMap::new();
        for record in &page {
            if record.kind != OriginKind::PushEnvelope as i64
                || record.flags & (ORIGIN_FLAG_QUARANTINED | ORIGIN_FLAG_DISCARDED) != 0
            {
                continue;
            }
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
            let mut push = envelope_decode(record)?;
            self.queued_read(generation, &record.identity_key, &mut push)?;
            if !target.admits(&push, &self.numbers())? {
                thresholds
                    .entry(record.identity_key.as_str())
                    .and_modify(|seq: &mut i64| *seq = (*seq).min(push.commit_seq))
                    .or_insert(push.commit_seq);
            }
        }
        let next = page.last().map(|record| OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        });
        self.atomic(|| {
            for (identity, commit_seq) in &thresholds {
                self.queue_policy_threshold_write(generation, identity, *commit_seq)?;
            }
            if let Some(next) = &next {
                self.queue_policy_cursor_write(next, None)?;
                return Ok(MigrationStep {
                    done: false,
                    records: page.len(),
                });
            }
            let complete = !self.driver.keys(&mut |keys| {
                keys.origin_kind_has(generation, OriginKind::CandidatePolicy as i64)
            })?;
            self.write_bootstrap(
                CANDIDATE_QUEUE_POLICY_STATE_KEY,
                if complete {
                    PolicyState::Complete
                } else {
                    PolicyState::Associate
                }
                .bytes(),
            )?;
            // The association pass reads the pushes from the first, as the apply pass does.
            self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_QUEUE_POLICY_CURSOR_KEY)?;
            Ok(MigrationStep {
                done: complete,
                records: 0,
            })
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
            self.queue_policy_phase_write(PolicyState::Apply)?;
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
            if envelope_decode(record)?.commit_seq >= threshold {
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
        let push = envelope_decode(record)?;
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
            for id in &push.local_schedules {
                write(&[SCHEDULE, id.as_bytes()])?;
            }
            for insert in &push.inserts {
                write(&[LOCAL, insert.table.as_bytes(), insert.local_id.as_bytes()])?;
            }
            let images = push.after_images.iter().map(|image| match image {
                Image::Value { table, row_id, .. } | Image::Deleted { table, row_id } => {
                    (table, row_id)
                }
            });
            let checkpoints = push
                .revision_checkpoints
                .iter()
                .map(|checkpoint| (&checkpoint.table, &checkpoint.row_id));
            for (table, id) in images.chain(checkpoints) {
                if id.starts_with("local:") {
                    write(&[LOCAL, table.as_bytes(), id.as_bytes()])?;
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
            self.queue_policy_phase_write(PolicyState::Cleanup)?;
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
                let selected = match Origin::decode(record.kind, &record.payload)? {
                    Origin::PushEnvelope(envelope) => {
                        let push = push_decode(record_mutation(record)?, &envelope)?;
                        let cut = push.commit_seq >= threshold;
                        // The cut push stays on the device as a rejected revision, so its call
                        // must not be replayed. A migration that fails leaves the push queued
                        // in the active generation, and `outbox().carry` appends it again.
                        if cut {
                            self.driver
                                .outbox_stage(crate::outbox::Frame::Settled(vec![
                                    push.mutation_id,
                                ]))?;
                        }
                        cut
                    }
                    Origin::Marker => {
                        self.queue_policy_forget(
                            generation,
                            &record.identity_key,
                            &record.record_key,
                        )?;
                        false
                    }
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
        let budget = lsm::STEP;
        let deleted = self.atomic(|| {
            self.driver.keys(&mut |keys| {
                keys.origin_delete_page(
                    generation,
                    Some(OriginKind::CandidatePolicy as i64),
                    budget,
                )
            })
        })?;
        if deleted != 0 {
            return Ok(false);
        }
        self.queue_policy_phase_write(PolicyState::Complete)?;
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
            == Some(DeleteState::Authorized.bytes())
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

/// The queued push a record holds.
fn envelope_decode(record: &OriginRecord) -> Result<Push, StorageError> {
    match Origin::decode(record.kind, &record.payload)? {
        Origin::PushEnvelope(envelope) => push_decode(record_mutation(record)?, &envelope),
        _ => Err(json_decode("push envelope")),
    }
}

#[cold]
#[inline(never)]
fn phase_invalid(bytes: &[u8]) -> StorageError {
    StorageError::IncompatibleStore(format!(
        "candidate queue policy phase is invalid: {}",
        String::from_utf8_lossy(bytes)
    ))
}
