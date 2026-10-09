use crate::keyspace::bootstrap::{self, CleanupState};
use crate::keyspace::origin::Reference;
use crate::store::{origin_payload_references, MigrationStep, StorageError, Txn};

/// Where a payload sweep's marking stands: the origin key it reached and how many of that
/// record's references it has marked.
type Cursor = (Vec<u8>, usize);

struct OriginPayloadMarkPage {
    hashes: Vec<Vec<u8>>,
    cursor: Cursor,
    touched: usize,
}

impl Txn<'_> {
    fn origin_payload_mark_page_collect(
        records: Vec<Reference>,
        cursor: &Cursor,
    ) -> Result<OriginPayloadMarkPage, StorageError> {
        let mut hashes = Vec::with_capacity(512);
        let mut next = cursor.clone();
        let mut touched = 0;
        for record in records {
            let references = origin_payload_references(record.kind, record.flags, &record.payload)?;
            let start = if record.key == cursor.0 { cursor.1 } else { 0 };
            if start > references.len() {
                return Err(StorageError::IncompatibleStore(
                    "payload cleanup reference offset exceeds its origin record".to_owned(),
                ));
            }
            let take = (512 - hashes.len()).min(references.len() - start);
            hashes.extend_from_slice(&references[start..start + take]);
            touched += 1;
            next = if start + take == references.len() {
                (record.key, 0)
            } else {
                (record.key, start + take)
            };
            if hashes.len() == 512 || next.1 != 0 {
                break;
            }
        }
        Ok(OriginPayloadMarkPage {
            hashes,
            cursor: next,
            touched,
        })
    }

    pub(in crate::store) fn origin_payload_orphan_delete(&self) -> Result<(), StorageError> {
        self.origin_reachable_reset(false)?;
        let mut cursor: Cursor = (Vec::new(), 0);
        loop {
            let records = self.origin_payload_reference_page_read(&cursor)?;
            if records.is_empty() {
                break;
            }
            let page = Self::origin_payload_mark_page_collect(records, &cursor)?;
            self.origin_reachable_mark(&page.hashes)?;
            cursor = page.cursor;
        }
        let mut after = None;
        loop {
            let (_, resume) = self
                .driver
                .keys(&mut |keys| keys.origin_unreachable_delete(after.as_deref(), 512))?;
            if resume.is_none() {
                break;
            }
            after = resume;
        }
        self.origin_reachable_reset(false)
    }

    /// Forgets every mark, leaving the one that says a sweep began when `begun` is set.
    fn origin_reachable_reset(&self, begun: bool) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            keys.origin_reachable_clear();
            if begun {
                keys.origin_reachable_write(&[]);
            }
            Ok(())
        })
    }

    fn origin_reachable_mark(&self, hashes: &[Vec<u8>]) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            for hash in hashes {
                keys.origin_reachable_write(hash);
            }
            Ok(())
        })
    }

    pub(crate) fn origin_payload_cleanup_step(
        &self,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let Some(state) = self.origin_payload_cleanup_state_prepare(generation)? else {
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        };
        match CleanupState::decode(&state) {
            Some(CleanupState::Complete) => Ok(MigrationStep {
                done: true,
                records: 0,
            }),
            Some(CleanupState::Mark) => self.origin_payload_cleanup_mark_step(),
            Some(CleanupState::Delete) => self.origin_payload_cleanup_delete_step(),
            None => Err(StorageError::IncompatibleStore(
                "payload cleanup state is invalid".to_owned(),
            )),
        }
    }

    fn origin_payload_cleanup_state_prepare(
        &self,
        generation: i64,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let cleanup_generation =
            self.bootstrap_i64_read(crate::keyspace::bootstrap::PAYLOAD_CLEANUP_GENERATION_KEY)?;
        if let Some(active) = cleanup_generation {
            if active != generation {
                return Err(StorageError::Unsatisfiable(format!(
                    "payload cleanup for generation {active} must finish before generation {generation}"
                )));
            }
        }
        let state = self.bootstrap_read(crate::keyspace::bootstrap::PAYLOAD_CLEANUP_STATE_KEY)?;
        let has_sentinel = self
            .driver
            .keys(&mut |keys| keys.origin_reachable_has(&[]))?;
        if cleanup_generation.is_none() {
            self.atomic(|| {
                self.origin_reachable_reset(true)?;
                self.write_bootstrap(
                    crate::keyspace::bootstrap::PAYLOAD_CLEANUP_GENERATION_KEY,
                    &bootstrap::number(generation),
                )?;
                self.write_bootstrap(
                    crate::keyspace::bootstrap::PAYLOAD_CLEANUP_STATE_KEY,
                    CleanupState::Mark.bytes(),
                )?;
                self.write_bootstrap(
                    crate::keyspace::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY,
                    &bootstrap::cleanup_cursor(0, &[]),
                )
            })?;
            return Ok(None);
        }

        let state = state.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "payload cleanup generation has no state; the store was preserved".to_owned(),
            )
        })?;
        if CleanupState::decode(&state) == Some(CleanupState::Complete) {
            return Ok(Some(state));
        }
        if !has_sentinel {
            self.atomic(|| {
                self.origin_reachable_reset(true)?;
                self.write_bootstrap(
                    crate::keyspace::bootstrap::PAYLOAD_CLEANUP_STATE_KEY,
                    CleanupState::Mark.bytes(),
                )?;
                self.write_bootstrap(
                    crate::keyspace::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY,
                    &bootstrap::cleanup_cursor(0, &[]),
                )
            })?;
            return Ok(None);
        }
        Ok(Some(state))
    }

    fn origin_payload_cleanup_mark_step(&self) -> Result<MigrationStep, StorageError> {
        let cursor = self.origin_payload_cleanup_cursor_read()?;
        let records = self.origin_payload_reference_page_read(&cursor)?;
        if records.is_empty() {
            self.atomic(|| {
                self.write_bootstrap(
                    crate::keyspace::bootstrap::PAYLOAD_CLEANUP_STATE_KEY,
                    CleanupState::Delete.bytes(),
                )?;
                self.bootstrap_delete(crate::keyspace::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY)
            })?;
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        }
        let OriginPayloadMarkPage {
            hashes,
            cursor: (key, offset),
            touched,
        } = Self::origin_payload_mark_page_collect(records, &cursor)?;
        let encoded = bootstrap::cleanup_cursor(offset as u64, &key);
        self.atomic(|| {
            self.origin_reachable_mark(&hashes)?;
            self.write_bootstrap(
                crate::keyspace::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY,
                &encoded,
            )
        })?;
        Ok(MigrationStep {
            done: false,
            records: touched,
        })
    }

    fn origin_payload_cleanup_cursor_read(&self) -> Result<Cursor, StorageError> {
        let Some(bytes) =
            self.bootstrap_read(crate::keyspace::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY)?
        else {
            return Ok((Vec::new(), 0));
        };
        let (offset, key) = bytes.split_first_chunk::<8>().ok_or_else(|| {
            StorageError::IncompatibleStore("payload cleanup cursor is truncated".to_owned())
        })?;
        let offset = usize::try_from(u64::from_le_bytes(*offset)).map_err(|_| {
            StorageError::IncompatibleStore("payload cleanup cursor offset is invalid".to_owned())
        })?;
        Ok((key.to_vec(), offset))
    }

    fn origin_payload_reference_page_read(
        &self,
        cursor: &Cursor,
    ) -> Result<Vec<Reference>, StorageError> {
        self.driver
            .keys(&mut |keys| keys.origin_references(&cursor.0, cursor.1 != 0, 512))
    }

    /// Deletes the unreachable payloads among the next 512, resuming after the last payload the
    /// previous step read, so each step reads only its own slice.
    fn origin_payload_cleanup_delete_step(&self) -> Result<MigrationStep, StorageError> {
        let after = self.bootstrap_read(crate::keyspace::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY)?;
        let deleted = self.atomic(|| {
            let (deleted, resume) = self
                .driver
                .keys(&mut |keys| keys.origin_unreachable_delete(after.as_deref(), 512))?;
            if let Some(key) = &resume {
                self.write_bootstrap(crate::keyspace::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY, key)?;
            } else {
                self.write_bootstrap(
                    crate::keyspace::bootstrap::PAYLOAD_CLEANUP_STATE_KEY,
                    CleanupState::Complete.bytes(),
                )?;
                self.bootstrap_delete(crate::keyspace::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY)?;
            }
            Ok(deleted)
        })?;
        Ok(MigrationStep {
            done: false,
            records: deleted,
        })
    }
}
