//! Closing, stopping and reopening an instance and its clients.

use binding::{CoreInput, Failure};
use storage::StorageError;
use value::Time;

#[cfg(unix)]
use super::operations;
use super::{ClientState, Core, IDLE, Phase, Step, dispatch, failed, indeterminate, stage};

impl Core {
    /// The store closes: a setup not yet answered is refused as the store's other calls are,
    /// its candidate released, and the deletions after one are left for the next install.
    pub(super) fn setup_close(&mut self) {
        let Some(mut setup) = self.setup.take() else {
            return;
        };
        if setup.answered() {
            return;
        }
        let mut released = Ok(());
        let error = self
            .store
            .job(&mut |store| released = setup.release(store))
            .and(released)
            .err()
            .unwrap_or(StorageError::Closed);
        self.outbox.settle(setup.call, failed(&error.into()));
    }

    /// Whether the store instance ended under the core just now: from then on the core stops it
    /// and reopens the path, emptied when the engine found its bytes corrupt, its calls carried
    /// as a reset's are (docs/spec/storage/end.md, Corrupt).
    pub(crate) fn notice(&mut self) -> bool {
        let ended = self.phase == Phase::Open && self.store.ended();
        if ended {
            if self.store.corrupt() {
                self.outbox.lose(&failed(&indeterminate().into()));
                self.empty();
            } else {
                self.end_instance();
            }
        }
        ended
    }

    /// The store instance ended under the core, by a failed durable sync or a panic in a store job:
    /// it stops as a close does, every call taken from now on refused `EMBEDDED_STORE_ENDED`, and
    /// once it has stopped the core reopens the same path (docs/spec/storage/end.md, Reopen).
    pub(super) fn end_instance(&mut self) {
        self.reopening = true;
        self.phase = Phase::Stopping;
        self.end_firsts();
        self.hosted.stir();
        self.close_client();
    }

    /// Stops the client behind the scope write the watches still owe it, so a page the app dropped
    /// is closed by the next session (docs/spec/sync/pages.yaml, Held).
    pub(super) fn close_client(&mut self) {
        if let ClientState::Active(client) = &mut self.client {
            let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, None);
            self.watches.write(&lens, client);
            client.close();
        }
    }

    /// Stops the client for `call` behind the scope write the watches still owe it
    /// (docs/spec/sync/pages.yaml, Held).
    pub(crate) fn stop_client(&mut self, call: u64) {
        if let ClientState::Active(client) = &mut self.client {
            let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, None);
            self.watches.write(&lens, client);
            client.stop(call);
        }
    }

    /// docs/spec/sync/reset.md, Epoch, Pending; docs/spec/storage/outbox.md, Kept
    pub(crate) fn reset_under(&mut self) -> Result<(), Failure> {
        if self.phase != Phase::Open {
            return Ok(());
        }
        self.stored(&mut |store| store.outbox().keep())?;
        self.empty();
        Ok(())
    }

    pub(super) fn empty(&mut self) {
        self.emptying = true;
        self.end_instance();
    }

    /// Takes the calls not yet run out of the ending instance, for the reopened one to run.
    pub(crate) fn carry_calls(&mut self) {
        if !self.carrying() {
            return;
        }
        let carried = self.calls.carry();
        for (call, request) in carried.calls {
            self.carry_call(call, request);
        }
        self.deferred.extend(carried.deferred);
    }

    /// Carries `call` to the reopened instance, but for a scheduled job's run: the emptying takes
    /// the job's row, and a job whose row is gone does not run (docs/spec/sync/reset.md, Carried).
    pub(super) fn carry_call(&mut self, call: u32, request: binding::CallRequest) {
        if request.job.is_some() {
            return self.outbox.settle(call, failed(&self.refused().into()));
        }
        self.carried.push(CoreInput::Call { call, request });
    }

    /// The host closed the store while a reopen was to carry its calls, or the reopen failed: each
    /// ends as the close or the instance's end ends every other.
    pub(super) fn refuse_carried(&mut self) {
        let refused = failed(&self.refused().into());
        for input in std::mem::take(&mut self.carried) {
            if let CoreInput::Call { call, .. } = input {
                self.outbox.settle(call, refused.clone());
            }
        }
        for (call, _) in std::mem::take(&mut self.deferred) {
            self.outbox.settle(call, refused.clone());
        }
    }

    /// Opens the path the ended instance held and asks it what the host asked that one: the
    /// reopened store resolves what the ended one could not report against what it made durable.
    /// The replication client's operations and its Convex session carry over, so no id the host
    /// still holds is numbered again, a mutation the ended driver left goes again under its request
    /// id, and the reconnect clock does not start afresh. A reopen that fails leaves the store
    /// ended.
    pub(super) fn reopen(&mut self, now: Time) {
        self.reopening = false;
        let emptied = self.emptying;
        let entropy = self.entropy.read();
        let opened = Self::opened(
            &self.opened.path,
            &self.opened.selector_key,
            &self.opened.default_identity_key,
            entropy,
            self.opened.key,
            now,
            self.emptying,
        );
        let mut fresh = match opened {
            Ok(fresh) => fresh,
            Err(error) => {
                self.emptying = false;
                self.setup_close();
                #[cfg(unix)]
                self.pack_close();
                self.refuse_carried();
                self.outbox.pay_all(&failed(&indeterminate().into()));
                self.outbox.end();
                self.hosted.stir();
                self.outbox.effect(&binding::CoreEffect::Ended {
                    failure: error.into(),
                });
                return;
            }
        };
        // The outbox carries the settlements the ended instance's watches held: each is released
        // once the watch the reopened core restores publishes (docs/spec/storage/end.md, Watches).
        std::mem::swap(&mut fresh.outbox, &mut self.outbox);
        fresh.watches.follow(&self.watches);
        std::mem::swap(&mut fresh.client, &mut self.client);
        fresh
            .store
            .remote()
            .session()
            .follow(self.store.remote().session().open());
        fresh.next_wait = self.next_wait;
        fresh.next_first = self.next_first;
        fresh.identity.follow(&self.identity);
        std::mem::swap(&mut fresh.slot, &mut self.slot);
        std::mem::swap(&mut fresh.sealing, &mut self.sealing);
        fresh.scope = std::mem::take(&mut self.scope);
        fresh.hosted.carry(&mut self.hosted);
        let owed = self.owed_install();
        #[cfg(unix)]
        if let Some(op) = self.served.take().and_then(|served| served.op()) {
            operations(&mut fresh.client).release(op);
        }
        let carried = std::mem::take(&mut self.carried);
        let deferred = std::mem::take(&mut self.deferred);
        let mut journal = std::mem::take(&mut self.journal);
        let mut active = Ok(None);
        let read = fresh
            .store
            .job(&mut |store| active = store.migration().active());
        let (providers, unclaimed, sets, hidden, inputs) =
            journal.replay(owed, emptied, read.and(active));
        fresh.journal = journal;
        *self = fresh;
        for (provider, hosted) in providers {
            let mut stage = stage(
                &self.store,
                &mut self.client,
                &mut self.calls,
                &mut self.outbox,
                &mut self.watches,
                &self.tally,
            );
            self.identity.enter(provider, hosted, &mut stage);
            self.journal.arrived(provider, hosted);
        }
        for provider in unclaimed {
            self.show(provider, false);
        }
        for (provider, source, fresh, generation) in sets {
            self.set_source(provider, source, fresh, Some(generation));
        }
        for provider in hidden {
            self.show(provider, false);
        }
        for input in inputs {
            self.take(now, input);
        }
        // The watches the host's subscribers share keep their ids and the answers they hold.
        for input in self.outbox.fan.reopened() {
            self.open_watch(input);
        }
        for (call, request) in deferred {
            self.calls.carried(call, request);
        }
        for input in carried {
            self.order(input);
        }
    }

    pub(super) fn maintain(&self) -> Result<Step, StorageError> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("store maintenance");
        let mut stepped = Ok(false);
        self.store.job(&mut |store| {
            let maintenance = store.maintenance();
            let due = maintenance.due();
            stepped = if due > 0 {
                maintenance.step(due).map(|step| step.owes())
            } else {
                maintenance.idle()
            };
        })?;
        Ok(if stepped? { Step::Busy } else { IDLE })
    }
}
