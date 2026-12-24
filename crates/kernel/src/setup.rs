//! docs/spec/storage/migration.md, Candidate, Units, Failure, Replaced

use storage::{MigrationStep, StorageError, StoreSchema, Target};

use crate::handlers::Root;
use crate::journal::Asker;
use crate::sealer::Sealer;

/// docs/spec/runtime/kernel.yaml, Installed; docs/spec/runtime/handlers.yaml, Touched
pub(crate) struct Checked {
    pub(crate) sealer: Sealer,
    pub(crate) opened: Option<String>,
    /// docs/spec/runtime/pack/place.yaml, Kept
    pub(crate) recorded: Option<Vec<u8>>,
}

impl Checked {
    pub(crate) const fn new(
        sealer: Sealer,
        opened: Option<String>,
        recorded: Option<Vec<u8>>,
    ) -> Self {
        Self {
            sealer,
            opened,
            recorded,
        }
    }
}

pub struct Setup {
    /// docs/spec/storage/migration.md, Install
    pub(crate) call: Asker,
    pub(crate) root: Root,
    /// docs/spec/runtime/kernel.yaml, Installed
    checked: Checked,
    target: Target,
    stage: Stage,
    /// docs/spec/storage/migration.md, Replaced
    deleted: Vec<i64>,
}

enum Stage {
    Prepare,
    /// docs/spec/storage/migration.md, Candidate
    Clean(i64),
    Copy(i64),
    Policy(i64),
    Finalize(i64),
    Materialize(i64),
    Check(i64),
    Cutover(i64),
    /// docs/spec/storage/migration.md, Failure
    Refused(StorageError),
    /// docs/spec/storage/migration.md, Install
    Ready,
    Delete,
}

/// docs/spec/storage/migration.md, Units
pub enum Unit {
    Ran {
        phase: &'static str,
        records: usize,
    },
    Ready,
    /// docs/spec/storage/migration.md, Failure
    Refused(StorageError),
    Done,
}

impl Setup {
    /// docs/spec/storage/migration.md, Install
    pub(crate) fn new(
        call: Asker,
        root: Root,
        schema: StoreSchema,
        checked: Checked,
    ) -> Result<Self, StorageError> {
        Ok(Self {
            call,
            root,
            checked,
            target: Target::new(schema)?,
            stage: Stage::Prepare,
            deleted: Vec::new(),
        })
    }

    /// docs/spec/storage/migration.md, Install
    pub(crate) fn delete(&mut self) -> Checked {
        self.stage = Stage::Delete;
        std::mem::replace(
            &mut self.checked,
            Checked::new(Sealer::new(None), None, None),
        )
    }

    /// docs/spec/storage/migration.md, Replaced
    pub(crate) fn replaced(&self) -> bool {
        !self.deleted.is_empty()
    }

    /// docs/spec/storage/migration.md, Failure
    const fn bound(&self) -> bool {
        matches!(
            self.stage,
            Stage::Materialize(_) | Stage::Check(_) | Stage::Refused(_)
        )
    }

    /// docs/spec/storage/migration.md, Abandoned
    const fn copied(&self) -> bool {
        matches!(
            self.stage,
            Stage::Copy(_)
                | Stage::Policy(_)
                | Stage::Finalize(_)
                | Stage::Materialize(_)
                | Stage::Check(_)
                | Stage::Cutover(_)
        )
    }

    /// docs/spec/storage/migration.md, Failure
    pub(crate) fn release(&mut self, store: &storage::Step<'_>) -> Result<(), StorageError> {
        if self.bound() {
            self.stage = Stage::Prepare;
            store.migration().unbind()?;
        }
        Ok(())
    }

    /// docs/spec/storage/migration.md, Failure; docs/spec/runtime/kernel.yaml, Broken
    pub fn step(&mut self, store: &storage::Step<'_>) -> Result<Unit, StorageError> {
        match self.unit(store) {
            Err(error) if self.copied() => {
                self.stage = Stage::Refused(error);
                self.unit(store)
            }
            Err(error) if !matches!(self.stage, Stage::Refused(_)) => Ok(Unit::Refused(error)),
            unit => unit,
        }
    }

    fn unit(&mut self, store: &storage::Step<'_>) -> Result<Unit, StorageError> {
        let migration = store.migration();
        let schema = self.target.schema();
        let ran = |phase, step: MigrationStep| Unit::Ran {
            phase,
            records: step.records,
        };
        Ok(match &mut self.stage {
            Stage::Prepare => {
                let prepared = migration.prepare(schema)?;
                if let Some(stale) = prepared.cleanup_generation {
                    self.stage = Stage::Clean(stale);
                    return Ok(Unit::Ran {
                        phase: "prepare",
                        records: 0,
                    });
                }
                self.deleted = prepared.deleted_generations;
                if prepared.required {
                    self.deleted.push(prepared.active_generation);
                    self.stage = Stage::Copy(prepared.candidate_generation);
                    Unit::Ran {
                        phase: "prepare",
                        records: 0,
                    }
                } else {
                    self.stage = Stage::Ready;
                    Unit::Ready
                }
            }
            Stage::Clean(generation) => {
                let step = migration.delete().step(*generation)?;
                if step.done {
                    self.stage = Stage::Prepare;
                }
                ran("clean", step)
            }
            Stage::Copy(generation) => {
                let generation = *generation;
                let step = migration.copy().step(generation)?;
                if step.done {
                    self.stage = Stage::Policy(generation);
                }
                ran("copy", step)
            }
            Stage::Policy(generation) => {
                let generation = *generation;
                let step = migration.policy().step(&self.target, generation)?;
                if step.done {
                    self.stage = Stage::Finalize(generation);
                }
                ran("policy", step)
            }
            Stage::Finalize(generation) => {
                let generation = *generation;
                migration.finalize(schema, generation)?;
                // docs/spec/storage/migration.md, Failure
                self.stage = Stage::Materialize(generation);
                migration.bind(schema, generation)?;
                Unit::Ran {
                    phase: "finalize",
                    records: 0,
                }
            }
            Stage::Materialize(generation) => {
                let generation = *generation;
                let step = migration.materialize().step(generation)?;
                if step.done {
                    self.stage = Stage::Check(generation);
                }
                ran("materialize", step)
            }
            Stage::Check(generation) => {
                let generation = *generation;
                let step = migration.check(&self.target, generation)?;
                if step.done {
                    migration.unbind()?;
                    self.stage = Stage::Cutover(generation);
                }
                ran("check", step)
            }
            Stage::Cutover(generation) => {
                migration.cutover(schema, *generation)?;
                self.stage = Stage::Ready;
                Unit::Ready
            }
            Stage::Refused(error) => {
                migration.abandon()?;
                Unit::Refused(error.clone())
            }
            Stage::Ready => Unit::Ready,
            Stage::Delete => {
                let Some(&generation) = self.deleted.first() else {
                    return Ok(Unit::Done);
                };
                let step = migration.delete().step(generation)?;
                if step.done {
                    self.deleted.remove(0);
                }
                ran("delete", step)
            }
        })
    }
}
