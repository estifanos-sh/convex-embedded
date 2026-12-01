use super::{scoped, subviews};
use crate::keyspace::bootstrap::{
    ACTIVE_CONTRACT_KEY, ACTIVE_GENERATION_KEY, CANDIDATE_CONTRACT_KEY, CANDIDATE_DELETE_STATE_KEY,
    CANDIDATE_FINALIZE_STATE_KEY, CANDIDATE_GENERATION_KEY, CANDIDATE_MATERIALIZE_STATE_KEY,
    CANDIDATE_QUEUE_POLICY_STATE_KEY, CANDIDATE_SOURCE_KEY,
};
use crate::keyspace::bootstrap::{
    DeleteState, FinalizeState, Layout, MaterializeState, PolicyState,
};
use crate::store::documents::TableRuntime;
use crate::store::migration::phases::{ActiveStore, MigrationSource};
use crate::store::migration::target::Target;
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

/// The meta key holding the digest of the pack whose engine opened over this store.
const PACK_KEY: &str = "pack_opened";

impl Migration<'_> {
    /// The digest of the last pack whose engine opened over this store
    /// (docs/spec/runtime/handlers.yaml, Touched).
    pub fn pack(&self) -> Result<Option<Vec<u8>>, StorageError> {
        self.store.read(|txn| txn.read_meta(PACK_KEY))
    }

    /// Records `digest` as the pack whose engine opened over this store.
    pub fn pack_write(&self, digest: &[u8]) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.write_meta(PACK_KEY, digest)))
    }

    #[inline(never)]
    pub fn prepare(&self, schema: &StoreSchema) -> Result<MigrationCandidate, StorageError> {
        self.store.read(|txn| txn.migration_prepare(schema))
    }

    /// The generation the store stands on, which only a cutover moves; `None` for a store nothing
    /// laid out.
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
                None => Some(FinalizeState::Pending),
                Some(bytes) => FinalizeState::decode(&bytes),
            };
            if finalize_state == Some(FinalizeState::Running) {
                return Ok(());
            }
            if finalize_state != Some(FinalizeState::Pending) {
                return Err(StorageError::IncompatibleStore(
                    "candidate finalization state is invalid; the active store was preserved"
                        .to_owned(),
                ));
            }
            let previous_generation = txn.driver.generation();
            let previous_tables = txn.store().tables.lock().clone();
            *txn.store().tables.lock() = TableRuntime::all(schema)?;
            txn.driver.generation_write(generation);
            let reset = txn.atomic(|| {
                txn.reset_candidate_projection(schema, generation)?;
                txn.write_bootstrap(CANDIDATE_FINALIZE_STATE_KEY, FinalizeState::Running.bytes())
            });
            txn.driver.generation_write(previous_generation);
            *txn.store().tables.lock() = previous_tables;
            reset
        })
    }

    /// One page of the check that every row the bound candidate `generation` hydrates holds
    /// `target`, resuming where the last page left it.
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
                != Some(FinalizeState::Running.bytes())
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
            // The generation's holds go first, a step's bytes of them at a time: releasing a hold
            // costs a few keys and one range deletion, whatever the file's size.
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
    /// One bounded step of the candidate's queue policy against `target`.
    #[inline(never)]
    pub fn step(&self, target: &Target, generation: i64) -> Result<MigrationStep, StorageError> {
        self.store
            .read(|txn| txn.queue_policy_step(target, generation))
    }
}

impl Txn<'_> {
    /// The candidate for a store already active at `schema`, judged on the stored contract's
    /// bytes, or `None` when anything differs and the full preparation must decide. The stored
    /// schema manifest is not read: the contract names the schema by its hash.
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
        self.activate_schema(schema)?;
        self.replica_id()?;
        Ok(Some(
            MigrationSource {
                active_generation: generation,
                deleted_generations,
            }
            .candidate(generation),
        ))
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
            self.activate_schema(schema)?;
            self.replica_id()?;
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
