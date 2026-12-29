//! docs/spec/runtime/kernel.yaml, Reopened, Journaled; docs/spec/storage/end.md, Reopen

use binding::CoreInput;
use storage::StorageError;
use value::Time;

use crate::broken::{Asked, Broken, Budgets};
use crate::calls::CallId;
use crate::life::Life;
use crate::open::Open;
use crate::outbox::Outbox;
use crate::reconcile::{Recovered, Reopen};
use crate::turn::Turn;
use crate::{Core, failed, indeterminate};

impl Core {
    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Reopen, Watches
    pub(crate) fn reopen(&mut self, now: Time, emptied: bool) {
        let mut budgets = Budgets::default();
        let opened = Open::open(
            &self.host.opened,
            &mut self.host.entropy,
            (now, emptied),
            &mut budgets.broken,
        );
        let mut fresh = match opened {
            Ok(fresh) => fresh,
            Err(error) => return self.unopened(now, error),
        };
        // docs/spec/storage/end.md, Reopen; docs/spec/storage/outbox.md, Recovery
        let emptied = fresh.store.emptied();
        if emptied {
            self.open.rejoin();
            // docs/spec/runtime/kernel.yaml, Barred
            self.open.hosted.unnamed();
        }
        fresh.follow(&mut self.open, &mut self.host.out, emptied);
        let ended = &mut *self.open;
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
            let (providers, unclaimed, sets, hidden, install) =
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
            if let Some(install) = install {
                open.reinstall(turn, install);
            }
            open.relinked(turn.life);
            // docs/spec/runtime/kernel.yaml, Subscribed
            for routed in turn.out.fan.reopened() {
                open.open_watch(turn, routed);
            }
            open.emptied(turn);
        });
    }

    /// docs/spec/storage/end.md, Watches, Stopped
    pub(crate) fn unopened(&mut self, now: Time, error: StorageError) {
        self.lend(now, |open, turn| {
            open.setup_close(turn);
            #[cfg(unix)]
            open.pack_close(turn);
            open.refuse_carried(turn);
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
    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Watches
    fn follow(&mut self, ended: &mut Self, out: &mut Outbox, emptied: bool) {
        std::mem::swap(&mut self.sealer, &mut ended.sealer);
        self.sealer.unload();
        out.refenced(self.store.fences());
        self.peers.follow(&mut ended.peers, out);
        self.watches.follow(&mut ended.watches, emptied);
        self.replication.follow(&mut ended.replication);
        self.schedule.follow(&ended.schedule);
        std::mem::swap(&mut self.client, &mut ended.client);
        self.store
            .identity()
            .follow(ended.store.identity().session());
        self.fetches.next = ended.fetches.next;
        self.watches.next_first = ended.watches.next_first;
        self.identity.follow(&ended.identity);
        self.reports.follow(&ended.reports);
        std::mem::swap(&mut self.slot, &mut ended.slot);
        std::mem::swap(&mut self.sealing, &mut ended.sealing);
        std::mem::swap(&mut self.tabs, &mut ended.tabs);
        // docs/spec/runtime/kernel.yaml, Lent
        std::mem::swap(&mut self.files.urls, &mut ended.files.urls);
        if !emptied {
            self.calls.landings = std::mem::take(&mut ended.calls.landings);
        }
        self.hosted.carry(&mut ended.hosted);
        self.calls.follow(&mut ended.calls);
        self.carry.unread = ended.carry.unread.take();
        #[cfg(feature = "counters")]
        self.store.carry_fault(&ended.store);
        self.carry.recovered = std::mem::take(&mut ended.carry.recovered);
        self.carry.reopen = ended.carry.reopen;
        if emptied {
            // docs/spec/storage/outbox.md, Crossed
            self.carry.reopen = Reopen::Held;
            out.emptied();
        }
        #[cfg(feature = "counters")]
        self.counters.follow(&mut ended.counters, emptied);
    }

    /// docs/spec/runtime/kernel.yaml, Reopened, Gated; docs/spec/sync/reset.md, Carried
    pub(crate) fn emptied(&mut self, turn: &mut Turn<'_>) {
        let admitted = self.calls.emptied(
            &self.identity.named(),
            (turn.store, &mut turn.budget.broken),
            turn.out,
        );
        for (call, request) in admitted {
            match call {
                CallId::Made(made) if request.job.is_none() => {
                    self.order(
                        turn,
                        CoreInput::Call {
                            call: made,
                            request,
                        },
                    );
                }
                _ => self.refuse(turn, call),
            }
        }
    }
}
