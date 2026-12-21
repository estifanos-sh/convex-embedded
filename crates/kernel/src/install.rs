//! docs/spec/runtime/kernel.yaml, Installed

use crate::handlers::{Handlers, Root};
use crate::journal::{self, Asker, Refused, Replaced};
use crate::setup::{Checked, Setup, Unit};
use binding::{CoreAnswer, CoreInput, Failure};
use storage::StorageError;
use value::Time;

#[cfg(unix)]
use super::served;
use super::{Core, IDLE, Step, failed, handlers, installing, sealer};

/// docs/spec/runtime/kernel.yaml, Installed; docs/spec/storage/migration.md, Replaced
#[derive(Default)]
pub(super) enum Install {
    #[default]
    Idle,
    #[cfg(unix)]
    Placing {
        served: Box<served::Served>,
        replacing: Option<Setup>,
    },
    Setting(Setup),
    Replacing(Setup),
}

impl Install {
    /// docs/spec/runtime/kernel.yaml, Installed
    fn owed(&self) -> Option<Asker> {
        match self {
            #[cfg(unix)]
            Self::Placing { served, .. } => Some(served.call()),
            Self::Setting(setup) => Some(setup.call),
            Self::Idle | Self::Replacing(_) => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(super) const fn installing(&self) -> bool {
        matches!(self, Self::Setting(_))
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(super) const fn placing(&self) -> bool {
        cfg_select! {
            unix => matches!(self, Self::Placing { .. }),
            _ => false,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Owes
    pub(super) const fn migrates(&self) -> bool {
        match self {
            #[cfg(unix)]
            Self::Placing { replacing, .. } => replacing.is_some(),
            Self::Setting(_) | Self::Replacing(_) => true,
            Self::Idle => false,
        }
    }

    const fn setup(&mut self) -> Option<&mut Setup> {
        match self {
            #[cfg(unix)]
            Self::Placing { replacing, .. } => replacing.as_mut(),
            Self::Setting(setup) | Self::Replacing(setup) => Some(setup),
            Self::Idle => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(super) fn take_setup(&mut self) -> Option<Setup> {
        match std::mem::take(self) {
            #[cfg(unix)]
            Self::Placing { served, replacing } => {
                *self = Self::Placing {
                    served,
                    replacing: None,
                };
                replacing
            }
            Self::Setting(setup) | Self::Replacing(setup) => Some(setup),
            Self::Idle => None,
        }
    }

    /// docs/spec/storage/migration.md, Replaced
    fn ready(&mut self, replaced: bool) {
        if let Self::Setting(_) = self
            && let Self::Setting(setup) = std::mem::take(self)
            && replaced
        {
            *self = Self::Replacing(setup);
        }
    }

    #[cfg(unix)]
    pub(super) const fn served(&self) -> Option<&served::Served> {
        match self {
            Self::Placing { served, .. } => Some(served),
            Self::Idle | Self::Setting(_) | Self::Replacing(_) => None,
        }
    }

    #[cfg(unix)]
    pub(super) const fn served_mut(&mut self) -> Option<&mut served::Served> {
        match self {
            Self::Placing { served, .. } => Some(served),
            Self::Idle | Self::Setting(_) | Self::Replacing(_) => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    #[cfg(unix)]
    pub(super) fn place(&mut self, served: Box<served::Served>) {
        let replacing = match std::mem::take(self) {
            Self::Setting(setup) | Self::Replacing(setup) => Some(setup),
            Self::Placing { replacing, .. } => replacing,
            Self::Idle => None,
        };
        *self = Self::Placing { served, replacing };
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    #[cfg(unix)]
    pub(super) fn unplace(&mut self) -> Option<Box<served::Served>> {
        let Self::Placing { .. } = self else {
            return None;
        };
        let Self::Placing { served, replacing } = std::mem::take(self) else {
            return None;
        };
        if let Some(setup) = replacing {
            *self = Self::Replacing(setup);
        }
        Some(served)
    }
}

impl Core {
    /// docs/spec/runtime/kernel.yaml, Installed
    pub(super) fn install_input(&mut self, now: Time, input: CoreInput) {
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
                now,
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
    pub(super) fn reinstall(&mut self, now: Time, install: journal::Install) {
        if self.owed_install().is_some() {
            return self.answer(install.call, failed(&installing()));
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
            now,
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
        now: Time,
        call: Asker,
        root: Result<Root, Failure>,
        files: Vec<binding::PackFile>,
    ) {
        let root = match root {
            Ok(root) => root,
            Err(failure) => return self.install_refused(now, call, &failure),
        };
        self.urls.cache(root.cache.as_deref());
        if files.is_empty() {
            return self.install(now, call, root);
        }
        cfg_select! {
            unix => {
                self.pack(now, call, root, files);
            }
            _ => {
                let worker = Failure::coded(
                    "EMBEDDED_INVARIANT",
                    "a browser's worker places its pack before it installs it",
                );
                self.install_refused(now, call, &worker);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(crate) fn install(&mut self, now: Time, call: Asker, root: Root) {
        let (opened, recorded) = match self.tried(now, &root) {
            Ok(tried) => tried,
            Err(failure) => return self.install_refused(now, call, &failure),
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
                    return self.install_refused(now, call, &error.into());
                }
                match Setup::new(call, root, schema, Checked::new(sealer, opened, recorded)) {
                    Ok(setup) => self.install = Install::Setting(setup),
                    Err(error) => self.install_refused(now, call, &error.into()),
                }
            }
            Ok(None) => {
                let checked = Checked::new(sealer::Sealer::new(None), opened, recorded);
                self.installed(now, call, &root, checked);
            }
            Err(failure) => self.install_refused(now, call, &failure),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(super) fn owed_install(&self) -> Option<Asker> {
        self.install.owed()
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(super) fn installed(&mut self, now: Time, call: Asker, root: &Root, checked: Checked) {
        let options = self.options().cloned();
        match Handlers::open(root, &mut self.entropy, options.as_ref()) {
            Ok(handlers) => {
                self.handlers = Some(handlers);
                self.outbox.sealer = checked.sealer;
                if let Some(digest) = checked.opened {
                    self.record(&digest);
                }
                self.watches.seal(self.outbox.sealer.filed());
                let read = crate::broken::Broken::held(self.own(
                    crate::broken::Asked::Somebody,
                    |budgets| &mut budgets.install,
                    |step| step.migration().active(),
                ));
                let generation = match read {
                    Ok(generation) => generation,
                    Err(error) => {
                        self.carry();
                        let error = error.unwrap_or(StorageError::Ended);
                        return self.answer(call, failed(&error.into()));
                    }
                };
                if let Replaced::Placed { before } = self.journal.serves(call, generation) {
                    cfg_select! {
                        unix => {
                            self.pack_prune(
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
                self.carry();
                self.answer(call, CoreAnswer::Done);
            }
            Err(failure) => {
                self.carry();
                self.install_refused(now, call, &failure);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed; docs/spec/runtime/handlers.yaml, Touched
    fn tried(
        &mut self,
        now: Time,
        root: &Root,
    ) -> Result<(Option<String>, Option<Vec<u8>>), Failure> {
        let mut opened = Ok(None);
        let took = crate::broken::Broken::held(self.own(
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
        Ok((handlers::trial(root, now, recorded.as_deref())?, recorded))
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    fn record(&mut self, digest: &str) {
        let took = crate::broken::Broken::held(self.own(
            crate::broken::Asked::Somebody,
            |budgets| &mut budgets.install,
            |step| step.migration().pack_write(digest.as_bytes()),
        ));
        if let Err(error) = took.map_err(|error| error.unwrap_or(StorageError::Ended)) {
            self.outbox.effect(&binding::CoreEffect::Trace {
                span: "store.pack".to_owned(),
                failure: error.into(),
            });
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed; docs/spec/storage/end.md, Reopen
    pub(super) fn install_refused(&mut self, now: Time, call: Asker, failure: &Failure) {
        self.answer(call, failed(failure));
        let mut active = Ok(None);
        let read = crate::broken::Broken::held(self.own(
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
                    self.reinstall(now, install);
                }
            }
            Refused::Moved => self.handlers = None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed; docs/spec/storage/lifecycle.yaml, Stepped
    pub(super) fn migrate(
        &mut self,
        step: &storage::Step<'_>,
        now: Time,
    ) -> Result<Step, StorageError> {
        let maintenance = step.maintenance();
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
                self.outbox.effect(&binding::CoreEffect::Migrated {
                    phase: phase.to_owned(),
                    records: u32::try_from(records).unwrap_or(u32::MAX),
                });
            }
            Ok(Unit::Ready) => {
                let checked = setup.delete();
                let (call, root, replaced) = (setup.call, setup.root.clone(), setup.replaced());
                self.install.ready(replaced);
                self.installed(now, call, &root, checked);
            }
            // docs/spec/runtime/kernel.yaml, Owes; docs/spec/storage/maintenance.md, Unit
            Ok(Unit::Done) => {
                drop(self.install.take_setup());
                return Self::maintain(step);
            }
            // docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Reopen
            Err(_) if self.store.ended() => {}
            Err(error) => {
                let answered = !self.install.installing();
                let Some(setup) = self.install.take_setup() else {
                    return Ok(IDLE);
                };
                if answered {
                    // docs/spec/storage/migration.md, Replaced
                    self.outbox.effect(&binding::CoreEffect::Trace {
                        span: "store.migration".to_owned(),
                        failure: error.into(),
                    });
                } else {
                    self.install_refused(now, setup.call, &error.into());
                }
            }
        }
        Ok(Step::Busy)
    }
}
