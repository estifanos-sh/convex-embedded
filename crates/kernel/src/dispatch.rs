//! docs/spec/runtime/kernel.yaml, Dispatched; docs/spec/runtime/handlers.yaml, Owned

use binding::{
    CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, FetchReply, FetchRequest, Header,
    HostFailure, Stand,
};
use runtime::Kind;
use value::{Time, Value};

use crate::broken::Took;
use crate::calls::{Account, Arrival, CallId, Parks, Ready, Until};
use crate::fan::FIRST;
use crate::handlers::{
    Advanced, Call, Commit, Context, Done, Handlers, Options, Parked, Pins, Push, Pushed, Ran,
    Reads, Rerun, Runner, Wait, system_row,
};
use crate::outbox::On;
use crate::quoted::Recorded;
use crate::schedule::Outcome;
use crate::{ClientState, Core};
use storage::{Owed, StorageError};

/// docs/spec/runtime/kernel.yaml, Dispatched
/// docs/spec/runtime/kernel.yaml, Dispatched
fn kind_of(kind: CallKind) -> Kind {
    match kind {
        CallKind::Query => Kind::Query,
        CallKind::Mutation => Kind::Mutation,
        CallKind::Action => Kind::Action,
    }
}

fn options_of(
    request: &CallRequest,
    identity: Option<Value>,
    partition: String,
    token: Option<String>,
    (push, laid, crossed): (Option<(Pushed, Push)>, bool, bool),
    (pins, base): (Pins, Option<crate::handlers::Base>),
) -> Options {
    // docs/spec/fields/base.yaml, Restart; docs/spec/storage/outbox.md, Crossed
    let handed = match request.landed.and_then(|landed| u64::try_from(landed).ok()) {
        _ if crossed => storage::Handed::Lost,
        Some(at) => storage::Handed::At(at),
        None => storage::Handed::Unnamed,
    };
    Options {
        internal: request.internal,
        replay: request.replay.as_ref().map(|replay| storage::RunCall {
            mutation_id: replay.mutation_id.clone(),
            owner: replay.owner.clone(),
            carried: replay.carried,
        }),
        push,
        job: request.job.clone(),
        pins,
        token,
        partition,
        identity,
        handed,
        laid,
        base,
    }
}

pub(crate) fn answer_of(done: Done) -> CoreAnswer {
    match done {
        Done::Returned(value) => CoreAnswer::Returned { value },
        Done::Threw(failure) | Done::Kept(failure) => CoreAnswer::Threw { failure: *failure },
        Done::Failed(failure) => CoreAnswer::Failed { failure: *failure },
        Done::Unread(error) => CoreAnswer::Failed {
            failure: error.into(),
        },
        Done::Refused(reason) => CoreAnswer::Failed {
            failure: reason.error().into(),
        },
        Done::Unsettled(..) => crate::failed(&crate::indeterminate().into()),
    }
}

/// docs/spec/runtime/kernel.yaml, Decided
#[derive(Clone, Copy, PartialEq, Eq)]
enum Handed {
    Goes,
    Stays,
    /// docs/spec/storage/end.md, Failed
    Waits,
}

impl Core {
    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(crate) fn serve_calls(&mut self, now: Time) {
        if self.installing() {
            return;
        }
        self.land(now);
        self.notice();
        if !self.is_open() && self.carrying() {
            return self.carry_calls(now);
        }
        let refused = (!self.is_open()).then(|| crate::failed(&self.refused().into()));
        let (served, waiters) = self.calls.serve(
            refused.as_ref(),
            (&self.store, &mut self.broken),
            &mut self.outbox,
        );
        self.answer_waiters(now, waiters);
        let mut served = served.into_iter();
        while let Some(mut ready) = served.next() {
            // docs/spec/fields/sealed.yaml, Quoted
            if self.quotes(&ready.request) {
                self.outbox.seal(ready.call);
            }
            // docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/durability.md, Marker
            if ready.request.kind == CallKind::Mutation
                && (self.calls.held_behind() || self.slot.unanswered(&self.store))
            {
                self.load(
                    ready.call,
                    ready.request,
                    ready.arrival,
                    Until::parked(ready.waiter),
                    ready.account,
                );
                continue;
            }
            match ready.waiter.take() {
                Some(parked) => self.continued(now, ready, parked),
                None => self.run_call(now, ready),
            }
            if self.notice() && self.carrying() {
                for rest in served.by_ref() {
                    self.carry_call(rest.call, rest.request, rest.account);
                }
            }
        }
        // docs/spec/mutations/online.yaml, Barrier
        if !self.hosted.forwards() {
            self.calls.judged();
        }
        self.renamed();
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/sync/keys.yaml, Loaded
    fn waits(&self) -> bool {
        self.reaches() || matches!(self.outbox.sealer.status(&self.store), Ok(None))
    }

    fn run_call(&mut self, now: Time, ready: Ready) {
        let Ready {
            call,
            request,
            identity,
            partition,
            arrival,
            account,
            ..
        } = ready;
        if request.kind == CallKind::Action
            && self
                .handlers
                .as_ref()
                .is_some_and(|handlers| handlers.hosted(&request.name))
        {
            return self.hosted_action(call, request);
        }
        if request.kind == CallKind::Query {
            return self.first_answer(call, request);
        }
        if request.kind == CallKind::Mutation
            && self
                .handlers
                .as_ref()
                .is_some_and(|handlers| handlers.hosted(&request.name))
        {
            return self.hosted_mutation(call, request);
        }
        let mut advanced = self.start_call(
            now,
            Runner::Call(call),
            &request,
            identity,
            partition,
            (Pins::default(), None),
            None,
        );
        if request.kind == CallKind::Mutation && self.phase == crate::Phase::Open {
            let mut settled = advanced
                .settled
                .iter_mut()
                .find(|settled| settled.runner == Runner::Call(call));
            let mut handed = Handed::Stays;
            if let Some(settled) = settled.as_mut() {
                self.crossed(call, &request, &mut settled.ran);
                handed = self.hands(call, &request, &mut settled.ran);
            }
            let verdict = settled
                .as_ref()
                .and_then(|settled| settled.ran.unready.as_ref())
                .filter(|_| self.waits())
                .map(|loading| self.calls.parks(loading));
            if let Some(settled) = settled.filter(|_| verdict == Some(Parks::Exceeded)) {
                settled.ran.exceeded();
            }
            let ran = advanced
                .settled
                .iter()
                .find(|settled| settled.runner == Runner::Call(call))
                .map(|settled| &settled.ran);
            let loading = ran.and_then(|ran| ran.unready.as_ref());
            let parks = verdict == Some(Parks::Parked);
            let waited =
                self.outbox.waited(call).is_some() && self.terminal().is_none() && !self.reaches();
            let waits = handed == Handed::Waits;
            if parks || waits || waited && ran.is_some_and(unheld) {
                if let Some(loading) = loading.filter(|_| parks) {
                    self.rouses(loading);
                }
                let until = until(&mut advanced, call, waits);
                advanced
                    .settled
                    .retain(|settled| settled.runner != Runner::Call(call));
                self.load(call, request, arrival, until, account);
                // docs/spec/storage/end.md, Failed
                if waits && matches!(self.budgets.handed, Owed::Again { .. }) {
                    self.calls.landed();
                }
            } else if let Some(ran) =
                ran.filter(|ran| handed == Handed::Goes && self.decides(&request, ran))
            {
                let refusal = match &ran.done {
                    _ if ran.unheld() => "unheld",
                    Done::Threw(failure) | Done::Failed(failure) | Done::Kept(failure) => {
                        failure.code.as_deref().unwrap_or("threw")
                    }
                    Done::Unread(_) => "unread",
                    Done::Unsettled(..) => "unsettled",
                    Done::Refused(_) => "refused",
                    Done::Returned(_) => "returned",
                };
                if let Some(mut trace) = self.outbox.traced() {
                    trace.forwarded(call, refusal);
                }
                advanced
                    .settled
                    .retain(|settled| settled.runner != Runner::Call(call));
                self.defer(call, request, arrival, account);
            }
        }
        self.absorb(now, advanced);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    fn load(
        &mut self,
        call: CallId,
        request: CallRequest,
        arrival: crate::calls::Arrival,
        until: Until,
        account: Option<crate::calls::Account>,
    ) {
        // docs/spec/runtime/kernel.yaml, Gated
        let account = account.or_else(|| self.calls.standing_as(&request.stand));
        let made = account.as_ref().and_then(crate::calls::Account::record);
        if self.outbox.waited(call).is_none()
            && !self.lay((call, account.as_ref()), &request, &|receipt| match &made {
                Some(_) => storage::Outcome::Gated {
                    receipt,
                    account: made.clone(),
                },
                None => storage::Outcome::Parked(receipt),
            })
        {
            return;
        }
        let replicated = self.replicated(&request);
        self.calls
            .load(call, request, arrival, until, (account, replicated));
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn replicated(&self, request: &CallRequest) -> bool {
        request.kind == CallKind::Mutation
            && self
                .handlers
                .as_ref()
                .is_some_and(|handlers| handlers.replicated(&request.name))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited, Reopened
    pub(crate) fn answer_waiters(&mut self, now: Time, waiters: Vec<Parked>) {
        let failure = binding::Failure::from(self.refused());
        for parked in waiters {
            let parked = parked.ended(failure.clone());
            self.handled(now, |handlers, cx| handlers.refuse(cx, parked));
        }
    }

    /// docs/spec/storage/outbox.md, Parked; docs/spec/runtime/kernel.yaml, Loaded, Gated
    pub(crate) fn lay(
        &mut self,
        (call, account): (CallId, Option<&crate::calls::Account>),
        request: &CallRequest,
        parked: &dyn Fn(Option<(String, String)>) -> storage::Outcome,
    ) -> bool {
        let Some((durable, _)) = self
            .handlers
            .as_mut()
            .filter(|_| request.job.is_none())
            .and_then(|handlers| handlers.push(&request.name))
        else {
            return true;
        };
        let parked = parked(request.replay.as_ref().map(crate::hosted::kept));
        self.lay_under((call, account), request, durable, &parked)
    }

    /// docs/spec/mutations/online.yaml, Crossed
    fn crossed(&mut self, call: CallId, request: &binding::CallRequest, ran: &mut Ran) {
        if !self.outbox.crossed(call)
            || !self
                .handlers
                .as_ref()
                .is_some_and(|handlers| handlers.seals(&request.name, &request.args))
        {
            return;
        }
        #[cfg(feature = "counters")]
        if ran.unvouched && matches!(ran.done, Done::Threw(_)) {
            let durable = self.outbox.durable_of(call).map(str::to_owned);
            self.replaced.push((call, durable));
        }
        ran.crossed();
    }

    /// docs/spec/fields/sealed.yaml, Laid
    pub(super) fn seal_stored(
        &mut self,
        (name, author): (&str, &crate::calls::Author),
        args: &mut Value,
        work: &mut dyn FnMut(&storage::Step<'_>, &Value) -> Result<(), StorageError>,
    ) -> Result<(), binding::Failure> {
        let (handlers, sealer, entropy) = (
            self.handlers.as_ref(),
            &mut self.outbox.sealer,
            &mut self.sealing,
        );
        let mut stored = Err(binding::Failure::from(StorageError::Ended));
        crate::broken::Broken::held(self.broken.own(
            &self.store,
            crate::broken::Asked::Somebody,
            &mut self.budgets.stored,
            |step| {
                stored = handlers
                    .map_or(Ok(()), |handlers| {
                        handlers.seal_laid((step, sealer, entropy), (name, author), args)
                    })
                    .and_then(|()| work(step, args).map_err(binding::Failure::from));
                Ok(())
            },
        ))
        .map_err(|error| binding::Failure::from(error.unwrap_or(StorageError::Ended)))
        .and(stored)
    }

    /// docs/spec/storage/outbox.md, Parked; docs/spec/runtime/kernel.yaml, Gated
    fn lay_under(
        &mut self,
        (call, account): (CallId, Option<&crate::calls::Account>),
        request: &CallRequest,
        durable: String,
        parked: &storage::Outcome,
    ) -> bool {
        let Some(mut args) = self.objected(call, request) else {
            return false;
        };
        let waited = storage::Waited {
            witness: self.outbox.witness(call),
            landed: request.landed,
        };
        let author = self.calls.author(&request.stand, account);
        let sealing = (request.name.as_str(), &author);
        if let Err(failure) = self.seal_stored(sealing, &mut args, &mut |step, args| {
            step.outbox()
                .wait(&durable, (&request.name, args), (parked, waited))
        }) {
            self.outbox.settle(
                (&self.store, &mut self.broken),
                call,
                CoreAnswer::Failed { failure },
            );
            return false;
        }
        self.outbox.give(
            durable.clone(),
            crate::outbox::Given {
                account: account.cloned(),
                args: request.args.clone(),
                stand: request.stand.clone(),
            },
        );
        self.outbox.laid(call, durable, args);
        true
    }

    /// docs/spec/runtime/kernel.yaml, Decided; docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/storage/end.md, Failed
    fn hands(&mut self, call: CallId, request: &CallRequest, ran: &mut Ran) -> Handed {
        if !self.decides(request, ran) {
            return Handed::Stays;
        }
        let Some(handlers) = self
            .handlers
            .as_ref()
            .filter(|handlers| handlers.seals(&request.name, &request.args))
        else {
            return Handed::Goes;
        };
        let Ok(args) = Value::decode(&request.args) else {
            return Handed::Stays;
        };
        let waited = self.outbox.waited(call).is_some();
        let asked = if waited {
            crate::broken::Asked::Nobody
        } else {
            crate::broken::Asked::Somebody
        };
        let sealer = &mut self.outbox.sealer;
        let mut keyless = Ok(false);
        let read = self
            .broken
            .own(&self.store, asked, &mut self.budgets.handed, |step| {
                #[cfg(feature = "counters")]
                storage::owed("handed")?;
                keyless = handlers.keyless((step, sealer), &request.name, &args);
                Ok(())
            });
        if let Err(error) = crate::broken::Broken::held(read) {
            if waited {
                return Handed::Waits;
            }
            ran.done = Done::Unread(error.unwrap_or(StorageError::Ended));
            ran.unready = None;
            return Handed::Stays;
        }
        match keyless {
            Ok(true) => Handed::Goes,
            Ok(false) => Handed::Stays,
            Err(unsealed) => {
                if !self.reaches() {
                    ran.done = Done::Failed(unsealed.failure);
                }
                ran.unready = ran.unready.take().or(unsealed.unready);
                Handed::Stays
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Decided; docs/spec/mutations/online.yaml, Deployment, Offline, Unheld, Own; docs/spec/fields/disclosure.yaml, Forwarded; docs/spec/fields/base.yaml, Trailed; docs/spec/fields/sealed.yaml, Laid
    fn decides(&self, request: &CallRequest, ran: &Ran) -> bool {
        const UNHELD: Option<&str> = Some("EMBEDDED_UNHELD");
        let deployment = ran.unheld()
            || match &ran.done {
                Done::Threw(failure) => matches!(
                    failure.code.as_deref(),
                    None | Some("EMBEDDED_INVALID_ARGUMENT") | UNHELD
                ),
                Done::Failed(failure) => failure.code.as_deref() == UNHELD,
                Done::Kept(_)
                | Done::Unread(_)
                | Done::Refused(_)
                | Done::Returned(_)
                | Done::Unsettled(..) => false,
            };
        deployment
            && self.answerable()
            && !ran.members
            && !request.internal
            && request.job.is_none()
            && !crate::sealer::Sealer::marked(&request.args)
            && self
                .handlers
                .as_ref()
                .is_some_and(|handlers| handlers.replicated(&request.name))
    }

    /// docs/spec/runtime/kernel.yaml, Decided; docs/spec/mutations/online.yaml, Offline
    fn defer(
        &mut self,
        call: CallId,
        request: CallRequest,
        arrival: crate::calls::Arrival,
        account: Option<crate::calls::Account>,
    ) {
        let Some(args) = self.objected(call, &request) else {
            return;
        };
        let Some((durable, _)) = self
            .handlers
            .as_mut()
            .and_then(|handlers| handlers.push(&request.name))
        else {
            return self.outbox.settle(
                (&self.store, &mut self.broken),
                call,
                answer_of(crate::handlers::Ran::unready().done),
            );
        };
        let receipt = request.replay.as_ref().map(crate::hosted::kept);
        let waited = self.outbox.waited(call).map(str::to_owned);
        let witness = self.outbox.witness(call);
        let stored = self.stored(&mut |step| {
            let high = step
                .writes()
                .last()?
                .map_or_default(storage::CommitSeq::cast_signed);
            let forward = storage::Forward {
                replica: step.replica().own()?,
                receipt: receipt.clone(),
            };
            let forwarded = storage::Forwarded { barrier: high };
            step.outbox().forward(
                (&durable, waited.as_deref()),
                (&request.name, &args),
                &forward,
                (forwarded, witness),
            )?;
            Ok((high, forward.replica))
        });
        let (barrier, replica) = match stored {
            Ok(stored) => stored,
            Err(error) => return self.unstored(call, error),
        };
        #[cfg(feature = "counters")]
        self.handed
            .push((waited.unwrap_or_else(|| durable.clone()), durable.clone()));
        let provider = crate::provider_of(&request.stand);
        let asked = crate::hosted::Asked::new(call, request.name.clone(), args, provider);
        self.hosted.mutate(
            asked
                .arrived(arrival.0)
                .kept(receipt)
                .forwarded(remote::Forward {
                    mutation: durable.clone(),
                    replica,
                    partition: self.calls.partition().to_owned(),
                    sends: remote::Sends::Call,
                }),
            barrier,
        );
        self.bar(call);
        self.outbox.forward(call, durable);
        let replicated = self.replicated(&request);
        self.calls
            .defer(call, request, arrival, (account, replicated));
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    fn installing(&self) -> bool {
        self.install.installing()
    }

    /// docs/spec/runtime/kernel.yaml, Found; docs/spec/queries/watches.yaml, Call
    fn first_answer(&mut self, call: CallId, request: CallRequest) {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("first watch");
        self.next_first = self.next_first.wrapping_add(1) & !FIRST;
        let watch = FIRST | self.next_first;
        self.outbox.first(watch, call);
        let provider = match request.stand {
            Stand::Provider { provider } => provider,
            Stand::Any | Stand::Partition { .. } => 0,
        };
        let hosted = self.configured()
            && !self
                .handlers
                .as_ref()
                .is_some_and(|handlers| handlers.local(&request.name));
        self.watch(CoreInput::Watch {
            watch,
            provider,
            request,
            hosted,
        });
    }

    /// docs/spec/runtime/kernel.yaml, Found
    #[inline(never)]
    pub(crate) fn release_firsts(&mut self) {
        for watch in self.outbox.answered() {
            self.watch(CoreInput::Unwatch { watch });
        }
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    pub(crate) fn objected(&mut self, call: CallId, request: &CallRequest) -> Option<Value> {
        if let Ok(args @ Value::Object(_)) = Value::decode(&request.args) {
            return Some(args);
        }
        self.outbox
            .settle((&self.store, &mut self.broken), call, not_object());
        None
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned, Mapped
    fn hosted_action(&mut self, call: CallId, request: CallRequest) {
        match Value::decode(&request.args) {
            Ok(args @ Value::Object(_)) => {
                let provider = crate::provider_of(&request.stand);
                self.hosted.ask(call, request.name, args, provider);
            }
            _ => self
                .outbox
                .settle((&self.store, &mut self.broken), call, not_object()),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned, Mapped
    pub(crate) fn hosted_watch(&mut self, watch: u32, request: &CallRequest) {
        if let Ok(args @ Value::Object(_)) = Value::decode(&request.args) {
            self.hosted.watch(watch, request, args);
        } else {
            let at = self.watches.at();
            self.outbox.publish(
                (&self.store, &mut self.broken),
                watch,
                at,
                Some(not_object()),
            );
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned, Mapped; docs/spec/mutations/online.yaml, Barrier; docs/spec/runtime/tabs.yaml, Hosted
    fn hosted_mutation(&mut self, call: CallId, request: CallRequest) {
        let Some(args) = self.objected(call, &request) else {
            return;
        };
        match self.receipted(&request) {
            Ok(Some(answer)) => self
                .outbox
                .settle((&self.store, &mut self.broken), call, answer),
            Ok(None) => {
                let barrier = match self.stored(&mut |step| step.writes().last()) {
                    Ok(last) => last.map_or_default(storage::CommitSeq::cast_signed),
                    Err(error) => return self.unstored(call, error),
                };
                let provider = crate::provider_of(&request.stand);
                let receipt = request.replay.as_ref().map(crate::hosted::kept);
                let asked = crate::hosted::Asked::new(call, request.name, args, provider);
                self.hosted.mutate(asked.kept(receipt), barrier);
                self.bar(call);
            }
            Err(error) => self.unstored(call, error),
        }
    }

    /// docs/spec/runtime/tabs.yaml, Receipt
    pub(super) fn receipted(
        &mut self,
        request: &CallRequest,
    ) -> Result<Option<CoreAnswer>, storage::StorageError> {
        let Some(replay) = request.replay.as_ref().filter(|replay| replay.carried) else {
            return Ok(None);
        };
        let held = self.stored(&mut |store| {
            store
                .mutation()
                .receipt()
                .read(&replay.owner, &replay.mutation_id)
        })?;
        Ok(held.map(|record| answer_of(crate::handlers::answered(record))))
    }

    /// docs/spec/errors/codes.yaml, Storage
    pub(crate) fn unstored(&mut self, call: CallId, error: storage::StorageError) {
        self.outbox.settle(
            (&self.store, &mut self.broken),
            call,
            CoreAnswer::Failed {
                failure: binding::Failure::from(error),
            },
        );
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    #[expect(
        clippy::too_many_arguments,
        reason = "a call's request, the grant it runs under, and the arguments its watch decoded"
    )]
    fn start_call(
        &mut self,
        now: Time,
        runner: Runner,
        request: &CallRequest,
        identity: Option<Value>,
        partition: String,
        (pins, base): (Pins, Option<crate::handlers::Base>),
        given: Option<Value>,
    ) -> Advanced {
        let Some(handlers) = self.handlers.as_mut() else {
            return unready(runner);
        };
        let token = self.session_token.clone().filter(|_| identity.is_some());
        let push = if request.kind == CallKind::Mutation && request.job.is_none() {
            handlers.push(&request.name).map(|(minted, push)| {
                match runner.call().and_then(|call| self.outbox.waited(call)) {
                    Some(waited) => (Pushed::Parked(waited.to_owned()), push),
                    None => (Pushed::Minted(minted), push),
                }
            })
        } else {
            None
        };
        if let (Some((mutation_id, _)), Some(provider), None, Some(call)) = (
            &push,
            crate::provider_of(&request.stand),
            &request.replay,
            runner.call(),
        ) {
            self.authoring
                .insert(call, (mutation_id.id().to_owned(), provider));
        }
        let laid = runner.call().is_some_and(|call| self.outbox.reparked(call));
        let crossed = runner.call().is_some_and(|call| self.outbox.crossed(call));
        let options = options_of(
            request,
            identity,
            partition,
            token,
            (push, laid, crossed),
            (pins, base),
        );
        self.lent(now, |handlers, cx| {
            handlers.call(
                cx,
                runner,
                &Call {
                    name: &request.name,
                    kind: kind_of(request.kind),
                    args: &request.args,
                    options,
                },
                given,
            )
        })
        .unwrap_or_else(|| unready(runner))
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(crate) fn absorb(&mut self, now: Time, advanced: Advanced) {
        let Advanced {
            settled,
            waits,
            parked,
            commits,
        } = advanced;
        for commit in commits {
            self.landings.push_back(Tail::new(commit, None));
        }
        for wait in waits {
            self.wait(&wait);
        }
        for settled in settled {
            self.settled(now, settled.runner, settled.ran);
        }
        self.land(now);
        for parked in parked {
            self.park(now, parked, None);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited, Loaded; docs/spec/storage/outbox.md, Parked
    fn park(&mut self, now: Time, parked: Parked, ticket: Option<Laid>) {
        let verdict = if self.is_open() && self.waits() {
            self.calls.parks(&parked.loading)
        } else {
            Parks::Refused
        };
        let parked = match verdict {
            Parks::Parked => parked,
            Parks::Refused | Parks::Exceeded => {
                let parked = if matches!(verdict, Parks::Exceeded) {
                    parked.exceeded()
                } else {
                    parked
                };
                if let Some((call, ..)) = ticket {
                    self.outbox
                        .settle((&self.store, &mut self.broken), call, parked.refused());
                }
                return self.handled(now, |handlers, cx| handlers.refuse(cx, parked));
            }
        };
        self.rouses(&parked.loading);
        let Some((call, request, arrival, account)) = ticket.or_else(|| self.laid(&parked)) else {
            return self.handled(now, |handlers, cx| handlers.refuse(cx, parked));
        };
        let replicated = self.replicated(&request);
        self.calls.load(
            call,
            request,
            arrival,
            Until::Parked(parked),
            (account, replicated),
        );
    }

    /// docs/spec/fields/sealed.yaml, Looked; docs/spec/mutations/online.yaml, Roused
    fn rouses(&mut self, loading: &crate::handlers::Unready) {
        match loading {
            crate::handlers::Unready::Unmapped(_) => self.hosted.stir(),
            crate::handlers::Unready::Unlanded | crate::handlers::Unready::Unheld => {}
            crate::handlers::Unready::Dormant { pages, .. } => {
                if let ClientState::Active(client) = &mut self.client {
                    client.command(remote::Command::Wake {
                        pages: pages.clone(),
                    });
                }
            }
        }
    }

    /// docs/spec/mutations/online.yaml, Woken, Roused
    pub(crate) fn woken(&mut self) {
        let ClientState::Active(client) = &mut self.client else {
            return;
        };
        if !client.landed() {
            return;
        }
        let rows = self.calls.dormant();
        let Some(live) = client.paged().filter(|_| !rows.is_empty()) else {
            return;
        };
        let rows: Vec<(&str, &str)> = rows
            .iter()
            .map(|(table, id)| (table.as_str(), id.as_str()))
            .collect();
        let read = self
            .broken
            .read(&self.store, &mut self.budgets.woken, |step| {
                step.pages().dormant(&rows, &|query| live.covers(query))
            });
        let Some(dormant) = read else {
            return;
        };
        if dormant.listed.is_empty() {
            return self.calls.landed();
        }
        client.command(remote::Command::Wake {
            pages: dormant
                .pages
                .into_iter()
                .map(|(query, request)| (query, std::sync::Arc::new(request)))
                .collect(),
        });
    }

    /// docs/spec/storage/outbox.md, Parked
    fn laid(&mut self, parked: &Parked) -> Option<Laid> {
        let call = self.hosted.relaunched();
        let request = CallRequest {
            kind: CallKind::Mutation,
            name: parked.name.clone(),
            args: parked.args.clone(),
            stand: Stand::Any,
            internal: true,
            replay: None,
            job: None,
            landed: None,
        };
        let durable = parked.mutation.clone();
        self.lay_under(
            (call, None),
            &request,
            durable,
            &storage::Outcome::Parked(None),
        )
        .then(|| (call, request, self.calls.made(), None))
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    fn continued(&mut self, now: Time, ready: Ready, parked: Parked) {
        match self.handled_with(now, |handlers, cx| handlers.rerun(cx, parked)) {
            Some(Rerun::Parked(parked)) => {
                self.park(
                    now,
                    parked,
                    Some((ready.call, ready.request, ready.arrival, ready.account)),
                );
            }
            Some(Rerun::Answered(answer)) => {
                self.outbox
                    .settle((&self.store, &mut self.broken), ready.call, answer);
            }
            Some(Rerun::Ended) => self.run_call(now, ready),
            None => {}
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn handled(
        &mut self,
        now: Time,
        work: impl FnOnce(&mut Handlers, &mut Context<'_, storage::EmbeddedStore>) -> Advanced,
    ) {
        self.handled_with(now, |handlers, cx| (work(handlers, cx), ()));
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn handled_with<T>(
        &mut self,
        now: Time,
        work: impl FnOnce(&mut Handlers, &mut Context<'_, storage::EmbeddedStore>) -> (Advanced, T),
    ) -> Option<T> {
        let (advanced, worked) = self.lent(now, work)?;
        self.absorb(now, advanced);
        Some(worked)
    }

    /// docs/spec/runtime/kernel.yaml, Owned
    fn lent<T>(
        &mut self,
        now: Time,
        work: impl FnOnce(&mut Handlers, &mut Context<'_, storage::EmbeddedStore>) -> T,
    ) -> Option<T> {
        let handlers = self.handlers.as_mut()?;
        let mut cx = Context {
            store: &*self.store,
            urls: &mut self.urls,
            now,
            standing: self.calls.partition(),
            sealer: &mut self.outbox.sealer,
            sealing: &mut self.sealing,
            rooms: &mut self.peers.rooms,
            live: match &self.client {
                ClientState::Active(client) => client.paged(),
                ClientState::Idle(_) => None,
            },
        };
        Some(work(handlers, &mut cx))
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    pub fn took(&mut self) -> u32 {
        let settled = self.outbox.settled();
        self.calls.took(&settled)
    }

    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/storage/lifecycle.yaml, Stepped
    pub(crate) fn land(&mut self, now: Time) {
        self.reseal(now);
        self.told(now);
        // docs/spec/sync/keys.yaml, Borne
        if !self.landings.is_empty()
            && let ClientState::Active(client) = &mut self.client
        {
            client.keyrings(
                now,
                (
                    &self.store,
                    &mut self.outbox,
                    &mut self.watches,
                    &mut self.broken,
                ),
            );
        }
        while let Some(Tail { settles, commit }) = self.landings.pop_front() {
            let mut lent = &self.outbox.sealer;
            match self
                .broken
                .step(&self.store, commit, &mut lent, |commit, sealer, step| {
                    read(step, sealer, commit)
                }) {
                Took::Landed(commit, read) => self.landed(now, settles, commit, read),
                Took::Owed(commit) | Took::Refused { owed: commit, .. } => {
                    self.landings.push_front(Tail { settles, commit });
                    return;
                }
                // docs/spec/runtime/kernel.yaml, Broken, Recorded
                Took::Answer(_) | Took::Broke => {
                    if let Some((call, answer)) = settles {
                        self.outbox
                            .settle((&self.store, &mut self.broken), call, answer);
                    }
                }
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Told
    fn told(&mut self, now: Time) {
        let ClientState::Active(client) = &mut self.client else {
            self.telling = None;
            return;
        };
        // docs/spec/sync/keys.yaml, Told
        let told = client.told().filter(|_| self.outbox.sealer.online());
        let Some((mutation_id, seq, removals)) = told else {
            self.telling = None;
            return;
        };
        let seen = self.outbox.sealer.seen();
        let unloadable = self.outbox.sealer.unloadable();
        if !unloadable
            && self
                .telling
                .as_ref()
                .is_some_and(|(waiting, at)| *waiting == mutation_id && *at == seen)
        {
            return;
        }
        let declined = self.outbox.sealer.told(seq, &removals);
        self.telling = declined.is_none().then_some((mutation_id, seen));
        let lent = (
            &*self.store,
            &mut self.outbox,
            &mut self.watches,
            &mut self.broken,
        );
        match declined {
            Some(declined) => client.answered_told(now, declined, lent),
            // docs/spec/sync/sealer.yaml, Needed
            None => client.keyrings(now, lent),
        }
    }

    /// docs/spec/sync/keys.yaml, Resealed
    fn reseal(&mut self, now: Time) {
        let ClientState::Active(client) = &mut self.client else {
            self.resealing = None;
            return;
        };
        let Some((mutation_id, reseals)) = client.resealing() else {
            self.resealing = None;
            return;
        };
        let seen = self.outbox.sealer.seen();
        let unloadable = self.outbox.sealer.unloadable();
        if !unloadable
            && self
                .resealing
                .as_ref()
                .is_some_and(|(waiting, at)| *waiting == mutation_id && *at == seen)
        {
            return;
        }
        let handlers = self.handlers.as_ref();
        let sealer = &mut self.outbox.sealer;
        let entropy = &mut self.sealing;
        let mut swaps = unloadable.then(Vec::new);
        let took = crate::broken::Broken::held(self.broken.own(
            &self.store,
            crate::broken::Asked::Nobody,
            &mut self.budgets.stored,
            |step| {
                if swaps.is_some() {
                    return Ok(());
                }
                let writes = step.writes();
                let Some(push) = writes.resealing(&mutation_id)? else {
                    swaps = Some(Vec::new());
                    return Ok(());
                };
                let placed =
                    handlers.map_or_else(Vec::new, |handlers| handlers.placed(sealer, &push));
                swaps = sealer.reseal_push(step, entropy, placed, &reseals)?;
                if let Some(swaps) = swaps.as_ref().filter(|swaps| !swaps.is_empty()) {
                    writes.resealed(&mutation_id, swaps)?;
                }
                Ok(())
            },
        ));
        if took.is_err() {
            return;
        }
        self.resealing = swaps.is_none().then(|| (mutation_id.clone(), seen));
        let lent = (
            &*self.store,
            &mut self.outbox,
            &mut self.watches,
            &mut self.broken,
        );
        if self.resealing.is_some() {
            // docs/spec/sync/sealer.yaml, Needed
            client.keyrings(now, lent);
        } else {
            client.resealed(now, &mutation_id, lent);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/storage/end.md, Watches; docs/spec/storage/close.md, Drained
    pub(crate) fn release_landings(&mut self, lost: bool) {
        self.recover();
        while let Some(Tail { settles, commit }) = self.landings.pop_front() {
            let commit = commit.into_input();
            if let Some(seq) = commit.queued {
                self.watches.committed(seq);
            }
            let at = self.watches.moved(&commit.change);
            let Some((call, answer)) = settles else {
                continue;
            };
            if lost && commit.pushed.is_none() {
                self.outbox.settle(
                    (&self.store, &mut self.broken),
                    call,
                    crate::failed(&crate::indeterminate().into()),
                );
            } else {
                self.outbox.settle_at(
                    (&self.store, &mut self.broken),
                    call,
                    answer,
                    at,
                    On::Device(commit.pushed),
                );
            }
        }
    }

    fn landed(
        &mut self,
        now: Time,
        settles: Option<(CallId, CoreAnswer)>,
        mut commit: Commit,
        read: Read,
    ) {
        let ranked = std::mem::take(&mut commit.rendered.rows);
        reranked(&mut commit.change, ranked, read.images);
        self.rendered(now, std::mem::take(&mut commit.rendered));
        self.outbox.sealer.committed(
            &read.hosts,
            read.seq,
            &commit.change.rows,
            &commit.removed,
            &commit.moved,
        );
        if commit.scheduled {
            self.schedule.stale();
        }
        self.replication.owe();
        if let Some(seq) = commit.queued {
            self.watches.committed(seq);
        }
        let at = self.watches.moved(&commit.change);
        let Some((call, answer)) = settles else {
            return;
        };
        if let (Some(mut trace), Some(mutation)) = (self.outbox.traced(), commit.pushed.as_deref())
        {
            trace.applied(call, mutation);
        }
        self.outbox.settle_at(
            (&self.store, &mut self.broken),
            call,
            answer,
            at,
            On::Device(commit.pushed),
        );
    }

    fn wait(&mut self, wait: &Wait) {
        self.next_wait = self.next_wait.wrapping_add(1);
        let op = self.next_wait;
        self.awaiting.insert(op, (wait.run, wait.effect));
        self.outbox.effect(&CoreEffect::Fetch {
            op,
            request: fetch_request(&wait.request),
        });
    }

    fn settled(&mut self, now: Time, runner: Runner, mut ran: Ran) {
        let call = match runner {
            Runner::Call(call) => call,
            Runner::Job => {
                if let Some(commit) = ran.commit.take() {
                    self.landings.push_back(Tail::new(commit, None));
                }
                return self.job_ended(now, ran);
            }
            // docs/spec/runtime/kernel.yaml, Watched
            Runner::Watch => return,
        };
        if ran.opened {
            self.outbox.seal(call);
        }
        let Ran { done, commit, .. } = ran;
        // docs/spec/storage/end.md, Sync
        if let Done::Unsettled(value, pushed) = done {
            self.authoring.remove(&call);
            return self.unsettle(crate::Unsettled::Run(call, value, pushed));
        }
        if let Some((mutation, provider)) = self.authoring.remove(&call)
            && commit.is_some()
        {
            self.authors.insert(mutation, provider);
        }
        let answer = answer_of(done);
        // docs/spec/storage/outbox.md, Parked
        if commit.is_some() || matches!(answer, CoreAnswer::Returned { .. }) {
            self.outbox.replaced(call);
        }
        match commit {
            Some(commit) => self
                .landings
                .push_back(Tail::new(commit, Some((call, answer)))),
            None => self
                .outbox
                .settle((&self.store, &mut self.broken), call, answer),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    #[inline(never)]
    pub(crate) fn fetched(
        &mut self,
        now: Time,
        op: u32,
        reply: Option<FetchReply>,
        failure: Option<HostFailure>,
    ) {
        let Some((run, effect)) = self.awaiting.remove(&op) else {
            return;
        };
        let answer = match (reply, failure) {
            (Some(reply), None) => Ok(fetch_reply(reply)),
            (_, failure) => Err(Box::new(binding::Failure::plain(
                failure.map_or_else(|| "fetch failed".to_owned(), |failure| failure.message),
            ))
            .into()),
        };
        self.handled(now, |handlers, cx| {
            handlers.complete(cx, run, effect, &answer)
        });
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn wake_actions(&mut self, now: Time) {
        self.handled(now, Handlers::wake_due);
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn run_watches(&mut self, now: Time) {
        // docs/spec/runtime/kernel.yaml, Reopened
        self.notice();
        if self.installing() || self.ending() {
            return;
        }
        self.route();
        // docs/spec/files/reads.yaml, Uninstalled
        self.watches.fetch((&mut self.outbox, &mut self.broken));
        while let Some(due) = self.watches.next() {
            #[cfg(feature = "counters")]
            self.stood();
            // docs/spec/runtime/kernel.yaml, Admitted
            let views = crate::provider_of(&due.request.stand)
                .is_some_and(|provider| self.watches.views(provider));
            let outcome = if views || self.calls.serves(&due.request.stand) {
                let identity = self.calls.identity();
                let partition = self.calls.partition().to_owned();
                let mut advanced = self.start_call(
                    now,
                    Runner::Watch,
                    &due.request,
                    identity,
                    partition,
                    (due.pins.clone(), None),
                    due.args.clone(),
                );
                advanced.settled.pop().map(|settled| {
                    let Ran {
                        done, reads, value, ..
                    } = settled.ran;
                    (done, value, reads.unwrap_or_else(Reads::empty))
                })
            } else if self.calls.refuses(&due.request.stand) {
                let refused = Box::new(crate::calls::unadmitted());
                Some((Done::Failed(refused), None, Reads::empty()))
            } else {
                None
            };
            let client = match &self.client {
                ClientState::Active(client) if client.connected() => Some(client),
                ClientState::Active(_) | ClientState::Idle(_) => None,
            };
            let live =
                |query| client.is_some_and(|client| storage::room::Covers::covers(client, query));
            let online: Option<&dyn Fn(value::QueryKey) -> bool> =
                client.is_some().then_some(&live);
            self.watches
                .ran(&due, outcome, online, (&mut self.outbox, &mut self.broken));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn expire_jobs(&mut self, now: Time) {
        if self.handlers.is_none() {
            return;
        }
        self.schedule
            .expire(now, &self.store, &self.calls, &mut self.broken);
        self.jobs_written();
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    fn jobs_written(&mut self) {
        let written = self.schedule.take_written();
        if !written.is_empty() {
            let change = binding::WatchChange {
                tables: Vec::new(),
                rows: written
                    .into_iter()
                    .map(|job| system_row("_scheduled_jobs", job))
                    .collect(),
            };
            self.watches.moved(&change);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn run_job(&mut self, now: Time) {
        if self.handlers.is_none() || !self.is_open() {
            return;
        }
        let leased = self
            .schedule
            .serve(now, &self.store, &self.calls, &mut self.broken);
        let Some((job, partition)) = leased else {
            return self.jobs_written();
        };
        let request = CallRequest {
            kind: match job.kind {
                storage::ScheduledFunctionKind::Mutation => CallKind::Mutation,
                storage::ScheduledFunctionKind::Action => CallKind::Action,
            },
            name: job.name.clone(),
            args: job.args.encode(),
            stand: Stand::Any,
            internal: true,
            replay: None,
            job: Some(job.job_id.clone()),
            landed: None,
        };
        let partition = partition.to_owned();
        #[cfg(feature = "counters")]
        self.stood();
        self.jobs_written();
        let identity = self.calls.identity();
        let advanced = self.start_call(
            now,
            Runner::Job,
            &request,
            identity,
            partition,
            (Pins::default(), None),
            None,
        );
        self.absorb(now, advanced);
    }

    fn job_ended(&mut self, now: Time, ran: Ran) {
        let Some(kind) = self.schedule.running() else {
            return;
        };
        let outcome = match (ran.done, kind) {
            (Done::Unread(error), storage::ScheduledFunctionKind::Mutation) => {
                return self.schedule.unread(error, &mut self.broken);
            }
            (Done::Refused(_), _) => return self.schedule.refused(),
            // docs/spec/fields/sealed.yaml, Quoted
            (done, kind) => match (Recorded::of(&answer_of(done), ran.opened), kind) {
                (Some(recorded), _) => Outcome::Failed(recorded),
                (None, storage::ScheduledFunctionKind::Mutation) => Outcome::Committed,
                (None, storage::ScheduledFunctionKind::Action) => Outcome::Completed,
            },
        };
        self.schedule
            .finished(now, &self.store, &self.calls, outcome, &mut self.broken);
        self.jobs_written();
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) struct Tail {
    settles: Option<(CallId, CoreAnswer)>,
    commit: Owed<Commit>,
}

impl Tail {
    const fn new(commit: Commit, settles: Option<(CallId, CoreAnswer)>) -> Self {
        Self {
            settles,
            commit: Owed::Fresh(commit),
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) struct Read {
    /// docs/spec/sync/peers.yaml, Ranked
    images: Vec<Option<Value>>,
    /// docs/spec/sync/keys.yaml, Ordered
    seq: Option<i64>,
    /// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Owes
    hosts: crate::sealer::Hosts,
}

/// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/sync/peers.yaml, Ranked; docs/spec/sync/keys.yaml, Ordered
fn read(
    store: &storage::Step<'_>,
    sealer: &crate::sealer::Sealer,
    commit: &Commit,
) -> Result<Read, StorageError> {
    let ranked = &commit.rendered.rows;
    let images = ranked
        .iter()
        .map(|(table, id)| store.doc().image(table, id))
        .collect::<Result<_, _>>()?;
    let seq = (commit.queued)
        .filter(|_| sealer.binds())
        .map(storage::CommitSeq::cast_signed);
    let hosts = sealer.hosts(store, &commit.change.rows, &commit.removed, &commit.moved)?;
    Ok(Read { images, seq, hosts })
}

/// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/queries/watches.yaml, Rerun; docs/spec/sync/peers.yaml, Ranked
fn reranked(
    change: &mut binding::WatchChange,
    ranked: Vec<(String, String)>,
    images: Vec<Option<Value>>,
) {
    for ((table, id), doc) in ranked.into_iter().zip(images) {
        match change
            .rows
            .iter_mut()
            .find(|row| row.table == table && row.id == id)
        {
            Some(row) => row.doc = doc,
            None => change.rows.push(binding::WatchedDoc {
                table,
                id,
                doc,
                fields: None,
            }),
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn not_object() -> CoreAnswer {
    CoreAnswer::Failed {
        failure: binding::Failure::coded(
            "EMBEDDED_INVALID_ARGUMENT",
            "The arguments to a Convex function must be an object.",
        ),
    }
}

fn unready(runner: Runner) -> Advanced {
    let mut advanced = Advanced::default();
    advanced.settled.push(crate::handlers::Settled {
        runner,
        ran: Ran::unready(),
    });
    advanced
}

fn fetch_request(request: &Value) -> FetchRequest {
    let text = |name: &str| {
        request
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let headers = request
        .get("headers")
        .and_then(Value::as_array)
        .unwrap_or(&[])
        .iter()
        .filter_map(|pair| {
            let pair = pair.as_array()?;
            Some(Header {
                name: pair.first()?.as_str()?.to_owned(),
                value: pair.get(1)?.as_str()?.to_owned(),
            })
        })
        .collect();
    FetchRequest {
        url: text("url"),
        method: text("method"),
        headers,
        body: match request.get("body") {
            Some(Value::Bytes(bytes)) => Some(bytes.clone()),
            _ => None,
        },
    }
}

fn fetch_reply(reply: FetchReply) -> Value {
    let mut out = value::Object::new();
    out.insert("status", Value::Float64(f64::from(reply.status)));
    out.insert("statusText", Value::String(reply.status_text));
    out.insert(
        "headers",
        Value::Array(
            reply
                .headers
                .into_iter()
                .map(|header| {
                    Value::Array(vec![
                        Value::String(header.name),
                        Value::String(header.value),
                    ])
                })
                .collect(),
        ),
    );
    out.insert("body", Value::Bytes(reply.body));
    out.insert("url", Value::String(reply.url));
    Value::Object(out)
}

/// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/end.md, Failed
fn until(advanced: &mut Advanced, call: CallId, store: bool) -> Until {
    let settled =
        (advanced.settled.iter_mut()).find(|settled| settled.runner == Runner::Call(call));
    settled
        .and_then(|settled| settled.ran.unready.take())
        .map_or(if store { Until::Store } else { Until::Unheld }, Until::Met)
}

/// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
fn unheld(ran: &Ran) -> bool {
    ran.unready.is_some()
        || matches!(&ran.done, Done::Threw(failure) | Done::Failed(failure)
            if failure.code.as_deref() == Some("EMBEDDED_UNHELD"))
}

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
type Laid = (CallId, CallRequest, Arrival, Option<Account>);
