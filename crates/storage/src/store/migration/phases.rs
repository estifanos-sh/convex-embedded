//! Migration phase entry points.
#![allow(clippy::wildcard_imports)]

use crate::store::*;

impl EmbeddedStore {
    /// Create or resume an isolated generation carrying the active originated ledger.
    #[allow(clippy::too_many_lines)]
    pub fn migration_prepare(
        &self,
        schema: &StoreSchema,
    ) -> Result<MigrationCandidate, StorageError> {
        validate_store_schema(schema)?;
        let target = StoreContract::for_schema(schema);
        let mut target_contract_hash = target
            .hash()
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let guard = lock(&self.operation_lock);
        let existing_tables = self.read_tables()?;
        if existing_tables.is_empty() {
            // A first-install setup action still needs an unpublished generation: seed an empty
            // active base contract, then re-enter normal candidate creation below. The action can
            // therefore fail or be interrupted without ever publishing partial seed data.
            let mut base_schema = schema.clone();
            let has_setup = !base_schema.setup_hash.is_empty();
            if has_setup {
                base_schema.setup_hash.clear();
            }
            let signature = base_schema.hash.clone();
            let manifest = serde_json::to_string(&base_schema)
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
            self.replace_store_unlocked(&base_schema, &signature, &manifest, &existing_tables)?;
            self.validate_physical_schema_unlocked(&base_schema)?;
            self.activate_schema_unlocked(&base_schema)?;
            if has_setup {
                drop(guard);
                return self.migration_prepare(schema);
            }
            return Ok(MigrationCandidate {
                active_generation: self.driver.generation(),
                candidate_generation: self.driver.generation(),
                cleanup_generation: None,
                source_schema: base_schema,
                setup_complete: true,
                source_contract_hash: target_contract_hash.clone(),
                target_contract_hash,
                deleted_generations: Vec::new(),
                required: false,
                resumed: false,
            });
        }
        if !existing_tables
            .iter()
            .any(|table| table == sql::bootstrap::BOOTSTRAP)
        {
            return Err(StorageError::IncompatibleStore(
                "the store has no current bootstrap layout; the store was preserved".to_owned(),
            ));
        }
        let resolved_generation = self
            .bootstrap_i64_read_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })?;
        self.driver.generation_write(resolved_generation);
        let active_generation = self.driver.generation();
        let source_schema = self.stored_schema_manifest_unlocked()?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "active generation has no stored schema manifest; the store was preserved"
                    .to_owned(),
            )
        })?;
        let deleted_generations = self.deleted_generations_read_unlocked()?;
        let active = self
            .bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active contract; the store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_current_layout(&active) || active.app_schema_hash != source_schema.hash
        {
            return Err(StorageError::IncompatibleStore(
                "the active contract does not match the current exact physical layout and schema; the store was preserved"
                .to_owned(),
            ));
        }
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        let active_setup_hash =
            self.setup_hash_read_unlocked(sql::bootstrap::ACTIVE_SETUP_HASH_KEY)?;
        let target_setup_hash = Self::target_setup_hash(&active_setup_hash, schema);
        target_contract_hash = target
            .hash()
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let source_contract_hash = active
            .hash()
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        if active.bootstrap_layout_hash != target.bootstrap_layout_hash {
            return Err(StorageError::IncompatibleStore(
                "the bootstrap layout fingerprint changed without a supported store-contract upgrade; the store was preserved"
                    .to_owned(),
            ));
        }
        if active.has_same_candidate_identity(&target) && target_setup_hash == active_setup_hash {
            self.validate_physical_schema_unlocked(schema)?;
            self.activate_schema_unlocked(schema)?;
            return Ok(MigrationCandidate {
                active_generation,
                candidate_generation: active_generation,
                cleanup_generation: None,
                source_schema,
                setup_complete: true,
                source_contract_hash,
                target_contract_hash,
                deleted_generations,
                required: false,
                resumed: false,
            });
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
        let resume = self
            .bootstrap_i64_read_unlocked(sql::bootstrap::CANDIDATE_GENERATION_KEY)?
            .zip(self.bootstrap_i64_read_unlocked(sql::bootstrap::CANDIDATE_SOURCE_KEY)?)
            .filter(|(_, source)| *source == active_generation)
            .filter(|_| {
                self.bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_CONTRACT_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(target_json.as_slice())
            })
            .filter(|_| {
                self.bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_SETUP_HASH_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(target_setup_hash.as_bytes())
            })
            .filter(|_| {
                self.bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_DELETE_STATE_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    != Some(b"authorized")
            });
        if let Some((candidate_generation, _)) = resume {
            // A process can die while finalization is rebuilding the candidate projection. Origins
            // remain authoritative for everything they can rebuild, so discard those unpublished
            // generation tables and recreate an empty target projection before the next bind.
            // Resetting only the cursor would replay non-idempotent system records (notably
            // mutations) over their partial prior copies.
            if self
                .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_FINALIZE_STATE_KEY)?
                .as_deref()
                == Some(b"running")
            {
                let previous_generation = self.driver.generation();
                self.driver.generation_write(candidate_generation);
                let rebuilt =
                    self.reset_candidate_projection_unlocked(schema, candidate_generation);
                self.driver.generation_write(previous_generation);
                rebuilt?;
                self.write_bootstrap_unlocked(
                    sql::bootstrap::CANDIDATE_FINALIZE_STATE_KEY,
                    b"pending",
                )?;
            }
            return Ok(MigrationCandidate {
                active_generation,
                candidate_generation,
                cleanup_generation: None,
                source_schema,
                setup_complete: matches!(
                    self.bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_SETUP_STATE_KEY)?
                        .as_deref(),
                    Some(b"complete" | b"skipped")
                ),
                source_contract_hash,
                target_contract_hash,
                deleted_generations,
                required: true,
                resumed: true,
            });
        }

        let stale_candidate =
            self.bootstrap_i64_read_unlocked(sql::bootstrap::CANDIDATE_GENERATION_KEY)?;
        if let Some(stale) = stale_candidate {
            if stale <= active_generation {
                return Err(StorageError::IncompatibleStore(
                    "candidate generation metadata is not ahead of the active generation; the store was preserved"
                        .to_owned(),
                ));
            }
            if self
                .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_DELETE_STATE_KEY)?
                .as_deref()
                != Some(b"authorized")
            {
                self.transaction_unlocked(|| {
                    self.write_bootstrap_unlocked(
                        sql::bootstrap::CANDIDATE_DELETE_STATE_KEY,
                        b"authorized",
                    )
                })?;
            }
            return Ok(MigrationCandidate {
                active_generation,
                candidate_generation: stale,
                cleanup_generation: Some(stale),
                source_schema,
                setup_complete: true,
                source_contract_hash,
                target_contract_hash,
                deleted_generations,
                required: false,
                resumed: false,
            });
        }
        let candidate_generation = self
            .bootstrap_i64_read_unlocked(sql::bootstrap::NEXT_GENERATION_KEY)?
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
                sql::bootstrap::CANDIDATE_GENERATION_KEY,
                candidate_generation.to_string().as_bytes(),
            )?;
            self.write_bootstrap_unlocked(
                sql::bootstrap::CANDIDATE_SOURCE_KEY,
                active_generation.to_string().as_bytes(),
            )?;
            self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_CONTRACT_KEY, &target_json)?;
            self.write_bootstrap_unlocked(
                sql::bootstrap::CANDIDATE_SETUP_HASH_KEY,
                target_setup_hash.as_bytes(),
            )?;
            self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_COPY_STATE_KEY, b"pending")?;
            self.write_bootstrap_unlocked(
                sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
                b"pending",
            )?;
            self.write_bootstrap_unlocked(
                sql::bootstrap::CANDIDATE_SETUP_STATE_KEY,
                if target_setup_hash.is_empty() {
                    b"skipped"
                } else {
                    b"pending"
                },
            )?;
            self.write_bootstrap_unlocked(
                sql::bootstrap::CANDIDATE_FINALIZE_STATE_KEY,
                b"pending",
            )?;
            self.write_bootstrap_unlocked(
                sql::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY,
                b"collecting",
            )?;
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(
                    sql::bootstrap::CANDIDATE_DELETE_STATE_KEY.to_owned(),
                )],
            )?;
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(
                    sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY.to_owned(),
                )],
            )?;
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(
                    sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY.to_owned(),
                )],
            )?;
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(
                    sql::bootstrap::CANDIDATE_QUEUE_POLICY_CURSOR_KEY.to_owned(),
                )],
            )?;
            self.write_bootstrap_unlocked(
                sql::bootstrap::NEXT_GENERATION_KEY,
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
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                return Err(combine_rollback(error, rolled));
            }
        }
        Ok(MigrationCandidate {
            active_generation,
            candidate_generation,
            cleanup_generation: None,
            source_schema,
            setup_complete: target_setup_hash.is_empty(),
            source_contract_hash,
            target_contract_hash,
            deleted_generations,
            required: true,
            resumed: false,
        })
    }

    /// Bind ordinary store reads and commits to a prepared candidate generation.
    ///
    /// The caller must unbind before committing or abandoning the candidate. This is deliberately
    /// a store phase, rather than a second raw-record API: a setup runner sees the usual document
    /// store and every one of its transactions is written into the unpublished generation.
    pub fn migration_bind_prepare(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        let active_generation = self
            .bootstrap_i64_read_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY)?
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

    /// Restore ordinary store reads and commits to the published generation after setup work.
    pub fn migration_unbind(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let bound_generation = self.driver.generation();
        let bound_tables = lock(&self.tables).clone();
        let active_generation = self
            .bootstrap_i64_read_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY)?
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

    /// Durably records that the app setup action returned successfully for this candidate.
    /// A crash before this transition reruns the idempotent action; a crash after it resumes at
    /// target finalization without repeating already-completed application work.
    pub fn migration_setup_complete(&self, generation: i64) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        if self.driver.generation() != generation {
            return Err(StorageError::Unsatisfiable(
                "candidate setup can complete only while that generation is bound".to_owned(),
            ));
        }
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_SETUP_STATE_KEY, b"complete")
        })
    }

    /// Copy at most one ledger page into an unpublished candidate.
    pub fn migration_copy_step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        let source_generation = self
            .bootstrap_i64_read_unlocked(sql::bootstrap::CANDIDATE_SOURCE_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate source generation is missing; the active store was preserved"
                        .to_owned(),
                )
            })?;
        if self
            .bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .is_none()
        {
            return Err(StorageError::IncompatibleStore(
                "active contract is missing; the active store was preserved".to_owned(),
            ));
        }
        if self
            .bootstrap_contract_read_unlocked(sql::bootstrap::CANDIDATE_CONTRACT_KEY)?
            .is_none()
        {
            return Err(StorageError::IncompatibleStore(
                "candidate contract is missing; the active store was preserved".to_owned(),
            ));
        }
        self.candidate_origin_copy_step_unlocked(source_generation, generation)
    }

    /// Reset the unpublished projection to the exact target schema in one durable transaction.
    /// Production callers then bind the target and advance bounded materialization steps.
    pub fn migration_finalize_prepare(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        validate_store_schema(schema)?;
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        if self.bootstrap_i64_read_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY)?
            != Some(self.driver.generation())
        {
            return Err(StorageError::Unsatisfiable(
                "candidate setup must be unbound before cutover".to_owned(),
            ));
        }
        let candidate_target = self
            .bootstrap_contract_read_unlocked(sql::bootstrap::CANDIDATE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate target contract is missing; the active store was preserved"
                        .to_owned(),
                )
            })?;
        let target = StoreContract::for_schema(schema);
        let active = self
            .bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "active contract is missing; the active store was preserved".to_owned(),
                )
            })?;
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        let active_setup = self.setup_hash_read_unlocked(sql::bootstrap::ACTIVE_SETUP_HASH_KEY)?;
        let target_setup = Self::target_setup_hash(&active_setup, schema);
        let candidate_setup =
            self.setup_hash_read_unlocked(sql::bootstrap::CANDIDATE_SETUP_HASH_KEY)?;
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
        if !matches!(
            self.bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_SETUP_STATE_KEY)?
                .as_deref(),
            Some(b"complete" | b"skipped")
        ) {
            return Err(StorageError::Unsatisfiable(
                "candidate app setup has not completed".to_owned(),
            ));
        }
        if self
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY)?
            .as_deref()
            != Some(b"complete")
        {
            return Err(StorageError::Unsatisfiable(
                "candidate queued-mutation policy has not completed".to_owned(),
            ));
        }
        let finalize_state = self
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_FINALIZE_STATE_KEY)?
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
        // Setup may have used source-only tables. Resetting, the materialization cursor, and the
        // running marker commit together, so a killed process observes either the workspace or a
        // clean target projection and never a half-reset generation.
        let reset = self.transaction_unlocked(|| {
            self.reset_candidate_projection_unlocked(schema, generation)?;
            self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_FINALIZE_STATE_KEY, b"running")
        });
        self.driver.generation_write(previous_generation);
        *lock(&self.tables) = previous_tables;
        reset
    }

    /// Atomically publish a fully materialized and validated target generation.
    #[allow(clippy::too_many_lines)]
    pub fn migration_cutover(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        validate_store_schema(schema)?;
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        let active_generation = self
            .bootstrap_i64_read_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY)?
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
            .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_FINALIZE_STATE_KEY)?
            .as_deref()
            != Some(b"running")
            || self
                .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY)?
                .as_deref()
                != Some(b"complete")
        {
            return Err(StorageError::Unsatisfiable(
                "candidate target materialization has not completed".to_owned(),
            ));
        }
        let candidate_target = self
            .bootstrap_contract_read_unlocked(sql::bootstrap::CANDIDATE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate target contract is missing; the active store was preserved"
                        .to_owned(),
                )
            })?;
        let target = StoreContract::for_schema(schema);
        let active = self
            .bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "active contract is missing; the active store was preserved".to_owned(),
                )
            })?;
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        let active_setup = self.setup_hash_read_unlocked(sql::bootstrap::ACTIVE_SETUP_HASH_KEY)?;
        let target_setup = Self::target_setup_hash(&active_setup, schema);
        let candidate_setup =
            self.setup_hash_read_unlocked(sql::bootstrap::CANDIDATE_SETUP_HASH_KEY)?;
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
        if let Err(error) = self.validate_physical_schema_unlocked(schema) {
            self.driver.generation_write(previous_generation);
            *lock(&self.tables) = previous_tables;
            return Err(error);
        }
        // Capture every fallible activation read while the candidate is still unpublished. Once
        // the pointer transaction commits, this function must return published semantics rather
        // than an ordinary error that could be mistaken for "the old generation is still active".
        let candidate_activation = (|| {
            Ok::<_, StorageError>((
                self.commit_seq_high_unlocked()?,
                self.creation_time_high_unlocked()?,
            ))
        })();
        let (candidate_max_commit_seq, candidate_high) = match candidate_activation {
            Ok(state) => state,
            Err(error) => {
                self.driver.generation_write(previous_generation);
                *lock(&self.tables) = previous_tables;
                return Err(error);
            }
        };
        let candidate_tables = lock(&self.tables).clone();
        self.driver.generation_write(previous_generation);

        if let Err(error) = self.driver.execute("PRAGMA synchronous = FULL", Vec::new()) {
            *lock(&self.tables) = previous_tables;
            return Err(error);
        }
        let contract = match serde_json::to_vec(&target) {
            Ok(contract) => contract,
            Err(error) => {
                drop(
                    self.driver
                        .execute("PRAGMA synchronous = NORMAL", Vec::new()),
                );
                *lock(&self.tables) = previous_tables;
                return Err(StorageError::Unsatisfiable(error.to_string()));
            }
        };
        let cutover = self.transaction_unlocked(|| {
            if self.bootstrap_i64_read_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY)?
                != Some(active_generation)
            {
                return Err(StorageError::IncompatibleStore(
                    "active generation changed during migration".to_owned(),
                ));
            }
            self.write_bootstrap_unlocked(
                sql::bootstrap::ACTIVE_GENERATION_KEY,
                generation.to_string().as_bytes(),
            )?;
            self.write_bootstrap_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY, &contract)?;
            self.write_bootstrap_unlocked(
                sql::bootstrap::ACTIVE_SETUP_HASH_KEY,
                target_setup.as_bytes(),
            )?;
            let mut deleted = self.deleted_generations_read_unlocked()?;
            if !deleted.contains(&active_generation) {
                deleted.push(active_generation);
            }
            self.deleted_generations_write_unlocked(&deleted)?;
            for key in [
                sql::bootstrap::CANDIDATE_GENERATION_KEY,
                sql::bootstrap::CANDIDATE_SOURCE_KEY,
                sql::bootstrap::CANDIDATE_CONTRACT_KEY,
                sql::bootstrap::CANDIDATE_SETUP_HASH_KEY,
                sql::bootstrap::CANDIDATE_COPY_STATE_KEY,
                sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
                sql::bootstrap::CANDIDATE_SETUP_STATE_KEY,
                sql::bootstrap::CANDIDATE_FINALIZE_STATE_KEY,
                sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY,
                sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY,
                sql::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY,
                sql::bootstrap::CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
                sql::bootstrap::CANDIDATE_DELETE_STATE_KEY,
            ] {
                self.driver.execute(
                    sql::bootstrap::DELETE_BOOTSTRAP,
                    vec![text_value(key.to_owned())],
                )?;
            }
            Ok(())
        });
        let normal = self
            .driver
            .execute("PRAGMA synchronous = NORMAL", Vec::new());
        if let Err(error) = cutover {
            *lock(&self.tables) = previous_tables;
            return Err(error);
        }
        // Durability was already provided by the FULL cutover transaction. Restoring the
        // connection's performance mode is best-effort and cannot roll publication back.
        drop(normal);
        self.driver.generation_write(generation);
        *lock(&self.tables) = candidate_tables;
        lock(&self.plans).clear();
        self.reset_commit_seq_cache(candidate_max_commit_seq);
        lock(&self.clock).observe(candidate_high);
        *lock(&self.replica_id) = None;
        self.driver.clear_statements();
        Ok(())
    }

    /// Materialize at most one originated-record page into the bound candidate generation.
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

    /// Remove a deleted generation after a later active generation has opened successfully.
    pub fn migration_delete_step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        let _guard = lock(&self.operation_lock);
        if self.bootstrap_i64_read_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY)?
            == Some(generation)
        {
            return Err(StorageError::Unsatisfiable(
                "published active generation cannot be deleted".to_owned(),
            ));
        }
        if generation == self.driver.generation() {
            return Err(StorageError::Unsatisfiable(
                "currently bound generation cannot be deleted".to_owned(),
            ));
        }
        let stale_candidate = self
            .bootstrap_i64_read_unlocked(sql::bootstrap::CANDIDATE_GENERATION_KEY)?
            == Some(generation);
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
                .bootstrap_read_unlocked(sql::bootstrap::CANDIDATE_DELETE_STATE_KEY)?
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
                sql::bootstrap::HAS_ORIGIN_GENERATION,
                vec![Value::from_i64(generation)],
                |_| Ok(()),
            )?
            .is_some();
        if has_origins {
            let deleted = self.transaction_unlocked(|| {
                self.driver.execute(
                    sql::bootstrap::DELETE_ORIGIN_GENERATION_PAGE,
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
            self.transaction_unlocked(|| {
                self.driver
                    .execute(&sql::core::drop_table(&table), Vec::new())
            })?;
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
                if self.bootstrap_i64_read_unlocked(sql::bootstrap::CANDIDATE_GENERATION_KEY)?
                    != Some(generation)
                {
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
                sql::bootstrap::PAYLOAD_CLEANUP_GENERATION_KEY,
                sql::bootstrap::PAYLOAD_CLEANUP_STATE_KEY,
                sql::bootstrap::PAYLOAD_CLEANUP_CURSOR_KEY,
            ] {
                self.driver.execute(
                    sql::bootstrap::DELETE_BOOTSTRAP,
                    vec![text_value(key.to_owned())],
                )?;
            }
            self.driver
                .execute(sql::bootstrap::CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())
        })?;
        Ok(MigrationStep {
            done: true,
            records: 0,
        })
    }

    fn candidate_metadata_clear_unlocked(&self) -> Result<(), StorageError> {
        for key in [
            sql::bootstrap::CANDIDATE_GENERATION_KEY,
            sql::bootstrap::CANDIDATE_SOURCE_KEY,
            sql::bootstrap::CANDIDATE_CONTRACT_KEY,
            sql::bootstrap::CANDIDATE_SETUP_HASH_KEY,
            sql::bootstrap::CANDIDATE_COPY_STATE_KEY,
            sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
            sql::bootstrap::CANDIDATE_SETUP_STATE_KEY,
            sql::bootstrap::CANDIDATE_FINALIZE_STATE_KEY,
            sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY,
            sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY,
            sql::bootstrap::CANDIDATE_QUEUE_POLICY_STATE_KEY,
            sql::bootstrap::CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
            sql::bootstrap::CANDIDATE_DELETE_STATE_KEY,
        ] {
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(key.to_owned())],
            )?;
        }
        Ok(())
    }

    fn deleted_generations_read_unlocked(&self) -> Result<Vec<i64>, StorageError> {
        let Some(bytes) = self.bootstrap_read_unlocked(sql::bootstrap::DELETED_GENERATIONS_KEY)?
        else {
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
        self.write_bootstrap_unlocked(sql::bootstrap::DELETED_GENERATIONS_KEY, &encoded)
    }
}
