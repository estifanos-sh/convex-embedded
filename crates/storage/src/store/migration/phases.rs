use crate::keyspace::bootstrap::{
    self, CopyState, DeleteState, FinalizeState, Layout, MaterializeState, PolicyState,
};
use crate::keyspace::bootstrap::{
    ACTIVE_CONTRACT_KEY, ACTIVE_GENERATION_KEY, CANDIDATE_CHECK_CURSOR_KEY, CANDIDATE_CONTRACT_KEY,
    CANDIDATE_COPY_CURSOR_KEY, CANDIDATE_COPY_STATE_KEY, CANDIDATE_DELETE_STATE_KEY,
    CANDIDATE_FINALIZE_STATE_KEY, CANDIDATE_GENERATION_KEY, CANDIDATE_MATERIALIZE_CURSOR_KEY,
    CANDIDATE_MATERIALIZE_STATE_KEY, CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
    CANDIDATE_QUEUE_POLICY_STATE_KEY, CANDIDATE_SOURCE_KEY, DELETED_GENERATIONS_KEY,
    NEXT_GENERATION_KEY,
};
use crate::keyspace::record::Values;
use crate::store::documents::Tables;
use crate::store::writes::carried::unsealed;
use crate::store::{
    MigrationCandidate, SCHEMA_MANIFEST_KEY, SCHEMA_SIGNATURE_KEY, StorageError, StoreContract,
    StoreSchema, Txn, contract_matches_current_layout,
};
use crate::types::TablePlacement;

pub(crate) struct MigrationSource {
    pub(crate) active_generation: i64,
    pub(crate) deleted_generations: Vec<i64>,
}

impl MigrationSource {
    pub(crate) fn candidate(self, generation: i64) -> MigrationCandidate {
        MigrationCandidate {
            active_generation: self.active_generation,
            candidate_generation: generation,
            cleanup_generation: None,
            deleted_generations: self.deleted_generations,
            required: false,
        }
    }
}

pub(crate) struct ActiveStore {
    pub(crate) contract: StoreContract,
    pub(crate) generation: i64,
    pub(crate) deleted_generations: Vec<i64>,
}

impl Txn<'_> {
    pub(crate) fn store_create(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        self.replace_store(schema, &schema.hash, &schema.encode())?;
        self.activate_schema(schema)
    }

    pub(crate) fn active_store(&self, layout: Layout) -> Result<ActiveStore, StorageError> {
        if layout != Layout::Bootstrapped {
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
            deleted_generations,
        })
    }

    /// docs/spec/storage/migration.md, Widened
    pub(crate) fn schema_widen(
        &self,
        schema: &StoreSchema,
        contract: &[u8],
    ) -> Result<(), StorageError> {
        self.driver.synchronous(true);
        let written = self.atomic(|| {
            self.write_meta(SCHEMA_SIGNATURE_KEY, schema.hash.as_bytes())?;
            self.write_meta(SCHEMA_MANIFEST_KEY, &schema.encode())?;
            self.write_bootstrap(ACTIVE_CONTRACT_KEY, contract)
        });
        self.driver.synchronous(false);
        written
    }

    /// docs/spec/storage/migration.md, Units
    pub(crate) fn candidate_resume(
        &self,
        active_generation: i64,
        target_json: &[u8],
    ) -> Result<Option<i64>, StorageError> {
        let resume = match self
            .bootstrap_i64_read(CANDIDATE_GENERATION_KEY)?
            .zip(self.bootstrap_i64_read(CANDIDATE_SOURCE_KEY)?)
            .filter(|(_, source)| *source == active_generation)
        {
            Some(candidate)
                if self.bootstrap_read(CANDIDATE_CONTRACT_KEY)?.as_deref() == Some(target_json)
                    && self
                        .bootstrap_read(CANDIDATE_DELETE_STATE_KEY)?
                        .as_deref()
                        .and_then(DeleteState::decode)
                        != Some(DeleteState::Authorized) =>
            {
                Some(candidate)
            }
            _ => None,
        };
        Ok(resume.map(|(candidate_generation, _)| candidate_generation))
    }

    /// docs/spec/storage/durability.md, Marker; docs/spec/storage/migration.md, Abandoned
    pub(crate) fn candidate_stands(&self) -> Result<bool, StorageError> {
        Ok(self.bootstrap_i64_read(CANDIDATE_GENERATION_KEY)?.is_some()
            && self.bootstrap_read(CANDIDATE_DELETE_STATE_KEY)?.as_deref()
                != Some(DeleteState::Authorized.bytes()))
    }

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
        let authorized = DeleteState::Authorized.bytes();
        if self.bootstrap_read(CANDIDATE_DELETE_STATE_KEY)?.as_deref() != Some(authorized) {
            self.atomic(|| self.write_bootstrap(CANDIDATE_DELETE_STATE_KEY, authorized))?;
        }
        Ok(Some(stale))
    }

    pub(crate) fn candidate_create(
        &self,
        schema: &StoreSchema,
        active_generation: i64,
        target_json: &[u8],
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
        let schema_manifest = schema.encode();
        let previous_generation = self.driver.generation();
        self.transaction_begin()?;
        let written = (|| -> Result<(), StorageError> {
            self.driver.generation_write(candidate_generation);
            self.write_meta(SCHEMA_SIGNATURE_KEY, schema.hash.as_bytes())?;
            self.write_meta(SCHEMA_MANIFEST_KEY, &schema_manifest)?;
            self.write_bootstrap(
                CANDIDATE_GENERATION_KEY,
                &bootstrap::number(candidate_generation),
            )?;
            self.write_bootstrap(CANDIDATE_SOURCE_KEY, &bootstrap::number(active_generation))?;
            self.write_bootstrap(CANDIDATE_CONTRACT_KEY, target_json)?;
            self.write_bootstrap(CANDIDATE_COPY_STATE_KEY, CopyState::Unstarted.bytes())?;
            self.write_bootstrap(
                CANDIDATE_MATERIALIZE_STATE_KEY,
                MaterializeState::Unstarted.bytes(),
            )?;
            self.write_bootstrap(
                CANDIDATE_FINALIZE_STATE_KEY,
                FinalizeState::Unstarted.bytes(),
            )?;
            self.write_bootstrap(
                CANDIDATE_QUEUE_POLICY_STATE_KEY,
                PolicyState::Collection.bytes(),
            )?;
            for key in [
                CANDIDATE_DELETE_STATE_KEY,
                CANDIDATE_COPY_CURSOR_KEY,
                CANDIDATE_MATERIALIZE_CURSOR_KEY,
                CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
            ] {
                self.bootstrap_delete(key)?;
            }
            self.write_bootstrap(
                NEXT_GENERATION_KEY,
                &bootstrap::number(candidate_generation.saturating_add(1)),
            )?;
            Ok(())
        })();
        self.driver.generation_write(previous_generation);
        match written {
            Ok(()) => self.commit_transaction()?,
            Err(error) => {
                let rolled = self.driver.rollback();
                return Err(error.with_rollback(rolled));
            }
        }
        Ok(candidate_generation)
    }

    pub(crate) fn candidate_target(
        &self,
        schema: &StoreSchema,
    ) -> Result<StoreContract, StorageError> {
        let candidate_target = self
            .bootstrap_contract_read(CANDIDATE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate target contract is missing; the active store was preserved"
                        .to_owned(),
                )
            })?;
        let target = StoreContract::for_schema(schema);
        self.active_contract()?;
        self.leader_fence_read()?;
        if candidate_target != target {
            return Err(StorageError::IncompatibleStore(
                "candidate contract no longer matches the target".to_owned(),
            ));
        }
        Ok(target)
    }

    pub(crate) fn candidate_publish(
        &self,
        schema: &StoreSchema,
        generation: i64,
        active_generation: i64,
        target: &StoreContract,
    ) -> Result<(), StorageError> {
        // docs/spec/storage/outbox.md, Restored
        self.driver.fence(false)?;
        self.driver
            .outbox_keep(&mut crate::outbox::Outbox::compact_held)?;
        let previous_generation = self.driver.generation();
        // docs/spec/storage/outbox.md, Restored
        let refused = self.driver.keys(&mut |keys| keys.restore_refuses())?;
        let due = {
            let previous = self.store().tables.lock();
            schema.tables.iter().any(|table| {
                table.placement == TablePlacement::Device
                    && previous.def(&table.name).is_none_or(|before| {
                        before.placement != TablePlacement::Device
                            || refused && before.document != table.document
                    })
            })
        };
        self.store().tables.write(Tables::new(schema));
        self.driver.generation_write(generation);
        let highs = self
            .commit_seq_high()
            .and_then(|seq| Ok((seq, self.creation_time_high()?)));
        self.driver.generation_write(previous_generation);
        let (candidate_max_commit_seq, candidate_high) = highs?;

        self.driver.synchronous(true);
        let contract = target.encode();
        let cutover = self.atomic(|| {
            self.bootstrap_activate(active_generation, generation, &contract)?;
            // docs/spec/storage/migration.md, Policy
            self.cut_marks(generation)?;
            if !due {
                return Ok(());
            }
            self.driver.generation_write(generation);
            let owed = self.restores_owe();
            self.driver.generation_write(previous_generation);
            owed
        });
        self.driver.synchronous(false);
        cutover?;
        self.driver.generation_write(generation);
        self.store()
            .reset_commit_seq_cache(candidate_max_commit_seq);
        self.store().clock.lock().observe(candidate_high);
        *self.store().replica_id.lock() = None;
        self.store().held.lock().forget();
        Ok(())
    }

    /// docs/spec/storage/migration.md, Policy
    fn cut_marks(&self, generation: i64) -> Result<(), StorageError> {
        let bound = self.driver.generation();
        let mut after = None;
        loop {
            self.driver.generation_write(generation);
            let next = self.writes().walk(after);
            self.driver.generation_write(bound);
            let Some((at, pending)) = next? else {
                return Ok(());
            };
            after = Some(at);
            if let crate::types::Unreleased::Cut { envelope } = pending {
                let id = unsealed(&envelope)?.push.mutation_id;
                self.driver.outbox_stage(crate::outbox::Frame::Cut(id))?;
            }
        }
    }

    fn bootstrap_activate(
        &self,
        active_generation: i64,
        generation: i64,
        contract: &[u8],
    ) -> Result<(), StorageError> {
        if self.bootstrap_i64_read(ACTIVE_GENERATION_KEY)? != Some(active_generation) {
            return Err(StorageError::IncompatibleStore(
                "active generation changed during migration".to_owned(),
            ));
        }
        self.write_bootstrap(ACTIVE_GENERATION_KEY, &bootstrap::number(generation))?;
        self.write_bootstrap(ACTIVE_CONTRACT_KEY, contract)?;
        let mut deleted = self.deleted_generations_read()?;
        if !deleted.contains(&active_generation) {
            deleted.push(active_generation);
        }
        self.deleted_generations_write(&deleted)?;
        for key in [
            CANDIDATE_GENERATION_KEY,
            CANDIDATE_SOURCE_KEY,
            CANDIDATE_CONTRACT_KEY,
            CANDIDATE_COPY_STATE_KEY,
            CANDIDATE_MATERIALIZE_STATE_KEY,
            CANDIDATE_FINALIZE_STATE_KEY,
            CANDIDATE_COPY_CURSOR_KEY,
            CANDIDATE_MATERIALIZE_CURSOR_KEY,
            CANDIDATE_CHECK_CURSOR_KEY,
            CANDIDATE_QUEUE_POLICY_STATE_KEY,
            CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
            CANDIDATE_DELETE_STATE_KEY,
        ] {
            self.bootstrap_delete(key)?;
        }
        Ok(())
    }
    pub(crate) fn candidate_metadata_clear(&self) -> Result<(), StorageError> {
        for key in [
            CANDIDATE_GENERATION_KEY,
            CANDIDATE_SOURCE_KEY,
            CANDIDATE_CONTRACT_KEY,
            CANDIDATE_COPY_STATE_KEY,
            CANDIDATE_MATERIALIZE_STATE_KEY,
            CANDIDATE_FINALIZE_STATE_KEY,
            CANDIDATE_COPY_CURSOR_KEY,
            CANDIDATE_MATERIALIZE_CURSOR_KEY,
            CANDIDATE_QUEUE_POLICY_STATE_KEY,
            CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
            CANDIDATE_DELETE_STATE_KEY,
        ] {
            self.bootstrap_delete(key)?;
        }
        Ok(())
    }

    pub(crate) fn deleted_generations_read(&self) -> Result<Vec<i64>, StorageError> {
        let Some(bytes) = self.bootstrap_read(DELETED_GENERATIONS_KEY)? else {
            return Ok(Vec::new());
        };
        let corrupt = |error: StorageError| {
            StorageError::IncompatibleStore(format!(
                "deleted generation metadata is corrupt: {error}"
            ))
        };
        let mut values = Values::new(&bytes);
        let count = usize::try_from(values.int().map_err(corrupt)?).unwrap_or(usize::MAX);
        let mut generations = Vec::with_capacity(count.min(bytes.len()));
        for _ in 0..count {
            generations.push(values.int().map_err(corrupt)?);
        }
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
        self.write_bootstrap(
            DELETED_GENERATIONS_KEY,
            &bootstrap::generations(generations),
        )
    }
}
