//! Installing a pack and migrating to it.

use crate::handlers::{Handlers, Root};
use crate::journal::Refused;
use crate::setup::{Checked, Setup, Unit};
use binding::{CoreAnswer, CoreInput, Failure};
use storage::StorageError;
use value::Time;

#[cfg(unix)]
use super::served;
use super::{Core, IDLE, Step, failed, handlers, installing, sealer};

impl Core {
    /// Takes the host's install, refused while another is owed its answer, so the journal holds
    /// the one the core is setting up.
    pub(super) fn install_input(&mut self, now: Time, input: CoreInput) {
        if let CoreInput::Install { call, .. } = input
            && self.owed_install().is_some()
        {
            return self.outbox.settle(call, failed(&installing()));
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

    /// Installs the pack `root` names once the `files` a development server serves are placed
    /// beside it; a browser's worker places every file before it installs.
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

    /// Sets the store up for the schema the pack at `root` holds, which the install `call` is
    /// answered after; a pack that holds none installs at once.
    pub(crate) fn install(&mut self, now: Time, call: u32, root: Root) {
        let opened = match self.tried(now, &root) {
            Ok(opened) => opened,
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
                match Setup::new(call, root, schema, Checked::new(sealer, opened)) {
                    Ok(setup) => self.setup = Some(setup),
                    Err(error) => self.install_refused(now, call, &error.into()),
                }
            }
            Ok(None) => {
                let checked = Checked::new(sealer::Sealer::new(None), opened);
                self.installed(now, call, &root, checked);
            }
            Err(failure) => self.install_refused(now, call, &failure),
        }
    }

    /// The host's install the core still owes its answer: the pack it places, or the setup for
    /// its schema.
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

    /// Installs the application's functions from the pack whose manifest is `root`.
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
                let mut active = Ok(None);
                let read = self
                    .store
                    .job(&mut |store| active = store.migration().active());
                self.journal.serves(call, read.and(active).ok().flatten());
                self.carry();
                self.outbox.settle(call, CoreAnswer::Done);
            }
            Err(failure) => {
                self.carry();
                self.install_refused(now, call, &failure);
            }
        }
    }

    /// Opens the engine of a pack this store has not seen open once: its digest, which the
    /// install records once it is answered (docs/spec/runtime/handlers.yaml, Touched).
    fn tried(&self, now: Time, root: &Root) -> Result<Option<String>, Failure> {
        let mut opened = Ok(None);
        self.store
            .job(&mut |store| opened = store.migration().pack())?;
        handlers::trial(root, now, opened?.as_deref())
    }

    /// Records `digest` as the pack whose engine opened over this store. A store that refuses
    /// the record only costs the next install of the pack one more trial.
    fn record(&mut self, digest: &str) {
        let mut written = Ok(());
        let job = self
            .store
            .job(&mut |store| written = store.migration().pack_write(digest.as_bytes()));
        if let Err(error) = job.and(written) {
            self.outbox.effect(&binding::CoreEffect::Trace {
                span: "store.pack".to_owned(),
                error: error.message(),
            });
        }
    }

    /// Refuses the install `call`. While the store stands on the generation the pack that serves
    /// was answered on, that pack serves on, installed again when an instance's end left nothing
    /// serving; once a cutover moved the store, the refusal stands and no pack serves, for none
    /// may migrate it back (docs/spec/storage/end.md, Reopen).
    pub(super) fn install_refused(&mut self, now: Time, call: u32, failure: &Failure) {
        self.outbox.settle(call, failed(failure));
        let mut active = Ok(None);
        let read = self
            .store
            .job(&mut |store| active = store.migration().active());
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

    /// One unit of the setup, behind any maintenance the store's commits owe, so the migration's
    /// writes are folded as they land rather than held until it ends.
    pub(super) fn migrate(&mut self, now: Time) -> Result<Step, StorageError> {
        let mut stepped = Ok(false);
        self.store.job(&mut |store| {
            let maintenance = store.maintenance();
            let due = maintenance.due();
            stepped = if due > 0 {
                maintenance.step(due).map(|_| true)
            } else {
                Ok(false)
            };
        })?;
        if stepped? {
            return Ok(Step::Busy);
        }
        let Some(setup) = &mut self.setup else {
            return Ok(IDLE);
        };
        let mut unit = Err(StorageError::Ended);
        #[cfg(feature = "counters")]
        let stepping = storage::Phase::enter("install setup");
        let ran = self.store.job(&mut |store| unit = setup.step(store));
        #[cfg(feature = "counters")]
        drop(stepping);
        match ran.and(unit) {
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
            // A `Done` unit deletes nothing: the turn takes the maintenance's step instead, so no
            // exchange comes back to find nothing (docs/spec/storage/maintenance.md, Unit).
            Ok(Unit::Done) => {
                self.setup = None;
                return self.maintain();
            }
            // The reopened instance answers the install the end interrupted
            // (docs/spec/storage/end.md, Reopen).
            Err(_) if self.store.ended() => {}
            Err(error) => {
                let Some(setup) = self.setup.take() else {
                    return Ok(IDLE);
                };
                if setup.answered() {
                    // The replaced generations are deleted again by the next install's setup.
                    self.outbox.effect(&binding::CoreEffect::Trace {
                        span: "store.migration".to_owned(),
                        error: error.message(),
                    });
                } else {
                    self.install_refused(now, setup.call, &error.into());
                }
            }
        }
        Ok(Step::Busy)
    }
}
