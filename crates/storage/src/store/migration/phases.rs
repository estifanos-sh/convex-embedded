#![allow(clippy::wildcard_imports)]

use crate::sql::bootstrap::{
    ACTIVE_CONTRACT_KEY, ACTIVE_GENERATION_KEY, ACTIVE_SETUP_HASH_KEY, BOOTSTRAP,
    CANDIDATE_CONTRACT_KEY, CANDIDATE_COPY_CURSOR_KEY, CANDIDATE_COPY_STATE_KEY,
    CANDIDATE_DELETE_STATE_KEY, CANDIDATE_FINALIZE_STATE_KEY, CANDIDATE_GENERATION_KEY,
    CANDIDATE_MATERIALIZE_CURSOR_KEY, CANDIDATE_MATERIALIZE_STATE_KEY,
    CANDIDATE_QUEUE_POLICY_CURSOR_KEY, CANDIDATE_QUEUE_POLICY_STATE_KEY, CANDIDATE_SETUP_HASH_KEY,
    CANDIDATE_SETUP_STATE_KEY, CANDIDATE_SOURCE_KEY, DELETED_GENERATIONS_KEY, DELETE_BOOTSTRAP,
    NEXT_GENERATION_KEY, ROLLBACK,
};
use crate::store::documents::TableRuntime;
use crate::store::*;

/// The active generation as every prepared candidate reports it.
pub(crate) struct MigrationSource {
    pub(crate) active_generation: i64,
    pub(crate) schema: StoreSchema,
    pub(crate) contract_hash: String,
    pub(crate) target_contract_hash: String,
    pub(crate) deleted_generations: Vec<i64>,
}

impl MigrationSource {
    /// The candidate at `generation` with nothing required, nothing resumed, and setup complete.
    pub(crate) fn candidate(self, generation: i64) -> MigrationCandidate {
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

pub(crate) struct ActiveStore {
    pub(crate) contract: StoreContract,
    pub(crate) generation: i64,
    pub(crate) schema: StoreSchema,
    pub(crate) deleted_generations: Vec<i64>,
}

impl Txn<'_> {
    /// Lay out an empty store for `schema` without its setup hash; the schema as stored.
    pub(crate) fn store_create(
        &self,
        schema: &StoreSchema,
        existing_tables: &[String],
    ) -> Result<StoreSchema, StorageError> {
        let mut base_schema = schema.clone();
        base_schema.setup_hash.clear();
        let signature = base_schema.hash.clone();
        let manifest = serde_json::to_string(&base_schema)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.replace_store(&base_schema, &signature, &manifest, existing_tables)?;
        self.validate_physical_schema(&base_schema)?;
        self.activate_schema(&base_schema)?;
        Ok(base_schema)
    }

    /// Bind the driver to the bootstrapped active generation and read what it holds.
    pub(crate) fn active_store(
        &self,
        existing_tables: &[String],
    ) -> Result<ActiveStore, StorageError> {
        if !existing_tables.iter().any(|table| table == BOOTSTRAP) {
            return Err(StorageError::IncompatibleStore(
                "the store has no current bootstrap layout; the store was preserved".to_owned(),
            ));
        }
        let resolved_generation =
            self.bootstrap_i64_read(ACTIVE_GENERATION_KEY)?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "bootstrap has no active generation; the store was preserved".to_owned(),
                    )
                })?;
        self.driver.generation_write(resolved_generation);
        let generation = self.driver.generation();
        let schema = self.stored_schema_manifest()?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "active generation has no stored schema manifest; the store was preserved"
                    .to_owned(),
            )
        })?;
        let deleted_generations = self.deleted_generations_read()?;
        let contract = self
            .bootstrap_contract_read(ACTIVE_CONTRACT_KEY)?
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
    pub(crate) fn candidate_resume(
        &self,
        schema: &StoreSchema,
        active_generation: i64,
        target_json: &[u8],
        target_setup_hash: &str,
    ) -> Result<Option<i64>, StorageError> {
        let resume = self
            .bootstrap_i64_read(CANDIDATE_GENERATION_KEY)?
            .zip(self.bootstrap_i64_read(CANDIDATE_SOURCE_KEY)?)
            .filter(|(_, source)| *source == active_generation)
            .filter(|_| {
                self.bootstrap_read(CANDIDATE_CONTRACT_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(target_json)
            })
            .filter(|_| {
                self.bootstrap_read(CANDIDATE_SETUP_HASH_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(target_setup_hash.as_bytes())
            })
            .filter(|_| {
                self.bootstrap_read(CANDIDATE_DELETE_STATE_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    != Some(b"authorized")
            });
        let Some((candidate_generation, _)) = resume else {
            return Ok(None);
        };
        if self
            .bootstrap_read(CANDIDATE_FINALIZE_STATE_KEY)?
            .as_deref()
            == Some(b"running")
        {
            let previous_generation = self.driver.generation();
            self.driver.generation_write(candidate_generation);
            let rebuilt = self.reset_candidate_projection(schema, candidate_generation);
            self.driver.generation_write(previous_generation);
            rebuilt?;
            self.write_bootstrap(CANDIDATE_FINALIZE_STATE_KEY, b"pending")?;
        }
        Ok(Some(candidate_generation))
    }

    /// The generation of a candidate prepared for another target, its deletion authorized.
    pub(crate) fn candidate_stale(
        &self,
        active_generation: i64,
    ) -> Result<Option<i64>, StorageError> {
        let Some(stale) = self.bootstrap_i64_read(CANDIDATE_GENERATION_KEY)? else {
            return Ok(None);
        };
        if stale <= active_generation {
            return Err(StorageError::IncompatibleStore(
                "candidate generation metadata is not ahead of the active generation; the store was preserved"
                    .to_owned(),
            ));
        }
        if self.bootstrap_read(CANDIDATE_DELETE_STATE_KEY)?.as_deref() != Some(b"authorized") {
            self.atomic(|| self.write_bootstrap(CANDIDATE_DELETE_STATE_KEY, b"authorized"))?;
        }
        Ok(Some(stale))
    }

    /// Lay out the next generation for `schema` and record it as the pending candidate.
    pub(crate) fn candidate_create(
        &self,
        schema: &StoreSchema,
        active_generation: i64,
        target_json: &[u8],
        target_setup_hash: &str,
    ) -> Result<i64, StorageError> {
        let candidate_generation = self
            .bootstrap_i64_read(NEXT_GENERATION_KEY)?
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
        self.transaction_begin()?;
        let written = (|| -> Result<(), StorageError> {
            self.driver.generation_write(candidate_generation);
            self.create_system_schema()?;
            self.create_doc_schema(schema)?;
            self.write_meta(SCHEMA_SIGNATURE_KEY, &schema.hash)?;
            self.write_meta(SCHEMA_MANIFEST_KEY, &schema_manifest)?;
            self.write_bootstrap(
                CANDIDATE_GENERATION_KEY,
                candidate_generation.to_string().as_bytes(),
            )?;
            self.write_bootstrap(
                CANDIDATE_SOURCE_KEY,
                active_generation.to_string().as_bytes(),
            )?;
            self.write_bootstrap(CANDIDATE_CONTRACT_KEY, target_json)?;
            self.write_bootstrap(CANDIDATE_SETUP_HASH_KEY, target_setup_hash.as_bytes())?;
            self.write_bootstrap(CANDIDATE_COPY_STATE_KEY, b"pending")?;
            self.write_bootstrap(CANDIDATE_MATERIALIZE_STATE_KEY, b"pending")?;
            self.write_bootstrap(
                CANDIDATE_SETUP_STATE_KEY,
                if target_setup_hash.is_empty() {
                    b"skipped"
                } else {
                    b"pending"
                },
            )?;
            self.write_bootstrap(CANDIDATE_FINALIZE_STATE_KEY, b"pending")?;
            self.write_bootstrap(CANDIDATE_QUEUE_POLICY_STATE_KEY, b"collecting")?;
            for key in [
                CANDIDATE_DELETE_STATE_KEY,
                CANDIDATE_COPY_CURSOR_KEY,
                CANDIDATE_MATERIALIZE_CURSOR_KEY,
                CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
            ] {
                self.driver
                    .execute(DELETE_BOOTSTRAP, vec![text_value(key)])?;
            }
            self.write_bootstrap(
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
            Ok(()) => self.commit_transaction()?,
            Err(error) => {
                let rolled = self.driver.execute(ROLLBACK, Vec::new());
                return Err(error.with_rollback(rolled));
            }
        }
        Ok(candidate_generation)
    }

    /// The contract and setup hash `schema` targets, once the prepared candidate still matches
    /// them and the active contract still passes the leader fence.
    pub(crate) fn candidate_target(
        &self,
        schema: &StoreSchema,
    ) -> Result<(StoreContract, String), StorageError> {
        let candidate_target = self
            .bootstrap_contract_read(CANDIDATE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate target contract is missing; the active store was preserved"
                        .to_owned(),
                )
            })?;
        let target = StoreContract::for_schema(schema);
        let active = self
            .bootstrap_contract_read(ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "active contract is missing; the active store was preserved".to_owned(),
                )
            })?;
        self.leader_fence_validate_for_contract(&active)?;
        let active_setup = self.setup_hash_read(ACTIVE_SETUP_HASH_KEY)?;
        let target_setup = EmbeddedStore::target_setup_hash(&active_setup, schema);
        let candidate_setup = self.setup_hash_read(CANDIDATE_SETUP_HASH_KEY)?;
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
    pub(crate) fn candidate_publish(
        &self,
        schema: &StoreSchema,
        generation: i64,
        active_generation: i64,
        target: &StoreContract,
        target_setup: &str,
    ) -> Result<(), StorageError> {
        let previous_generation = self.driver.generation();
        *self.store().tables.lock() = schema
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
            .validate_physical_schema(schema)
            .and_then(|()| Ok((self.commit_seq_high()?, self.creation_time_high()?)));
        self.driver.generation_write(previous_generation);
        let (candidate_max_commit_seq, candidate_high) = highs?;

        self.driver
            .execute("PRAGMA synchronous = FULL", Vec::new())?;
        let cutover = serde_json::to_vec(target)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
            .and_then(|contract| {
                self.atomic(|| {
                    self.bootstrap_activate(active_generation, generation, &contract, target_setup)
                })
            });
        drop(
            self.driver
                .execute("PRAGMA synchronous = NORMAL", Vec::new()),
        );
        cutover?;
        self.driver.generation_write(generation);
        self.store().plans.lock().clear();
        self.store()
            .reset_commit_seq_cache(candidate_max_commit_seq);
        self.store().clock.lock().observe(candidate_high);
        *self.store().replica_id.lock() = None;
        self.driver.clear_statements();
        Ok(())
    }

    fn bootstrap_activate(
        &self,
        active_generation: i64,
        generation: i64,
        contract: &[u8],
        target_setup: &str,
    ) -> Result<(), StorageError> {
        if self.bootstrap_i64_read(ACTIVE_GENERATION_KEY)? != Some(active_generation) {
            return Err(StorageError::IncompatibleStore(
                "active generation changed during migration".to_owned(),
            ));
        }
        self.write_bootstrap(ACTIVE_GENERATION_KEY, generation.to_string().as_bytes())?;
        self.write_bootstrap(ACTIVE_CONTRACT_KEY, contract)?;
        self.write_bootstrap(ACTIVE_SETUP_HASH_KEY, target_setup.as_bytes())?;
        let mut deleted = self.deleted_generations_read()?;
        if !deleted.contains(&active_generation) {
            deleted.push(active_generation);
        }
        self.deleted_generations_write(&deleted)?;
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
    pub(crate) fn candidate_metadata_clear(&self) -> Result<(), StorageError> {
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

    pub(crate) fn deleted_generations_read(&self) -> Result<Vec<i64>, StorageError> {
        let Some(bytes) = self.bootstrap_read(DELETED_GENERATIONS_KEY)? else {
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

    pub(crate) fn deleted_generations_write(
        &self,
        generations: &[i64],
    ) -> Result<(), StorageError> {
        let encoded = serde_json::to_vec(generations)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.write_bootstrap(DELETED_GENERATIONS_KEY, &encoded)
    }
}
