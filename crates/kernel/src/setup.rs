//! The store's setup for the schema the installed pack holds, a unit a turn: the preparation
//! finds that schema active, or prepares a candidate generation and copies the active one into
//! it, cuts each identity's queued mutations at the first the schema refuses, finalizes, binds and
//! hydrates it, checks every row it holds against the schema and cuts over to it in a FULL commit.
//! Each unit is one bounded store transaction, so a store of any size migrates without one
//! large one, and a crash resumes from the candidate the units left. A failure leaves the active
//! generation in place. Once the install is answered, the generations the cutover replaced are
//! deleted, a unit at a time as well.

use storage::{EmbeddedStore, MigrationStep, StorageError, StoreSchema, Target};

use crate::handlers::Root;
use crate::sealer::Sealer;

/// What an install's checks hand to the pack it installs: the sealed and membership fields its
/// schema declares, and the digest of the pack whose engine opened for the first time over this
/// store, recorded once the store is laid out (docs/spec/runtime/handlers.yaml, Touched).
pub(crate) struct Checked {
    pub(crate) sealer: Sealer,
    pub(crate) opened: Option<String>,
}

impl Checked {
    pub(crate) const fn new(sealer: Sealer, opened: Option<String>) -> Self {
        Self { sealer, opened }
    }
}

pub struct Setup {
    /// The install this setup answers.
    pub(crate) call: u32,
    pub(crate) root: Root,
    /// What the install's checks hand to the pack once it is installed.
    checked: Checked,
    target: Target,
    stage: Stage,
    /// The generations the store no longer reads from, deleted after the install is answered.
    deleted: Vec<i64>,
}

enum Stage {
    Prepare,
    /// A candidate prepared for another schema, deleted before the preparation runs again.
    Clean(i64),
    Copy(i64),
    Policy(i64),
    Finalize(i64),
    Materialize(i64),
    Check(i64),
    Cutover(i64),
    /// The store stands on the schema: the install is owed its answer.
    Ready,
    Delete,
}

/// What one unit did: `Ran` a step of `phase` that moved `records`, or the store now stands on
/// the target (`Ready`), or the deletions after it ended (`Done`).
pub enum Unit {
    Ran { phase: &'static str, records: usize },
    Ready,
    Done,
}

impl Setup {
    /// The setup for `schema` the install `call` of the pack at `root` waits on.
    ///
    /// # Errors
    /// A schema the store refuses to hold.
    pub(crate) fn new(
        call: u32,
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

    /// Whether the install is answered and only the deletions remain.
    #[must_use]
    pub const fn answered(&self) -> bool {
        matches!(self.stage, Stage::Delete)
    }

    /// The install is answered with what its checks hand over: what remains is deleting the
    /// replaced generations.
    pub(crate) fn delete(&mut self) -> Checked {
        self.stage = Stage::Delete;
        std::mem::replace(&mut self.checked, Checked::new(Sealer::new(None), None))
    }

    /// Whether a generation the cutover replaced remains to delete.
    pub(crate) fn replaced(&self) -> bool {
        !self.deleted.is_empty()
    }

    /// The candidate the store holds bound, which a failure must release.
    const fn bound(&self) -> bool {
        matches!(self.stage, Stage::Materialize(_) | Stage::Check(_))
    }

    /// Releases the candidate the store holds bound, if any, so it reads the active generation.
    pub(crate) fn release(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        if self.bound() {
            self.stage = Stage::Prepare;
            store.migration().unbind()?;
        }
        Ok(())
    }

    /// One bounded unit of the setup. A failure while the candidate is bound releases it first,
    /// so the store reads the active generation again.
    ///
    /// # Errors
    /// The store's refusal of the unit, a row the schema refuses among them.
    pub fn step(&mut self, store: &EmbeddedStore) -> Result<Unit, StorageError> {
        let unit = self.unit(store);
        if unit.is_err() {
            self.release(store)?;
        }
        unit
    }

    fn unit(&mut self, store: &EmbeddedStore) -> Result<Unit, StorageError> {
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
                // A bind that fails after the store took the candidate still leaves it bound, so
                // the release is owed from the moment the bind is asked for.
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
