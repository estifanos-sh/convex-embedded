//! docs/spec/runtime/kernel.yaml, Driven

use crate::client::Arrived;
use binding::{CoreAnswer, CoreInput, Failure};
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
    placed: Vec<(
        Carried,
        storage::Forward,
        (storage::Forwarded, storage::Witness),
    )>,
}

enum Landed {
    Carried(Requeued),
    Done,
    /// docs/spec/storage/outbox.md, Forwarded, Reconcile
    Placed(storage::Forward, (storage::Forwarded, storage::Witness)),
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
            |core, step| core.judged(|identity, stage| identity.settle(step, stage)),
        );
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(super) fn signed_out(&mut self, session: Option<(u32, u32)>) {
        self.judged(|identity, stage| identity.refused(session, stage));
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(super) fn judged<T>(
        &mut self,
        judge: impl FnOnce(&mut crate::identity::Identity, &mut crate::identity::Stage<'_>) -> T,
    ) -> T {
        let mut stage = stage(
            (&self.store, &mut self.broken),
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        let judged = judge(&mut self.identity, &mut stage);
        self.identity.waits(&mut stage);
        judged
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    #[inline(never)]
    pub(super) fn order(&mut self, input: CoreInput) {
        if let CoreInput::Abandon { call } = &input {
            let call = CallId::Made(*call);
            if self.hosted.abandon(call) {
                self.outbox.forget(call);
            }
            if let Some(watch) = self.outbox.abandon(call) {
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
        let mut refused = (self.phase != Phase::Open).then(|| failed(&self.refused().into()));
        let mut bound = None;
        let made = match &input {
            CoreInput::Call { request, .. } if refused.is_none() => {
                crate::provider_of(&request.stand).and_then(|provider| {
                    self.identity
                        .account(provider, self.calls.standing().identity.as_ref())
                })
            }
            _ => None,
        };
        let replicated = match &input {
            CoreInput::Call { request, .. } => self.replicated(request),
            _ => false,
        };
        // docs/spec/sync/auth/switch.yaml, Refused; docs/spec/runtime/kernel.yaml, Gated
        if refused.is_none()
            && replicated
            && let CoreInput::Call { request, .. } = &input
            && request.kind == binding::CallKind::Mutation
            && let Some(maker) = crate::provider_of(&request.stand)
                .and_then(|provider| self.identity.given(provider).cloned())
        {
            refused = Some(self.keep_given(request, &maker));
        }
        // docs/spec/runtime/kernel.yaml, Gated, Admitted; docs/spec/storage/outbox.md, Parked
        if refused.is_none()
            && let CoreInput::Call { call, request } = &input
            && request.kind == binding::CallKind::Mutation
            && (self.calls.gates(&request.stand, made.as_ref())
                || (self.halted() && self.calls.refuses(&request.stand)))
            && crate::provider_of(&request.stand).is_some()
        {
            let call = CallId::Made(*call);
            let account = made.as_ref().and_then(crate::calls::Account::record);
            if !self.lay((call, made.as_ref()), request, &|receipt| {
                storage::Outcome::Gated {
                    receipt,
                    account: account.clone(),
                }
            }) {
                return self.entered(before);
            }
            bound.clone_from(&made);
        }
        // docs/spec/runtime/kernel.yaml, Gated
        if matches!(made, Some(crate::calls::Account::Nobody)) {
            bound = made;
        }
        self.calls.take(
            input,
            (bound, replicated),
            refused.as_ref(),
            (&self.store, &mut self.broken),
            &mut self.outbox,
        );
        self.entered(before);
    }

    /// docs/spec/sync/auth/switch.yaml, Refused; docs/spec/mutations/revisions.yaml, Called
    #[inline(never)]
    fn keep_given(
        &mut self,
        request: &binding::CallRequest,
        maker: &storage::Maker,
    ) -> binding::CoreAnswer {
        match self.receipted(request) {
            Ok(Some(answer)) => return answer,
            Ok(None) => {}
            Err(error) => return failed(&error.into()),
        }
        let answer = crate::calls::signed_out();
        let told = crate::quoted::Told::of(answer.clone(), self.quotes(request));
        let Some(handlers) = self.handlers.as_mut().filter(|_| request.job.is_none()) else {
            return answer;
        };
        let (Some((durable, _)), Ok(mut args @ value::Value::Object(_)), Some(recorded)) = (
            handlers.push(&request.name),
            value::Value::decode(&request.args),
            told.recorded(),
        ) else {
            return answer;
        };
        let (code, failure) = recorded.kept();
        let receipt = crate::handlers::record(&recorded.clone().failure());
        let mut kept = Vec::new();
        let author = match maker {
            storage::Maker::Held(partition) => crate::calls::Author::Stands(partition.clone()),
            storage::Maker::Unheld { .. } => crate::calls::Author::Elsewhere,
            storage::Maker::Unnamed(_) => crate::calls::Author::Unnamed,
        };
        let stored = self.seal_stored((&request.name, &author), &mut args, &mut |step, args| {
            kept =
                step.outbox()
                    .refused(maker, (&durable, &request.name, args), (code, &failure))?;
            // docs/spec/runtime/tabs.yaml, Receipt
            request.replay.as_ref().map_or(Ok(()), |replay| {
                step.mutation()
                    .receipt()
                    .answer(&replay.owner, &replay.mutation_id, Err(&receipt))
            })
        });
        self.rows_kept(kept);
        stored.map_or_else(|failure| failed(&failure), |()| answer)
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
        if self.reopen == crate::Reopen::Held {
            let stood = self
                .identity
                .holder()
                .is_some_and(|(provider, _)| self.identity.stood(provider));
            if entered || stood {
                self.reopen = crate::Reopen::Judged;
            }
            if stood && !entered {
                self.fence_left(Vec::new());
            }
        }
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
    fn regate(&mut self, only: Option<&std::collections::BTreeSet<CallId>>) {
        type Gated = (
            CallId,
            String,
            (String, value::Value),
            Option<(String, String)>,
            Option<(String, String)>,
            Option<crate::calls::Author>,
        );
        let calls: Vec<_> = match only {
            Some(only) => self.calls.gated_of(only),
            None => self.calls.gated().collect(),
        };
        let gated: Vec<Gated> = calls
            .into_iter()
            .filter_map(|(call, request, account)| {
                // docs/spec/fields/sealed.yaml, Relaid
                let (durable, laid) = self.outbox.kept(call)?;
                let receipt = request.replay.as_ref().map(crate::hosted::kept);
                let name = request.name.clone();
                let (args, author) = self.unsealed(durable, laid, account.as_ref()).map_or_else(
                    || (laid.clone(), None),
                    |(args, author)| (args, Some(author)),
                );
                Some((
                    call,
                    durable.to_owned(),
                    (name, args),
                    receipt,
                    account,
                    author,
                ))
            })
            .collect();
        for (call, durable, (name, mut args), receipt, account, author) in gated {
            let outcome = storage::Outcome::Gated { receipt, account };
            let regated = |step: &storage::Step<'_>, args: &value::Value| {
                step.outbox().regate(&durable, (&name, args), &outcome)
            };
            let stored = if let Some(author) = &author {
                self.seal_stored((&name, author), &mut args, &mut |step, args| {
                    regated(step, args)
                })
                .map(|()| self.outbox.relay(call, args))
            } else {
                self.stored(&mut |step| regated(step, &args))
                    .map_err(binding::Failure::from)
            };
            if let Err(failure) = stored {
                self.calls.unblock(call);
                self.outbox.settle(
                    (&self.store, &mut self.broken),
                    call,
                    binding::CoreAnswer::Failed { failure },
                );
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Relaid
    fn unsealed(
        &self,
        durable: &str,
        laid: &value::Value,
        account: Option<&(String, String)>,
    ) -> Option<(value::Value, crate::calls::Author)> {
        let value::Value::Object(object) = laid else {
            return None;
        };
        let given = self.outbox.given(durable)?;
        if storage::marks(object)
            .iter()
            .all(|(_, mark)| *mark != value::Value::Null)
        {
            return None;
        }
        let (issuer, subject) = account?;
        let account = crate::calls::Account::Named(crate::identity::Subject::new(
            issuer.clone(),
            subject.clone(),
        ));
        let args = value::Value::decode(&given.args).ok()?;
        Some((args, self.calls.author(&given.stand, Some(&account))))
    }

    /// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/outbox.md, Reconcile;
    /// docs/engineering/lexicon.yaml, Outbox
    pub(super) fn carry(&mut self) {
        if self.handlers.is_some() {
            self.outbox.acks.open(self.calls.partition());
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
    fn relaunched(
        &mut self,
        waiting: Vec<(
            Carried,
            storage::Forward,
            (storage::Forwarded, storage::Witness),
        )>,
    ) {
        let partition = self.calls.partition().to_owned();
        for (call, (durable, witness), request) in self.hosted.relaunch(&partition, waiting) {
            self.bar(call);
            if let Some(replay) = &request.replay {
                self.scope.relaunched(call, crate::hosted::kept(replay));
            }
            if matches!(call, CallId::Relaunched(_)) {
                self.outbox.reopen(call, durable, witness);
            }
            // docs/spec/fields/sealed.yaml, Quoted
            if self.quotes(&request) {
                self.outbox.seal(call);
            }
            let replicated = self.replicated(&request);
            self.calls.carried(call, request, (None, replicated));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked, Reconcile
    fn reload(&mut self, loading: Vec<(Carried, storage::Waited)>) {
        let (mut reloaded, mut regated) = (Vec::new(), Vec::new());
        for (carried, waited) in loading {
            let given = self.outbox.given(&carried.id);
            let account = given.and_then(|given| given.account.clone());
            let (args, stand) = given.map_or_else(
                || (carried.args.encode(), binding::Stand::Any),
                |given| (given.args.clone(), given.stand.clone()),
            );
            // docs/spec/runtime/tabs.yaml, Receipt
            let (receipt, gated) = match carried.outcome {
                storage::Outcome::Parked(receipt) => (receipt, account.map(Some)),
                storage::Outcome::Gated {
                    receipt,
                    account: named,
                } => (
                    receipt,
                    Some(
                        named
                            .map(|(issuer, subject)| {
                                crate::calls::Account::Named(crate::identity::Subject::new(
                                    issuer, subject,
                                ))
                            })
                            .or(account),
                    ),
                ),
                _ => continue,
            };
            let call = self.hosted.relaunched();
            self.outbox
                .relaid(call, carried.id, carried.args, waited.witness);
            if let Some(landed) = waited.landed.and_then(|landed| u64::try_from(landed).ok()) {
                self.outbox.acks.named(call, landed, true);
            }
            if let Some(receipt) = &receipt {
                self.scope.relaunched(call, receipt.clone());
            }
            let request = binding::CallRequest {
                kind: binding::CallKind::Mutation,
                name: carried.path,
                args,
                stand,
                internal: false,
                replay: receipt.map(|(mutation_id, owner)| binding::Replay {
                    mutation_id,
                    owner,
                    carried: true,
                }),
                job: None,
                landed: waited.landed,
            };
            let arrival = self.calls.relaunching();
            match gated {
                Some(account) => regated.push(((call, request, account), arrival, true)),
                None => reloaded.push((call, request, arrival)),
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
            (Carry::Requeue, Landed::Carried(requeued)) => {
                self.rows_kept(requeued.filed);
                self.cut_told(&requeued.cut);
                for durable in &requeued.gone {
                    self.outbox.ungive(durable);
                }
                for client in self.outbox.acks.adopt(requeued.named) {
                    if self.scope.attend(&client) {
                        self.outbox.effect(&binding::CoreEffect::Attend { client });
                    }
                }
                // docs/spec/mutations/online.yaml, Offline
                self.relaunched(requeued.waiting);
                self.reload(requeued.loading);
                self.outbox.acks.reconciled();
                self.floored();
                let mut hidden = requeued.replayed;
                for replay in &requeued.replays {
                    hidden.insert(replay.id.clone(), replay.tables());
                }
                self.watches.hide(hidden, &mut self.outbox);
                if requeued.replays.is_empty() {
                    self.unrejoined();
                    Carry::Land
                } else {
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
                let replayed = replaying.left.pop_front();
                #[cfg(feature = "counters")]
                self.replays.extend(replayed.map(|call| call.id));
                #[cfg(not(feature = "counters"))]
                drop(replayed);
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
                // docs/spec/sync/keys.yaml, Borne
                if batch.keyed() {
                    self.outbox.sealer.unload();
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
                self.cut_told(&restored.cut);
                Carry::Place
            }
            _ => return None,
        })
    }

    /// docs/spec/storage/migration.md, Policy; docs/spec/sync/peers.yaml, Unsigned
    fn cut_told(&mut self, cut: &[storage::CutFrames]) {
        for cut in cut {
            let framed = remote::link::room::Principal::framed(&cut.room, &cut.header);
            if let Some(principal) = framed {
                let cut_call = (principal, cut.mutation_id.as_str());
                self.peers
                    .settled(&self.store, cut_call, (true, &cut.rooms));
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Stored, Owes
    pub(super) const fn reconciling(&self) -> bool {
        matches!(self.phase, Phase::Open) && !matches!(self.reconcile, Reconcile::Idle)
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear
    pub(super) fn clearing(&self) -> bool {
        self.asked
            .stored
            .iter()
            .any(|ask| matches!(ask, Stored::Reset { .. }))
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched; docs/spec/storage/migration.md, Units
    pub(super) const fn copying(&self) -> bool {
        matches!(self.phase, Phase::Open) && self.install.installing()
    }

    /// docs/spec/runtime/kernel.yaml, Stored
    pub(super) fn admit(&mut self, step: &storage::Step<'_>) -> Result<(), StorageError> {
        let installed = self.handlers.is_some();
        let before = self.calls.moves();
        let admitted = self.judged(|identity, stage| {
            identity
                .sync(false, step, stage)
                .and_then(|()| {
                    if installed {
                        identity.progress(step, stage)
                    } else {
                        Ok(())
                    }
                })
                .and_then(|()| identity.settle(step, stage))
        });
        self.entered(before);
        admitted
    }

    /// docs/spec/runtime/kernel.yaml, Stored
    pub(super) fn serve(&mut self) {
        let ended = matches!(self.phase, Phase::Fenced(_) | Phase::Closed(_));
        while let Some(ask) = self.asked.stored.pop_front() {
            // docs/spec/storage/migration.md, Units; docs/spec/storage/outbox.md, Restored
            if matches!(ask, Stored::Reset { .. }) && (self.copying() || self.reconciling()) {
                self.asked.stored.push_front(ask);
                break;
            }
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
                    .map(|queued| {
                        self.schedule.cleared();
                        let rereads = self.watches.cleared(&mut self.outbox);
                        self.tally.reread(rereads);
                        self.restart();
                        self.outbox.cleared(queued);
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

    /// docs/spec/runtime/kernel.yaml, Stored, Fenced; docs/spec/storage/durability.md, Edges, Marker
    pub(super) fn edge(&mut self) -> Result<(), StorageError> {
        let copying = self.copying();
        self.stored(&mut |store| {
            if !copying {
                store.mutation().receipt().flush()?;
            }
            store.replica().edge()
        })
    }

    /// docs/spec/storage/maintenance.md, Called; docs/spec/runtime/calls.yaml, Visible
    pub(super) fn hidden(&mut self) {
        if let Err(error) = self.stored(&mut |store| store.maintenance().hidden()) {
            self.outbox.effect(&binding::CoreEffect::Trace {
                span: "store.hidden".to_owned(),
                failure: Failure::from(error),
            });
        }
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
            outbox.carry(&live, &waiting.giving()).map(Landed::Carried)
        }
        Carry::Replay(replaying) => {
            let (Some(handlers), Some(call)) = (handlers, replaying.left.front()) else {
                return Ok(Landed::Done);
            };
            // docs/spec/storage/outbox.md, Forwarded, Reconcile
            if let storage::Outcome::Forwarded(forward) = &call.outcome {
                let (_, barrier) = step.remote().envelope().span()?;
                let forwarded = storage::Forwarded { barrier };
                let witness = outbox.placed(&call.id, forwarded.clone())?;
                return Ok(Landed::Placed(forward.clone(), (forwarded, witness)));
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
