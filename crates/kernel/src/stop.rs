//! docs/spec/runtime/kernel.yaml, Reopened, Freed; docs/spec/storage/end.md, Reopen; docs/spec/storage/close.md, Steps

use binding::{CallRequest, CoreInput, Failure};
use remote::{Cause, Wake};
use storage::StorageError;
use value::{Mono, Time, Wall};

use crate::calls::{Account, CallId};
use crate::client::{Caller, ClientState};
use crate::handlers::Handlers;
use crate::life::{Held, Life, Stop};
use crate::open::Open;
use crate::turn::{Decided, Turn};
use crate::{Core, IDLE, Step, done, failed, indeterminate, scheduled};

impl Open {
    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Corrupt
    pub(crate) fn notice(&mut self, turn: &mut Turn<'_>) -> bool {
        let ended = turn.life.is_open() && turn.store.ended();
        if ended {
            if turn.store.corrupt() {
                self.release_landings(turn, false);
                self.lose_recovered(turn);
                turn.out.lose();
                self.end_instance(turn, true);
            } else {
                self.end_instance(turn, false);
            }
        }
        ended
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Reopen
    pub(crate) fn end_instance(&mut self, turn: &mut Turn<'_>, emptied: bool) {
        turn.life.ends(emptied);
        self.end_firsts(turn);
        self.hosted.stir();
        self.stop_client(Caller::Nobody);
    }

    /// docs/spec/runtime/kernel.yaml, Driven; docs/spec/sync/pages.yaml, Held
    pub(crate) fn close_client(&mut self) {
        if let ClientState::Active(client) = &mut self.client {
            client.close();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Driven; docs/spec/sync/pages.yaml, Held
    pub(crate) fn stop_client(&mut self, call: Caller) {
        if let ClientState::Active(client) = &mut self.client {
            client.stop(call);
        }
    }

    /// docs/spec/sync/reset.md, Epoch, Left; docs/spec/storage/outbox.md, Kept
    pub(crate) fn reset_under(&mut self, turn: &mut Turn<'_>) -> Result<(), Failure> {
        if !turn.life.is_open() {
            return Ok(());
        }
        turn.stored(&mut |store| store.lifecycle().outbox().keep())?;
        self.release_landings(turn, false);
        self.end_instance(turn, true);
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Reopened
    pub(crate) fn carry_calls(&mut self, turn: &mut Turn<'_>) {
        if !turn.life.carrying() {
            return;
        }
        let carried = self.calls.carry();
        for (call, request, account) in carried.calls {
            self.carry_call(turn, call, request, account);
        }
        if let Some(held) = turn.life.held() {
            held.deferred.extend(carried.deferred);
        }
        self.answer_waiters(turn, carried.waiters);
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/reset.md, Carried
    pub(crate) fn carry_call(
        &mut self,
        turn: &mut Turn<'_>,
        call: CallId,
        request: CallRequest,
        account: Option<Account>,
    ) {
        if request.job.is_some() {
            return self.refuse(turn, call);
        }
        // docs/spec/storage/outbox.md, Crossed; docs/spec/sync/reset.md, Carried
        turn.out.cross(call);
        if let Some(held) = turn.life.held() {
            match (call, account) {
                (CallId::Made(call), None) => {
                    held.inputs.push(CoreInput::Call { call, request });
                }
                (call, account) => held.reloaded.push((call, request, account)),
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Corrupt
    pub(crate) fn refuse_carried(&mut self, turn: &mut Turn<'_>, held: Held) {
        for input in held.inputs {
            if let CoreInput::Call { call, .. } = input {
                self.refuse(turn, CallId::Made(call));
            }
        }
        for (call, ..) in held.reloaded {
            self.refuse(turn, call);
        }
        for (call, ..) in held.deferred {
            self.refuse(turn, call);
        }
        for call in self.hosted.unjoin() {
            self.settle(turn, call, crate::hosted::indeterminate());
        }
    }
}

impl Core {
    /// docs/spec/runtime/kernel.yaml, Owes, Reopened; docs/spec/storage/close.md, Drained
    pub(crate) fn advance(&mut self, now: Time) -> Decided<Step> {
        match self.life {
            Life::Halted { .. } if self.life.ending() => Decided::Landed(IDLE),
            Life::Open | Life::Halted { .. } => self.unit(now),
            Life::Fenced { stop, .. } => {
                // docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/reset.md, Epoch
                let closed = if stop == (Stop::Reopen { emptied: true }) {
                    self.open.store.close().map(|()| true)
                } else {
                    self.open.store.close_step()
                };
                if closed.as_ref().is_ok_and(|closed| !closed) {
                    return Decided::Landed(Step::Busy);
                }
                let Some((stop, held)) = self.life.stepped() else {
                    return Decided::Landed(IDLE);
                };
                self.open.files.urls.sweep();
                self.open.release_pages();
                if let Stop::Reopen { emptied } = stop {
                    // docs/spec/mutations/online.yaml, Offline
                    self.lend(now, Open::coordinate);
                    self.reopen(now, emptied, held);
                    self.lend(now, Open::settle_unread);
                    return Decided::Landed(Step::Busy);
                }
                self.lend(now, |open, turn| {
                    let ended = turn.life.ending();
                    open.refuse_carried(turn, held);
                    open.settle_unread(turn);
                    open.release_landings(turn, ended);
                    if ended {
                        turn.out.pay_all(
                            (turn.store, &mut turn.budget.broken, &mut open.sealer),
                            &failed(&indeterminate().into()),
                        );
                    }
                    turn.out
                        .end((turn.store, &mut turn.budget.broken, &mut open.sealer));
                    // docs/spec/storage/close.md, Drained
                    open.coordinate(turn);
                    let answer = closed.map(|_| ()).map_err(Failure::from);
                    for call in std::mem::take(&mut open.asks.closes) {
                        open.settle(turn, CallId::Made(call), done(answer.clone()));
                    }
                });
                Decided::Landed(IDLE)
            }
            Life::Closed { .. } => Decided::Landed(IDLE),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Owes; docs/spec/storage/migration.md, Units
    fn unit(&mut self, now: Time) -> Decided<Step> {
        let decided = self.lend(now, |open, turn| {
            open.decide(
                turn,
                |slots| &mut slots.unit,
                |open, turn, step| {
                    if open.install.setup().is_some() {
                        open.migrate(turn, step).map(|step| (step, None))
                    } else {
                        let step = maintain(step)?;
                        Ok((step, Some(step == Step::Busy)))
                    }
                },
            )
        });
        match decided {
            Decided::Landed((step, maintained)) => {
                if maintained.is_some_and(|owes| self.pages.maintained(owes)) {
                    self.open.release_pages();
                }
                Decided::Landed(step)
            }
            Decided::Owed => Decided::Owed,
            Decided::Broke => Decided::Broke,
            Decided::Refused(refusal) => Decided::Refused(refusal),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Freed; docs/spec/storage/owner.yaml, Suspended
    #[cfg(not(target_arch = "wasm32"))]
    pub fn suspend(&mut self) -> Result<(), StorageError> {
        self.lend(Time::ZERO, Open::edge)?;
        self.open.store.suspend()?;
        self.open.store.uncache();
        self.open.release_pages();
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Freed; docs/spec/storage/end.md, Reopen
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resume(&mut self) -> Result<(), StorageError> {
        self.open.store.resume()?;
        self.lend(Time::ZERO, Open::notice);
        if let ClientState::Active(client) = &mut self.open.client {
            client.resumed();
        }
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    pub fn close(&mut self, now: Time) -> Result<(), StorageError> {
        self.open.store.lifecycle().clock(now);
        if !matches!(self.life, Life::Closed { .. }) {
            self.lend(now, Open::closes);
        }
        self.lend(now, |open, turn| {
            open.client = ClientState::default();
            open.refuse_calls(turn);
            open.send_hosted(turn);
            turn.fence();
        });
        while matches!(self.life, Life::Fenced { .. }) {
            self.advance(now);
        }
        match self.open.store.close() {
            Err(StorageError::Ended) => Ok(()),
            closed => closed,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Woken
    pub(crate) fn wake(&mut self, now: Time) -> Option<Wake> {
        let open = &mut *self.open;
        let scheduled = [
            open.schedule
                .wake(now, &open.store, &mut self.host.budgets.broken),
            open.handlers.as_ref().and_then(Handlers::wake),
        ]
        .into_iter()
        .flatten()
        .reduce(Wall::min)
        .map(|at| at.on(now))
        .into_iter()
        .chain(open.peers.wake())
        .reduce(Mono::min)
        .map(scheduled);
        let replication = match &open.client {
            ClientState::Active(client) => client.wake(),
            ClientState::Idle(_) => open.resumes(&self.life).map(|at| Wake {
                at,
                cause: Cause::Reconnect,
            }),
        };
        Wake::min(scheduled, replication)
    }
}

/// docs/spec/storage/lifecycle.yaml, Stepped
pub(crate) fn maintain(step: &storage::Step<'_>) -> Result<Step, StorageError> {
    #[cfg(feature = "counters")]
    let _phase = storage::Phase::enter("store maintenance");
    let maintenance = step.lifecycle().maintenance();
    if maintenance.fenced() {
        return Ok(IDLE);
    }
    Ok(if maintenance.idle()? {
        Step::Busy
    } else {
        IDLE
    })
}
