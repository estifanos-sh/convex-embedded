//! docs/spec/runtime/kernel.yaml, Installed

use crate::handlers::{Handlers, Root};
use crate::journal::{self, Asker, Refused, Replaced};
use crate::setup::{Checked, Setup, Unit};
use binding::{CoreAnswer, CoreInput, Failure};
use storage::StorageError;

use crate::open::Open;
use crate::turn::Turn;

#[cfg(unix)]
use super::served;
use super::{IDLE, Step, failed, handlers, installing, sealer};

/// docs/spec/runtime/kernel.yaml, Installed; docs/spec/storage/migration.md, Replaced
#[derive(Default)]
pub(super) enum Install {
    #[default]
    Idle,
    #[cfg(unix)]
    Served {
        served: Box<served::Served>,
        answered: Option<Setup>,
    },
    Unanswered(Setup),
    Answered(Setup),
}

impl Install {
    /// docs/spec/runtime/kernel.yaml, Installed
    fn owed(&self) -> Option<Asker> {
        match self {
            #[cfg(unix)]
            Self::Served { served, .. } => Some(served.call()),
            Self::Unanswered(setup) => Some(setup.call),
            Self::Idle | Self::Answered(_) => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(super) const fn installing(&self) -> bool {
        matches!(self, Self::Unanswered(_))
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(super) const fn placing(&self) -> bool {
        cfg_select! {
            unix => matches!(self, Self::Served { .. }),
            _ => false,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Owes
    pub(super) const fn setup(&mut self) -> Option<&mut Setup> {
        match self {
            #[cfg(unix)]
            Self::Served { answered, .. } => answered.as_mut(),
            Self::Unanswered(setup) | Self::Answered(setup) => Some(setup),
            Self::Idle => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(super) fn take_setup(&mut self) -> Option<Setup> {
        match std::mem::take(self) {
            #[cfg(unix)]
            Self::Served { served, answered } => {
                *self = Self::Served {
                    served,
                    answered: None,
                };
                answered
            }
            Self::Unanswered(setup) | Self::Answered(setup) => Some(setup),
            Self::Idle => None,
        }
    }

    /// docs/spec/storage/migration.md, Replaced
    fn ready(&mut self, replaced: bool) {
        if let Self::Unanswered(_) = self
            && let Self::Unanswered(setup) = std::mem::take(self)
            && replaced
        {
            *self = Self::Answered(setup);
        }
    }

    #[cfg(unix)]
    pub(super) const fn served_mut(&mut self) -> Option<&mut served::Served> {
        match self {
            Self::Served { served, .. } => Some(served),
            Self::Idle | Self::Unanswered(_) | Self::Answered(_) => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    #[cfg(unix)]
    pub(super) fn place(&mut self, served: Box<served::Served>) {
        let answered = match std::mem::take(self) {
            Self::Unanswered(setup) | Self::Answered(setup) => Some(setup),
            Self::Served { answered, .. } => answered,
            Self::Idle => None,
        };
        *self = Self::Served { served, answered };
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    #[cfg(unix)]
    pub(super) fn unplace(&mut self) -> Option<Box<served::Served>> {
        let Self::Served { .. } = self else {
            return None;
        };
        let Self::Served { served, answered } = std::mem::take(self) else {
            return None;
        };
        if let Some(setup) = answered {
            *self = Self::Answered(setup);
        }
        Some(served)
    }
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Installed
    pub(super) fn install_input(&mut self, turn: &mut Turn<'_>, input: CoreInput<'_>) {
        if let CoreInput::Install {
            call,
            root,
            files,
            icu,
            key,
            cache,
        } = input
        {
            self.reinstall(
                turn,
                journal::Install {
                    call: Asker::Host(call),
                    root,
                    files,
                    icu,
                    key,
                    cache,
                },
            );
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed, Journaled
    pub(super) fn reinstall(&mut self, turn: &mut Turn<'_>, install: journal::Install) {
        if self.owed_install().is_some() {
            return self.answer(turn, install.call, failed(&installing()));
        }
        self.journal.installed(install.clone());
        let journal::Install {
            call,
            root,
            files,
            icu,
            key,
            cache,
        } = install;
        self.installs(
            turn,
            call,
            Root::new(root, icu, key.as_deref(), cache),
            files,
        );
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    #[cfg_attr(
        not(unix),
        expect(
            clippy::needless_pass_by_value,
            reason = "only a unix host places the files it is handed"
        )
    )]
    pub(super) fn installs(
        &mut self,
        turn: &mut Turn<'_>,
        call: Asker,
        root: Result<Root, Failure>,
        files: Vec<binding::PackFile>,
    ) {
        let root = match root {
            Ok(root) => root,
            Err(failure) => return self.install_refused(turn, call, &failure),
        };
        self.files.urls.cache(root.cache.as_deref());
        self.watches.cache(root.cache.as_deref());
        if files.is_empty() {
            return self.install(turn, call, root);
        }
        cfg_select! {
            unix => {
                self.pack(turn, call, root, files);
            }
            _ => {
                let worker = Failure::coded(
                    "EMBEDDED_INVARIANT",
                    "a browser's worker places its pack before it installs it",
                );
                self.install_refused(turn, call, &worker);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(crate) fn install(&mut self, turn: &mut Turn<'_>, call: Asker, root: Root) {
        let (opened, recorded) = match tried(turn, &root) {
            Ok(tried) => tried,
            Err(failure) => return self.install_refused(turn, call, &failure),
        };
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("install schema");
        let schema = handlers::pack_schema(&root).and_then(|schema| {
            schema
                .map(|schema| {
                    let sealer = sealer::Sealer::new(Some(&schema));
                    storage::StoreSchema::try_from(schema).map(|store| (store, sealer))
                })
                .transpose()
        });
        match schema {
            Ok(Some((schema, sealer))) => {
                if opened.is_some()
                    && let Err(error) = schema.touch()
                {
                    return self.install_refused(turn, call, &error.into());
                }
                match Setup::new(call, root, schema, Checked::new(sealer, opened, recorded)) {
                    Ok(setup) => self.install = Install::Unanswered(setup),
                    Err(error) => self.install_refused(turn, call, &error.into()),
                }
            }
            Ok(None) => {
                let checked = Checked::new(sealer::Sealer::new(None), opened, recorded);
                self.installed(turn, call, &root, checked);
            }
            Err(failure) => self.install_refused(turn, call, &failure),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(super) fn owed_install(&self) -> Option<Asker> {
        self.install.owed()
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(super) fn installed(
        &mut self,
        turn: &mut Turn<'_>,
        call: Asker,
        root: &Root,
        checked: Checked,
    ) {
        let options = self.options().cloned();
        match Handlers::open(root, turn.entropy, options.as_ref()) {
            Ok(handlers) => {
                let context = handlers.keyrings();
                self.repack(turn, Some(handlers));
                // docs/spec/runtime/kernel.yaml, Loaded
                self.calls.landed();
                // docs/spec/mutations/online.yaml, Barrier
                self.hosted.stir();
                self.sealer = checked.sealer.sized(context);
                if let Some(digest) = checked.opened {
                    record(turn, &digest);
                }
                let read = crate::broken::Broken::held(turn.own(
                    crate::broken::Asked::Somebody,
                    |budgets| &mut budgets.install,
                    |step| step.migration().active(),
                ));
                let generation = match read {
                    Ok(generation) => generation,
                    Err(error) => {
                        self.carry(turn);
                        let error = error.unwrap_or(StorageError::Ended);
                        return self.answer(turn, call, failed(&error.into()));
                    }
                };
                if let Replaced::Placed { before } = self.journal.serves(call, generation) {
                    cfg_select! {
                        unix => {
                            served::pack_prune(
                                turn,
                                &root.manifest,
                                before.as_deref(),
                                checked.recorded.as_deref(),
                            );
                        }
                        _ => {
                            drop((before, checked.recorded));
                        }
                    }
                }
                self.carry(turn);
                self.answer(turn, call, CoreAnswer::Done);
            }
            Err(failure) => {
                self.carry(turn);
                self.install_refused(turn, call, &failure);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed; docs/spec/storage/end.md, Reopen
    pub(super) fn install_refused(&mut self, turn: &mut Turn<'_>, call: Asker, failure: &Failure) {
        self.answer(turn, call, failed(failure));
        let mut active = Ok(None);
        let read = crate::broken::Broken::held(turn.own(
            crate::broken::Asked::Somebody,
            |budgets| &mut budgets.install,
            |step| {
                active = step.migration().active();
                Ok(())
            },
        ));
        let read = read.map_err(|error| error.unwrap_or(StorageError::Ended));
        match self.journal.refused(call, read.and(active)) {
            Refused::Unserved => {}
            Refused::Serves => {
                if self.handlers.is_none()
                    && let Some(install) = self.journal.again()
                {
                    self.reinstall(turn, install);
                }
            }
            Refused::Moved => self.repack(turn, None),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed; docs/spec/storage/lifecycle.yaml, Stepped
    pub(super) fn migrate(
        &mut self,
        turn: &mut Turn<'_>,
        step: &storage::Step<'_>,
    ) -> Result<Step, StorageError> {
        let maintenance = step.lifecycle().maintenance();
        // docs/spec/storage/maintenance.md, Fenced
        let due = if maintenance.fenced() {
            0
        } else {
            maintenance.due()
        };
        if due > 0 {
            maintenance.step(due)?;
            return Ok(Step::Busy);
        }
        let Some(setup) = self.install.setup() else {
            return Ok(IDLE);
        };
        #[cfg(feature = "counters")]
        let stepping = storage::Phase::enter("install setup");
        let unit = setup.step(step);
        #[cfg(feature = "counters")]
        drop(stepping);
        match unit {
            Ok(Unit::Ran { phase, records }) => {
                turn.out.effect(&binding::CoreEffect::Migrated {
                    phase: phase.to_owned(),
                    records: u32::try_from(records).unwrap_or(u32::MAX),
                });
            }
            Ok(Unit::Ready) => {
                let checked = setup.delete();
                let (call, root, replaced) = (setup.call, setup.root.clone(), setup.replaced());
                self.install.ready(replaced);
                self.installed(turn, call, &root, checked);
            }
            // docs/spec/runtime/kernel.yaml, Owes; docs/spec/storage/maintenance.md, Unit
            Ok(Unit::Done) => {
                drop(self.install.take_setup());
                return crate::stop::maintain(step);
            }
            // docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Reopen
            Ok(Unit::Refused(_)) | Err(_) if turn.store.ended() => {}
            // docs/spec/runtime/kernel.yaml, Broken
            Err(error) => return Err(error),
            Ok(Unit::Refused(error)) => {
                let answered = !self.install.installing();
                let Some(setup) = self.install.take_setup() else {
                    return Ok(IDLE);
                };
                if answered {
                    // docs/spec/storage/migration.md, Replaced
                    turn.out.effect(&binding::CoreEffect::Trace {
                        span: "store.migration".to_owned(),
                        failure: error.into(),
                    });
                } else {
                    self.install_refused(turn, setup.call, &error.into());
                }
            }
        }
        Ok(Step::Busy)
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(crate) fn setup_close(&mut self, turn: &mut Turn<'_>) {
        if !self.install.installing() {
            drop(self.install.take_setup());
            return;
        }
        let Some(mut setup) = self.install.take_setup() else {
            return;
        };
        let took = crate::broken::Broken::held(turn.own(
            crate::broken::Asked::Somebody,
            |budgets| &mut budgets.install,
            |step| setup.release(step),
        ));
        // docs/spec/storage/close.md, Settled
        let error = took.err().flatten().unwrap_or(StorageError::Closed);
        self.answer(turn, setup.call, failed(&error.into()));
    }
}

/// docs/spec/runtime/kernel.yaml, Installed; docs/spec/runtime/handlers.yaml, Touched
fn tried(turn: &mut Turn<'_>, root: &Root) -> Result<(Option<String>, Option<Vec<u8>>), Failure> {
    let mut opened = Ok(None);
    let took = crate::broken::Broken::held(turn.own(
        crate::broken::Asked::Somebody,
        |budgets| &mut budgets.install,
        |step| {
            opened = step.migration().pack();
            Ok(())
        },
    ));
    match took {
        Ok(()) => {}
        Err(Some(error)) => return Err(error.into()),
        Err(None) => return Err(Failure::from(StorageError::Ended)),
    }
    let recorded = opened?;
    Ok((
        handlers::trial(root, turn.now, recorded.as_deref())?,
        recorded,
    ))
}

/// docs/spec/runtime/kernel.yaml, Installed
fn record(turn: &mut Turn<'_>, digest: &str) {
    let took = crate::broken::Broken::held(turn.own(
        crate::broken::Asked::Somebody,
        |budgets| &mut budgets.install,
        |step| step.migration().pack_write(digest.as_bytes()),
    ));
    if let Err(error) = took.map_err(|error| error.unwrap_or(StorageError::Ended)) {
        turn.out.effect(&binding::CoreEffect::Trace {
            span: "store.pack".to_owned(),
            failure: error.into(),
        });
    }
}
