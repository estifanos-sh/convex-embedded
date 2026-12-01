//! Frames, carried records and their settlement.

use crate::client::Arrived;
use binding::{CoreAnswer, CoreInput, Failure};
use remote::Operations;
use std::borrow::Cow;
use std::collections::VecDeque;
use storage::{EmbeddedStore, StorageError};
use value::Time;

use super::{
    ClientState, Core, IDLE, Phase, Step, Stored, client, done, failed, indeterminate, stage,
};

impl Core {
    /// A frame of the host's socket: a client takes it on its credit in this turn or keeps it, and
    /// none releases the reader at once.
    pub(super) fn frame<'a>(
        &mut self,
        socket: u32,
        text: Cow<'a, str>,
        frames: &mut Vec<Arrived<'a>>,
    ) {
        match &mut self.client {
            ClientState::Active(client) => frames.push(client.arrive(socket, text)),
            ClientState::Idle(operations) => {
                self.outbox.effect(&binding::CoreEffect::Taken { socket });
                operations.discard();
            }
        }
    }

    /// The frames of a turn the client did not run: it keeps them for its next.
    pub(super) fn keep(&mut self, frames: Vec<Arrived<'_>>) {
        if let ClientState::Active(client) = &mut self.client {
            client.hold(frames);
        } else {
            for (_, socket, _) in frames {
                self.outbox.effect(&binding::CoreEffect::Taken { socket });
            }
        }
    }

    /// The identities the deployment accepted for the session of `session`.
    pub(super) fn negotiated(
        &mut self,
        session: Option<(u32, u32)>,
        accepted: &[remote::AcceptedIdentity],
    ) {
        for accepted in accepted {
            let mut stage = stage(
                &self.store,
                &mut self.client,
                &mut self.calls,
                &mut self.outbox,
                &mut self.watches,
                &self.tally,
            );
            if let Err(error) = self.identity.negotiated(session, accepted, &mut stage) {
                self.failure.get_or_insert_with(|| error.into());
            }
        }
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(super) fn signed_out(&mut self, session: Option<(u32, u32)>) {
        let mut stage = stage(
            &self.store,
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        self.identity.refused(session, &mut stage);
    }

    /// Takes one of the application's calls.
    #[inline(never)]
    pub(super) fn order(&mut self, input: CoreInput) {
        if let CoreInput::Abandon { call } = &input {
            self.hosted.abandon(*call);
            if let Some(watch) = self.outbox.abandon(*call) {
                self.watch(CoreInput::Unwatch { watch });
            }
        }
        if self.phase != Phase::Open && self.carrying() {
            return match input.owned() {
                CoreInput::Call { call, request } => self.carry_call(call, request),
                input => self.carried.push(input),
            };
        }
        let before = self.calls.moves();
        let refused = (self.phase != Phase::Open).then(|| failed(&self.refused().into()));
        self.calls.take(input, refused.as_ref(), &mut self.outbox);
        self.entered(before);
    }

    /// Whether the instance ends for a reset of the deployment's state under the store, which the
    /// reopened instance replicates on: the calls in flight carry over to it rather than end with
    /// this one (docs/spec/sync/reset.md, Epoch). A host's close ends them as any close does.
    pub(crate) const fn carrying(&self) -> bool {
        self.emptying && !self.closed
    }

    /// A move to another partition spends the upload URLs minted in the one left, and the stages
    /// lent are dropped when a call ends or the store moves.
    pub(super) fn entered(&mut self, before: u32) {
        let entered = self.calls.moves() != before;
        if entered {
            self.urls.keep(Some(self.calls.partition()));
        }
        if entered {
            self.drop_stages();
            if let Some(handlers) = &mut self.handlers {
                handlers.moved();
            }
            self.carry();
        }
    }

    /// Queues again the calls the outbox carried for the partition the store is in: those a
    /// store that was reset left, or a commit that did not reach the store
    /// (docs/spec/storage/outbox.md, Reconcile).
    pub(super) fn carry(&mut self) {
        let Some(handlers) = &mut self.handlers else {
            return;
        };
        match handlers.carry(&self.store) {
            Ok((owed, restored)) => {
                if owed {
                    self.replication.owe();
                }
                if restored.damaged > 0 {
                    self.outbox.effect(&binding::CoreEffect::Trace {
                        span: "store.restore".to_owned(),
                        error: restored.report(),
                    });
                }
            }
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
            }
        }
        self.place();
    }

    /// Notices a move of the store and writes the identity a provider that names no one moves it
    /// to, once an install has set the store up: the setup's is the first write a store takes.
    pub(super) fn admit(&mut self) -> Result<(), StorageError> {
        let installed = self.handlers.is_some();
        let before = self.calls.moves();
        let mut stage = stage(
            &self.store,
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        let admitted = self.identity.sync(false, &mut stage).and_then(|()| {
            if installed {
                self.identity.progress(&mut stage)
            } else {
                Ok(())
            }
        });
        self.entered(before);
        admitted
    }

    /// Answers the store's own calls the unit holds: the leader fences and resets in order, then
    /// every flush behind one sync, since a sync covers each commit before it.
    pub(super) fn serve(&mut self) {
        let ended = matches!(self.phase, Phase::Closing | Phase::Closed);
        while let Some(ask) = self.asked.stored.pop_front() {
            let (call, answer) = match ask {
                Stored::Fence {
                    call,
                    floor,
                    leader,
                } => (
                    call,
                    if ended {
                        Err(self.refused())
                    } else {
                        self.stored(&mut |store| {
                            let fence = store.fence().write(floor.as_deref())?;
                            Ok((fence, store.mutation().receipt().owners()?))
                        })
                    }
                    .map(|(fence, owners)| {
                        for client in self.scope.begin(fence.clone(), leader.clone(), owners) {
                            self.outbox.effect(&binding::CoreEffect::Attend { client });
                        }
                        CoreAnswer::Fenced { fence }
                    }),
                ),
                Stored::Reset { call } => (
                    call,
                    if ended {
                        Err(self.refused())
                    } else {
                        self.stored(&mut |store| store.identity().clear())
                    }
                    .map(|()| {
                        self.schedule.cleared();
                        let rereads = self.watches.cleared(&mut self.outbox);
                        self.tally.reread(rereads);
                        self.restart();
                        self.carry();
                        CoreAnswer::Done
                    }),
                ),
            };
            self.outbox
                .settle(call, answer.unwrap_or_else(|error| failed(&error.into())));
        }
        if !self.asked.flushes.is_empty() {
            let answer = match self.phase {
                Phase::Closing => Ok(()),
                Phase::Closed => Err(self.refused()),
                Phase::Open | Phase::Stopping => self.fence(),
            }
            .map_err(Failure::from);
            for call in std::mem::take(&mut self.asked.flushes) {
                self.outbox.settle(call, done(answer.clone()));
            }
        }
    }

    /// Makes every write the store took durable: its receipts drained and its log's tail synced
    /// (docs/spec/storage/durability.md, Edges).
    pub(super) fn fence(&self) -> Result<(), StorageError> {
        self.stored(&mut |store| {
            store.mutation().receipt().flush()?;
            store.wal().fence_write()
        })
    }

    /// A lifecycle edge's fence: [`Self::fence`]'s, its commit clearing the store's marker
    /// (docs/spec/storage/durability.md, Marker).
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn edge(&self) -> Result<(), StorageError> {
        self.stored(&mut |store| {
            store.mutation().receipt().flush()?;
            store.replica().edge()
        })
    }

    /// Runs `work` as one store job on the owning thread.
    pub(super) fn stored<T>(
        &self,
        work: &mut dyn FnMut(&EmbeddedStore) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut answer = Err(StorageError::Ended);
        self.store.job(&mut |store| answer = work(store))?;
        answer
    }

    /// One bounded unit: a step of the store's close while it closes, else of its maintenance,
    /// the step its commits owe or the step an idle wake asks for. `Busy` while more is owed, so
    /// the host comes back for the next.
    pub(super) fn advance(&mut self, now: Time) -> Result<Step, StorageError> {
        match self.phase {
            Phase::Stopping if self.reopening => Ok(IDLE),
            Phase::Open | Phase::Stopping if self.setup.is_some() => self.migrate(now),
            Phase::Open | Phase::Stopping => {
                let step = self.maintain()?;
                if self.pages.maintained(step == Step::Busy) {
                    self.release_pages();
                }
                Ok(step)
            }
            Phase::Closing => {
                // A reopen that carries the calls closes in one unit, so no call of the host's
                // between units meets the closing instance (docs/spec/sync/reset.md, Epoch).
                let closed = if self.reopening && self.carrying() {
                    self.anchor();
                    self.store.close().map(|()| true)
                } else {
                    self.store.close_step()
                };
                if closed.as_ref().is_ok_and(|closed| !closed) {
                    return Ok(Step::Busy);
                }
                self.phase = Phase::Closed;
                self.urls.sweep();
                self.release_pages();
                if self.reopening && self.asked.closes.is_empty() {
                    self.reopen(now);
                    return Ok(Step::Busy);
                }
                self.refuse_carried();
                if self.reopening {
                    self.outbox.pay_all(&failed(&indeterminate().into()));
                }
                self.outbox.end();
                let answer = closed.map(|_| ()).map_err(Failure::from);
                for call in std::mem::take(&mut self.asked.closes) {
                    self.outbox.settle(call, done(answer.clone()));
                }
                Ok(IDLE)
            }
            Phase::Closed => Ok(IDLE),
        }
    }

    /// Settles the POST answers taken while no client runs, each through the claim its operation
    /// carries (`remote::Operations::uploaded`).
    pub(super) fn settle(
        store: &EmbeddedStore,
        now: Time,
        operations: &mut Operations,
        posted: &mut VecDeque<CoreInput<'static>>,
    ) -> Result<(), remote::RemoteError> {
        while let Some(input) = posted.pop_front() {
            if let CoreInput::Uploaded { op, reply, failure } = &input {
                let answer = client::uploaded(reply.clone(), failure.clone());
                if let Err(error) = operations.uploaded(store, now, *op, answer) {
                    if error.is_transient() {
                        posted.push_front(input);
                    }
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}
