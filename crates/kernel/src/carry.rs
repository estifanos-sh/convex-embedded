//! docs/spec/runtime/kernel.yaml, Driven

use crate::client::Arrived;
use binding::{CoreAnswer, CoreInput, Failure};
use remote::Operations;
use std::borrow::Cow;
use std::collections::VecDeque;
use storage::{EmbeddedStore, StorageError};
use value::Time;

use super::{
    ClientState, Core, IDLE, Phase, Phased, Step, Stop, Stored, done, failed, indeterminate, stage,
};

/// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/outbox.md, Reconcile
#[derive(Default)]
pub(super) enum Reconcile {
    #[default]
    Idle,
    Replay {
        partition: String,
    },
    Place {
        partition: String,
    },
}

impl Core {
    /// docs/spec/runtime/kernel.yaml, Driven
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

    /// docs/spec/runtime/kernel.yaml, Driven
    pub(super) fn keep(&mut self, frames: Vec<Arrived<'_>>) {
        if let ClientState::Active(client) = &mut self.client {
            client.hold(frames);
        } else {
            for (_, socket, _) in frames {
                self.outbox.effect(&binding::CoreEffect::Taken { socket });
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Driven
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
                self.broken.unread(error);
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

    /// docs/spec/runtime/kernel.yaml, Driven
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

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/reset.md, Epoch
    pub(crate) const fn carrying(&self) -> bool {
        matches!(
            self.phase,
            Phase::Halted(Stop::Reopen { emptied: true })
                | Phase::Fenced(Stop::Reopen { emptied: true })
        )
    }

    /// docs/spec/runtime/kernel.yaml, Lent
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

    /// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/outbox.md, Reconcile;
    /// docs/engineering/lexicon.yaml, Outbox
    pub(super) fn carry(&mut self) {
        if self.handlers.is_some() {
            self.reconcile = Reconcile::Replay {
                partition: self.calls.partition().to_owned(),
            };
        }
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    pub(super) fn place(&mut self) {
        self.reconcile = Reconcile::Place {
            partition: self.calls.partition().to_owned(),
        };
    }

    /// docs/spec/runtime/kernel.yaml, Stored, Broken; docs/spec/storage/outbox.md, Reconcile
    pub(super) fn reconcile(&mut self) {
        if self.phase != Phase::Open {
            return;
        }
        let partition = match &self.reconcile {
            Reconcile::Idle => return,
            Reconcile::Replay { partition } | Reconcile::Place { partition } => partition,
        };
        if partition != self.calls.partition() {
            self.reconcile = Reconcile::Idle;
            return;
        }
        if let Reconcile::Replay { partition } = &self.reconcile {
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
                            failure: binding::Failure::coded("EMBEDDED_STORAGE", restored.report()),
                        });
                    }
                    self.reconcile = Reconcile::Place {
                        partition: partition.clone(),
                    };
                }
                Err(error) => {
                    // docs/spec/storage/outbox.md, Reconcile
                    self.replication.owe();
                    self.broken.unread(error);
                    return;
                }
            }
        }
        match self.place_hosted() {
            Ok(()) => self.reconcile = Reconcile::Idle,
            Err(error) => self.broken.unread(error),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Stored, Owes
    pub(super) const fn reconciling(&self) -> bool {
        matches!(self.phase, Phase::Open) && !matches!(self.reconcile, Reconcile::Idle)
    }

    /// docs/spec/runtime/kernel.yaml, Stored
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
        let admitted = self
            .identity
            .sync(false, &mut stage)
            .and_then(|()| {
                if installed {
                    self.identity.progress(&mut stage)
                } else {
                    Ok(())
                }
            })
            .and_then(|()| self.identity.settle(&mut stage));
        self.entered(before);
        admitted
    }

    /// docs/spec/runtime/kernel.yaml, Stored
    pub(super) fn serve(&mut self) {
        let ended = matches!(self.phase, Phase::Fenced(_) | Phase::Closed(_));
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
                        let anchors = self.peers.cleared();
                        self.stored(&mut |store| store.identity().clear(&anchors))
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
                Phase::Fenced(_) => Ok(()),
                Phase::Closed(_) => Err(self.refused()),
                Phase::Open | Phase::Halted(_) => self.edge(),
            }
            .map_err(Failure::from);
            for call in std::mem::take(&mut self.asked.flushes) {
                self.outbox.settle(call, done(answer.clone()));
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/durability.md, Edges, Marker
    pub(super) fn edge(&self) -> Result<(), StorageError> {
        self.stored(&mut |store| {
            store.mutation().receipt().flush()?;
            store.replica().edge()
        })
    }

    /// docs/spec/runtime/kernel.yaml, Owned
    pub(super) fn stored<T>(
        &self,
        work: &mut dyn FnMut(&EmbeddedStore) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut answer = Err(StorageError::Ended);
        self.store.step(&mut |store| {
            answer = work(store);
            Ok(())
        })?;
        answer
    }

    /// docs/spec/runtime/kernel.yaml, Owes
    pub(super) fn advance(&mut self, now: Time) -> Result<Step, StorageError> {
        match self.phase {
            Phase::Halted(stop) if stop.ended() => Ok(IDLE),
            Phase::Open | Phase::Halted(_) if self.setup.is_some() => self.migrate(now),
            Phase::Open | Phase::Halted(_) => {
                let step = self.maintain()?;
                if self.pages.maintained(step == Step::Busy) {
                    self.release_pages();
                }
                Ok(step)
            }
            Phase::Fenced(stop) => {
                // docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/reset.md, Epoch
                let closed = if stop == (Stop::Reopen { emptied: true }) {
                    self.store.close().map(|()| true)
                } else {
                    self.store.close_step()
                };
                if closed.as_ref().is_ok_and(|closed| !closed) {
                    return Ok(Step::Busy);
                }
                self.moves(Phased::Stepped);
                self.urls.sweep();
                self.release_pages();
                if let Stop::Reopen { emptied } = stop {
                    self.reopen(now, emptied);
                    return Ok(Step::Busy);
                }
                self.refuse_carried();
                if stop.ended() {
                    self.outbox.pay_all(&failed(&indeterminate().into()));
                }
                self.outbox.end();
                let answer = closed.map(|_| ()).map_err(Failure::from);
                for call in std::mem::take(&mut self.asked.closes) {
                    self.outbox.settle(call, done(answer.clone()));
                }
                Ok(IDLE)
            }
            Phase::Closed(_) => Ok(IDLE),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    pub(super) fn settle(
        store: &EmbeddedStore,
        now: Time,
        operations: &mut Operations,
        posted: &mut VecDeque<CoreInput<'static>>,
    ) -> Result<(), remote::RemoteError> {
        while let Some(input) = posted.front() {
            if let CoreInput::Uploaded { op, reply, failure } = input {
                let reply = match (reply, failure) {
                    (Some(reply), None) => Ok((reply.status, reply.body.as_str())),
                    (_, failure) => Err(failure.as_ref().map_or_default(|f| f.message.as_str())),
                };
                operations.uploaded(store, now, *op, reply)?;
            }
            posted.pop_front();
        }
        Ok(())
    }
}
