//! docs/spec/runtime/kernel.yaml, Installed

use crate::calls::CallId;
use crate::handlers::{Handlers, Root};
use crate::journal::{Refused, Replaced};
use crate::setup::{Checked, Setup, Unit};
use binding::{CoreAnswer, CoreInput, Failure};
use storage::StorageError;
use value::Time;

#[cfg(unix)]
use super::served;
use super::{Core, IDLE, Step, failed, handlers, installing, sealer};

impl Core {
    /// docs/spec/runtime/kernel.yaml, Installed
    pub(super) fn install_input(&mut self, now: Time, input: CoreInput) {
        if let CoreInput::Install { call, .. } = input
            && self.owed_install().is_some()
        {
            return self.outbox.settle(
                (&self.store, &mut self.broken),
                CallId::Made(call),
                failed(&installing()),
            );
        }
        self.journal.installed(&input);
        if let CoreInput::Install {
            call,
            root,
            files,
            icu,
            key,
            cache,
        } = input
        {
            self.installs(
                now,
                call,
                Root::new(root, icu, key.as_deref(), cache),
                files,
            );
        }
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
        call: u32,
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
    pub(crate) fn install(&mut self, now: Time, call: u32, root: Root) {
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
                    Ok(setup) => self.setup = Some(setup),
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
    pub(super) fn owed_install(&self) -> Option<u32> {
        let placing = cfg_select! {
            unix => self.served.as_ref().map(served::Served::call),
            _ => None,
        };
        placing.or_else(|| {
            self.setup
                .as_ref()
                .filter(|setup| !setup.answered())
                .map(|setup| setup.call)
        })
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(super) fn installed(&mut self, now: Time, call: u32, root: &Root, checked: Checked) {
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
                        return self.outbox.settle(
                            (&self.store, &mut self.broken),
                            CallId::Made(call),
                            failed(&error.into()),
                        );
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
                self.outbox.settle(
                    (&self.store, &mut self.broken),
                    CallId::Made(call),
                    CoreAnswer::Done,
                );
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
    pub(super) fn install_refused(&mut self, now: Time, call: u32, failure: &Failure) {
        self.outbox.settle(
            (&self.store, &mut self.broken),
            CallId::Made(call),
            failed(failure),
        );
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
                    && let Some(input) = self.journal.again()
                {
                    self.install_input(now, input);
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
        let Some(setup) = &mut self.setup else {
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
                let (call, root) = (setup.call, setup.root.clone());
                if !setup.replaced() {
                    self.setup = None;
                }
                self.installed(now, call, &root, checked);
            }
            // docs/spec/runtime/kernel.yaml, Owes; docs/spec/storage/maintenance.md, Unit
            Ok(Unit::Done) => {
                self.setup = None;
                return Self::maintain(step);
            }
            // docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Reopen
            Err(_) if self.store.ended() => {}
            Err(error) => {
                let Some(setup) = self.setup.take() else {
                    return Ok(IDLE);
                };
                if setup.answered() {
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
