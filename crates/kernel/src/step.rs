//! docs/spec/runtime/kernel.yaml, Turn, Owes, Broken

use std::sync::Arc;

use binding::{CoreEffect, CoreInput, Reply};
use value::Time;

use crate::broken::Refusal;
use crate::client::{Client, ClientState};
use crate::handlers::Handlers;
use crate::life::{Life, Stop};
use crate::open::Open;
use crate::turn::{Decided, Effects, Turn};
use crate::{Core, IDLE, Step, failed, indeterminate, scheduled};

impl Core {
    /// docs/spec/runtime/kernel.yaml, Turn; docs/engineering/size.yaml, Compiles
    pub fn run(&mut self, now: Time, decoded: Vec<CoreInput<'_>>) -> Vec<u8> {
        let _turn = value::region::Turn::begin();
        let mut effects = match self.begin(now) {
            Ok(effects) => effects,
            Err(reply) => return reply,
        };
        for input in decoded {
            self.input(input, now, &mut effects);
        }
        let step = self.step(now, &mut effects);
        self.reply(now, step)
    }

    /// docs/spec/runtime/kernel.yaml, Turn, Broken, Fenced
    fn begin<'a>(&mut self, now: Time) -> Result<Effects<'a>, Vec<u8>> {
        self.open.slot.sealed = false;
        self.open.store.lifecycle().clock(now);
        self.host.out.spans.at(now);
        #[expect(clippy::unused_result_ok, reason = "docs/spec/storage/end.md, Turn")]
        self.open.store.fence_take().ok();
        self.lend(now, |open, turn| {
            open.fenced(turn);
            turn.spare();
        });
        if let Some(failure) = self.host.budgets.broken.answer(false) {
            return Err(Reply::failed(&failure));
        }
        self.lend(now, Open::write_receipts);
        Ok(Effects { frames: Vec::new() })
    }

    /// docs/spec/runtime/kernel.yaml, Turn
    pub fn step(&mut self, now: Time, out: &mut Effects<'_>) -> Step {
        let frames = std::mem::take(&mut out.frames);
        self.lend(now, Open::prepare);
        #[cfg(feature = "counters")]
        self.open.counters.panicked();
        let step =
            if self.open.store.lifecycle().gated() || matches!(self.life, Life::Closed { .. }) {
                self.lend(now, |open, turn| {
                    if !turn.broke() {
                        open.keep(turn, frames);
                    }
                });
                IDLE
            } else {
                self.lend(now, |open, turn| {
                    if !turn.broke() {
                        open.supervise(turn);
                    }
                    if !turn.broke() {
                        open.send_hosted(turn);
                    }
                    if !turn.broke() {
                        if open.reconciling(turn.life) || open.copying(turn.life) {
                            open.keep(turn, frames);
                        } else if matches!(open.client, ClientState::Active(_)) {
                            open.online(turn, frames);
                        } else {
                            open.offline(turn, frames);
                        }
                    }
                    if !turn.broke() {
                        open.woken(turn);
                    }
                });
                self.conclude(now)
            };
        // docs/spec/runtime/kernel.yaml, Owes
        if self.lend(now, Open::notice) {
            Step::Busy
        } else {
            step
        }
    }

    /// docs/spec/runtime/kernel.yaml, Turn, Slotted, Owes, Broken
    fn reply(&mut self, now: Time, mut step: Step) -> Vec<u8> {
        let syncer = Arc::clone(&self.host.syncer);
        self.lend(now, |open, turn| {
            turn.spare();
            // docs/spec/runtime/kernel.yaml, Broken
            let outbox = &mut *turn.out;
            turn.budget
                .broken
                .read(turn.store, &mut turn.budget.slots.flush, |step| {
                    outbox.flush(step)
                });
            open.release_firsts(turn);
            open.coordinate(turn);
            if !turn.broke() {
                // docs/spec/runtime/kernel.yaml, Dispatched
                let waits = open.routing() || open.copying(turn.life);
                if turn.life.is_open() && !waits && open.turn_peers(turn) {
                    step = Step::Busy;
                }
            }
            // docs/spec/runtime/kernel.yaml, Broken, Owes
            if let ClientState::Active(client) = &mut open.client {
                if let Some(error) = client.unread() {
                    let owed =
                        std::mem::replace(&mut turn.budget.slots.driven, storage::Owed::Fresh(()));
                    if let Some(again) = turn.budget.broken.owe(owed, error) {
                        turn.budget.slots.driven = again;
                    }
                } else if !client.owed() {
                    turn.budget.slots.driven = storage::Owed::Fresh(());
                }
            }
            // docs/spec/storage/end.md, Unknown
            if turn.broke() {
                open.refuse_calls(turn);
            }
            // docs/spec/runtime/kernel.yaml, Broken, Owes
            let outbox = &mut *turn.out;
            turn.budget
                .broken
                .read(turn.store, &mut turn.budget.slots.flush, |step| {
                    outbox.flush(step)
                });
            open.floored(turn);
            if let Some(unread) = turn.budget.broken.turned() {
                turn.out.effect(&CoreEffect::Trace {
                    span: "store.read".to_owned(),
                    failure: unread,
                });
                step = Step::Busy;
            }
            // docs/spec/storage/durability.md, Asked
            if let Some(fence) = turn.store.fence_hand() {
                syncer.sync(fence);
                // docs/spec/storage/end.md, Turn; docs/spec/storage/maintenance.md, Called
                if turn.store.fence_take().unwrap_or(false) {
                    step = Step::Busy;
                }
                // docs/spec/storage/durability.md, Sent
                let sends = matches!(&open.client, ClientState::Active(client) if client.syncing());
                if open.fenced(turn) && (sends || open.hosted.owes(open.calls.changes())) {
                    step = Step::Busy;
                }
            }
            #[cfg(feature = "counters")]
            let released = storage::Phase::enter("reply release");
            let effects = turn.out.release();
            #[cfg(feature = "counters")]
            drop(released);
            #[cfg(feature = "counters")]
            let _encode = storage::Phase::enter("reply encode");
            if let Some(error) = turn.budget.broken.answer(!effects.is_empty()) {
                return Reply::failed(&error);
            }
            // docs/spec/runtime/kernel.yaml, Owes
            if turn.budget.broken.owed() {
                step = Step::Busy;
            }
            let mut out = Reply::ok(10 + effects.len() + open.slot.owed());
            match step {
                Step::Busy => {
                    out.bool(true);
                    out.bool(false);
                }
                Step::Idle { wake } => {
                    out.bool(false);
                    out.bool(wake.is_some());
                    if let Some(wake) = wake {
                        out.f64(wake.at);
                    }
                }
            }
            out.raw(&effects);
            open.slot.release(&mut out);
            out.finish()
        })
    }

    /// docs/spec/runtime/kernel.yaml, Turn, Leased, Freed, Reopened; docs/spec/files/upload.yaml, Answer
    pub(crate) fn conclude(&mut self, now: Time) -> Step {
        let clearing = self.lend(now, |open, turn| {
            if !turn.broke() && !open.copying(turn.life) {
                open.decide(turn, |slots| &mut slots.admit, Open::admit);
            }
            if !turn.broke() {
                open.settled_turn(turn);
            }
            let clearing = open.asks.clearing();
            if !turn.broke() {
                open.serve(turn);
            }
            if turn.life.is_open() && !open.reconciling(turn.life) && !open.copying(turn.life) {
                // docs/spec/sync/sealer.yaml, Needed
                if !turn.broke() {
                    open.stand_keys(turn);
                }
                if !turn.broke() {
                    open.expire_jobs(turn);
                }
                if !turn.broke() {
                    open.run_job(turn);
                }
                if !turn.broke() {
                    open.run_watches(turn);
                }
            }
            // docs/spec/runtime/kernel.yaml, Freed, Reopened; docs/spec/files/upload.yaml, Answer
            if !turn.broke()
                && open.calls.quiet()
                && (open.hosted.quiet() || turn.life.carrying())
                && !open.handlers.as_ref().is_some_and(Handlers::running)
                && matches!(&open.client, ClientState::Idle(operations)
                    if !operations.posting()
                        || matches!(turn.life, Life::Halted { .. }) && turn.life.reopening())
            {
                turn.fence();
            }
            clearing
        });
        let step = if self.lend(now, |_, turn| turn.broke()) {
            IDLE
        } else {
            self.owed(now)
        };
        // docs/spec/runtime/kernel.yaml, Owes
        if clearing && !self.open.asks.clearing() && self.life.is_open() {
            Step::Busy
        } else {
            step
        }
    }

    /// docs/spec/runtime/kernel.yaml, Owes, Woken
    pub(crate) fn owed(&mut self, now: Time) -> Step {
        if matches!(
            self.life,
            Life::Fenced {
                stop: Stop::Reopen { emptied: true },
                ..
            }
        ) {
            let anchored = self.lend(now, |open, turn| {
                open.rejoin(turn);
                open.decide(
                    turn,
                    |slots| &mut slots.anchor,
                    |open, _, step| open.anchor(step),
                )
            });
            match anchored {
                Decided::Landed(()) => {}
                Decided::Refused(Refusal::Ended) => {
                    self.lend(now, Open::unanchored);
                }
                Decided::Refused(Refusal::Closed) => return IDLE,
                Decided::Owed | Decided::Broke => return Step::Busy,
            }
        }
        // docs/spec/runtime/kernel.yaml, Owes
        let unwritten = self.lend(now, |open, turn| {
            open.watches.owing() && !turn.life.ending()
                || turn.life.is_open()
                    && (open.reconciling(turn.life) || !open.calls.landings.is_empty())
                || open.calls.owed()
                || open.hosted.owes(open.calls.changes())
                    && (turn.life.is_open() || !turn.life.carrying())
                || matches!(&open.client, ClientState::Active(client) if client.owed())
                || open.startable(turn)
                || open.pulling()
        });
        // docs/spec/runtime/kernel.yaml, Owes
        match self.advance(now) {
            Decided::Refused(Refusal::Ended) if self.lend(now, Open::notice) => Step::Busy,
            Decided::Landed(Step::Idle { .. }) | Decided::Refused(_)
                if matches!(self.life, Life::Closed { .. }) =>
            {
                IDLE
            }
            Decided::Landed(Step::Idle { .. }) | Decided::Refused(Refusal::Ended) if unwritten => {
                Step::Busy
            }
            Decided::Landed(Step::Idle { .. }) | Decided::Refused(Refusal::Ended)
                if self.life.is_open() =>
            {
                Step::Idle {
                    wake: self.wake(now),
                }
            }
            // docs/spec/runtime/kernel.yaml, Owes
            Decided::Landed(Step::Idle { .. }) | Decided::Refused(_)
                if matches!(self.life, Life::Halted { .. }) =>
            {
                Step::Idle {
                    wake: self
                        .open
                        .handlers
                        .as_ref()
                        .and_then(Handlers::wake)
                        .map(|at| scheduled(at.on(now))),
                }
            }
            Decided::Landed(step) => step,
            Decided::Refused(Refusal::Closed | Refusal::Ended) => IDLE,
            Decided::Owed | Decided::Broke => Step::Busy,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Slot
    #[must_use]
    pub const fn sealed(&self) -> bool {
        self.open.slot.sealed
    }

    /// docs/spec/runtime/kernel.yaml, Driven; docs/spec/sync/contracts.yaml, Derived
    #[must_use]
    pub const fn unread() -> &'static str {
        "the replication driver ended"
    }
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Turn; docs/spec/storage/migration.md, Units; docs/spec/sync/auth/partitions.yaml, Clear
    #[inline(never)]
    pub(crate) fn prepare(&mut self, turn: &mut Turn<'_>) {
        // docs/spec/storage/migration.md, Units
        if self.copying(turn.life) {
            return;
        }
        if !turn.broke() {
            let moved = self.peers.drive(
                turn.store,
                self.client.active().and_then(Client::paged),
                &mut turn.budget.broken,
            );
            self.rendered(turn, moved);
            self.sealer.note(turn.store, &mut turn.budget.broken);
        }
        if !turn.broke() {
            self.decide(turn, |slots| &mut slots.admit, Self::admit);
        }
        if !turn.broke() {
            self.reconcile(turn);
        }
        // docs/spec/sync/auth/partitions.yaml, Clear
        if self.reconciling(turn.life) || self.asks.clearing() {
            return;
        }
        if !turn.broke() {
            self.stand_keys(turn);
        }
        if !turn.broke() {
            self.hold(turn);
        }
        if !turn.broke() {
            self.serve_calls(turn);
        }
        if !turn.broke() {
            self.run_watches(turn);
        }
        if !turn.broke() {
            self.wake_actions(turn);
        }
        if !turn.broke() {
            self.stand_keys(turn);
        }
        if !turn.broke()
            && matches!(
                self.decide(
                    turn,
                    |slots| &mut slots.keep,
                    |open, _, step| open.sealer.keep(step)
                ),
                Decided::Landed(true)
            )
        {
            self.unseal(turn);
        }
        if !turn.broke() {
            self.linked_keys(turn);
        }
    }

    /// docs/spec/storage/durability.md, Asked, Sent
    pub(crate) fn fenced(&mut self, turn: &mut Turn<'_>) -> bool {
        let returned = turn.out.fenced(turn.store.fences());
        if returned {
            self.hosted.settled();
        }
        returned
    }

    /// docs/spec/runtime/kernel.yaml, Broken, Freed; docs/spec/storage/end.md, Unknown
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn refuse_calls(&mut self, turn: &mut Turn<'_>) {
        let refused = failed(&turn.life.refused().into());
        let (served, waiters) = self.calls.serve(
            Some(&refused),
            (turn.store, &mut turn.budget.broken),
            turn.out,
        );
        let mut waiters = waiters;
        for ready in served {
            self.settle(turn, ready.call, refused.clone());
            waiters.extend(ready.waiter);
        }
        self.refuse_hosted(turn);
        self.answer_waiters(turn, waiters);
    }
}

impl Turn<'_> {
    /// docs/spec/runtime/kernel.yaml, Freed; docs/spec/storage/end.md, Watches; docs/spec/files/upload.yaml, Answer
    pub(crate) fn fence(&mut self) {
        if matches!(self.life, Life::Halted { .. }) {
            let closing = matches!(self.life.stop(), Some(Stop::Close { .. }));
            self.life.drained();
            if closing {
                self.out.end_replays(&failed(&indeterminate().into()));
            }
        }
    }
}
