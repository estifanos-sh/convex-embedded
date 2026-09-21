use super::Scope;
use crate::sql::bootstrap::{
    ACTIVE_CONTRACT_KEY, ACTIVE_GENERATION_KEY, ACTIVE_SETUP_HASH_KEY, CANDIDATE_CONTRACT_KEY,
    CANDIDATE_DELETE_STATE_KEY, CANDIDATE_FINALIZE_STATE_KEY, CANDIDATE_GENERATION_KEY,
    CANDIDATE_MATERIALIZE_STATE_KEY, CANDIDATE_QUEUE_POLICY_STATE_KEY, CANDIDATE_SETUP_STATE_KEY,
    CANDIDATE_SOURCE_KEY, CLEAR_ORIGIN_PAYLOAD_REACHABLE, DELETE_BOOTSTRAP,
    DELETE_ORIGIN_GENERATION_PAGE, HAS_ORIGIN_GENERATION, PAYLOAD_CLEANUP_CURSOR_KEY,
    PAYLOAD_CLEANUP_GENERATION_KEY, PAYLOAD_CLEANUP_STATE_KEY,
};
use crate::sql::core::drop_table;
use crate::store::documents::TableRuntime;
use crate::store::migration::phases::{ActiveStore, MigrationSource};
use crate::store::migration::policy::{
    Disposition, QUEUE_POLICY_MAX_REQUEST_BYTES, QUEUE_POLICY_PAGE_SIZE,
};
use crate::store::{
    decode_base64_field, json_decode, json_i64, json_str, lock, origin_cursor_json, sql,
    text_value, validate_store_schema, Arc, BTreeMap, EmbeddedStore, MigrationCandidate,
    MigrationStep, OriginCursor, OriginKind, StorageError, StoreContract, StoreSchema, Value,
};

#[derive(Clone, Copy)]
pub struct Migration<'a> {
    pub(super) scope: Scope<'a>,
}

impl<'a> Migration<'a> {
    #[must_use]
    pub fn copy(&self) -> CopyPhase<'a> {
        CopyPhase { scope: self.scope }
    }

    #[must_use]
    pub fn materialize(&self) -> MaterializePhase<'a> {
        MaterializePhase { scope: self.scope }
    }

    #[must_use]
    pub fn delete(&self) -> DeletePhase<'a> {
        DeletePhase { scope: self.scope }
    }

    #[must_use]
    pub fn disposition(&self) -> RecordDisposition<'a> {
        RecordDisposition { scope: self.scope }
    }

    #[must_use]
    pub fn policy(&self) -> Policy<'a> {
        Policy { scope: self.scope }
    }

    pub fn prepare(&self, schema: &StoreSchema) -> Result<MigrationCandidate, StorageError> {
        self.scope.run(|txn| {
        validate_store_schema(schema)?;
        let target = StoreContract::for_schema(schema);
        let target_contract_hash = target
            .hash()
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let existing_tables = txn.store().read_tables()?;
        if existing_tables.is_empty() {
            let base_schema = txn.store_create(schema, &existing_tables)?;
            if !schema.setup_hash.is_empty() {
                return txn.migration().prepare(schema);
            }
            let generation = txn.driver.generation();
            return Ok(MigrationSource {
                active_generation: generation,
                schema: base_schema,
                contract_hash: target_contract_hash.clone(),
                target_contract_hash,
                deleted_generations: Vec::new(),
            }
            .candidate(generation));
        }
        let ActiveStore {
            contract: active,
            generation: active_generation,
            schema: source_schema,
            deleted_generations,
        } = txn.active_store(&existing_tables)?;
        txn.leader_fence_validate_for_contract(&active)?;
        let active_setup_hash = txn.setup_hash_read(ACTIVE_SETUP_HASH_KEY)?;
        let target_setup_hash = EmbeddedStore::target_setup_hash(&active_setup_hash, schema);
        let source = MigrationSource {
            active_generation,
            schema: source_schema,
            contract_hash: active
                .hash()
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?,
            target_contract_hash,
            deleted_generations,
        };
        if active.bootstrap_layout_hash != target.bootstrap_layout_hash {
            return Err(StorageError::IncompatibleStore(
                "the bootstrap layout fingerprint changed without a supported store-contract upgrade; the store was preserved"
                    .to_owned(),
            ));
        }
        if active.has_same_candidate_identity(&target) && target_setup_hash == active_setup_hash {
            txn.validate_physical_schema(schema)?;
            txn.activate_schema(schema)?;
            return Ok(source.candidate(active_generation));
        }
        if target.generation_layout_hash != active.generation_layout_hash
            || target.origin_writer_hash != active.origin_writer_hash
        {
            return Err(StorageError::IncompatibleStore(
                "the generation layout or origin writer differs from the current physical layout; the store was preserved"
                    .to_owned(),
            ));
        }
        let target_json = serde_json::to_vec(&target)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        if let Some(candidate_generation) =
            txn.candidate_resume(schema, active_generation, &target_json, &target_setup_hash)?
        {
            let setup_complete = matches!(
                txn.bootstrap_read(CANDIDATE_SETUP_STATE_KEY)?.as_deref(),
                Some(b"complete" | b"skipped")
            );
            return Ok(MigrationCandidate {
                setup_complete,
                required: true,
                resumed: true,
                ..source.candidate(candidate_generation)
            });
        }
        if let Some(stale) = txn.candidate_stale(active_generation)? {
            return Ok(MigrationCandidate {
                cleanup_generation: Some(stale),
                ..source.candidate(stale)
            });
        }
        let candidate_generation =
            txn.candidate_create(schema, active_generation, &target_json, &target_setup_hash)?;
        Ok(MigrationCandidate {
            setup_complete: target_setup_hash.is_empty(),
            required: true,
            ..source.candidate(candidate_generation)
        })
        })
    }

    pub fn bind(&self, schema: &StoreSchema, generation: i64) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.ensure_candidate(generation)?;
            let active_generation =
                txn.bootstrap_i64_read(ACTIVE_GENERATION_KEY)?
                    .ok_or_else(|| {
                        StorageError::IncompatibleStore(
                            "bootstrap has no active generation; the store was preserved"
                                .to_owned(),
                        )
                    })?;
            if txn.driver.generation() != active_generation {
                return Err(StorageError::Unsatisfiable(
                    "cannot bind a candidate while another store generation is active".to_owned(),
                ));
            }
            let active_tables = lock(&txn.store().tables).clone();
            txn.driver.generation_write(generation);
            if let Err(error) = txn.create_doc_schema(schema) {
                txn.driver.generation_write(active_generation);
                return Err(error);
            }
            if let Err(error) = txn.activate_schema(schema) {
                txn.driver.generation_write(active_generation);
                *lock(&txn.store().tables) = active_tables;
                return Err(error);
            }
            Ok(())
        })
    }

    pub fn unbind(&self) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            let bound_generation = txn.driver.generation();
            let bound_tables = lock(&txn.store().tables).clone();
            let active_generation =
                txn.bootstrap_i64_read(ACTIVE_GENERATION_KEY)?
                    .ok_or_else(|| {
                        StorageError::IncompatibleStore(
                            "bootstrap has no active generation; the store was preserved"
                                .to_owned(),
                        )
                    })?;
            txn.driver.generation_write(active_generation);
            let active_schema = txn.stored_schema_manifest()?.ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "active generation has no stored schema manifest; the store was preserved"
                        .to_owned(),
                )
            })?;
            if let Err(error) = txn.activate_schema(&active_schema) {
                txn.driver.generation_write(bound_generation);
                *lock(&txn.store().tables) = bound_tables;
                return Err(error);
            }
            Ok(())
        })
    }

    pub fn complete(&self, generation: i64) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.ensure_candidate(generation)?;
            if txn.driver.generation() != generation {
                return Err(StorageError::Unsatisfiable(
                    "candidate setup can complete only while that generation is bound".to_owned(),
                ));
            }
            txn.atomic(|| txn.write_bootstrap(CANDIDATE_SETUP_STATE_KEY, b"complete"))
        })
    }

    pub fn finalize(&self, schema: &StoreSchema, generation: i64) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            validate_store_schema(schema)?;
            txn.ensure_candidate(generation)?;
            if txn.bootstrap_i64_read(ACTIVE_GENERATION_KEY)? != Some(txn.driver.generation()) {
                return Err(StorageError::Unsatisfiable(
                    "candidate setup must be unbound before cutover".to_owned(),
                ));
            }
            txn.candidate_target(schema)?;
            if !matches!(
                txn.bootstrap_read(CANDIDATE_SETUP_STATE_KEY)?.as_deref(),
                Some(b"complete" | b"skipped")
            ) {
                return Err(StorageError::Unsatisfiable(
                    "candidate app setup has not completed".to_owned(),
                ));
            }
            if txn
                .bootstrap_read(CANDIDATE_QUEUE_POLICY_STATE_KEY)?
                .as_deref()
                != Some(b"complete")
            {
                return Err(StorageError::Unsatisfiable(
                    "candidate queued-mutation policy has not completed".to_owned(),
                ));
            }
            let finalize_state = txn
                .bootstrap_read(CANDIDATE_FINALIZE_STATE_KEY)?
                .unwrap_or_else(|| b"pending".to_vec());
            if finalize_state.as_slice() == b"running" {
                return Ok(());
            }
            if finalize_state.as_slice() != b"pending" {
                return Err(StorageError::IncompatibleStore(
                    "candidate finalization state is invalid; the active store was preserved"
                        .to_owned(),
                ));
            }
            let previous_generation = txn.driver.generation();
            let previous_tables = lock(&txn.store().tables).clone();
            *lock(&txn.store().tables) = schema
                .tables
                .iter()
                .map(|table| {
                    (
                        table.name.clone(),
                        Arc::new(TableRuntime::new(table.clone())),
                    )
                })
                .collect();
            txn.driver.generation_write(generation);
            let reset = txn.atomic(|| {
                txn.reset_candidate_projection(schema, generation)?;
                txn.write_bootstrap(CANDIDATE_FINALIZE_STATE_KEY, b"running")
            });
            txn.driver.generation_write(previous_generation);
            *lock(&txn.store().tables) = previous_tables;
            reset
        })
    }

    pub fn cutover(&self, schema: &StoreSchema, generation: i64) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            validate_store_schema(schema)?;
            txn.ensure_candidate(generation)?;
            let active_generation =
                txn.bootstrap_i64_read(ACTIVE_GENERATION_KEY)?
                    .ok_or_else(|| {
                        StorageError::IncompatibleStore(
                            "bootstrap has no active generation; the active store was preserved"
                                .to_owned(),
                        )
                    })?;
            if txn.driver.generation() != active_generation {
                return Err(StorageError::Unsatisfiable(
                    "candidate must be unbound before cutover".to_owned(),
                ));
            }
            if txn.bootstrap_read(CANDIDATE_FINALIZE_STATE_KEY)?.as_deref() != Some(b"running")
                || txn
                    .bootstrap_read(CANDIDATE_MATERIALIZE_STATE_KEY)?
                    .as_deref()
                    != Some(b"complete")
            {
                return Err(StorageError::Unsatisfiable(
                    "candidate target materialization has not completed".to_owned(),
                ));
            }
            let (target, target_setup) = txn.candidate_target(schema)?;
            let previous_tables = lock(&txn.store().tables).clone();
            if let Err(error) = txn.candidate_publish(
                schema,
                generation,
                active_generation,
                &target,
                &target_setup,
            ) {
                *lock(&txn.store().tables) = previous_tables;
                return Err(error);
            }
            Ok(())
        })
    }
}

#[derive(Clone, Copy)]
pub struct CopyPhase<'a> {
    pub(super) scope: Scope<'a>,
}

impl CopyPhase<'_> {
    pub fn step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        self.scope.run(|txn| {
            txn.ensure_candidate(generation)?;
            let source_generation =
                txn.bootstrap_i64_read(CANDIDATE_SOURCE_KEY)?
                    .ok_or_else(|| {
                        StorageError::IncompatibleStore(
                    "candidate source generation is missing; the active store was preserved"
                        .to_owned(),
                )
                    })?;
            if txn.bootstrap_contract_read(ACTIVE_CONTRACT_KEY)?.is_none() {
                return Err(StorageError::IncompatibleStore(
                    "active contract is missing; the active store was preserved".to_owned(),
                ));
            }
            if txn
                .bootstrap_contract_read(CANDIDATE_CONTRACT_KEY)?
                .is_none()
            {
                return Err(StorageError::IncompatibleStore(
                    "candidate contract is missing; the active store was preserved".to_owned(),
                ));
            }
            txn.candidate_origin_copy_step(source_generation, generation)
        })
    }
}

#[derive(Clone, Copy)]
pub struct MaterializePhase<'a> {
    pub(super) scope: Scope<'a>,
}

impl MaterializePhase<'_> {
    pub fn step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        self.scope.run(|txn| {
            txn.ensure_candidate(generation)?;
            if txn.driver.generation() != generation {
                return Err(StorageError::Unsatisfiable(
                    "candidate materialization requires that generation to be bound".to_owned(),
                ));
            }
            txn.materialize_candidate_step(generation)
        })
    }
}

#[derive(Clone, Copy)]
pub struct DeletePhase<'a> {
    pub(super) scope: Scope<'a>,
}

impl DeletePhase<'_> {
    pub fn step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        self.scope.run(|txn| {
            if txn.bootstrap_i64_read(ACTIVE_GENERATION_KEY)? == Some(generation) {
                return Err(StorageError::Unsatisfiable(
                    "published active generation cannot be deleted".to_owned(),
                ));
            }
            if generation == txn.driver.generation() {
                return Err(StorageError::Unsatisfiable(
                    "currently bound generation cannot be deleted".to_owned(),
                ));
            }
            let stale_candidate =
                txn.bootstrap_i64_read(CANDIDATE_GENERATION_KEY)? == Some(generation);
            let deleted_generation = txn.deleted_generations_read()?.contains(&generation);
            if !stale_candidate && !deleted_generation {
                return Err(StorageError::Unsatisfiable(
                    "generation is neither deleted nor an authorized stale candidate".to_owned(),
                ));
            }
            if stale_candidate
                && txn.bootstrap_read(CANDIDATE_DELETE_STATE_KEY)?.as_deref() != Some(b"authorized")
            {
                return Err(StorageError::Unsatisfiable(
                    "live candidate generation cannot be deleted".to_owned(),
                ));
            }
            let has_origins = txn
                .driver
                .run_row(
                    HAS_ORIGIN_GENERATION,
                    vec![Value::from_i64(generation)],
                    |_| Ok(()),
                )?
                .is_some();
            if has_origins {
                let deleted = txn.atomic(|| {
                    txn.driver.execute(
                        DELETE_ORIGIN_GENERATION_PAGE,
                        vec![Value::from_i64(generation)],
                    )?;
                    Ok(txn.driver.changes())
                })?;
                return Ok(MigrationStep {
                    done: false,
                    records: usize::try_from(deleted).unwrap_or(usize::MAX),
                });
            }
            let prefix = format!("g{generation}__");
            if let Some(table) = txn
                .store()
                .read_tables()?
                .into_iter()
                .find(|table| table.starts_with(&prefix))
            {
                txn.atomic(|| txn.driver.execute(&drop_table(&table), Vec::new()))?;
                return Ok(MigrationStep {
                    done: false,
                    records: 1,
                });
            }
            let payload = txn.origin_payload_cleanup_step(generation)?;
            if !payload.done {
                return Ok(payload);
            }
            txn.atomic(|| {
                if stale_candidate {
                    if txn.bootstrap_i64_read(CANDIDATE_GENERATION_KEY)? != Some(generation) {
                        return Err(StorageError::IncompatibleStore(
                            "stale candidate changed during cleanup".to_owned(),
                        ));
                    }
                    txn.candidate_metadata_clear()
                } else {
                    let mut deleted = txn.deleted_generations_read()?;
                    deleted.retain(|candidate| *candidate != generation);
                    txn.deleted_generations_write(&deleted)
                }?;
                for key in [
                    PAYLOAD_CLEANUP_GENERATION_KEY,
                    PAYLOAD_CLEANUP_STATE_KEY,
                    PAYLOAD_CLEANUP_CURSOR_KEY,
                ] {
                    txn.driver
                        .execute(DELETE_BOOTSTRAP, vec![text_value(key)])?;
                }
                txn.driver
                    .execute(CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())
            })?;
            Ok(MigrationStep {
                done: true,
                records: 0,
            })
        })
    }
}

#[derive(Clone, Copy)]
pub struct RecordDisposition<'a> {
    pub(super) scope: Scope<'a>,
}

impl RecordDisposition<'_> {
    #[allow(clippy::too_many_arguments)]
    pub fn write(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
        migration_id: &str,
        reason: &str,
        discard: bool,
    ) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.ensure_candidate(generation)?;
            let disposition = Disposition {
                migration_id,
                reason,
                discard,
            };
            txn.atomic(|| {
                txn.migration_record_disposition_write(
                    generation,
                    identity_key,
                    kind,
                    record_key,
                    disposition,
                )
            })
        })
    }
}

#[derive(Clone, Copy)]
pub struct Policy<'a> {
    pub(super) scope: Scope<'a>,
}

impl Policy<'_> {
    pub fn write(&self, generation: i64, policy_json: &str) -> Result<bool, StorageError> {
        self.scope.run(|txn| {
        txn.ensure_candidate(generation)?;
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
        let state = txn
            .bootstrap_read(sql::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY)?
            .and_then(|value| String::from_utf8(value).ok())
            .unwrap_or_else(|| "collecting".to_owned());
        if state == "complete" {
            return Ok(true);
        }
        if state == "collecting" {
            return txn.atomic(|| {
                for (identity, commit_seq) in &thresholds {
                    txn.queue_policy_threshold_write(generation, identity, *commit_seq)?;
                }
                if let Some(cursor) = &collection_cursor {
                    txn.queue_policy_cursor_write(cursor, None)?;
                }
                if !collect_complete {
                    return Ok(false);
                }
                let has_threshold = txn.driver.run_row(
                    sql::bootstrap::HAS_ORIGIN_KIND,
                    vec![
                        Value::from_i64(generation),
                        Value::from_i64(OriginKind::CandidatePolicy as i64),
                    ],
                    |_| Ok(()),
                )?;
                let complete = has_threshold.is_none();
                txn.write_bootstrap(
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
            "associate" => txn.queue_policy_association_page(generation),
            "apply" => txn.queue_policy_apply_page(generation),
            "cleanup" => txn.queue_policy_cleanup_page(generation),
            other => Err(StorageError::IncompatibleStore(format!(
                "candidate queue policy phase is invalid: {other}"
            ))),
        }
        })
    }

    pub fn read(&self, generation: i64) -> Result<String, StorageError> {
        self.scope.run(|txn| {
            txn.ensure_candidate(generation)?;
            let state = txn
                .bootstrap_read(sql::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY)?
                .and_then(|value| String::from_utf8(value).ok())
                .unwrap_or_else(|| "collecting".to_owned());
            let cursor = txn.queue_policy_cursor_read()?;
            serde_json::to_string(&serde_json::json!({
                "done": state == "complete",
                "state": state,
                "cursor": (cursor.origin != OriginCursor::default())
                    .then(|| origin_cursor_json(&cursor.origin)),
            }))
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
        })
    }
}
