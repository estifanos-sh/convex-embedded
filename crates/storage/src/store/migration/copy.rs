use crate::sql;
use crate::store::{
    decode_base64_field, json_decode, json_i64, json_str, origin_cursor_json,
    origin_record_reencode, replica_id_decode, text_value, Deserialize, MigrationStep,
    OriginCursor, OriginKind, OriginRecord, Serialize, StorageError, StoreSchema, Txn, Value,
};
use crate::store::{origin_encode, origin_key};

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CandidateMergeCursor {
    #[serde(default)]
    identity_key: String,
    table: String,
    row_id: String,
    field: String,
    epoch: i64,
    effect_id: String,
}

/// Device fields a migration copies per step.
const LOCAL_FIELD_PAGE: usize = 512;

/// One device field as the source generation holds it; the last one copied is where the copy
/// resumes.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalFieldCursor {
    identity_key: String,
    table: String,
    id: String,
    field: String,
    #[serde(skip)]
    value: String,
}

struct CandidateReplica {
    identity_key: String,
    replica_id: [u8; 16],
}

fn candidate_merge_checkpoint_cursor(
    checkpoint: &crate::types::MergeCheckpoint,
) -> CandidateMergeCursor {
    CandidateMergeCursor {
        identity_key: String::new(),
        table: checkpoint.table.clone(),
        row_id: checkpoint.row_id.clone(),
        field: checkpoint.field.clone(),
        epoch: checkpoint.epoch,
        effect_id: String::new(),
    }
}

fn candidate_merge_manifest_cursor(
    manifest: &crate::types::MergeFieldManifest,
) -> CandidateMergeCursor {
    CandidateMergeCursor {
        identity_key: String::new(),
        table: manifest.table.clone(),
        row_id: manifest.row_id.clone(),
        field: manifest.field.clone(),
        epoch: -1,
        effect_id: String::new(),
    }
}

fn candidate_merge_kind_assert(
    target: &StoreSchema,
    manifest: &crate::types::MergeFieldManifest,
    generation: i64,
) -> Result<(), StorageError> {
    let Some(declared) = target
        .tables
        .iter()
        .find(|table| table.name == manifest.table)
        .and_then(|table| {
            table
                .merge_fields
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
        "{}.{} on row {} holds {} merge state and generation {generation} declares it {}; a merge \
         field's kind cannot change while the field holds causal history. Declare the new kind \
         under a new field name and carry the value across in an ordinary replicated mutation \
         once the store is open, or remove this field's merge state first. The active store was \
         preserved.",
        manifest.table,
        manifest.field,
        manifest.row_id,
        manifest.kind.as_wire(),
        declared.kind.as_wire(),
    )))
}

fn candidate_merge_effect_cursor(effect: &crate::types::MergeEffectRecord) -> CandidateMergeCursor {
    CandidateMergeCursor {
        identity_key: String::new(),
        table: effect.table.clone(),
        row_id: effect.row_id.clone(),
        field: effect.field.clone(),
        epoch: effect.epoch,
        effect_id: effect.effect_id.clone(),
    }
}

impl Txn<'_> {
    pub(crate) fn candidate_origin_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        match self
            .bootstrap_read(sql::bootstrap::CANDIDATE_COPY_STATE_KEY)?
            .as_deref()
        {
            Some(b"origins" | b"complete") => {}
            Some(b"fields") => {
                return self
                    .candidate_local_fields_copy_step(source_generation, candidate_generation)
            }
            _ => return self.candidate_merge_copy_step(source_generation, candidate_generation),
        }
        if self.candidate_origin_copy_complete()? {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        let cursor = self.candidate_origin_copy_cursor_read()?;
        let mut page = self.candidate_origin_copy_page_read(source_generation, cursor)?;
        if page.is_empty() {
            self.atomic(|| {
                self.write_bootstrap(sql::bootstrap::CANDIDATE_COPY_STATE_KEY, b"fields")?;
                self.bootstrap_delete(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY)
            })?;
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        }
        for record in &mut page {
            *record = origin_record_reencode(record)?;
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
        let records = page.len();
        self.atomic(|| {
            for record in page {
                self.driver.execute(
                    sql::bootstrap::WRITE_ORIGIN,
                    vec![
                        Value::from_i64(candidate_generation),
                        text_value(record.identity_key),
                        Value::from_i64(record.kind),
                        Value::Blob(record.record_key),
                        Value::from_i64(record.flags),
                        Value::Blob(record.payload),
                        Value::Blob(record.payload_hash),
                    ],
                )?;
            }
            self.write_bootstrap(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY, &encoded)
        })?;
        Ok(MigrationStep {
            done: false,
            records,
        })
    }

    fn candidate_merge_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let phase = self.candidate_merge_copy_phase_read()?;
        let cursor = self.candidate_merge_copy_cursor_read()?;
        let source = self.driver.generation();
        if source != source_generation {
            return Err(StorageError::Unsatisfiable(
                "candidate merge copy must read the active source generation".to_owned(),
            ));
        }
        match phase.as_str() {
            "checkpoints" => {
                let page = self.candidate_merge_checkpoints_read(&cursor)?;
                let Some(last) = page.last() else {
                    return self.candidate_merge_copy_phase_advance("manifests");
                };
                let next = candidate_merge_checkpoint_cursor(last);
                self.driver.generation_write(candidate_generation);
                let written = self.atomic(|| {
                    for checkpoint in &page {
                        self.merge_checkpoint_write(checkpoint)?;
                    }
                    self.candidate_merge_copy_cursor_write(&next, "checkpoints")
                });
                self.driver.generation_write(source_generation);
                written?;
                Ok(MigrationStep {
                    done: false,
                    records: page.len(),
                })
            }
            "manifests" => {
                let page = self.candidate_merge_manifests_read(&cursor)?;
                let Some(last) = page.last() else {
                    return self.candidate_merge_copy_phase_advance("effects");
                };
                let next = candidate_merge_manifest_cursor(last);
                self.driver.generation_write(candidate_generation);
                let written = (|| {
                    let target = self.stored_schema_manifest()?.ok_or_else(|| {
                        StorageError::IncompatibleStore(
                            "the candidate generation has no stored schema manifest; the active store was preserved"
                                .to_owned(),
                        )
                    })?;
                    self.atomic(|| {
                        for manifest in &page {
                            candidate_merge_kind_assert(&target, manifest, candidate_generation)?;
                            self.merge_manifest_write(manifest)?;
                        }
                        self.candidate_merge_copy_cursor_write(&next, "manifests")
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
                let page = self.candidate_merge_effects_read(&cursor)?;
                let Some(last) = page.last() else {
                    return self.candidate_merge_copy_phase_advance("replicas");
                };
                let next = candidate_merge_effect_cursor(last);
                self.driver.generation_write(candidate_generation);
                let written = self.atomic(|| {
                    for effect in &page {
                        self.merge_effect_copy(effect)?;
                    }
                    self.candidate_merge_copy_cursor_write(&next, "effects")
                });
                self.driver.generation_write(source_generation);
                written?;
                Ok(MigrationStep {
                    done: false,
                    records: page.len(),
                })
            }
            "replicas" => {
                self.candidate_replicas_copy_step(source_generation, candidate_generation, &cursor)
            }
            _ => unreachable!("candidate merge copy phase was validated"),
        }
    }

    fn candidate_merge_copy_phase_advance(
        &self,
        phase: &str,
    ) -> Result<MigrationStep, StorageError> {
        self.atomic(|| {
            self.write_bootstrap(sql::bootstrap::CANDIDATE_COPY_STATE_KEY, phase.as_bytes())?;
            self.bootstrap_delete(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY)
        })?;
        Ok(MigrationStep {
            done: false,
            records: 0,
        })
    }

    fn candidate_merge_copy_phase_read(&self) -> Result<String, StorageError> {
        let bytes = self
            .bootstrap_read(sql::bootstrap::CANDIDATE_COPY_STATE_KEY)?
            .unwrap_or_else(|| b"pending".to_vec());
        let phase = std::str::from_utf8(&bytes).map_err(|error| {
            StorageError::IncompatibleStore(format!(
                "candidate merge copy state is invalid: {error}"
            ))
        })?;
        match phase {
            "pending" => Ok("checkpoints".to_owned()),
            "checkpoints" | "manifests" | "effects" | "replicas" => Ok(phase.to_owned()),
            other => Err(StorageError::IncompatibleStore(format!(
                "candidate merge copy state is invalid: {other}"
            ))),
        }
    }

    fn candidate_replicas_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
        cursor: &CandidateMergeCursor,
    ) -> Result<MigrationStep, StorageError> {
        let page = self.candidate_replicas_read(&cursor.identity_key)?;
        let Some(last) = page.last() else {
            return self.candidate_merge_copy_phase_advance("origins");
        };
        let next = CandidateMergeCursor {
            identity_key: last.identity_key.clone(),
            ..CandidateMergeCursor::default()
        };
        self.driver.generation_write(candidate_generation);
        let written = self.atomic(|| {
            for replica in &page {
                self.write_replica_for_identity(&replica.identity_key, replica.replica_id)?;
            }
            self.candidate_merge_copy_cursor_write(&next, "replicas")
        });
        self.driver.generation_write(source_generation);
        written?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    fn candidate_merge_copy_cursor_read(&self) -> Result<CandidateMergeCursor, StorageError> {
        self.bootstrap_read(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| {
                serde_json::from_slice(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate merge copy cursor is invalid: {error}"
                    ))
                })
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn candidate_merge_copy_cursor_write(
        &self,
        cursor: &CandidateMergeCursor,
        phase: &str,
    ) -> Result<(), StorageError> {
        let bytes = serde_json::to_vec(cursor)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.write_bootstrap(sql::bootstrap::CANDIDATE_COPY_STATE_KEY, phase.as_bytes())?;
        self.write_bootstrap(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY, &bytes)
    }

    fn candidate_merge_checkpoints_read(
        &self,
        cursor: &CandidateMergeCursor,
    ) -> Result<Vec<crate::types::MergeCheckpoint>, StorageError> {
        let identity = self.identity_key.read();
        let page = self.driver.keys(|keys| {
            keys.checkpoints_after(
                &identity,
                (&cursor.table, &cursor.row_id, &cursor.field, cursor.epoch),
                256,
            )
        })?;
        for checkpoint in &page {
            crate::types::MergeCheckpoint::decode(checkpoint)?;
        }
        Ok(page)
    }

    fn candidate_merge_manifests_read(
        &self,
        cursor: &CandidateMergeCursor,
    ) -> Result<Vec<crate::types::MergeFieldManifest>, StorageError> {
        let identity = self.identity_key.read();
        let page = self.driver.keys(|keys| {
            keys.manifests_after(
                &identity,
                Some((&cursor.table, &cursor.row_id, &cursor.field)),
                256,
            )
        })?;
        for manifest in &page {
            crate::types::MergeFieldManifest::decode(manifest)?;
        }
        Ok(page)
    }

    fn candidate_merge_effects_read(
        &self,
        cursor: &CandidateMergeCursor,
    ) -> Result<Vec<crate::types::MergeEffectRecord>, StorageError> {
        let identity = self.identity_key.read();
        let page = self.driver.keys(|keys| {
            keys.effects_after(
                &identity,
                (
                    &cursor.table,
                    &cursor.row_id,
                    &cursor.field,
                    cursor.epoch,
                    &cursor.effect_id,
                ),
                256,
            )
        })?;
        for effect in &page {
            crate::types::MergeEffectRecord::decode(effect)?;
        }
        Ok(page)
    }

    fn candidate_replicas_read(
        &self,
        identity_key: &str,
    ) -> Result<Vec<CandidateReplica>, StorageError> {
        self.driver
            .keys(|keys| keys.replicas_after(identity_key, 256))?
            .into_iter()
            .map(|(identity_key, replica_id)| {
                Ok(CandidateReplica {
                    identity_key,
                    replica_id: replica_id_decode(&replica_id)?,
                })
            })
            .collect()
    }

    /// Copies one page of the source generation's device fields into the candidate's origin log,
    /// where the target contract's checks and the queue policy judge them and materialization
    /// reads them. A device field is kept once, in its generation's table, so this copy is made
    /// only while a migration runs.
    fn candidate_local_fields_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let cursor = self
            .bootstrap_read(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| serde_json::from_slice::<LocalFieldCursor>(&bytes))
            .transpose()
            .map_err(|error| {
                StorageError::IncompatibleStore(format!(
                    "candidate device field copy cursor is corrupt: {error}"
                ))
            })?
            .unwrap_or_default();
        let bound = self.driver.generation();
        self.driver.generation_write(source_generation);
        let page = self.candidate_local_fields_read(&cursor);
        self.driver.generation_write(bound);
        let page = page?;
        let Some(last) = page.last() else {
            self.atomic(|| {
                self.write_bootstrap(sql::bootstrap::CANDIDATE_COPY_STATE_KEY, b"complete")?;
                self.bootstrap_delete(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY)
            })?;
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        };
        let next = serde_json::to_vec(last)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let records = page.len();
        self.atomic(|| {
            for field in &page {
                let value: serde_json::Value = serde_json::from_str(&field.value)
                    .map_err(|error| json_decode(&error.to_string()))?;
                self.origin_write_for_generation_identity(
                    candidate_generation,
                    &field.identity_key,
                    OriginKind::LocalField,
                    &origin_key(&[
                        field.table.as_bytes(),
                        field.id.as_bytes(),
                        field.field.as_bytes(),
                    ]),
                    &origin_encode(&serde_json::json!({
                        "table": field.table,
                        "id": field.id,
                        "field": field.field,
                        "value": value,
                    }))?,
                )?;
            }
            self.write_bootstrap(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY, &next)
        })?;
        Ok(MigrationStep {
            done: false,
            records,
        })
    }

    fn candidate_local_fields_read(
        &self,
        after: &LocalFieldCursor,
    ) -> Result<Vec<LocalFieldCursor>, StorageError> {
        Ok(self
            .driver
            .keys(|keys| {
                keys.local_fields_after(
                    (&after.identity_key, &after.table, &after.id, &after.field),
                    LOCAL_FIELD_PAGE,
                )
            })?
            .into_iter()
            .map(|field| LocalFieldCursor {
                identity_key: field.identity,
                table: field.table,
                id: field.id,
                field: field.field,
                value: field.value,
            })
            .collect())
    }

    fn candidate_origin_copy_complete(&self) -> Result<bool, StorageError> {
        Ok(self
            .bootstrap_read(sql::bootstrap::CANDIDATE_COPY_STATE_KEY)?
            .as_deref()
            == Some(b"complete"))
    }

    fn candidate_origin_copy_cursor_read(&self) -> Result<OriginCursor, StorageError> {
        Ok(self
            .bootstrap_read(sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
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

    fn candidate_origin_copy_page_read(
        &self,
        source_generation: i64,
        cursor: OriginCursor,
    ) -> Result<Vec<OriginRecord>, StorageError> {
        let mut page = Vec::with_capacity(512);
        self.driver.run_rows(
            sql::bootstrap::READ_ORIGIN,
            vec![
                Value::from_i64(source_generation),
                text_value(&cursor.identity_key),
                text_value(&cursor.identity_key),
                Value::from_i64(cursor.kind),
                text_value(&cursor.identity_key),
                Value::from_i64(cursor.kind),
                Value::Blob(cursor.record_key),
                Value::from_i64(512),
            ],
            |row| {
                page.push(OriginRecord {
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
        Ok(page)
    }
}
