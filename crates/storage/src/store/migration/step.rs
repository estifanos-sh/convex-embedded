use super::target::Target;
use crate::keyspace::bootstrap::{
    ACTIVE_CONTRACT_KEY, ACTIVE_GENERATION_KEY, CANDIDATE_CONTRACT_KEY, CANDIDATE_COPY_CURSOR_KEY,
    CANDIDATE_COPY_STATE_KEY, CANDIDATE_GENERATION_KEY, CANDIDATE_MATERIALIZE_CURSOR_KEY,
    CANDIDATE_MATERIALIZE_STATE_KEY, CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
    CANDIDATE_QUEUE_POLICY_STATE_KEY, CopyState, MaterializeState, PolicyState,
};
use crate::store::{MigrationStep, StorageError, Txn};

/// docs/spec/storage/migration.md, Units
struct Stage {
    state: &'static str,
    cursor: &'static str,
    running: &'static [u8],
    finished: &'static [u8],
    rests: bool,
    run: fn(&Txn<'_>, &At<'_>) -> Result<Ran, StorageError>,
}

pub(super) struct At<'a> {
    pub(super) cursor: Option<&'a [u8]>,
    pub(super) target: &'a Target,
    pub(super) source: i64,
    pub(super) generation: i64,
}

/// docs/spec/storage/migration.md, Units
pub(super) struct Ran {
    pub(super) cursor: Option<Vec<u8>>,
    pub(super) records: usize,
}

const REST: MigrationStep = MigrationStep {
    done: true,
    records: 0,
};

const fn copying(
    running: CopyState,
    finished: CopyState,
    run: fn(&Txn<'_>, &At<'_>) -> Result<Ran, StorageError>,
) -> Stage {
    Stage {
        state: CANDIDATE_COPY_STATE_KEY,
        cursor: CANDIDATE_COPY_CURSOR_KEY,
        running: running.bytes(),
        finished: finished.bytes(),
        rests: false,
        run,
    }
}

const fn materializing(
    running: MaterializeState,
    finished: MaterializeState,
    run: fn(&Txn<'_>, &At<'_>) -> Result<Ran, StorageError>,
) -> Stage {
    Stage {
        state: CANDIDATE_MATERIALIZE_STATE_KEY,
        cursor: CANDIDATE_MATERIALIZE_CURSOR_KEY,
        running: running.bytes(),
        finished: finished.bytes(),
        rests: matches!(finished, MaterializeState::Complete),
        run,
    }
}

const REPLICAS: Stage = copying(CopyState::Replicas, CopyState::Tables, |txn, at| {
    txn.copy_replicas(at)
});
const TABLES: Stage = copying(CopyState::Tables, CopyState::Holds, |txn, at| {
    txn.copy_tables(at)
});
const HOLDS: Stage = copying(CopyState::Holds, CopyState::Origins, |txn, at| {
    txn.copy_holds(at)
});
const ORIGINS: Stage = copying(CopyState::Origins, CopyState::Complete, |txn, at| {
    txn.copy_origins(at)
});
const POLICY: Stage = Stage {
    state: CANDIDATE_QUEUE_POLICY_STATE_KEY,
    cursor: CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
    running: PolicyState::Collection.bytes(),
    finished: PolicyState::Complete.bytes(),
    rests: true,
    run: |txn, at| txn.queue_policy_entry(at),
};
#[expect(
    clippy::redundant_closure_for_method_calls,
    reason = "docs/engineering/shape.yaml, Types"
)]
const WRITES: Stage = materializing(
    MaterializeState::Started,
    MaterializeState::Documents,
    |txn, at| txn.materialize_writes(at),
);
#[expect(
    clippy::redundant_closure_for_method_calls,
    reason = "docs/engineering/shape.yaml, Types"
)]
const DOCUMENTS: Stage = materializing(
    MaterializeState::Documents,
    MaterializeState::Complete,
    |txn, at| txn.materialize_documents(at),
);

/// docs/spec/storage/migration.md, Units
const COPIES: [&Stage; 5] = [&REPLICAS, &REPLICAS, &TABLES, &HOLDS, &ORIGINS];
/// docs/spec/storage/migration.md, Units
const HYDRATIONS: [&Stage; 3] = [&WRITES, &WRITES, &DOCUMENTS];

impl Txn<'_> {
    /// docs/spec/storage/migration.md, Units
    pub(super) fn migration_step(
        &self,
        target: &Target,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let source = self.candidate_owned(generation)?;
        self.bootstrap_contract_read(ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "active contract is missing; the active store was preserved".to_owned(),
                )
            })?;
        self.bootstrap_contract_read(CANDIDATE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate contract is missing; the active store was preserved".to_owned(),
                )
            })?;
        self.stage_run(self.unit_stage()?, target, source, generation)
    }

    /// docs/spec/storage/migration.md, Units
    pub(super) fn migration_hydrate(
        &self,
        target: &Target,
        source: i64,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let materialize = self
            .bootstrap_read(CANDIDATE_MATERIALIZE_STATE_KEY)?
            .as_deref()
            .and_then(MaterializeState::decode)
            .unwrap_or(MaterializeState::Unstarted);
        let stage = HYDRATIONS.get(materialize as usize).copied();
        self.stage_run(stage, target, source, generation)
    }

    fn stage_run(
        &self,
        stage: Option<&Stage>,
        target: &Target,
        source: i64,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let Some(stage) = stage else {
            return Ok(REST);
        };
        self.atomic(|| {
            let cursor = self.bootstrap_read(stage.cursor)?;
            let at = At {
                cursor: cursor.as_deref(),
                target,
                source,
                generation,
            };
            let Ran { cursor, records } = (stage.run)(self, &at)?;
            if let Some(cursor) = &cursor {
                self.write_bootstrap(stage.state, stage.running)?;
                self.write_bootstrap(stage.cursor, cursor)?;
            } else {
                self.write_bootstrap(stage.state, stage.finished)?;
                self.bootstrap_delete(stage.cursor)?;
            }
            Ok(MigrationStep {
                done: stage.rests && cursor.is_none(),
                records,
            })
        })
    }

    pub(super) fn under<T>(
        &self,
        generation: i64,
        run: &mut dyn FnMut() -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let bound = self.driver.generation();
        self.driver.generation_write(generation);
        let ran = run();
        self.driver.generation_write(bound);
        ran
    }

    fn unit_stage(&self) -> Result<Option<&'static Stage>, StorageError> {
        let copy = self
            .stage_state(CANDIDATE_COPY_STATE_KEY, CopyState::decode, "copy state")?
            .unwrap_or(CopyState::Unstarted);
        if let Some(stage) = COPIES.get(copy as usize) {
            return Ok(Some(stage));
        }
        let policy = self.stage_state(
            CANDIDATE_QUEUE_POLICY_STATE_KEY,
            PolicyState::decode,
            "queue policy phase",
        )?;
        Ok((policy != Some(PolicyState::Complete)).then_some(&POLICY))
    }

    fn stage_state<T>(
        &self,
        key: &str,
        decode: fn(&[u8]) -> Option<T>,
        what: &str,
    ) -> Result<Option<T>, StorageError> {
        self.bootstrap_read(key)?
            .map(|bytes| decode(&bytes).ok_or_else(|| invalid(what, &bytes)))
            .transpose()
    }

    /// docs/spec/storage/migration.md, Replaced
    pub(super) fn generation_delete_step(
        &self,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        if self.bootstrap_i64_read(ACTIVE_GENERATION_KEY)? == Some(generation) {
            return Err(StorageError::Unsatisfiable(
                "published active generation cannot be deleted".to_owned(),
            ));
        }
        if generation == self.driver.generation() {
            return Err(StorageError::Unsatisfiable(
                "currently bound generation cannot be deleted".to_owned(),
            ));
        }
        let claim = self.claim()?.filter(|claim| claim.generation == generation);
        let deleted = self.deleted_generations_read()?.contains(&generation);
        if claim.is_none() && !deleted {
            return Err(StorageError::Unsatisfiable(
                "generation is neither deleted nor an authorized stale candidate".to_owned(),
            ));
        }
        if claim.as_ref().is_some_and(|claim| !claim.abandoned) {
            return Err(StorageError::Unsatisfiable(
                "live candidate generation cannot be deleted".to_owned(),
            ));
        }
        let (mut records, _) = self.atomic(|| self.holds_release_step(generation))?;
        if records == 0 {
            records = self.atomic(|| {
                self.driver
                    .keys(&mut |keys| keys.origin_delete_page(generation, lsm::STEP))
            })?;
        }
        if records > 0 {
            return Ok(MigrationStep {
                done: false,
                records,
            });
        }
        self.atomic(|| {
            self.driver.keys(&mut |keys| {
                keys.documents_drop_generation(generation);
                keys.tables_drop(generation);
                Ok(())
            })
        })?;
        self.atomic(|| {
            if claim.is_none() {
                let mut deleted = self.deleted_generations_read()?;
                deleted.retain(|replaced| *replaced != generation);
                return self.deleted_generations_write(&deleted);
            }
            if self.bootstrap_i64_read(CANDIDATE_GENERATION_KEY)? != Some(generation) {
                return Err(StorageError::IncompatibleStore(
                    "stale candidate changed during cleanup".to_owned(),
                ));
            }
            self.candidate_forget()
        })?;
        Ok(REST)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid(what: &str, bytes: &[u8]) -> StorageError {
    StorageError::IncompatibleStore(format!(
        "candidate {what} is invalid: {}",
        String::from_utf8_lossy(bytes)
    ))
}
