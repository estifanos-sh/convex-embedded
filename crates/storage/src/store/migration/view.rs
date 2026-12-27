use crate::keyspace::bootstrap::{
    ACTIVE_GENERATION_KEY, CANDIDATE_FINALIZE_STATE_KEY, CANDIDATE_MATERIALIZE_STATE_KEY,
    CANDIDATE_QUEUE_POLICY_STATE_KEY, FinalizeState, MaterializeState, PolicyState,
};
use crate::store::documents::Tables;
use crate::store::migration::candidate::unmanifested;
use crate::store::migration::target::Target;
use crate::store::receivers::scoped;
use crate::store::{MigrationCandidate, MigrationStep, StorageError, StoreSchema, Txn};

scoped! { Migration }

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
            let active = txn.candidate_owned(generation)?;
            txn.bound_to(
                active,
                "cannot bind a candidate while another store generation is active",
            )?;
            txn.driver.generation_write(generation);
            txn.activate_or_return(active, schema)
        })
    }

    #[inline(never)]
    pub fn unbind(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let bound = txn.driver.generation();
            let active = txn.active_generation()?;
            txn.driver.generation_write(active);
            let schema = txn.stored_schema_manifest()?.ok_or_else(unmanifested)?;
            txn.activate_or_return(bound, &schema)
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
    pub fn check(&self, target: &Target, generation: i64) -> Result<MigrationStep, StorageError> {
        self.store.read(|txn| {
            txn.candidate_owned(generation)?;
            txn.bound_to(
                generation,
                "a candidate's check requires that generation to be bound",
            )?;
            txn.migration_check_page(target, generation)
        })
    }

    /// docs/spec/storage/migration.md, Units
    #[inline(never)]
    pub fn step(&self, target: &Target, generation: i64) -> Result<MigrationStep, StorageError> {
        self.store
            .read(|txn| txn.migration_step(target, generation))
    }

    /// docs/spec/storage/migration.md, Units
    #[inline(never)]
    pub fn hydrate(&self, target: &Target, generation: i64) -> Result<MigrationStep, StorageError> {
        self.store.read(|txn| {
            let source = txn.candidate_owned(generation)?;
            txn.bound_to(
                generation,
                "candidate materialization requires that generation to be bound",
            )?;
            txn.migration_hydrate(target, source, generation)
        })
    }

    /// docs/spec/storage/migration.md, Replaced
    #[inline(never)]
    pub fn delete(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        self.store
            .read(|txn| txn.generation_delete_step(generation))
    }

    /// docs/spec/storage/migration.md, Candidate
    #[inline(never)]
    pub fn finalize(&self, schema: &StoreSchema, generation: i64) -> Result<(), StorageError> {
        self.store.read(|txn| {
            StoreSchema::decode(schema)?;
            let active = txn.candidate_owned(generation)?;
            txn.bound_to(active, "candidate must be unbound before finalizing")?;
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
            let kept = txn.bootstrap_read(CANDIDATE_FINALIZE_STATE_KEY)?;
            match kept.map(|bytes| FinalizeState::decode(&bytes)) {
                None | Some(Some(FinalizeState::Unstarted)) => {
                    txn.projection_reset(schema, generation)
                }
                Some(Some(FinalizeState::Started)) => Ok(()),
                Some(None) => Err(StorageError::IncompatibleStore(
                    "candidate finalization state is invalid; the active store was preserved"
                        .to_owned(),
                )),
            }
        })
    }

    #[inline(never)]
    pub fn cutover(&self, schema: &StoreSchema, generation: i64) -> Result<(), StorageError> {
        self.store.read(|txn| {
            StoreSchema::decode(schema)?;
            let active = txn.candidate_owned(generation)?;
            txn.bound_to(active, "candidate must be unbound before cutover")?;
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
            let tables = txn.store().tables.lock().clone();
            txn.candidate_publish(schema, generation, active, &target)
                .inspect_err(|_| *txn.store().tables.lock() = tables)
        })
    }
}

impl Txn<'_> {
    fn bound_to(&self, generation: i64, refusal: &str) -> Result<(), StorageError> {
        if self.driver.generation() == generation {
            return Ok(());
        }
        Err(StorageError::Unsatisfiable(refusal.to_owned()))
    }

    fn activate_or_return(&self, bound: i64, schema: &StoreSchema) -> Result<(), StorageError> {
        let tables: Tables = self.store().tables.lock().clone();
        self.activate_schema(schema).inspect_err(|_| {
            self.driver.generation_write(bound);
            *self.store().tables.lock() = tables;
        })
    }

    fn projection_reset(&self, schema: &StoreSchema, generation: i64) -> Result<(), StorageError> {
        let tables = self.store().tables.lock().clone();
        self.store().tables.write(Tables::new(schema));
        let reset = self.under(generation, &mut || {
            self.atomic(|| {
                self.reset_candidate_projection(schema, generation)?;
                self.write_bootstrap(CANDIDATE_FINALIZE_STATE_KEY, FinalizeState::Started.bytes())
            })
        });
        *self.store().tables.lock() = tables;
        reset
    }
}
