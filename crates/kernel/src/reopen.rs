//! docs/spec/runtime/kernel.yaml, Reopened, Journaled; docs/spec/storage/end.md, Reopen

use storage::StorageError;
use value::Time;

use crate::broken::{Asked, Broken, Budgets};
use crate::calls::Bound;
use crate::journal::{Asker, Replayed};
use crate::life::{Held, Life};
use crate::open::Open;
use crate::reconcile::{Recovered, Reopen};
use crate::turn::Turn;
use crate::{Core, failed, indeterminate};

impl Core {
    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Reopen, Watches
    pub(crate) fn reopen(&mut self, now: Time, emptied: bool, mut held: Held) {
        let mut budgets = Budgets::default();
        let opened = Open::open(
            &self.host.opened,
            &mut self.host.entropy,
            (now, emptied),
            &mut budgets.broken,
        );
        let mut fresh = match opened {
            Ok(fresh) => fresh,
            Err(error) => return self.unopened(now, error, held),
        };
        // docs/spec/storage/end.md, Reopen; docs/spec/storage/outbox.md, Recovery
        let emptied = fresh.store.emptied();
        if emptied {
            let rejoined = self.lend(now, |open, turn| {
                let rejoined = open.rejoin(turn);
                // docs/spec/runtime/kernel.yaml, Barred
                open.hosted.unnamed();
                rejoined
            });
            held.deferred.retain(|(call, ..)| !rejoined.contains(call));
        }
        // docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Watches
        let ended = &mut *self.open;
        std::mem::swap(&mut fresh.sealer, &mut ended.sealer);
        fresh.sealer.unload();
        self.host.out.refenced(fresh.store.fences());
        fresh.peers.follow(&mut ended.peers, &mut self.host.out);
        fresh.watches.follow(&mut ended.watches, emptied);
        fresh.replication.follow(&ended.replication);
        std::mem::swap(&mut fresh.client, &mut ended.client);
        fresh
            .store
            .identity()
            .follow(ended.store.identity().session());
        fresh.fetches.next = ended.fetches.next;
        fresh.watches.next_first = ended.watches.next_first;
        fresh.identity.follow(&ended.identity);
        fresh.reports.follow(&ended.reports);
        std::mem::swap(&mut fresh.slot, &mut ended.slot);
        std::mem::swap(&mut fresh.sealing, &mut ended.sealing);
        std::mem::swap(&mut fresh.tabs, &mut ended.tabs);
        // docs/spec/runtime/kernel.yaml, Lent
        std::mem::swap(&mut fresh.files.urls, &mut ended.files.urls);
        if !emptied {
            fresh.calls.landings = std::mem::take(&mut ended.calls.landings);
        }
        fresh.hosted.carry(&mut ended.hosted);
        fresh.calls.follow(&mut ended.calls);
        fresh.carry.unread = ended.carry.unread.take();
        #[cfg(feature = "counters")]
        fresh.store.carry_fault(&ended.store);
        fresh.carry.recovered = std::mem::take(&mut ended.carry.recovered);
        fresh.carry.reopen = ended.carry.reopen;
        if emptied {
            // docs/spec/storage/outbox.md, Crossed
            fresh.carry.reopen = Reopen::Held;
            self.host.out.emptied();
        }
        #[cfg(feature = "counters")]
        fresh.counters.follow(&mut ended.counters, emptied);
        let owed = ended.owed_install();
        #[cfg(unix)]
        if let Some(op) = ended.install.unplace().and_then(|served| served.op()) {
            fresh.client.operations_mut().release(op);
        }
        let mut journal = std::mem::take(&mut ended.journal);
        *self.open = fresh;
        self.host.budgets = budgets;
        self.life = Life::Open;

        self.lend(now, |open, turn| {
            let active = Broken::held(turn.own(
                Asked::Nobody,
                |slots| &mut slots.opened,
                |step| step.migration().active(),
            ))
            .map_err(|error| error.unwrap_or(StorageError::Ended));
            let (providers, unclaimed, sets, hidden, inputs) =
                journal.replay(owed, emptied, active);
            open.journal = journal;
            for (provider, hosted) in providers {
                open.judged(turn, |identity, stage| {
                    identity.enter(provider, hosted, stage);
                });
                open.journal.arrived(provider, hosted);
            }
            for provider in unclaimed {
                open.show(provider, false);
            }
            for (provider, source, fresh, generation) in sets {
                open.set_source(turn, provider, source, fresh, Some(generation));
            }
            for provider in hidden {
                open.show(provider, false);
            }
            open.replayed(turn, inputs);
            // docs/spec/runtime/kernel.yaml, Subscribed
            for routed in turn.out.fan.reopened() {
                open.open_watch(turn, routed);
            }
            open.reseat(turn, held.deferred, held.reloaded);
            for input in held.inputs {
                open.order(turn, input);
            }
        });
    }

    /// docs/spec/storage/end.md, Watches, Stopped
    pub(crate) fn unopened(&mut self, now: Time, error: StorageError, held: Held) {
        self.lend(now, |open, turn| {
            open.setup_close(turn);
            #[cfg(unix)]
            open.pack_close(turn);
            open.refuse_carried(turn, held);
            let ended = failed(&indeterminate().into());
            for Recovered { call, .. } in std::mem::take(&mut open.carry.recovered) {
                open.settle(turn, call, ended.clone());
            }
            open.release_landings(turn, true);
            turn.out.pay_all(
                (turn.store, &mut turn.budget.broken, &mut open.sealer),
                &ended,
            );
            turn.out
                .end((turn.store, &mut turn.budget.broken, &mut open.sealer));
            // docs/spec/storage/close.md, Drained
            open.coordinate(turn);
            open.hosted.stir();
            turn.out.effect(&binding::CoreEffect::Ended {
                failure: error.into(),
            });
        });
    }
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Reopened, Gated; docs/spec/sync/reset.md, Carried
    pub(crate) fn reseat(
        &mut self,
        turn: &mut Turn<'_>,
        deferred: Vec<Bound>,
        reloaded: Vec<Bound>,
    ) {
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
        let gated = gated
            .into_iter()
            .map(|(bound, arrival)| {
                let replicated = self.replicated(&bound.1);
                (bound, arrival, replicated)
            })
            .collect();
        self.calls.regate(
            gated,
            &self.identity.named(),
            (turn.store, &mut turn.budget.broken),
            turn.out,
        );
    }

    /// docs/spec/runtime/kernel.yaml, Journaled
    pub(crate) fn replayed(&mut self, turn: &mut Turn<'_>, inputs: Vec<Replayed>) {
        for replayed in inputs {
            match replayed {
                Replayed::Install(install) => self.reinstall(turn, install),
                Replayed::Jobs(local) => self.replayed_jobs(turn, local),
                Replayed::Start(options) => {
                    self.journal.started(&options);
                    self.start(turn, Asker::Replayed, options);
                }
                Replayed::Stop => self.stopped(),
            }
        }
    }
}
