//! Bounded candidate copy: the originated-ledger cursor pages and the CRDT candidate copy.
#![allow(clippy::wildcard_imports)]

use crate::store::*;

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CandidateCrdtCursor {
    #[serde(default)]
    identity_key: String,
    table: String,
    row_id: String,
    field: String,
    epoch: i64,
    effect_id: String,
}

struct CandidateReplica {
    identity_key: String,
    replica_id: [u8; 16],
}

fn candidate_crdt_checkpoint_cursor(
    checkpoint: &crate::types::CrdtCheckpoint,
) -> CandidateCrdtCursor {
    CandidateCrdtCursor {
        identity_key: String::new(),
        table: checkpoint.table.clone(),
        row_id: checkpoint.row_id.clone(),
        field: checkpoint.field.clone(),
        epoch: checkpoint.epoch,
        effect_id: String::new(),
    }
}

fn candidate_crdt_manifest_cursor(
    manifest: &crate::types::CrdtFieldManifest,
) -> CandidateCrdtCursor {
    CandidateCrdtCursor {
        identity_key: String::new(),
        table: manifest.table.clone(),
        row_id: manifest.row_id.clone(),
        field: manifest.field.clone(),
        epoch: -1,
        effect_id: String::new(),
    }
}

/// Refuse to carry one field's causal state into a generation whose schema declares a different
/// kind for it. Kind is part of a CRDT field's durable identity: a `text` history is a text container
/// at the reserved value container, a `doc` history is whatever containers the application
/// authored, and neither can be read as the other. Copying the state forward would hand the target
/// generation a manifest its own schema contradicts, so the store refuses here — before anything is
/// published or discarded — instead of at the first read, where the failure is unrecoverable.
///
/// A field the target no longer declares as a CRDT field is left alone: its state stays dormant in
/// the generation, exactly as an incompatible `OriginKind::LocalField` does, so a later release can
/// declare it again and reclaim it.
fn candidate_crdt_kind_assert(
    target: &StoreSchema,
    manifest: &crate::types::CrdtFieldManifest,
    generation: i64,
) -> Result<(), StorageError> {
    let Some(declared) = target
        .tables
        .iter()
        .find(|table| table.name == manifest.table)
        .and_then(|table| {
            table
                .crdt_fields
                .iter()
                .find(|field| field.field == manifest.field)
        })
    else {
        return Ok(());
    };
    if declared.kind == manifest.kind {
        return Ok(());
    }
    Err(StorageError::IncompatibleStore(format!(
        "{}.{} on row {} holds {} CRDT state and generation {generation} declares it {}; a CRDT \
         field's kind cannot change while the field holds causal history. Declare the new kind \
         under a new field name and carry the value across in an ordinary replicated mutation \
         once the store is open, or remove this field's CRDT state first. The active store was \
         preserved.",
        manifest.table,
        manifest.field,
        manifest.row_id,
        manifest.kind.as_wire(),
        declared.kind.as_wire(),
    )))
}

fn candidate_crdt_effect_cursor(effect: &crate::types::CrdtEffectRecord) -> CandidateCrdtCursor {
    CandidateCrdtCursor {
        identity_key: String::new(),
        table: effect.table.clone(),
        row_id: effect.row_id.clone(),
        field: effect.field.clone(),
        epoch: effect.epoch,
        effect_id: effect.effect_id.clone(),
    }
}

impl EmbeddedStore {
    pub(super) fn candidate_origin_copy_step_unlocked(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        if self
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_COPY_STATE_KEY)?
            .as_deref()
            != Some(b"origins")
            && self
                .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_COPY_STATE_KEY)?
                .as_deref()
                != Some(b"complete")
        {
            return self.candidate_crdt_copy_step_unlocked(source_generation, candidate_generation);
        }
        if self.candidate_origin_copy_complete_unlocked()? {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        let cursor = self.candidate_origin_copy_cursor_read_unlocked()?;
        let mut page = self.candidate_origin_copy_page_read_unlocked(source_generation, cursor)?;
        if page.is_empty() {
            self.transaction_unlocked(|| {
                self.write_bootstrap_unlocked(
                    sql::bootstrap::CANDIDATE_COPY_STATE_KEY,
                    b"complete",
                )?;
                self.driver.execute(
                    sql::bootstrap::DELETE_BOOTSTRAP,
                    vec![text_value(
                        sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY.to_owned(),
                    )],
                )
            })?;
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        for record in &mut page {
            *record = origin_record_reencode(record)?;
        }
        let next = page
            .last()
            .map(|record| OriginCursor {
                identity_key: record.identity_key.clone(),
                kind: record.kind,
                record_key: record.record_key.clone(),
            })
            .expect("non-empty candidate copy page");
        let encoded = serde_json::to_vec(&origin_cursor_json(&next))
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.transaction_unlocked(|| {
            for record in &page {
                self.driver.execute(
                    sql::bootstrap::WRITE_ORIGIN,
                    vec![
                        Value::from_i64(candidate_generation),
                        text_value(record.identity_key.clone()),
                        Value::from_i64(record.kind),
                        Value::Blob(record.record_key.clone()),
                        Value::from_i64(record.flags),
                        Value::Blob(record.payload.clone()),
                        Value::Blob(record.payload_hash.clone()),
                    ],
                )?;
            }
            self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY, &encoded)
        })?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    fn candidate_crdt_copy_step_unlocked(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let phase = self.candidate_crdt_copy_phase_read_unlocked()?;
        let cursor = self.candidate_crdt_copy_cursor_read_unlocked()?;
        let source = self.driver.generation();
        if source != source_generation {
            return Err(StorageError::Unsatisfiable(
                "candidate CRDT copy must read the active source generation".to_owned(),
            ));
        }
        match phase.as_str() {
            "checkpoints" => {
                let page = self.candidate_crdt_checkpoints_read_unlocked(&cursor)?;
                if page.is_empty() {
                    return self.candidate_crdt_copy_phase_advance_unlocked("manifests");
                }
                let next = candidate_crdt_checkpoint_cursor(page.last().expect("non-empty page"));
                self.driver.generation_write(candidate_generation);
                let written = self.transaction_unlocked(|| {
                    for checkpoint in &page {
                        self.crdt_checkpoint_write_unlocked(checkpoint)?;
                    }
                    self.candidate_crdt_copy_cursor_write_unlocked(&next, "checkpoints")
                });
                self.driver.generation_write(source_generation);
                written?;
                Ok(MigrationStep {
                    done: false,
                    records: page.len(),
                })
            }
            "manifests" => {
                let page = self.candidate_crdt_manifests_read_unlocked(&cursor)?;
                if page.is_empty() {
                    return self.candidate_crdt_copy_phase_advance_unlocked("effects");
                }
                let next = candidate_crdt_manifest_cursor(page.last().expect("non-empty page"));
                self.driver.generation_write(candidate_generation);
                let written = (|| {
                    let target = self.stored_schema_manifest_unlocked()?.ok_or_else(|| {
                        StorageError::IncompatibleStore(
                            "the candidate generation has no stored schema manifest; the active store was preserved"
                                .to_owned(),
                        )
                    })?;
                    self.transaction_unlocked(|| {
                        for manifest in &page {
                            candidate_crdt_kind_assert(&target, manifest, candidate_generation)?;
                            self.crdt_manifest_write_unlocked(manifest)?;
                        }
                        self.candidate_crdt_copy_cursor_write_unlocked(&next, "manifests")
                    })
                })();
                self.driver.generation_write(source_generation);
                written?;
                Ok(MigrationStep {
                    done: false,
                    records: page.len(),
                })
            }
            "effects" => {
                let page = self.candidate_crdt_effects_read_unlocked(&cursor)?;
                if page.is_empty() {
                    return self.candidate_crdt_copy_phase_advance_unlocked("replicas");
                }
                let next = candidate_crdt_effect_cursor(page.last().expect("non-empty page"));
                self.driver.generation_write(candidate_generation);
                let written = self.transaction_unlocked(|| {
                    for effect in &page {
                        self.crdt_effect_copy_unlocked(effect)?;
                    }
                    self.candidate_crdt_copy_cursor_write_unlocked(&next, "effects")
                });
                self.driver.generation_write(source_generation);
                written?;
                Ok(MigrationStep {
                    done: false,
                    records: page.len(),
                })
            }
            "replicas" => self.candidate_replicas_copy_step_unlocked(
                source_generation,
                candidate_generation,
                &cursor,
            ),
            _ => unreachable!("candidate CRDT copy phase was validated"),
        }
    }

    fn candidate_crdt_copy_phase_advance_unlocked(
        &self,
        phase: &str,
    ) -> Result<MigrationStep, StorageError> {
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(
                sql::bootstrap::CANDIDATE_COPY_STATE_KEY,
                phase.as_bytes(),
            )?;
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(
                    sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY.to_owned(),
                )],
            )
        })?;
        Ok(MigrationStep {
            done: false,
            records: 0,
        })
    }

    fn candidate_crdt_copy_phase_read_unlocked(&self) -> Result<String, StorageError> {
        let bytes = self
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_COPY_STATE_KEY)?
            .unwrap_or_else(|| b"pending".to_vec());
        let phase = std::str::from_utf8(&bytes).map_err(|error| {
            StorageError::IncompatibleStore(format!(
                "candidate CRDT copy state is invalid: {error}"
            ))
        })?;
        match phase {
            "pending" => Ok("checkpoints".to_owned()),
            "checkpoints" | "manifests" | "effects" | "replicas" => Ok(phase.to_owned()),
            other => Err(StorageError::IncompatibleStore(format!(
                "candidate CRDT copy state is invalid: {other}"
            ))),
        }
    }

    fn candidate_replicas_copy_step_unlocked(
        &self,
        source_generation: i64,
        candidate_generation: i64,
        cursor: &CandidateCrdtCursor,
    ) -> Result<MigrationStep, StorageError> {
        let page = self.candidate_replicas_read_unlocked(&cursor.identity_key)?;
        if page.is_empty() {
            return self.candidate_crdt_copy_phase_advance_unlocked("origins");
        }
        let next = CandidateCrdtCursor {
            identity_key: page.last().expect("non-empty page").identity_key.clone(),
            ..CandidateCrdtCursor::default()
        };
        self.driver.generation_write(candidate_generation);
        let written = self.transaction_unlocked(|| {
            for replica in &page {
                self.write_replica_for_identity_unlocked(
                    &replica.identity_key,
                    replica.replica_id,
                )?;
            }
            self.candidate_crdt_copy_cursor_write_unlocked(&next, "replicas")
        });
        self.driver.generation_write(source_generation);
        written?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    fn candidate_crdt_copy_cursor_read_unlocked(
        &self,
    ) -> Result<CandidateCrdtCursor, StorageError> {
        self.bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| {
                serde_json::from_slice(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate CRDT copy cursor is invalid: {error}"
                    ))
                })
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn candidate_crdt_copy_cursor_write_unlocked(
        &self,
        cursor: &CandidateCrdtCursor,
        phase: &str,
    ) -> Result<(), StorageError> {
        let bytes = serde_json::to_vec(cursor)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_COPY_STATE_KEY, phase.as_bytes())?;
        self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY, &bytes)
    }

    fn candidate_crdt_checkpoints_read_unlocked(
        &self,
        cursor: &CandidateCrdtCursor,
    ) -> Result<Vec<crate::types::CrdtCheckpoint>, StorageError> {
        let mut page = Vec::with_capacity(256);
        self.driver.run_rows(
            sql::crdt_state::read_crdt_checkpoints_after(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.field.clone()),
                text_value(cursor.field.clone()),
                Value::from_i64(cursor.epoch),
                Value::from_i64(256),
            ],
            |row| {
                page.push(crate::types::CrdtCheckpoint {
                    table: text_at(row, 0)?,
                    row_id: text_at(row, 1)?,
                    field: text_at(row, 2)?,
                    epoch: int_at(row, 3)?,
                    kind: crate::types::CrdtFieldKind::parse_wire(&text_at(row, 4)?)
                        .ok_or_else(|| json_decode("CRDT checkpoint kind"))?,
                    hash: text_at(row, 5)?,
                    through_cursor: optional_text_at(row, 6)?,
                    bytes: blob_at(row, 7)?,
                    created_time: int_at(row, 8)?,
                });
                Ok(())
            },
        )?;
        page.iter().try_for_each(validate_crdt_checkpoint)?;
        Ok(page)
    }

    fn candidate_crdt_manifests_read_unlocked(
        &self,
        cursor: &CandidateCrdtCursor,
    ) -> Result<Vec<crate::types::CrdtFieldManifest>, StorageError> {
        let mut page = Vec::with_capacity(256);
        self.driver.run_rows(
            sql::crdt_state::read_crdt_manifests_after(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.field.clone()),
                Value::from_i64(256),
            ],
            |row| {
                let hash = optional_text_at(row, 9)?;
                let through_cursor = optional_text_at(row, 10)?;
                let checkpoint = match (hash, through_cursor) {
                    (Some(hash), through_cursor) => Some(crate::types::CrdtCheckpointRef {
                        hash,
                        through_cursor,
                    }),
                    (None, None) => None,
                    (None, Some(_)) => return Err(json_decode("CRDT manifest checkpoint hash")),
                };
                page.push(crate::types::CrdtFieldManifest {
                    table: text_at(row, 0)?,
                    row_id: text_at(row, 1)?,
                    field: text_at(row, 2)?,
                    kind: crate::types::CrdtFieldKind::parse_wire(&text_at(row, 3)?)
                        .ok_or_else(|| json_decode("CRDT manifest kind"))?,
                    epoch: int_at(row, 4)?,
                    version: int_at(row, 5)?,
                    frontier: blob_at(row, 6)?,
                    accepted_frontier: blob_at(row, 7)?,
                    accepted_cursor: optional_text_at(row, 8)?,
                    checkpoint,
                });
                Ok(())
            },
        )?;
        page.iter().try_for_each(validate_crdt_manifest)?;
        Ok(page)
    }

    fn candidate_crdt_effects_read_unlocked(
        &self,
        cursor: &CandidateCrdtCursor,
    ) -> Result<Vec<crate::types::CrdtEffectRecord>, StorageError> {
        let mut page = Vec::with_capacity(256);
        self.driver.run_rows(
            sql::crdt_state::read_crdt_effects_after_global(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.field.clone()),
                text_value(cursor.field.clone()),
                Value::from_i64(cursor.epoch),
                Value::from_i64(cursor.epoch),
                text_value(cursor.effect_id.clone()),
                Value::from_i64(256),
            ],
            |row| {
                page.push(crate::types::CrdtEffectRecord {
                    table: text_at(row, 0)?,
                    row_id: text_at(row, 1)?,
                    field: text_at(row, 2)?,
                    epoch: int_at(row, 3)?,
                    effect_id: text_at(row, 4)?,
                    actor_id: optional_text_at(row, 5)?,
                    kind: crate::types::CrdtFieldKind::parse_wire(&text_at(row, 6)?)
                        .ok_or_else(|| json_decode("CRDT effect kind"))?,
                    hash: text_at(row, 7)?,
                    intent: optional_text_at(row, 8)?
                        .map(|intent| {
                            serde_json::from_str(&intent).map_err(|error| StorageError::Decode {
                                expected: "CRDT effect intent JSON",
                                index: 8,
                                got: error.to_string(),
                            })
                        })
                        .transpose()?,
                    status: crate::types::CrdtEffectStatus::parse_wire(&text_at(row, 9)?)
                        .ok_or_else(|| json_decode("CRDT effect status"))?,
                    append_cursor: optional_text_at(row, 10)?,
                    payload: blob_at(row, 11)?,
                    created_time: int_at(row, 12)?,
                });
                Ok(())
            },
        )?;
        page.iter().try_for_each(validate_crdt_effect)?;
        Ok(page)
    }

    fn candidate_replicas_read_unlocked(
        &self,
        identity_key: &str,
    ) -> Result<Vec<CandidateReplica>, StorageError> {
        let mut page = Vec::with_capacity(256);
        self.driver.run_rows(
            sql::replication::read_replicas_after(),
            vec![text_value(identity_key.to_owned()), Value::from_i64(256)],
            |row| {
                let replica_id = replica_id_from_bytes(&blob_at(row, 1)?)?;
                page.push(CandidateReplica {
                    identity_key: text_at(row, 0)?,
                    replica_id,
                });
                Ok(())
            },
        )?;
        Ok(page)
    }

    fn candidate_origin_copy_complete_unlocked(&self) -> Result<bool, StorageError> {
        Ok(self
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_COPY_STATE_KEY)?
            .as_deref()
            == Some(b"complete"))
    }

    fn candidate_origin_copy_cursor_read_unlocked(&self) -> Result<OriginCursor, StorageError> {
        Ok(self
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| -> Result<OriginCursor, StorageError> {
                let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate copy cursor is corrupt: {error}"
                    ))
                })?;
                Ok(OriginCursor {
                    identity_key: json_str(&value, "identityKey")?.to_owned(),
                    kind: json_i64(&value, "kind")?,
                    record_key: decode_base64_field(&value, "recordKey")?,
                })
            })
            .transpose()?
            .unwrap_or_default())
    }

    fn candidate_origin_copy_page_read_unlocked(
        &self,
        source_generation: i64,
        cursor: OriginCursor,
    ) -> Result<Vec<OriginRecord>, StorageError> {
        let mut page = Vec::with_capacity(512);
        self.driver.run_rows(
            sql::bootstrap::READ_ORIGIN,
            vec![
                Value::from_i64(source_generation),
                text_value(cursor.identity_key.clone()),
                text_value(cursor.identity_key.clone()),
                Value::from_i64(cursor.kind),
                text_value(cursor.identity_key.clone()),
                Value::from_i64(cursor.kind),
                Value::Blob(cursor.record_key),
                Value::from_i64(512),
            ],
            |row| {
                page.push(OriginRecord {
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
        Ok(page)
    }
}
