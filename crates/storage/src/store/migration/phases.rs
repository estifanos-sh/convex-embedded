#![allow(clippy::wildcard_imports)]

use crate::sql::bootstrap::{
    ACTIVE_CONTRACT_KEY, ACTIVE_GENERATION_KEY, ACTIVE_SETUP_HASH_KEY, BOOTSTRAP,
    CANDIDATE_CONTRACT_KEY, CANDIDATE_COPY_CURSOR_KEY, CANDIDATE_COPY_STATE_KEY,
    CANDIDATE_DELETE_STATE_KEY, CANDIDATE_FINALIZE_STATE_KEY, CANDIDATE_GENERATION_KEY,
    CANDIDATE_MATERIALIZE_CURSOR_KEY, CANDIDATE_MATERIALIZE_STATE_KEY,
    CANDIDATE_QUEUE_POLICY_CURSOR_KEY, CANDIDATE_QUEUE_POLICY_STATE_KEY, CANDIDATE_SETUP_HASH_KEY,
    CANDIDATE_SETUP_STATE_KEY, CANDIDATE_SOURCE_KEY, CLEAR_ORIGIN_PAYLOAD_REACHABLE,
    DELETED_GENERATIONS_KEY, DELETE_BOOTSTRAP, DELETE_ORIGIN_GENERATION_PAGE,
    HAS_ORIGIN_GENERATION, NEXT_GENERATION_KEY, PAYLOAD_CLEANUP_CURSOR_KEY,
    PAYLOAD_CLEANUP_GENERATION_KEY, PAYLOAD_CLEANUP_STATE_KEY, ROLLBACK,
};
use crate::sql::core::drop_table;
use crate::store::documents::TableRuntime;
use crate::store::*;

/// The active generation as every prepared candidate reports it.
struct MigrationSource {
    active_generation: i64,
    schema: StoreSchema,
    contract_hash: String,
    target_contract_hash: String,
    deleted_generations: Vec<i64>,
}

impl MigrationSource {
    /// The candidate at `generation` with nothing required, nothing resumed, and setup complete.
    fn candidate(self, generation: i64) -> MigrationCandidate {
        MigrationCandidate {
            active_generation: self.active_generation,
            candidate_generation: generation,
            cleanup_generation: None,
            source_schema: self.schema,
            setup_complete: true,
            source_contract_hash: self.contract_hash,
            target_contract_hash: self.target_contract_hash,
            deleted_generations: self.deleted_generations,
            required: false,
            resumed: false,
        }
    }
}

struct ActiveStore {
    contract: StoreContract,
    generation: i64,
    schema: StoreSchema,
    deleted_generations: Vec<i64>,
}

impl EmbeddedStore {
    pub fn migration_prepare(
        &self,
        schema: &StoreSchema,
    ) -> Result<MigrationCandidate, StorageError> {
        validate_store_schema(schema)?;
        let target = StoreContract::for_schema(schema);
        let target_contract_hash = target
            .hash()
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let guard = lock(&self.operation_lock);
        let existing_tables = self.read_tables()?;
        if existing_tables.is_empty() {
            let base_schema = self.store_create_unlocked(schema, &existing_tables)?;
            if !schema.setup_hash.is_empty() {
                drop(guard);
                return self.migration_prepare(schema);
            }
            let generation = self.driver.generation();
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
        } = self.active_store_unlocked(&existing_tables)?;
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        let active_setup_hash = self.setup_hash_read_unlocked(ACTIVE_SETUP_HASH_KEY)?;
        let target_setup_hash = Self::target_setup_hash(&active_setup_hash, schema);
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
            self.validate_physical_schema_unlocked(schema)?;
            self.activate_schema_unlocked(schema)?;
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
        if let Some(candidate_generation) = self.candidate_resume_unlocked(
            schema,
            active_generation,
            &target_json,
            &target_setup_hash,
        )? {
            let setup_complete = matches!(
                self.bootstrap_read_unlocked(CANDIDATE_SETUP_STATE_KEY)?
                    .as_deref(),
                Some(b"complete" | b"skipped")
            );
            return Ok(MigrationCandidate {
                setup_complete,
                required: true,
                resumed: true,
                ..source.candidate(candidate_generation)
            });
        }
        if let Some(stale) = self.candidate_stale_unlocked(active_generation)? {
            return Ok(MigrationCandidate {
                cleanup_generation: Some(stale),
                ..source.candidate(stale)
            });
        }
        let candidate_generation = self.candidate_create_unlocked(
            schema,
            active_generation,
            &target_json,
            &target_setup_hash,
        )?;
        Ok(MigrationCandidate {
            setup_complete: target_setup_hash.is_empty(),
            required: true,
            ..source.candidate(candidate_generation)
        })
    }

    /// Lay out an empty store for `schema` without its setup hash; the schema as stored.
    fn store_create_unlocked(
        &self,
        schema: &StoreSchema,
        existing_tables: &[String],
    ) -> Result<StoreSchema, StorageError> {
        let mut base_schema = schema.clone();
        base_schema.setup_hash.clear();
        let signature = base_schema.hash.clone();
        let manifest = serde_json::to_string(&base_schema)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.replace_store_unlocked(&base_schema, &signature, &manifest, existing_tables)?;
        self.validate_physical_schema_unlocked(&base_schema)?;
        self.activate_schema_unlocked(&base_schema)?;
        Ok(base_schema)
    }

    /// Bind the driver to the bootstrapped active generation and read what it holds.
    fn active_store_unlocked(
        &self,
        existing_tables: &[String],
    ) -> Result<ActiveStore, StorageError> {
        if !existing_tables.iter().any(|table| table == BOOTSTRAP) {
            return Err(StorageError::IncompatibleStore(
                "the store has no current bootstrap layout; the store was preserved".to_owned(),
            ));
        }
        let resolved_generation = self
            .bootstrap_i64_read_unlocked(ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })?;
        self.driver.generation_write(resolved_generation);
        let generation = self.driver.generation();
        let schema = self.stored_schema_manifest_unlocked()?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "active generation has no stored schema manifest; the store was preserved"
                    .to_owned(),
            )
        })?;
        let deleted_generations = self.deleted_generations_read_unlocked()?;
        let contract = self
            .bootstrap_contract_read_unlocked(ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active contract; the store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_current_layout(&contract) || contract.app_schema_hash != schema.hash {
            return Err(StorageError::IncompatibleStore(
                "the active contract does not match the current exact physical layout and schema; the store was preserved"
                .to_owned(),
            ));
        }
        Ok(ActiveStore {
            contract,
            generation,
            schema,
            deleted_generations,
        })
    }

    /// The generation of a candidate already prepared for this exact target, with its projection
    /// rebuilt when a finalize was interrupted; `None` when no such candidate exists.
    fn candidate_resume_unlocked(
        &self,
        schema: &StoreSchema,
        active_generation: i64,
        target_json: &[u8],
        target_setup_hash: &str,
    ) -> Result<Option<i64>, StorageError> {
        let resume = self
            .bootstrap_i64_read_unlocked(CANDIDATE_GENERATION_KEY)?
            .zip(self.bootstrap_i64_read_unlocked(CANDIDATE_SOURCE_KEY)?)
            .filter(|(_, source)| *source == active_generation)
            .filter(|_| {
                self.bootstrap_read_unlocked(CANDIDATE_CONTRACT_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(target_json)
            })
            .filter(|_| {
                self.bootstrap_read_unlocked(CANDIDATE_SETUP_HASH_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(target_setup_hash.as_bytes())
            })
            .filter(|_| {
                self.bootstrap_read_unlocked(CANDIDATE_DELETE_STATE_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    != Some(b"authorized")
            });
        let Some((candidate_generation, _)) = resume else {
            return Ok(None);
        };
        if self
            .bootstrap_read_unlocked(CANDIDATE_FINALIZE_STATE_KEY)?
            .as_deref()
            == Some(b"running")
        {
            let previous_generation = self.driver.generation();
            self.driver.generation_write(candidate_generation);
            let rebuilt = self.reset_candidate_projection_unlocked(schema, candidate_generation);
            self.driver.generation_write(previous_generation);
            rebuilt?;
            self.write_bootstrap_unlocked(CANDIDATE_FINALIZE_STATE_KEY, b"pending")?;
        }
        Ok(Some(candidate_generation))
    }

    /// The generation of a candidate prepared for another target, its deletion authorized.
    fn candidate_stale_unlocked(
        &self,
        active_generation: i64,
    ) -> Result<Option<i64>, StorageError> {
        let Some(stale) = self.bootstrap_i64_read_unlocked(CANDIDATE_GENERATION_KEY)? else {
            return Ok(None);
        };
        if stale <= active_generation {
            return Err(StorageError::IncompatibleStore(
                "candidate generation metadata is not ahead of the active generation; the store was preserved"
                    .to_owned(),
            ));
        }
        if self
            .bootstrap_read_unlocked(CANDIDATE_DELETE_STATE_KEY)?
            .as_deref()
            != Some(b"authorized")
        {
            self.transaction_unlocked(|| {
                self.write_bootstrap_unlocked(CANDIDATE_DELETE_STATE_KEY, b"authorized")
            })?;
        }
        Ok(Some(stale))
    }

    /// Lay out the next generation for `schema` and record it as the pending candidate.
    fn candidate_create_unlocked(
        &self,
        schema: &StoreSchema,
        active_generation: i64,
        target_json: &[u8],
        target_setup_hash: &str,
    ) -> Result<i64, StorageError> {
        let candidate_generation = self
            .bootstrap_i64_read_unlocked(NEXT_GENERATION_KEY)?
            .unwrap_or_else(|| active_generation.saturating_add(1));
        if candidate_generation <= active_generation {
            return Err(StorageError::IncompatibleStore(
                "candidate generation metadata is not ahead of the active generation; the store was preserved"
                    .to_owned(),
            ));
        }
        let schema_manifest = serde_json::to_string(schema)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let previous_generation = self.driver.generation();
        self.transaction_begin_unlocked()?;
        let written = (|| {
            self.driver.generation_write(candidate_generation);
            self.create_system_schema_unlocked()?;
            self.create_doc_schema_unlocked(schema)?;
            self.write_meta_unlocked(SCHEMA_SIGNATURE_KEY, &schema.hash)?;
            self.write_meta_unlocked(SCHEMA_MANIFEST_KEY, &schema_manifest)?;
            self.write_bootstrap_unlocked(
                CANDIDATE_GENERATION_KEY,
                candidate_generation.to_string().as_bytes(),
            )?;
            self.write_bootstrap_unlocked(
                CANDIDATE_SOURCE_KEY,
                active_generation.to_string().as_bytes(),
            )?;
            self.write_bootstrap_unlocked(CANDIDATE_CONTRACT_KEY, target_json)?;
            self.write_bootstrap_unlocked(CANDIDATE_SETUP_HASH_KEY, target_setup_hash.as_bytes())?;
            self.write_bootstrap_unlocked(CANDIDATE_COPY_STATE_KEY, b"pending")?;
            self.write_bootstrap_unlocked(CANDIDATE_MATERIALIZE_STATE_KEY, b"pending")?;
            self.write_bootstrap_unlocked(
                CANDIDATE_SETUP_STATE_KEY,
                if target_setup_hash.is_empty() {
                    b"skipped"
                } else {
                    b"pending"
                },
            )?;
            self.write_bootstrap_unlocked(CANDIDATE_FINALIZE_STATE_KEY, b"pending")?;
            self.write_bootstrap_unlocked(CANDIDATE_QUEUE_POLICY_STATE_KEY, b"collecting")?;
            for key in [
                CANDIDATE_DELETE_STATE_KEY,
                CANDIDATE_COPY_CURSOR_KEY,
                CANDIDATE_MATERIALIZE_CURSOR_KEY,
                CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
            ] {
                self.driver
                    .execute(DELETE_BOOTSTRAP, vec![text_value(key)])?;
            }
            self.write_bootstrap_unlocked(
                NEXT_GENERATION_KEY,
                candidate_generation
                    .saturating_add(1)
                    .to_string()
                    .as_bytes(),
            )?;
            Ok(())
        })();
        self.driver.generation_write(previous_generation);
        match written {
            Ok(()) => self.commit_transaction_unlocked()?,
            Err(error) => {
                let rolled = self.driver.execute(ROLLBACK, Vec::new());
                return Err(combine_rollback(error, rolled));
            }
        }
        Ok(candidate_generation)
    }

    pub fn migration_bind_prepare(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        let active_generation = self
            .bootstrap_i64_read_unlocked(ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })?;
        if self.driver.generation() != active_generation {
            return Err(StorageError::Unsatisfiable(
                "cannot bind a candidate while another store generation is active".to_owned(),
            ));
        }
        let active_tables = lock(&self.tables).clone();
        self.driver.generation_write(generation);
        if let Err(error) = self.create_doc_schema_unlocked(schema) {
            self.driver.generation_write(active_generation);
            return Err(error);
        }
        if let Err(error) = self.activate_schema_unlocked(schema) {
            self.driver.generation_write(active_generation);
            *lock(&self.tables) = active_tables;
            return Err(error);
        }
        Ok(())
    }

    pub fn migration_unbind(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let bound_generation = self.driver.generation();
        let bound_tables = lock(&self.tables).clone();
        let active_generation = self
            .bootstrap_i64_read_unlocked(ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })?;
        self.driver.generation_write(active_generation);
        let active_schema = self.stored_schema_manifest_unlocked()?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "active generation has no stored schema manifest; the store was preserved"
                    .to_owned(),
            )
        })?;
        if let Err(error) = self.activate_schema_unlocked(&active_schema) {
            self.driver.generation_write(bound_generation);
            *lock(&self.tables) = bound_tables;
            return Err(error);
        }
        Ok(())
    }

    pub fn migration_setup_complete(&self, generation: i64) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        if self.driver.generation() != generation {
            return Err(StorageError::Unsatisfiable(
                "candidate setup can complete only while that generation is bound".to_owned(),
            ));
        }
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(CANDIDATE_SETUP_STATE_KEY, b"complete")
        })
    }

    pub fn migration_copy_step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        let source_generation = self
            .bootstrap_i64_read_unlocked(CANDIDATE_SOURCE_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate source generation is missing; the active store was preserved"
                        .to_owned(),
                )
            })?;
        if self
            .bootstrap_contract_read_unlocked(ACTIVE_CONTRACT_KEY)?
            .is_none()
        {
            return Err(StorageError::IncompatibleStore(
                "active contract is missing; the active store was preserved".to_owned(),
            ));
        }
        if self
            .bootstrap_contract_read_unlocked(CANDIDATE_CONTRACT_KEY)?
            .is_none()
        {
            return Err(StorageError::IncompatibleStore(
                "candidate contract is missing; the active store was preserved".to_owned(),
            ));
        }
        self.candidate_origin_copy_step_unlocked(source_generation, generation)
    }

    pub fn migration_finalize_prepare(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        validate_store_schema(schema)?;
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        if self.bootstrap_i64_read_unlocked(ACTIVE_GENERATION_KEY)?
            != Some(self.driver.generation())
        {
            return Err(StorageError::Unsatisfiable(
                "candidate setup must be unbound before cutover".to_owned(),
            ));
        }
        self.candidate_target_unlocked(schema)?;
        if !matches!(
            self.bootstrap_read_unlocked(CANDIDATE_SETUP_STATE_KEY)?
                .as_deref(),
            Some(b"complete" | b"skipped")
        ) {
            return Err(StorageError::Unsatisfiable(
                "candidate app setup has not completed".to_owned(),
            ));
        }
        if self
            .bootstrap_read_unlocked(CANDIDATE_QUEUE_POLICY_STATE_KEY)?
            .as_deref()
            != Some(b"complete")
        {
            return Err(StorageError::Unsatisfiable(
                "candidate queued-mutation policy has not completed".to_owned(),
            ));
        }
        let finalize_state = self
            .bootstrap_read_unlocked(CANDIDATE_FINALIZE_STATE_KEY)?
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
        let previous_generation = self.driver.generation();
        let previous_tables = lock(&self.tables).clone();
        *lock(&self.tables) = schema
            .tables
            .iter()
            .map(|table| {
                (
                    table.name.clone(),
                    Arc::new(TableRuntime::new(table.clone())),
                )
            })
            .collect();
        self.driver.generation_write(generation);
        let reset = self.transaction_unlocked(|| {
            self.reset_candidate_projection_unlocked(schema, generation)?;
            self.write_bootstrap_unlocked(CANDIDATE_FINALIZE_STATE_KEY, b"running")
        });
        self.driver.generation_write(previous_generation);
        *lock(&self.tables) = previous_tables;
        reset
    }

    pub fn migration_cutover(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        validate_store_schema(schema)?;
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        let active_generation = self
            .bootstrap_i64_read_unlocked(ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the active store was preserved".to_owned(),
                )
            })?;
        if self.driver.generation() != active_generation {
            return Err(StorageError::Unsatisfiable(
                "candidate must be unbound before cutover".to_owned(),
            ));
        }
        if self
            .bootstrap_read_unlocked(CANDIDATE_FINALIZE_STATE_KEY)?
            .as_deref()
            != Some(b"running")
            || self
                .bootstrap_read_unlocked(CANDIDATE_MATERIALIZE_STATE_KEY)?
                .as_deref()
                != Some(b"complete")
        {
            return Err(StorageError::Unsatisfiable(
                "candidate target materialization has not completed".to_owned(),
            ));
        }
        let (target, target_setup) = self.candidate_target_unlocked(schema)?;
        let previous_tables = lock(&self.tables).clone();
        if let Err(error) = self.candidate_publish_unlocked(
            schema,
            generation,
            active_generation,
            &target,
            &target_setup,
        ) {
            *lock(&self.tables) = previous_tables;
            return Err(error);
        }
        Ok(())
    }

    /// The contract and setup hash `schema` targets, once the prepared candidate still matches
    /// them and the active contract still passes the leader fence.
    fn candidate_target_unlocked(
        &self,
        schema: &StoreSchema,
    ) -> Result<(StoreContract, String), StorageError> {
        let candidate_target = self
            .bootstrap_contract_read_unlocked(CANDIDATE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate target contract is missing; the active store was preserved"
                        .to_owned(),
                )
            })?;
        let target = StoreContract::for_schema(schema);
        let active = self
            .bootstrap_contract_read_unlocked(ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "active contract is missing; the active store was preserved".to_owned(),
                )
            })?;
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        let active_setup = self.setup_hash_read_unlocked(ACTIVE_SETUP_HASH_KEY)?;
        let target_setup = Self::target_setup_hash(&active_setup, schema);
        let candidate_setup = self.setup_hash_read_unlocked(CANDIDATE_SETUP_HASH_KEY)?;
        if candidate_target != target {
            return Err(StorageError::IncompatibleStore(
                "candidate contract no longer matches the target".to_owned(),
            ));
        }
        if candidate_setup != target_setup {
            return Err(StorageError::IncompatibleStore(
                "candidate setup plan no longer matches the target; the active store was preserved"
                    .to_owned(),
            ));
        }
        Ok((target, target_setup))
    }

    /// Bind the candidate's tables, validate its physical schema, then switch the bootstrap to
    /// it under `PRAGMA synchronous = FULL`. The driver is back on the previous generation after
    /// any failure; the caller restores the previous tables.
    fn candidate_publish_unlocked(
        &self,
        schema: &StoreSchema,
        generation: i64,
        active_generation: i64,
        target: &StoreContract,
        target_setup: &str,
    ) -> Result<(), StorageError> {
        let previous_generation = self.driver.generation();
        *lock(&self.tables) = schema
            .tables
            .iter()
            .map(|table| {
                (
                    table.name.clone(),
                    Arc::new(TableRuntime::new(table.clone())),
                )
            })
            .collect();
        self.driver.generation_write(generation);
        let highs = self
            .validate_physical_schema_unlocked(schema)
            .and_then(|()| {
                Ok((
                    self.commit_seq_high_unlocked()?,
                    self.creation_time_high_unlocked()?,
                ))
            });
        self.driver.generation_write(previous_generation);
        let (candidate_max_commit_seq, candidate_high) = highs?;

        self.driver
            .execute("PRAGMA synchronous = FULL", Vec::new())?;
        let cutover = serde_json::to_vec(target)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
            .and_then(|contract| {
                self.transaction_unlocked(|| {
                    self.bootstrap_activate_unlocked(
                        active_generation,
                        generation,
                        &contract,
                        target_setup,
                    )
                })
            });
        drop(
            self.driver
                .execute("PRAGMA synchronous = NORMAL", Vec::new()),
        );
        cutover?;
        self.driver.generation_write(generation);
        lock(&self.plans).clear();
        self.reset_commit_seq_cache(candidate_max_commit_seq);
        lock(&self.clock).observe(candidate_high);
        *lock(&self.replica_id) = None;
        self.driver.clear_statements();
        Ok(())
    }

    fn bootstrap_activate_unlocked(
        &self,
        active_generation: i64,
        generation: i64,
        contract: &[u8],
        target_setup: &str,
    ) -> Result<(), StorageError> {
        if self.bootstrap_i64_read_unlocked(ACTIVE_GENERATION_KEY)? != Some(active_generation) {
            return Err(StorageError::IncompatibleStore(
                "active generation changed during migration".to_owned(),
            ));
        }
        self.write_bootstrap_unlocked(ACTIVE_GENERATION_KEY, generation.to_string().as_bytes())?;
        self.write_bootstrap_unlocked(ACTIVE_CONTRACT_KEY, contract)?;
        self.write_bootstrap_unlocked(ACTIVE_SETUP_HASH_KEY, target_setup.as_bytes())?;
        let mut deleted = self.deleted_generations_read_unlocked()?;
        if !deleted.contains(&active_generation) {
            deleted.push(active_generation);
        }
        self.deleted_generations_write_unlocked(&deleted)?;
        for key in [
            CANDIDATE_GENERATION_KEY,
            CANDIDATE_SOURCE_KEY,
            CANDIDATE_CONTRACT_KEY,
            CANDIDATE_SETUP_HASH_KEY,
            CANDIDATE_COPY_STATE_KEY,
            CANDIDATE_MATERIALIZE_STATE_KEY,
            CANDIDATE_SETUP_STATE_KEY,
            CANDIDATE_FINALIZE_STATE_KEY,
            CANDIDATE_COPY_CURSOR_KEY,
            CANDIDATE_MATERIALIZE_CURSOR_KEY,
            CANDIDATE_QUEUE_POLICY_STATE_KEY,
            CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
            CANDIDATE_DELETE_STATE_KEY,
        ] {
            self.driver
                .execute(DELETE_BOOTSTRAP, vec![text_value(key)])?;
        }
        Ok(())
    }
    pub fn migration_materialize_step(
        &self,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        if self.driver.generation() != generation {
            return Err(StorageError::Unsatisfiable(
                "candidate materialization requires that generation to be bound".to_owned(),
            ));
        }
        self.materialize_candidate_step_unlocked(generation)
    }

    pub fn migration_delete_step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        let _guard = lock(&self.operation_lock);
        if self.bootstrap_i64_read_unlocked(ACTIVE_GENERATION_KEY)? == Some(generation) {
            return Err(StorageError::Unsatisfiable(
                "published active generation cannot be deleted".to_owned(),
            ));
        }
        if generation == self.driver.generation() {
            return Err(StorageError::Unsatisfiable(
                "currently bound generation cannot be deleted".to_owned(),
            ));
        }
        let stale_candidate =
            self.bootstrap_i64_read_unlocked(CANDIDATE_GENERATION_KEY)? == Some(generation);
        let deleted_generation = self
            .deleted_generations_read_unlocked()?
            .contains(&generation);
        if !stale_candidate && !deleted_generation {
            return Err(StorageError::Unsatisfiable(
                "generation is neither deleted nor an authorized stale candidate".to_owned(),
            ));
        }
        if stale_candidate
            && self
                .bootstrap_read_unlocked(CANDIDATE_DELETE_STATE_KEY)?
                .as_deref()
                != Some(b"authorized")
        {
            return Err(StorageError::Unsatisfiable(
                "live candidate generation cannot be deleted".to_owned(),
            ));
        }
        let has_origins = self
            .driver
            .run_row(
                HAS_ORIGIN_GENERATION,
                vec![Value::from_i64(generation)],
                |_| Ok(()),
            )?
            .is_some();
        if has_origins {
            let deleted = self.transaction_unlocked(|| {
                self.driver.execute(
                    DELETE_ORIGIN_GENERATION_PAGE,
                    vec![Value::from_i64(generation)],
                )?;
                Ok(self.driver.changes())
            })?;
            return Ok(MigrationStep {
                done: false,
                records: usize::try_from(deleted).unwrap_or(usize::MAX),
            });
        }
        let prefix = format!("g{generation}__");
        if let Some(table) = self
            .read_tables()?
            .into_iter()
            .find(|table| table.starts_with(&prefix))
        {
            self.transaction_unlocked(|| self.driver.execute(&drop_table(&table), Vec::new()))?;
            return Ok(MigrationStep {
                done: false,
                records: 1,
            });
        }
        let payload = self.origin_payload_cleanup_step_unlocked(generation)?;
        if !payload.done {
            return Ok(payload);
        }
        self.transaction_unlocked(|| {
            if stale_candidate {
                if self.bootstrap_i64_read_unlocked(CANDIDATE_GENERATION_KEY)? != Some(generation) {
                    return Err(StorageError::IncompatibleStore(
                        "stale candidate changed during cleanup".to_owned(),
                    ));
                }
                self.candidate_metadata_clear_unlocked()
            } else {
                let mut deleted = self.deleted_generations_read_unlocked()?;
                deleted.retain(|candidate| *candidate != generation);
                self.deleted_generations_write_unlocked(&deleted)
            }?;
            for key in [
                PAYLOAD_CLEANUP_GENERATION_KEY,
                PAYLOAD_CLEANUP_STATE_KEY,
                PAYLOAD_CLEANUP_CURSOR_KEY,
            ] {
                self.driver
                    .execute(DELETE_BOOTSTRAP, vec![text_value(key)])?;
            }
            self.driver
                .execute(CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())
        })?;
        Ok(MigrationStep {
            done: true,
            records: 0,
        })
    }

    fn candidate_metadata_clear_unlocked(&self) -> Result<(), StorageError> {
        for key in [
            CANDIDATE_GENERATION_KEY,
            CANDIDATE_SOURCE_KEY,
            CANDIDATE_CONTRACT_KEY,
            CANDIDATE_SETUP_HASH_KEY,
            CANDIDATE_COPY_STATE_KEY,
            CANDIDATE_MATERIALIZE_STATE_KEY,
            CANDIDATE_SETUP_STATE_KEY,
            CANDIDATE_FINALIZE_STATE_KEY,
            CANDIDATE_COPY_CURSOR_KEY,
            CANDIDATE_MATERIALIZE_CURSOR_KEY,
            CANDIDATE_QUEUE_POLICY_STATE_KEY,
            CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
            CANDIDATE_DELETE_STATE_KEY,
        ] {
            self.driver
                .execute(DELETE_BOOTSTRAP, vec![text_value(key)])?;
        }
        Ok(())
    }

    fn deleted_generations_read_unlocked(&self) -> Result<Vec<i64>, StorageError> {
        let Some(bytes) = self.bootstrap_read_unlocked(DELETED_GENERATIONS_KEY)? else {
            return Ok(Vec::new());
        };
        let generations: Vec<i64> = serde_json::from_slice(&bytes).map_err(|error| {
            StorageError::IncompatibleStore(format!(
                "deleted generation metadata is corrupt: {error}"
            ))
        })?;
        if generations.iter().any(|generation| *generation < 0) {
            return Err(StorageError::IncompatibleStore(
                "deleted generation metadata contains a negative generation".to_owned(),
            ));
        }
        Ok(generations)
    }

    fn deleted_generations_write_unlocked(&self, generations: &[i64]) -> Result<(), StorageError> {
        let encoded = serde_json::to_vec(generations)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.write_bootstrap_unlocked(DELETED_GENERATIONS_KEY, &encoded)
    }
}
