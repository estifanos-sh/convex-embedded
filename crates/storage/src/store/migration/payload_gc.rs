//! Mark-and-sweep collection of immutable origin payloads no longer referenced by any generation.
#![allow(clippy::wildcard_imports)]

use crate::store::*;

struct OriginPayloadReference {
    row_id: i64,
    kind: i64,
    flags: i64,
    payload: Vec<u8>,
}

struct OriginPayloadMarkPage {
    hashes: Vec<Vec<u8>>,
    cursor: (i64, usize),
    touched: usize,
}

impl EmbeddedStore {
    /// Mark or delete one bounded unit of immutable-payload cleanup. Reachability lives in a temp
    /// table for speed; a sentinel proves it belongs to this connection. After a process restart
    /// the missing sentinel durably rewinds marking before any delete can run.
    pub(super) fn origin_payload_cleanup_step_unlocked(
        &self,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let Some(state) = self.origin_payload_cleanup_state_prepare_unlocked(generation)? else {
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        };
        match state.as_slice() {
            b"complete" => Ok(MigrationStep {
                done: true,
                records: 0,
            }),
            b"mark" => self.origin_payload_cleanup_mark_step_unlocked(),
            b"delete" => self.origin_payload_cleanup_delete_step_unlocked(),
            _ => Err(StorageError::IncompatibleStore(
                "payload cleanup state is invalid".to_owned(),
            )),
        }
    }

    fn origin_payload_cleanup_state_prepare_unlocked(
        &self,
        generation: i64,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver
            .execute(sql::bootstrap::CREATE_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
        let cleanup_generation =
            self.bootstrap_i64_read_unlocked(sql::bootstrap::PAYLOAD_CLEANUP_GENERATION_KEY)?;
        if let Some(active) = cleanup_generation {
            if active != generation {
                return Err(StorageError::Unsatisfiable(format!(
                    "payload cleanup for generation {active} must finish before generation {generation}"
                )));
            }
        }
        let state = self.bootstrap_read_unlocked(sql::bootstrap::PAYLOAD_CLEANUP_STATE_KEY)?;
        let has_sentinel = self
            .driver
            .run_row(
                sql::bootstrap::HAS_ORIGIN_PAYLOAD_REACHABLE_SENTINEL,
                Vec::new(),
                |_| Ok(()),
            )?
            .is_some();
        if cleanup_generation.is_none() {
            self.transaction_unlocked(|| {
                self.driver
                    .execute(sql::bootstrap::CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
                self.driver.execute(
                    sql::bootstrap::WRITE_ORIGIN_PAYLOAD_REACHABLE_SENTINEL,
                    Vec::new(),
                )?;
                self.write_bootstrap_unlocked(
                    sql::bootstrap::PAYLOAD_CLEANUP_GENERATION_KEY,
                    generation.to_string().as_bytes(),
                )?;
                self.write_bootstrap_unlocked(sql::bootstrap::PAYLOAD_CLEANUP_STATE_KEY, b"mark")?;
                self.write_bootstrap_unlocked(
                    sql::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY,
                    br#"{"rowId":0,"offset":0}"#,
                )
            })?;
            return Ok(None);
        }

        let state = state.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "payload cleanup generation has no state; the store was preserved".to_owned(),
            )
        })?;
        if state.as_slice() == b"complete" {
            return Ok(Some(state));
        }
        if !has_sentinel {
            self.transaction_unlocked(|| {
                self.driver
                    .execute(sql::bootstrap::CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
                self.driver.execute(
                    sql::bootstrap::WRITE_ORIGIN_PAYLOAD_REACHABLE_SENTINEL,
                    Vec::new(),
                )?;
                self.write_bootstrap_unlocked(sql::bootstrap::PAYLOAD_CLEANUP_STATE_KEY, b"mark")?;
                self.write_bootstrap_unlocked(
                    sql::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY,
                    br#"{"rowId":0,"offset":0}"#,
                )
            })?;
            return Ok(None);
        }
        Ok(Some(state))
    }

    fn origin_payload_cleanup_mark_step_unlocked(&self) -> Result<MigrationStep, StorageError> {
        let cursor = self.origin_payload_cleanup_cursor_read_unlocked()?;
        let records = self.origin_payload_reference_page_read_unlocked(cursor)?;
        if records.is_empty() {
            self.transaction_unlocked(|| {
                self.write_bootstrap_unlocked(
                    sql::bootstrap::PAYLOAD_CLEANUP_STATE_KEY,
                    b"delete",
                )?;
                self.driver.execute(
                    sql::bootstrap::DELETE_BOOTSTRAP,
                    vec![text_value(
                        sql::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY.to_owned(),
                    )],
                )
            })?;
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        }
        let page = Self::origin_payload_mark_page_collect(records, cursor)?;
        let encoded = serde_json::to_vec(&serde_json::json!({
            "rowId": page.cursor.0,
            "offset": page.cursor.1,
        }))
        .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.transaction_unlocked(|| {
            for hash in &page.hashes {
                self.driver.execute(
                    sql::bootstrap::WRITE_ORIGIN_PAYLOAD_REACHABLE,
                    vec![Value::Blob(hash.clone())],
                )?;
            }
            self.write_bootstrap_unlocked(sql::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY, &encoded)
        })?;
        Ok(MigrationStep {
            done: false,
            records: page.touched,
        })
    }

    fn origin_payload_cleanup_cursor_read_unlocked(&self) -> Result<(i64, usize), StorageError> {
        Ok(self
            .bootstrap_read_unlocked(sql::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY)?
            .map(|bytes| {
                let value: serde_json::Value = serde_json::from_slice(&bytes)
                    .map_err(|error| json_decode(&error.to_string()))?;
                let row_id = json_i64(&value, "rowId")?;
                let offset = value
                    .get("offset")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|offset| usize::try_from(offset).ok())
                    .ok_or_else(|| json_decode("offset"))?;
                Ok::<_, StorageError>((row_id, offset))
            })
            .transpose()?
            .unwrap_or((0, 0)))
    }

    fn origin_payload_reference_page_read_unlocked(
        &self,
        cursor: (i64, usize),
    ) -> Result<Vec<OriginPayloadReference>, StorageError> {
        let mut records = Vec::with_capacity(if cursor.1 == 0 { 512 } else { 1 });
        if cursor.1 == 0 {
            self.driver.run_rows(
                sql::bootstrap::READ_ORIGIN_PAYLOAD_REFERENCE_PAGE,
                vec![Value::from_i64(cursor.0)],
                |row| {
                    records.push(OriginPayloadReference {
                        row_id: int_at(row, 0)?,
                        kind: int_at(row, 1)?,
                        flags: int_at(row, 2)?,
                        payload: blob_at(row, 3)?,
                    });
                    Ok(())
                },
            )?;
        } else if let Some(record) = self.driver.run_row(
            sql::bootstrap::READ_ORIGIN_PAYLOAD_REFERENCE_ONE_AT,
            vec![Value::from_i64(cursor.0)],
            |row| {
                Ok(OriginPayloadReference {
                    row_id: int_at(row, 0)?,
                    kind: int_at(row, 1)?,
                    flags: int_at(row, 2)?,
                    payload: blob_at(row, 3)?,
                })
            },
        )? {
            records.push(record);
        }
        Ok(records)
    }

    fn origin_payload_mark_page_collect(
        records: Vec<OriginPayloadReference>,
        cursor: (i64, usize),
    ) -> Result<OriginPayloadMarkPage, StorageError> {
        let mut hashes = Vec::with_capacity(512);
        let mut next = cursor;
        let mut touched = 0;
        for record in records {
            let references = origin_payload_references(record.kind, record.flags, &record.payload)?;
            let start = if record.row_id == cursor.0 {
                cursor.1
            } else {
                0
            };
            if start > references.len() {
                return Err(StorageError::IncompatibleStore(
                    "payload cleanup reference offset exceeds its origin record".to_owned(),
                ));
            }
            let take = (512 - hashes.len()).min(references.len() - start);
            hashes.extend_from_slice(&references[start..start + take]);
            touched += 1;
            next = if start + take == references.len() {
                (record.row_id, 0)
            } else {
                (record.row_id, start + take)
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

    /// Reclaim the content-addressed payloads a `clear` left with no origin record referencing
    /// them. Reachability is not expressible in SQL — a reference lives encoded inside a record —
    /// so the surviving records are decoded into the same temp table the deleted-generation sweep
    /// marks into, unbounded rather than resumable because it runs inside the clear transaction.
    /// The sentinel is deliberately left unwritten: a deletion sweep interrupted by this reads its
    /// absence as the connection restart it already rewinds marking for.
    pub(in crate::store) fn origin_payload_orphan_delete_unlocked(
        &self,
    ) -> Result<(), StorageError> {
        self.driver
            .execute(sql::bootstrap::CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
        let mut cursor = (0_i64, 0_usize);
        loop {
            let records = self.origin_payload_reference_page_read_unlocked(cursor)?;
            if records.is_empty() {
                break;
            }
            let page = Self::origin_payload_mark_page_collect(records, cursor)?;
            for hash in &page.hashes {
                self.driver.execute(
                    sql::bootstrap::WRITE_ORIGIN_PAYLOAD_REACHABLE,
                    vec![Value::Blob(hash.clone())],
                )?;
            }
            cursor = page.cursor;
        }
        loop {
            self.driver.execute(
                sql::bootstrap::DELETE_UNREACHABLE_ORIGIN_PAYLOAD_PAGE,
                Vec::new(),
            )?;
            if self.driver.changes() == 0 {
                break;
            }
        }
        self.driver
            .execute(sql::bootstrap::CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())
    }

    fn origin_payload_cleanup_delete_step_unlocked(&self) -> Result<MigrationStep, StorageError> {
        let has_unreachable = self
            .driver
            .run_row(
                sql::bootstrap::HAS_UNREACHABLE_ORIGIN_PAYLOAD,
                Vec::new(),
                |_| Ok(()),
            )?
            .is_some();
        if has_unreachable {
            let deleted = self.transaction_unlocked(|| {
                self.driver.execute(
                    sql::bootstrap::DELETE_UNREACHABLE_ORIGIN_PAYLOAD_PAGE,
                    Vec::new(),
                )?;
                Ok(self.driver.changes())
            })?;
            return Ok(MigrationStep {
                done: false,
                records: usize::try_from(deleted).unwrap_or(usize::MAX),
            });
        }
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::bootstrap::PAYLOAD_CLEANUP_STATE_KEY, b"complete")?;
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(
                    sql::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY.to_owned(),
                )],
            )
        })?;
        Ok(MigrationStep {
            done: false,
            records: 0,
        })
    }
}
