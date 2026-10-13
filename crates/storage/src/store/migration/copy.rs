use crate::keyspace::bootstrap::CopyState;
use crate::keyspace::record::{Record, Values};
use crate::keyspace::replicas::ReplicaRecord;
use crate::store::{
    origin_record_check, MigrationStep, OriginCursor, OriginRecord, StorageError, Txn,
    ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED,
};
use crate::types::{Origin, OriginKind};

/// Where the replica copy resumes: past the identity whose replica it copied last.
#[derive(Debug, Default)]
pub(in crate::store) struct ReplicaCursor {
    pub(in crate::store) identity_key: String,
}

impl ReplicaCursor {
    pub(in crate::store) fn encode(&self) -> Vec<u8> {
        Record::default().text(&self.identity_key).into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let cursor = Self {
            identity_key: values.text()?,
        };
        values.end()?;
        Ok(cursor)
    }
}

struct CandidateReplica {
    identity_key: String,
    replica: ReplicaRecord,
}

impl Txn<'_> {
    pub(crate) fn candidate_origin_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        match self.candidate_copy_state_read()? {
            Some(CopyState::Origins | CopyState::Complete) => {}
            _ => return self.candidate_replicas_copy_step(source_generation, candidate_generation),
        }
        if self.candidate_origin_copy_complete()? {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        let cursor = self.candidate_origin_copy_cursor_read()?;
        let page = self.origin_page_read(source_generation, &cursor, usize::MAX)?;
        if page.is_empty() {
            self.atomic(|| {
                self.write_bootstrap(
                    crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY,
                    CopyState::Complete.bytes(),
                )?;
                self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)
            })?;
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        }
        for record in &page {
            origin_record_check(record)?;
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
        let encoded = next.encode();
        let records = page.len();
        self.atomic(|| {
            for record in &page {
                self.origin_record_write(candidate_generation, record)?;
                self.candidate_blob_hold(candidate_generation, record)?;
            }
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY,
                &encoded,
            )
        })?;
        Ok(MigrationStep {
            done: false,
            records,
        })
    }

    /// Holds the bytes a copied file names for the candidate, in the commit that copies its
    /// record, so a delete in the source generation before activation never drops them.
    fn candidate_blob_hold(
        &self,
        candidate_generation: i64,
        record: &OriginRecord,
    ) -> Result<(), StorageError> {
        if record.kind != OriginKind::Blob as i64
            || record.flags & (ORIGIN_FLAG_QUARANTINED | ORIGIN_FLAG_DISCARDED) != 0
        {
            return Ok(());
        }
        let Origin::Blob { metadata, .. } = Origin::decode(record.kind, &record.payload)? else {
            return Ok(());
        };
        let sha256 = value::Hex::array::<32>(&metadata.sha256).ok_or_else(|| {
            StorageError::IncompatibleStore("a copied file names no digest".to_owned())
        })?;
        self.file_hold(
            candidate_generation,
            &record.identity_key,
            &metadata.storage_id,
            &sha256,
        )
    }

    fn candidate_copy_phase_advance(
        &self,
        phase: CopyState,
    ) -> Result<MigrationStep, StorageError> {
        self.atomic(|| {
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY,
                phase.bytes(),
            )?;
            self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)
        })?;
        Ok(MigrationStep {
            done: false,
            records: 0,
        })
    }

    /// The copy's state, or none before it starts; a value no state spells is refused.
    fn candidate_copy_state_read(&self) -> Result<Option<CopyState>, StorageError> {
        self.bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY)?
            .map(|bytes| {
                CopyState::decode(&bytes).ok_or_else(|| {
                    StorageError::IncompatibleStore(format!(
                        "candidate copy state is invalid: {}",
                        String::from_utf8_lossy(&bytes)
                    ))
                })
            })
            .transpose()
    }

    fn candidate_replicas_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let cursor = self.candidate_replica_cursor_read()?;
        let page = self.candidate_replicas_read(&cursor.identity_key)?;
        let Some(last) = page.last() else {
            return self.candidate_copy_phase_advance(CopyState::Origins);
        };
        let next = ReplicaCursor {
            identity_key: last.identity_key.clone(),
        };
        self.driver.generation_write(candidate_generation);
        let written = self.atomic(|| {
            for replica in &page {
                self.write_replica_for_identity(&replica.identity_key, replica.replica)?;
            }
            self.candidate_replica_cursor_write(&next)
        });
        self.driver.generation_write(source_generation);
        written?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    fn candidate_replica_cursor_read(&self) -> Result<ReplicaCursor, StorageError> {
        self.bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| {
                ReplicaCursor::decode(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate replica copy cursor is invalid: {error}"
                    ))
                })
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn candidate_replica_cursor_write(&self, cursor: &ReplicaCursor) -> Result<(), StorageError> {
        self.write_bootstrap(
            crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY,
            CopyState::Replicas.bytes(),
        )?;
        self.write_bootstrap(
            crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY,
            &cursor.encode(),
        )
    }

    fn candidate_replicas_read(
        &self,
        identity_key: &str,
    ) -> Result<Vec<CandidateReplica>, StorageError> {
        let budget = self.driver.step_bytes();
        Ok(self
            .driver
            .keys(&mut |keys| keys.replicas_after(identity_key, budget))?
            .into_iter()
            .map(|(identity_key, replica)| CandidateReplica {
                identity_key,
                replica,
            })
            .collect())
    }

    fn candidate_origin_copy_complete(&self) -> Result<bool, StorageError> {
        Ok(self.candidate_copy_state_read()? == Some(CopyState::Complete))
    }

    fn candidate_origin_copy_cursor_read(&self) -> Result<OriginCursor, StorageError> {
        Ok(self
            .bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| {
                OriginCursor::decode(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate copy cursor is corrupt: {error}"
                    ))
                })
            })
            .transpose()?
            .unwrap_or_default())
    }
}
