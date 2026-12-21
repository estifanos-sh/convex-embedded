//! docs/spec/runtime/kernel.yaml, Driven

use crate::client::Arrived;
use binding::{CoreAnswer, CoreInput, Failure};
use remote::Operations;
use std::borrow::Cow;
use std::collections::VecDeque;
use storage::{Batch, Carried, Opened, Owed, Requeued, Restored, StorageError};

use crate::broken::{Refusal, Took};
use crate::calls::CallId;
use crate::handlers::Handlers;
use crate::hosted::Hosted;
use crate::outbox::Outbox;
use crate::step::Decided;
use value::Time;

use super::{
    ClientState, Core, IDLE, Phase, Phased, Step, Stop, Stored, done, failed, indeterminate, stage,
};

/// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/outbox.md, Reconcile
#[derive(Default)]
pub(super) enum Reconcile {
    #[default]
    Idle,
    Owed {
        partition: String,
        step: Owed<Carry>,
    },
}

/// docs/spec/storage/outbox.md, Reconcile
pub(super) enum Carry {
    Requeue,
    /// docs/spec/storage/outbox.md, Named
    Name {
        requeued: Box<Requeued>,
        unnamed: Vec<[u8; 16]>,
    },
    Replay(Replays),
    Land,
    Open,
    Restore(Box<Opened>),
    Shelve(Box<Opened>),
    Place,
}

/// docs/spec/storage/outbox.md, Reconcile, Replay
pub(super) struct Replays {
    left: VecDeque<Carried>,
    /// docs/spec/mutations/online.yaml, Offline
    placed: Vec<(Carried, storage::Forward, storage::Forwarded)>,
}

enum Landed {
    Carried(Requeued),
    /// docs/spec/storage/outbox.md, Named
    Unnamed(Vec<[u8; 16]>),
    Done,
    /// docs/spec/storage/outbox.md, Forwarded, Reconcile
    Placed(storage::Forward, storage::Forwarded),
    Opened(Option<Box<Opened>>),
    Batch(Batch),
    Shelved(Restored),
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
        if accepted.is_empty() {
            return;
        }
        for accepted in accepted {
            self.identity.accept(session, accepted);
        }
        self.decide(
            |owing| &mut owing.admit,
            |core, step| {
                let mut stage = stage(
                    (&core.store, &mut core.broken),
                    &mut core.client,
                    &mut core.calls,
                    &mut core.outbox,
                    &mut core.watches,
                    &core.tally,
                );
                core.identity.settle(step, &mut stage)
            },
        );
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(super) fn signed_out(&mut self, session: Option<(u32, u32)>) {
        self.judged(|identity, stage| identity.refused(session, stage));
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(super) fn judged(
        &mut self,
        judge: impl FnOnce(&mut crate::identity::Identity, &mut crate::identity::Stage<'_>),
    ) {
        let mut stage = stage(
            (&self.store, &mut self.broken),
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        judge(&mut self.identity, &mut stage);
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    #[inline(never)]
    pub(super) fn order(&mut self, input: CoreInput) {
        if let CoreInput::Abandon { call } = &input {
            self.hosted.abandon(CallId::Made(*call));
            if let Some(watch) = self.outbox.abandon(CallId::Made(*call)) {
                self.watch(CoreInput::Unwatch { watch });
            }
        }
        if self.phase != Phase::Open && self.carrying() {
            return match input.owned() {
                CoreInput::Call { call, request } => {
                    self.carry_call(CallId::Made(call), request, None);
                }
                input => self.carried.push(input),
            };
        }
        let before = self.calls.moves();
        let refused = (self.phase != Phase::Open).then(|| failed(&self.refused().into()));
        let mut bound = None;
        // docs/spec/runtime/kernel.yaml, Gated, Admitted; docs/spec/storage/outbox.md, Parked
        if refused.is_none()
            && let CoreInput::Call { call, request } = &input
            && request.kind == binding::CallKind::Mutation
            && (self.calls.gates(&request.stand)
                || (self.halted() && self.calls.refuses(&request.stand)))
            && let Some(provider) = crate::provider_of(&request.stand)
        {
            let call = CallId::Made(*call);
            let subject = self.identity.subject(provider);
            let account = subject.as_ref().map(crate::identity::Subject::record);
            if !self.lay(call, request, &|receipt| storage::Outcome::Gated {
                receipt,
                account: account.clone(),
            }) {
                return self.entered(before);
            }
            if self.outbox.waited(call).is_some() {
                bound = Some(subject.map_or(
                    crate::calls::Account::Unread { provider },
                    crate::calls::Account::Named,
                ));
            }
        }
        self.calls.take(
            input,
            bound,
            refused.as_ref(),
            (&self.store, &mut self.broken),
            &mut self.outbox,
        );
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
            self.regate(None);
            self.fence_left(Vec::new());
            self.drop_stages();
            self.carry();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(super) fn renamed(&mut self) {
        let renamed = self.calls.renamed();
        if !renamed.is_empty() {
            self.regate(Some(&renamed));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    fn regate(&mut self, only: Option<&[CallId]>) {
        type Gated = (
            CallId,
            String,
            (String, value::Value),
            Option<(String, String)>,
            Option<(String, String)>,
        );
        let gated: Vec<Gated> = self
            .calls
            .gated()
            .filter(|(call, ..)| only.is_none_or(|only| only.contains(call)))
            .filter_map(|(call, request, account)| {
                // docs/spec/fields/sealed.yaml, Relaid
                let (durable, laid) = self.outbox.kept(call)?;
                let receipt = request.replay.as_ref().map(crate::hosted::kept);
                let name = request.name.clone();
                Some((
                    call,
                    durable.to_owned(),
                    (name, laid.clone()),
                    receipt,
                    account,
                ))
            })
            .collect();
        for (call, durable, (name, args), receipt, account) in gated {
            if let Err(error) = self.stored(&mut |step| {
                step.outbox().regate(
                    &durable,
                    (&name, &args),
                    &storage::Outcome::Gated {
                        receipt: receipt.clone(),
                        account: account.clone(),
                    },
                )
            }) {
                self.calls.unblock(call);
                self.unstored(call, error);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/outbox.md, Reconcile;
    /// docs/engineering/lexicon.yaml, Outbox
    pub(super) fn carry(&mut self) {
        if self.handlers.is_some() {
            self.reconcile = Reconcile::Owed {
                partition: self.calls.partition().to_owned(),
                step: Owed::Fresh(Carry::Requeue),
            };
        }
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    pub(super) fn place(&mut self) {
        self.reconcile = Reconcile::Owed {
            partition: self.calls.partition().to_owned(),
            step: Owed::Fresh(Carry::Place),
        };
    }

    /// docs/spec/runtime/kernel.yaml, Stored, Broken; docs/spec/storage/outbox.md, Reconcile
    pub(super) fn reconcile(&mut self) {
        if self.phase != Phase::Open {
            return;
        }
        loop {
            let (partition, owed) = match std::mem::take(&mut self.reconcile) {
                Reconcile::Idle => return,
                Reconcile::Owed { partition, step } => (partition, step),
            };
            if partition != self.calls.partition() {
                return;
            }
            if matches!(owed.input(), Carry::Replay(_)) && self.handlers.is_none() {
                self.reconcile = Reconcile::Owed {
                    partition,
                    step: owed,
                };
                return;
            }
            let took = self.broken.step(
                &self.store,
                owed,
                &mut (&mut self.handlers, &mut self.hosted, &self.outbox),
                |carry, (handlers, hosted, waiting), step| {
                    carried(carry, (handlers.as_mut(), hosted, waiting), step)
                },
            );
            let next = match took {
                // docs/spec/storage/outbox.md, Named
                Took::Landed(Carry::Name { requeued, .. }, Landed::Unnamed(unnamed))
                    if !unnamed.is_empty() =>
                {
                    self.reconcile = Reconcile::Owed {
                        partition,
                        step: Owed::Fresh(Carry::Name { requeued, unnamed }),
                    };
                    return;
                }
                Took::Landed(carry, landed) => match self.carry_landed(carry, landed) {
                    Some(next) => next,
                    None => return,
                },
                Took::Owed(step) => {
                    self.reconcile = Reconcile::Owed { partition, step };
                    return;
                }
                Took::Refused { owed: step, reason } => {
                    self.reconcile = Reconcile::Owed { partition, step };
                    if reason == Refusal::Ended {
                        self.notice();
                    }
                    return;
                }
                Took::Answer(_) | Took::Broke => return,
            };
            self.reconcile = Reconcile::Owed {
                partition,
                step: Owed::Fresh(next),
            };
        }
    }

    /// docs/spec/mutations/online.yaml, Offline; docs/spec/runtime/tabs.yaml, Suspended
    fn relaunched(&mut self, waiting: Vec<(Carried, storage::Forward, storage::Forwarded)>) {
        let partition = self.calls.partition().to_owned();
        for (call, durable, request) in self.hosted.relaunch(&partition, waiting) {
            self.bar(call);
            if let Some(replay) = &request.replay {
                self.scope.relaunched(call, crate::hosted::kept(replay));
            }
            if matches!(call, CallId::Relaunched(_)) {
                self.outbox.reopen(call, durable);
            }
            self.calls.carried(call, request, None);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked, Reconcile
    fn reload(&mut self, loading: Vec<Carried>) {
        let (mut reloaded, mut regated) = (Vec::new(), Vec::new());
        for carried in loading {
            // docs/spec/runtime/tabs.yaml, Receipt
            let (receipt, gated) = match carried.outcome {
                storage::Outcome::Parked(receipt) => (receipt, None),
                storage::Outcome::Gated { receipt, account } => (
                    receipt,
                    Some(account.map(|(issuer, subject)| {
                        crate::calls::Account::Named(crate::identity::Subject::new(issuer, subject))
                    })),
                ),
                _ => continue,
            };
            let call = self.hosted.relaunched();
            let args = carried.args.encode();
            self.outbox.relaid(call, carried.id, carried.args);
            if let Some(receipt) = &receipt {
                self.scope.relaunched(call, receipt.clone());
            }
            let request = binding::CallRequest {
                kind: binding::CallKind::Mutation,
                name: carried.path,
                args,
                stand: binding::Stand::Any,
                internal: false,
                replay: receipt.map(|(mutation_id, owner)| binding::Replay {
                    mutation_id,
                    owner,
                    carried: true,
                }),
                job: None,
                landed: None,
            };
            match gated {
                Some(account) => regated.push((call, request, account)),
                None => reloaded.push((call, request)),
            }
        }
        self.calls.reload(reloaded);
        self.calls.regate(
            regated,
            &self.identity.named(),
            (&self.store, &mut self.broken),
            &mut self.outbox,
        );
        self.renamed();
    }

    /// docs/spec/storage/outbox.md, Reconcile, Replay
    fn replays_left(&mut self, replaying: Replays) -> Carry {
        if !replaying.left.is_empty() {
            return Carry::Replay(replaying);
        }
        self.relaunched(replaying.placed);
        self.unrejoined();
        Carry::Land
    }

    /// docs/spec/storage/end.md, Corrupt; docs/spec/storage/outbox.md, Damaged
    fn unrejoined(&mut self) {
        for call in self.hosted.unread(self.calls.partition()) {
            self.settle(call, crate::hosted::indeterminate());
        }
    }

    /// docs/spec/storage/outbox.md, Reconcile
    fn carry_landed(&mut self, carry: Carry, landed: Landed) -> Option<Carry> {
        Some(match (carry, landed) {
            (Carry::Requeue, Landed::Carried(requeued)) => Carry::Name {
                unnamed: named(&requeued),
                requeued: Box::new(requeued),
            },
            (Carry::Name { requeued, .. }, Landed::Unnamed(_)) => {
                let requeued = *requeued;
                // docs/spec/mutations/online.yaml, Offline
                self.relaunched(requeued.waiting);
                self.reload(requeued.loading);
                if requeued.replays.is_empty() {
                    self.unrejoined();
                    Carry::Land
                } else {
                    for replay in &requeued.replays {
                        let tables = replay
                            .inserts
                            .iter()
                            .map(|(table, _)| table)
                            .chain(replay.images.iter().map(|image| match image {
                                storage::push::Image::Value { table, .. }
                                | storage::push::Image::Deleted { table, .. } => table,
                            }))
                            .cloned()
                            .collect();
                        self.watches.hide(replay.id.clone(), tables);
                    }
                    self.replication.owe();
                    Carry::Replay(Replays {
                        left: requeued.replays.into(),
                        placed: Vec::new(),
                    })
                }
            }
            (Carry::Replay(mut replaying), Landed::Placed(forward, forwarded)) => {
                if let Some(call) = replaying.left.pop_front() {
                    replaying.placed.push((call, forward, forwarded));
                }
                self.replays_left(replaying)
            }
            (Carry::Replay(mut replaying), Landed::Done) => {
                self.replication.owe();
                replaying.left.pop_front();
                self.replays_left(replaying)
            }
            (Carry::Land, Landed::Done) => {
                // docs/spec/sync/keys.yaml, Borne
                self.outbox
                    .sealer
                    .requeued(&self.store, (&mut self.broken, &mut self.budgets.keys));
                Carry::Open
            }
            (Carry::Open, Landed::Opened(Some(restoring))) => Carry::Restore(restoring),
            (Carry::Open, Landed::Opened(None)) => Carry::Place,
            (Carry::Restore(mut restoring), Landed::Batch(batch)) => {
                if batch.written() > 0 {
                    self.replication.owe();
                }
                if restoring.land(batch) {
                    Carry::Shelve(restoring)
                } else {
                    Carry::Restore(restoring)
                }
            }
            (Carry::Shelve(_), Landed::Shelved(restored)) => {
                if restored.damaged > 0 {
                    self.outbox.effect(&binding::CoreEffect::Trace {
                        span: "store.restore".to_owned(),
                        failure: binding::Failure::coded("EMBEDDED_STORAGE", restored.report()),
                    });
                }
                Carry::Place
            }
            _ => return None,
        })
    }

    /// docs/spec/storage/outbox.md, Named
    pub(super) fn naming(&self) -> Option<&[[u8; 16]]> {
        match &self.reconcile {
            Reconcile::Owed { step, .. } => match step.input() {
                Carry::Name { unnamed, .. } if !unnamed.is_empty() => Some(unnamed),
                _ => None,
            },
            Reconcile::Idle => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Stored, Owes
    pub(super) const fn reconciling(&self) -> bool {
        matches!(self.phase, Phase::Open) && !matches!(self.reconcile, Reconcile::Idle)
    }

    /// docs/spec/runtime/kernel.yaml, Stored
    pub(super) fn admit(&mut self, step: &storage::Step<'_>) -> Result<(), StorageError> {
        let installed = self.handlers.is_some();
        let before = self.calls.moves();
        let mut stage = stage(
            (&self.store, &mut self.broken),
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        let admitted = self
            .identity
            .sync(false, step, &mut stage)
            .and_then(|()| {
                if installed {
                    self.identity.progress(step, &mut stage)
                } else {
                    Ok(())
                }
            })
            .and_then(|()| self.identity.settle(step, &mut stage));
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
                .stored(call, answer.unwrap_or_else(|error| failed(&error.into())));
        }
        if !self.asked.flushes.is_empty() {
            let answer = match self.phase {
                Phase::Fenced(_) => Ok(()),
                Phase::Closed(_) => Err(self.refused()),
                Phase::Open | Phase::Halted(_) => self.edge(),
            };
            // docs/spec/storage/end.md, Sync
            if matches!(answer, Err(StorageError::CommitIndeterminate(_))) && self.store.ended() {
                for call in std::mem::take(&mut self.asked.flushes) {
                    self.unsettle(crate::Unsettled::Flush(call));
                }
                return;
            }
            let answer = answer.map_err(Failure::from);
            for call in std::mem::take(&mut self.asked.flushes) {
                self.outbox.stored(call, done(answer.clone()));
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/durability.md, Edges, Marker
    pub(super) fn edge(&mut self) -> Result<(), StorageError> {
        self.stored(&mut |store| {
            store.mutation().receipt().flush()?;
            store.replica().edge()
        })
    }

    /// docs/spec/runtime/kernel.yaml, Owned
    pub(super) fn stored<T>(
        &mut self,
        work: &mut dyn FnMut(&storage::Step<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut answer = Err(StorageError::Ended);
        let took = crate::broken::Broken::held(self.own(
            crate::broken::Asked::Somebody,
            |budgets| &mut budgets.stored,
            |step| {
                answer = work(step);
                Ok(())
            },
        ));
        match took {
            Ok(()) => answer,
            Err(error) => Err(error.unwrap_or(StorageError::Ended)),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Owes
    pub(super) fn advance(&mut self, now: Time) -> Decided<Step> {
        match self.phase {
            Phase::Halted(stop) if stop.ended() => Decided::Landed(IDLE),
            Phase::Open | Phase::Halted(_) => self.decide(
                |owing| &mut owing.unit,
                |core, stepped| {
                    if core.install.setup().is_some() {
                        core.migrate(stepped, now)
                    } else {
                        let step = Self::maintain(stepped)?;
                        if core.pages.maintained(step == Step::Busy) {
                            core.release_pages();
                        }
                        Ok(step)
                    }
                },
            ),
            Phase::Fenced(stop) => {
                // docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/reset.md, Epoch
                let closed = if stop == (Stop::Reopen { emptied: true }) {
                    self.store.close().map(|()| true)
                } else {
                    self.store.close_step()
                };
                if closed.as_ref().is_ok_and(|closed| !closed) {
                    return Decided::Landed(Step::Busy);
                }
                self.moves(Phased::Stepped);
                self.urls.sweep();
                self.release_pages();
                if let Stop::Reopen { emptied } = stop {
                    // docs/spec/mutations/online.yaml, Offline
                    self.coordinate();
                    self.reopen(now, emptied);
                    self.settle_unread();
                    #[cfg(feature = "counters")]
                    self.reended();
                    return Decided::Landed(Step::Busy);
                }
                self.refuse_carried();
                self.settle_unread();
                self.release_landings(stop.ended());
                if stop.ended() {
                    self.outbox.pay_all(
                        (&self.store, &mut self.broken),
                        &failed(&indeterminate().into()),
                    );
                }
                self.outbox.end((&self.store, &mut self.broken));
                // docs/spec/storage/close.md, Drained
                self.coordinate();
                let answer = closed.map(|_| ()).map_err(Failure::from);
                for call in std::mem::take(&mut self.asked.closes) {
                    self.outbox.settle(
                        (&self.store, &mut self.broken),
                        CallId::Made(call),
                        done(answer.clone()),
                    );
                }
                Decided::Landed(IDLE)
            }
            Phase::Closed(_) => Decided::Landed(IDLE),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    pub(super) fn uploaded(
        store: &storage::Step<'_>,
        now: Time,
        operations: &mut Operations,
        input: &CoreInput<'static>,
    ) -> Result<(), remote::RemoteError> {
        if let CoreInput::Uploaded { op, reply, failure } = input {
            let reply = match (reply, failure) {
                (Some(reply), None) => Ok((reply.status, reply.body.as_str())),
                (_, failure) => Err(failure.as_ref().map_or_default(|f| f.message.as_str())),
            };
            operations.uploaded(store, now, *op, reply)?;
        }
        Ok(())
    }
}

/// docs/spec/storage/outbox.md, Reconcile
fn carried(
    carry: &Carry,
    (handlers, hosted, waiting): (Option<&mut Handlers>, &mut Hosted, &Outbox),
    step: &storage::Step<'_>,
) -> Result<Landed, StorageError> {
    let outbox = step.outbox();
    match carry {
        Carry::Requeue => {
            let live: Vec<&str> = waiting
                .durable()
                .into_iter()
                .filter(|durable| !hosted.rejoins(durable))
                .collect();
            outbox.carry(&live).map(Landed::Carried)
        }
        Carry::Name { requeued, .. } => step
            .replica()
            .unnamed(&named(requeued))
            .map(Landed::Unnamed),
        Carry::Replay(replaying) => {
            let (Some(handlers), Some(call)) = (handlers, replaying.left.front()) else {
                return Ok(Landed::Done);
            };
            // docs/spec/storage/outbox.md, Forwarded, Reconcile
            if let storage::Outcome::Forwarded(forward) = &call.outcome {
                let (_, barrier) = step.remote().envelope().span()?;
                let forwarded = storage::Forwarded { barrier };
                outbox.placed(&call.id, forwarded.clone())?;
                return Ok(Landed::Placed(forward.clone(), forwarded));
            }
            outbox
                .replay(handlers.replayed(call)?)
                .map(|()| Landed::Done)
        }
        Carry::Land => {
            outbox.carried()?;
            outbox.land().map(|()| Landed::Done)
        }
        Carry::Open => outbox
            .open()
            .map(|opened| Landed::Opened(opened.map(Box::new))),
        Carry::Restore(restoring) => outbox.restore(restoring).map(Landed::Batch),
        Carry::Shelve(restoring) => outbox.shelve(restoring).map(Landed::Shelved),
        Carry::Place => Core::place_hosted(hosted, step).map(|()| Landed::Done),
    }
}

/// docs/spec/storage/outbox.md, Named
fn named(requeued: &Requeued) -> Vec<[u8; 16]> {
    requeued
        .replays
        .iter()
        .chain(requeued.waiting.iter().map(|(call, _, _)| call))
        .filter_map(|call| match &call.outcome {
            storage::Outcome::Run(claim) | storage::Outcome::Answered(_, claim) => {
                Some(claim.writer)
            }
            storage::Outcome::Forwarded(forward) => Some(forward.replica),
            storage::Outcome::Parked(_) | storage::Outcome::Gated { .. } => None,
        })
        .collect()
}
