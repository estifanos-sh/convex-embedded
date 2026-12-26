use crate::keyspace::bootstrap::{
    ACTIVE_CONTRACT_KEY, ACTIVE_GENERATION_KEY, CANDIDATE_CONTRACT_KEY, CANDIDATE_DELETE_STATE_KEY,
    CANDIDATE_FINALIZE_STATE_KEY, CANDIDATE_GENERATION_KEY, CANDIDATE_MATERIALIZE_STATE_KEY,
    CANDIDATE_QUEUE_POLICY_STATE_KEY, CANDIDATE_SOURCE_KEY,
};
use crate::keyspace::bootstrap::{
    DeleteState, FinalizeState, Layout, MaterializeState, PolicyState,
};
use crate::store::documents::Tables;
use crate::store::migration::phases::{ActiveStore, MigrationSource};
use crate::store::migration::target::Target;
use crate::store::receivers::{scoped, subviews};
use crate::store::{
    MigrationCandidate, MigrationStep, StorageError, StoreContract, StoreSchema, Txn,
};

scoped! { Migration, CopyPhase, MaterializePhase, DeletePhase, Policy }

subviews!(Migration {
    copy: CopyPhase,
    materialize: MaterializePhase,
    delete: DeletePhase,
    policy: Policy,
});

const PACK_KEY: &str = "pack_opened";

impl Migration<'_> {
    /// docs/spec/runtime/handlers.yaml, Touched
    pub fn pack(&self) -> Result<Option<Vec<u8>>, StorageError> {
        self.store.read(|txn| txn.read_meta(PACK_KEY))
    }

    pub fn pack_write(&self, digest: &[u8]) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.write_meta(PACK_KEY, digest)))
    }

    #[inline(never)]
    pub fn prepare(&self, schema: &StoreSchema) -> Result<MigrationCandidate, StorageError> {
        self.store.read(|txn| txn.migration_prepare(schema))
    }

    pub fn active(&self) -> Result<Option<i64>, StorageError> {
        self.store
            .read(|txn| txn.bootstrap_i64_read(ACTIVE_GENERATION_KEY))
    }

    #[inline(never)]
    pub fn bind(&self, schema: &StoreSchema, generation: i64) -> Result<(), StorageError> {
        self.store.read(|txn| {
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
            let active_tables = txn.store().tables.lock().clone();
            txn.driver.generation_write(generation);
            if let Err(error) = txn.activate_schema(schema) {
                txn.driver.generation_write(active_generation);
                *txn.store().tables.lock() = active_tables;
                return Err(error);
            }
            Ok(())
        })
    }

    #[inline(never)]
    pub fn unbind(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let bound_generation = txn.driver.generation();
            let bound_tables = txn.store().tables.lock().clone();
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
                *txn.store().tables.lock() = bound_tables;
                return Err(error);
            }
            Ok(())
        })
    }

    /// docs/spec/storage/migration.md, Abandoned, Failure
    #[inline(never)]
    pub fn abandon(&self) -> Result<(), StorageError> {
        self.unbind()?;
        self.store
            .read(|txn| txn.candidate_stale(txn.active_generation()?).map(drop))
    }

    #[inline(never)]
    pub fn finalize(&self, schema: &StoreSchema, generation: i64) -> Result<(), StorageError> {
        self.store.read(|txn| {
            StoreSchema::decode(schema)?;
            txn.ensure_candidate(generation)?;
            if txn.bootstrap_i64_read(ACTIVE_GENERATION_KEY)? != Some(txn.driver.generation()) {
                return Err(StorageError::Unsatisfiable(
                    "candidate must be unbound before finalizing".to_owned(),
                ));
            }
            txn.candidate_target(schema)?;
            if txn
                .bootstrap_read(CANDIDATE_QUEUE_POLICY_STATE_KEY)?
                .as_deref()
                != Some(PolicyState::Complete.bytes())
            {
                return Err(StorageError::Unsatisfiable(
                    "candidate queued-mutation policy has not completed".to_owned(),
                ));
            }
            let finalize_state = match txn.bootstrap_read(CANDIDATE_FINALIZE_STATE_KEY)? {
                None => Some(FinalizeState::Unstarted),
                Some(bytes) => FinalizeState::decode(&bytes),
            };
            if finalize_state == Some(FinalizeState::Started) {
                return Ok(());
            }
            if finalize_state != Some(FinalizeState::Unstarted) {
                return Err(StorageError::IncompatibleStore(
                    "candidate finalization state is invalid; the active store was preserved"
                        .to_owned(),
                ));
            }
            let previous_generation = txn.driver.generation();
            let previous_tables = txn.store().tables.lock().clone();
            txn.store().tables.write(Tables::new(schema));
            txn.driver.generation_write(generation);
            let reset = txn.atomic(|| {
                txn.reset_candidate_projection(schema, generation)?;
                txn.write_bootstrap(CANDIDATE_FINALIZE_STATE_KEY, FinalizeState::Started.bytes())
            });
            txn.driver.generation_write(previous_generation);
            *txn.store().tables.lock() = previous_tables;
            reset
        })
    }

    #[inline(never)]
    pub fn check(&self, target: &Target, generation: i64) -> Result<MigrationStep, StorageError> {
        self.store.read(|txn| {
            txn.ensure_candidate(generation)?;
            if txn.driver.generation() != generation {
                return Err(StorageError::Unsatisfiable(
                    "a candidate's check requires that generation to be bound".to_owned(),
                ));
            }
            txn.migration_check_page(target, generation)
        })
    }

    #[inline(never)]
    pub fn cutover(&self, schema: &StoreSchema, generation: i64) -> Result<(), StorageError> {
        self.store.read(|txn| {
            StoreSchema::decode(schema)?;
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
            if txn.bootstrap_read(CANDIDATE_FINALIZE_STATE_KEY)?.as_deref()
                != Some(FinalizeState::Started.bytes())
                || txn
                    .bootstrap_read(CANDIDATE_MATERIALIZE_STATE_KEY)?
                    .as_deref()
                    != Some(MaterializeState::Complete.bytes())
            {
                return Err(StorageError::Unsatisfiable(
                    "candidate target materialization has not completed".to_owned(),
                ));
            }
            let target = txn.candidate_target(schema)?;
            let previous_tables = txn.store().tables.lock().clone();
            if let Err(error) =
                txn.candidate_publish(schema, generation, active_generation, &target)
            {
                *txn.store().tables.lock() = previous_tables;
                return Err(error);
            }
            Ok(())
        })
    }
}

impl CopyPhase<'_> {
    #[inline(never)]
    pub fn step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        self.store.read(|txn| {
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

impl MaterializePhase<'_> {
    #[inline(never)]
    pub fn step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        self.store.read(|txn| {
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

impl DeletePhase<'_> {
    #[inline(never)]
    pub fn step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        self.store.read(|txn| {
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
                && txn.bootstrap_read(CANDIDATE_DELETE_STATE_KEY)?.as_deref()
                    != Some(DeleteState::Authorized.bytes())
            {
                return Err(StorageError::Unsatisfiable(
                    "live candidate generation cannot be deleted".to_owned(),
                ));
            }
            let (released, _) = txn.atomic(|| txn.holds_release_step(generation))?;
            if released > 0 {
                return Ok(MigrationStep {
                    done: false,
                    records: released,
                });
            }
            let budget = lsm::STEP;
            let deleted = txn.atomic(|| {
                txn.driver
                    .keys(&mut |keys| keys.origin_delete_page(generation, None, budget))
            })?;
            if deleted > 0 {
                return Ok(MigrationStep {
                    done: false,
                    records: deleted,
                });
            }
            txn.atomic(|| {
                txn.driver.keys(&mut |keys| {
                    keys.documents_drop_generation(generation);
                    keys.tables_drop(generation);
                    Ok(())
                })
            })?;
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
                }
            })?;
            Ok(MigrationStep {
                done: true,
                records: 0,
            })
        })
    }
}

impl Policy<'_> {
    #[inline(never)]
    pub fn step(&self, target: &Target, generation: i64) -> Result<MigrationStep, StorageError> {
        self.store
            .read(|txn| txn.queue_policy_step(target, generation))
    }
}

impl Txn<'_> {
    fn migration_current(
        &self,
        schema: &StoreSchema,
        target_json: &[u8],
        layout: Layout,
    ) -> Result<Option<MigrationCandidate>, StorageError> {
        if layout != Layout::Bootstrapped
            || self.bootstrap_read(ACTIVE_CONTRACT_KEY)?.as_deref() != Some(target_json)
        {
            return Ok(None);
        }
        let generation = self.active_generation()?;
        self.driver.generation_write(generation);
        self.leader_fence_read()?;
        let deleted_generations = self.deleted_generations_read()?;
        self.migration_stands(schema, generation, deleted_generations)
            .map(Some)
    }

    /// docs/spec/storage/migration.md, Abandoned
    fn migration_stands(
        &self,
        schema: &StoreSchema,
        active_generation: i64,
        mut deleted_generations: Vec<i64>,
    ) -> Result<MigrationCandidate, StorageError> {
        self.activate_schema(schema)?;
        self.replica_id()?;
        deleted_generations.extend(self.candidate_stale(active_generation)?);
        Ok(MigrationSource {
            active_generation,
            deleted_generations,
        }
        .candidate(active_generation))
    }

    fn migration_prepare(&self, schema: &StoreSchema) -> Result<MigrationCandidate, StorageError> {
        StoreSchema::decode(schema)?;
        let target = StoreContract::for_schema(schema);
        let target_json = target.encode();
        let layout = self.store().layout()?;
        if layout == Layout::Empty {
            self.store_create(schema)?;
            self.replica_id()?;
            let generation = self.driver.generation();
            return Ok(MigrationSource {
                active_generation: generation,
                deleted_generations: Vec::new(),
            }
            .candidate(generation));
        }
        if let Some(current) = self.migration_current(schema, &target_json, layout)? {
            return Ok(current);
        }
        let ActiveStore {
            contract: active,
            generation: active_generation,
            deleted_generations,
            ..
        } = self.active_store(layout)?;
        self.leader_fence_read()?;
        let source = MigrationSource {
            active_generation,
            deleted_generations,
        };
        if active.bootstrap_layout_hash != target.bootstrap_layout_hash {
            return Err(StorageError::IncompatibleStore(
                "the bootstrap layout fingerprint changed without a supported store-contract upgrade; the store was preserved"
                    .to_owned(),
            ));
        }
        if active.has_same_candidate_identity(&target) {
            return self.migration_stands(schema, active_generation, source.deleted_generations);
        }
        if target.generation_layout_hash != active.generation_layout_hash
            || target.origin_writer_hash != active.origin_writer_hash
        {
            return Err(StorageError::IncompatibleStore(
                "the generation layout or origin writer differs from the current physical layout; the store was preserved"
                    .to_owned(),
            ));
        }
        // docs/spec/storage/migration.md, Widened
        let refused = self.driver.keys(&mut |keys| keys.restore_refuses())?;
        if let Some(stored) = self.stored_schema_manifest()?
            && schema.widens(&stored, refused)?
        {
            self.schema_widen(schema, &target_json)?;
            return self.migration_stands(schema, active_generation, source.deleted_generations);
        }
        if let Some(candidate_generation) =
            self.candidate_resume(active_generation, &target_json)?
        {
            return Ok(MigrationCandidate {
                required: true,
                ..source.candidate(candidate_generation)
            });
        }
        if let Some(stale) = self.candidate_stale(active_generation)? {
            return Ok(MigrationCandidate {
                cleanup_generation: Some(stale),
                ..source.candidate(stale)
            });
        }
        let candidate_generation =
            self.candidate_create(schema, active_generation, &target_json)?;
        Ok(MigrationCandidate {
            required: true,
            ..source.candidate(candidate_generation)
        })
    }
}
