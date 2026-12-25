//! docs/spec/runtime/kernel.yaml, Reopened

use binding::{CoreInput, Failure};
use std::sync::Arc;
use storage::StorageError;
use value::Time;

#[cfg(unix)]
use super::operations;
use super::{ClientState, Core, IDLE, Phase, Phased, Step, dispatch, failed, indeterminate};
use crate::calls::CallId;
use crate::journal::{Asker, Replayed};

impl Core {
    /// docs/spec/runtime/kernel.yaml, Installed
    pub(super) fn setup_close(&mut self) {
        if !self.install.installing() {
            drop(self.install.take_setup());
            return;
        }
        let Some(mut setup) = self.install.take_setup() else {
            return;
        };
        let took = crate::broken::Broken::held(self.own(
            crate::broken::Asked::Somebody,
            |budgets| &mut budgets.install,
            |step| setup.release(step),
        ));
        // docs/spec/storage/close.md, Settled
        let error = took.err().flatten().unwrap_or(StorageError::Closed);
        self.answer(setup.call, failed(&error.into()));
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Corrupt
    pub(crate) fn notice(&mut self) -> bool {
        let ended = self.phase == Phase::Open && self.store.ended();
        if ended {
            if self.store.corrupt() {
                self.release_landings(false);
                self.lose_recovered();
                self.outbox.lose();
                self.end_instance(true);
            } else {
                self.end_instance(false);
            }
        }
        ended
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Reopen
    pub(super) fn end_instance(&mut self, emptied: bool) {
        self.moves(Phased::Ended { emptied });
        self.end_firsts();
        self.hosted.stir();
        self.stop_client(crate::client::Caller::Nobody);
    }

    /// docs/spec/runtime/kernel.yaml, Driven; docs/spec/sync/pages.yaml, Held
    pub(super) fn close_client(&mut self) {
        if let ClientState::Active(client) = &mut self.client {
            let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, None, None);
            self.watches.write(&lens, client, &mut self.broken);
            client.close();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Driven; docs/spec/sync/pages.yaml, Held
    pub(crate) fn stop_client(&mut self, call: crate::client::Caller) {
        if let ClientState::Active(client) = &mut self.client {
            let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, None, None);
            self.watches.write(&lens, client, &mut self.broken);
            client.stop(call);
        }
    }

    /// docs/spec/sync/reset.md, Epoch, Left; docs/spec/storage/outbox.md, Kept
    pub(crate) fn reset_under(&mut self) -> Result<(), Failure> {
        if self.phase != Phase::Open {
            return Ok(());
        }
        self.stored(&mut |store| store.outbox().keep())?;
        self.release_landings(false);
        self.end_instance(true);
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Reopened
    pub(crate) fn carry_calls(&mut self, now: Time) {
        if !self.carrying() {
            return;
        }
        let carried = self.calls.carry();
        for (call, request, account) in carried.calls {
            self.carry_call(call, request, account);
        }
        self.deferred.extend(carried.deferred);
        self.answer_waiters(now, carried.waiters);
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/reset.md, Carried
    pub(super) fn carry_call(
        &mut self,
        call: CallId,
        request: binding::CallRequest,
        account: Option<crate::calls::Account>,
    ) {
        if request.job.is_some() {
            return self.refuse(call);
        }
        // docs/spec/storage/outbox.md, Crossed; docs/spec/sync/reset.md, Carried
        self.outbox.cross(call);
        match (call, account) {
            (CallId::Made(call), None) => self.carried.push(CoreInput::Call { call, request }),
            (call, account) => self.reloaded.push((call, request, account)),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Corrupt
    pub(super) fn refuse_carried(&mut self) {
        for input in std::mem::take(&mut self.carried) {
            if let CoreInput::Call { call, .. } = input {
                self.refuse(CallId::Made(call));
            }
        }
        for (call, ..) in std::mem::take(&mut self.reloaded) {
            self.refuse(call);
        }
        for (call, ..) in std::mem::take(&mut self.deferred) {
            self.refuse(call);
        }
        for call in self.hosted.unjoin() {
            self.settle(call, crate::hosted::indeterminate());
        }
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/outbox.md, Crossed
    fn emptied(&mut self) {
        self.reopen = crate::Reopen::Held;
        self.outbox.emptied();
    }

    /// docs/spec/runtime/kernel.yaml, Reopened
    pub(super) fn reopen(&mut self, now: Time, emptied: bool) {
        let entropy = self.entropy.read();
        #[cfg(feature = "counters")]
        let reending = self.reending.take();
        let opened = Self::opened(
            &self.opened.path,
            &self.opened.selector_key,
            &self.opened.default_identity_key,
            entropy,
            self.opened.key,
            (now, emptied),
            Arc::clone(&self.syncer),
        );
        #[cfg(feature = "counters")]
        let opened = opened.and_then(|fresh| match reending {
            Some(crate::Reend::Unopened) => Err(StorageError::Ended),
            _ => Ok(fresh),
        });
        let mut fresh = match opened {
            Ok(fresh) => fresh,
            Err(error) => return self.unopened(error),
        };
        // docs/spec/storage/end.md, Reopen; docs/spec/storage/outbox.md, Recovery
        let emptied = fresh.store.emptied();
        if emptied {
            self.rejoin();
            // docs/spec/runtime/kernel.yaml, Barred
            self.hosted.unnamed();
        }
        // docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Watches
        std::mem::swap(&mut fresh.outbox, &mut self.outbox);
        fresh.outbox.sealer.unload();
        fresh.outbox.refenced(fresh.store.fences());
        fresh.peers.follow(&mut self.peers, &mut fresh.outbox);
        fresh.watches.follow(&self.watches, emptied);
        fresh.replication.follow(&self.replication);
        std::mem::swap(&mut fresh.client, &mut self.client);
        fresh.store.session().follow(self.store.session().open());
        fresh.next_wait = self.next_wait;
        fresh.next_first = self.next_first;
        fresh.identity.follow(&self.identity);
        fresh.reports.follow(&self.reports);
        std::mem::swap(&mut fresh.slot, &mut self.slot);
        std::mem::swap(&mut fresh.sealing, &mut self.sealing);
        fresh.scope = std::mem::take(&mut self.scope);
        std::mem::swap(&mut fresh.receipts, &mut self.receipts);
        // docs/spec/runtime/kernel.yaml, Lent
        std::mem::swap(&mut fresh.urls, &mut self.urls);
        if !emptied {
            fresh.landings = std::mem::take(&mut self.landings);
        }
        fresh.hosted.carry(&mut self.hosted);
        // docs/spec/runtime/kernel.yaml, Barred
        fresh.store.barrier().hold(fresh.hosted.barrier());
        fresh.unread = self.unread.take();
        #[cfg(feature = "counters")]
        fresh.store.carry_fault(&self.store);
        fresh.recovered = std::mem::take(&mut self.recovered);
        fresh.reopen = self.reopen;
        if emptied {
            fresh.emptied();
        }
        #[cfg(feature = "counters")]
        {
            fresh.reending = reending;
            fresh.counted(self, emptied);
        }
        let owed = self.owed_install();
        #[cfg(unix)]
        if let Some(op) = self.install.unplace().and_then(|served| served.op()) {
            operations(&mut fresh.client).release(op);
        }
        let carried = std::mem::take(&mut self.carried);
        let reloaded = std::mem::take(&mut self.reloaded);
        let deferred = std::mem::take(&mut self.deferred);
        let mut journal = std::mem::take(&mut self.journal);
        let active = crate::broken::Broken::held(fresh.own(
            crate::broken::Asked::Nobody,
            |budgets| &mut budgets.opened,
            |step| step.migration().active(),
        ))
        .map_err(|error| error.unwrap_or(StorageError::Ended));
        let (providers, unclaimed, sets, hidden, inputs) = journal.replay(owed, emptied, active);
        fresh.journal = journal;
        *self = fresh;

        for (provider, hosted) in providers {
            self.judged(|identity, stage| identity.enter(provider, hosted, stage));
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
        self.replayed(now, inputs);
        // docs/spec/runtime/kernel.yaml, Subscribed
        for routed in self.outbox.fan.reopened() {
            self.open_watch(routed);
        }
        self.reseat(deferred, reloaded);
        for input in carried {
            self.order(input);
        }
    }

    /// docs/spec/storage/end.md, Watches, Stopped
    fn unopened(&mut self, error: StorageError) {
        self.setup_close();
        #[cfg(unix)]
        self.pack_close();
        self.refuse_carried();
        let ended = failed(&indeterminate().into());
        for crate::Recovered { call, .. } in std::mem::take(&mut self.recovered) {
            self.outbox
                .settle((&self.store, &mut self.broken), call, ended.clone());
        }
        self.release_landings(true);
        self.outbox.pay_all((&self.store, &mut self.broken), &ended);
        self.outbox.end((&self.store, &mut self.broken));
        // docs/spec/storage/close.md, Drained
        self.coordinate();
        self.hosted.stir();
        self.outbox.effect(&binding::CoreEffect::Ended {
            failure: error.into(),
        });
    }

    /// docs/spec/storage/end.md, Sync
    pub(crate) fn unsettle(&mut self, held: crate::Unsettled) {
        if let Some(unread) = self.unread.as_mut() {
            return unread.held.push(held);
        }
        let Some(unsure) = self.store.unsure() else {
            return self.settle_held(held, &Err(indeterminate()));
        };
        self.unread = Some(crate::Unread {
            held: vec![held],
            unsure,
        });
    }

    /// docs/spec/storage/end.md, Sync
    pub(super) fn settle_unread(&mut self) {
        let Some(crate::Unread { held, unsure }) = self.unread.take() else {
            return;
        };
        let read = if self.store.ended() {
            Err(indeterminate())
        } else {
            match self.store.reaches(unsure) {
                storage::Survived::Whole => Ok(()),
                storage::Survived::Lost => Err(StorageError::unlaid()),
                storage::Survived::Mixed => Err(StorageError::unsure()),
            }
        };
        for held in held {
            self.settle_held(held, &read);
        }
    }

    /// docs/spec/storage/end.md, Watches; docs/spec/queries/watches.yaml, Landed
    pub(super) fn recover(&mut self) {
        if self.recovered.is_empty() || self.phase == Phase::Open && self.routing() {
            return;
        }
        let open = self.phase == Phase::Open;
        let at = if open {
            self.watches.owe_watched(&mut self.outbox)
        } else {
            0
        };
        for crate::Recovered {
            call,
            value,
            pushed,
        } in std::mem::take(&mut self.recovered)
        {
            let answer = binding::CoreAnswer::Returned { value };
            let store = (&*self.store, &mut self.broken);
            if open {
                let on = crate::outbox::On::Device(pushed);
                self.outbox.settle_at(store, call, answer, at, on);
            } else {
                self.outbox.settle(store, call, answer);
            }
        }
    }

    /// docs/spec/storage/end.md, Watches, Corrupt
    fn lose_recovered(&mut self) {
        for recovered in std::mem::take(&mut self.recovered) {
            match recovered.pushed {
                Some(mutation) => {
                    let answer = binding::CoreAnswer::Returned {
                        value: recovered.value,
                    };
                    self.outbox.lost(mutation, recovered.call, answer);
                }
                None => self.recovered.push(recovered),
            }
        }
    }

    /// docs/spec/storage/end.md, Sync
    fn settle_held(&mut self, held: crate::Unsettled, read: &Result<(), StorageError>) {
        match (held, read) {
            (crate::Unsettled::Flush(call), read) => {
                let answer = read.clone().map_err(Failure::from);
                self.outbox.stored(call, crate::done(answer));
            }
            (crate::Unsettled::Run(call, value, pushed), Ok(())) => {
                self.recovered.push(crate::Recovered {
                    call,
                    value,
                    pushed,
                });
                self.recover();
            }
            (crate::Unsettled::Run(call, ..), Err(error)) => {
                let answer = failed(&error.clone().into());
                self.outbox
                    .settle((&self.store, &mut self.broken), call, answer);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Reopened, Gated; docs/spec/sync/reset.md, Carried
    fn reseat(&mut self, deferred: Vec<crate::calls::Bound>, reloaded: Vec<crate::calls::Bound>) {
        for (call, request, account) in deferred {
            let replicated = self.replicated(&request);
            self.calls.carried(call, request, (account, replicated));
        }
        let (gated, reloaded): (Vec<_>, Vec<_>) = reloaded
            .into_iter()
            .map(|bound| (bound, self.calls.relaunching()))
            .partition(|((.., account), _)| account.is_some());
        self.calls.reload(
            reloaded
                .into_iter()
                .map(|((call, request, _), arrival)| (call, request, arrival))
                .collect(),
        );
        self.calls.regate(
            gated,
            &self.identity.named(),
            (&self.store, &mut self.broken),
            &mut self.outbox,
        );
    }

    /// docs/spec/runtime/kernel.yaml, Journaled
    fn replayed(&mut self, now: Time, inputs: Vec<Replayed>) {
        for replayed in inputs {
            match replayed {
                Replayed::Install(install) => self.reinstall(now, install),
                Replayed::Jobs(local) => self.take(now, CoreInput::Jobs { local }),
                Replayed::Start(options) => {
                    self.journal.started(&options);
                    self.start(Asker::Replayed, options);
                }
                Replayed::Stop => self.stopped(),
            }
        }
    }

    /// docs/spec/storage/lifecycle.yaml, Stepped
    pub(super) fn maintain(step: &storage::Step<'_>) -> Result<Step, StorageError> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("store maintenance");
        let maintenance = step.maintenance();
        if maintenance.fenced() {
            return Ok(IDLE);
        }
        Ok(if maintenance.idle()? {
            Step::Busy
        } else {
            IDLE
        })
    }
}
