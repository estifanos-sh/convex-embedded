//! docs/spec/runtime/kernel.yaml, Dispatched, Loaded, Decided; docs/spec/runtime/handlers.yaml, Owned

use binding::{CallKind, CallRequest, CoreAnswer};
use storage::{Owed, StorageError};
use value::Value;

use crate::broken::{Asked, Broken};
use crate::calls::{Account, Arrival, Author, CallId, Met, Parks, Ready, Until};
use crate::handlers::{Done, Input, Parked, Pins, Ran, Runner};
use crate::open::Open;
use crate::outbox::Given;
use crate::runs::{answer_of, unheld, until};
use crate::turn::Turn;

/// docs/spec/runtime/kernel.yaml, Decided
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Handed {
    Goes,
    Stays,
    /// docs/spec/storage/end.md, Failed
    Waits,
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

impl Open {
    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(crate) fn serve_calls(&mut self, turn: &mut Turn<'_>) {
        if self.install.installing() {
            return;
        }
        self.land(turn);
        self.notice(turn);
        if turn.life.carrying() {
            return self.carry_calls(turn);
        }
        let refused = (!turn.life.is_open()).then(|| crate::failed(&turn.life.refused().into()));
        let (served, waiters) = self.calls.serve(
            refused.as_ref(),
            (turn.store, &mut turn.budget.broken),
            turn.out,
        );
        self.answer_waiters(turn, waiters);
        let mut served = served.into_iter();
        while let Some(mut ready) = served.next() {
            // docs/spec/runtime/kernel.yaml, Loaded, Awaited
            if self.handlers.is_none() && turn.out.waited(ready.call).is_some() {
                let until = (Until::Loaded(Met::Behind), ready.waiter);
                let made = (ready.account, ready.replicated);
                self.calls
                    .load(ready.call, ready.request, ready.arrival, until, made);
                continue;
            }
            // docs/spec/fields/sealed.yaml, Quoted
            if self.quotes(&ready.request) {
                turn.out.seal(ready.call);
            }
            // docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/durability.md, Marker
            if ready.request.kind == CallKind::Mutation
                && (self.calls.held_behind() || self.slot.unanswered(turn.store))
            {
                self.load(
                    turn,
                    ready.call,
                    ready.request,
                    ready.arrival,
                    (Until::Loaded(Met::Behind), ready.waiter),
                    ready.account,
                );
                continue;
            }
            match ready.waiter.take() {
                Some(parked) => self.continued(turn, ready, parked),
                None => self.run_call(turn, ready),
            }
            if self.notice(turn) && turn.life.carrying() {
                for rest in served.by_ref() {
                    self.carry_call(turn, rest.call, rest.request, rest.account);
                }
            }
        }
        // docs/spec/mutations/online.yaml, Barrier
        if !self.hosted.forwards() {
            self.calls.judged();
        }
        self.renamed(turn);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/sync/keys.yaml, Loaded
    pub(crate) fn waits(&self, turn: &Turn<'_>) -> bool {
        self.reaches() || matches!(self.sealer.status(turn.store), Ok(None))
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(crate) fn run_call(&mut self, turn: &mut Turn<'_>, ready: Ready) {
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
            return self.hosted_action(turn, call, request);
        }
        if request.kind == CallKind::Query {
            return self.first_answer(turn, call, request);
        }
        if request.kind == CallKind::Mutation
            && self
                .handlers
                .as_ref()
                .is_some_and(|handlers| handlers.hosted(&request.name))
        {
            return self.hosted_mutation(turn, call, request);
        }
        let mut advanced = self.start_call(
            turn,
            Runner::Call(call),
            &request,
            identity,
            partition,
            Pins::default(),
            None,
        );
        if request.kind == CallKind::Mutation && turn.life.is_open() {
            let mut settled = advanced
                .settled
                .iter_mut()
                .find(|settled| settled.runner == Runner::Call(call));
            let mut handed = Handed::Stays;
            if let Some(settled) = settled.as_mut() {
                self.crossed(turn, call, &request, &mut settled.ran);
                handed = self.hands(turn, call, &request, &mut settled.ran);
            }
            let verdict = settled
                .as_ref()
                .and_then(|settled| settled.ran.unready.as_ref())
                .filter(|_| self.waits(turn))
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
                turn.out.waited(call).is_some() && self.terminal().is_none() && !self.reaches();
            let waits = handed == Handed::Waits;
            if parks || waits || waited && ran.is_some_and(unheld) {
                if let Some(loading) = loading.filter(|_| parks) {
                    self.rouses(loading);
                }
                let until = until(&mut advanced, call, waits);
                advanced
                    .settled
                    .retain(|settled| settled.runner != Runner::Call(call));
                self.load(turn, call, request, arrival, (until, None), account);
                // docs/spec/storage/end.md, Failed
                if waits && matches!(turn.budget.slots.handed, Owed::Again { .. }) {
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
                if let Some(mut trace) = turn.out.traced() {
                    trace.forwarded(call, refusal);
                }
                advanced
                    .settled
                    .retain(|settled| settled.runner != Runner::Call(call));
                self.defer(turn, call, request, arrival, account);
            }
        }
        self.absorb(turn, advanced);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    pub(crate) fn load(
        &mut self,
        turn: &mut Turn<'_>,
        call: CallId,
        request: CallRequest,
        arrival: Arrival,
        until: (Until, Option<Parked>),
        account: Option<Account>,
    ) {
        // docs/spec/runtime/kernel.yaml, Gated
        let account = account.or_else(|| self.calls.standing_as(&request.stand));
        let made = account.as_ref().and_then(Account::record);
        if turn.out.waited(call).is_none()
            && !self.lay(
                turn,
                (call, account.as_ref()),
                &request,
                &|receipt| match &made {
                    Some(_) => storage::Outcome::Gated {
                        receipt,
                        account: made.clone(),
                    },
                    None => storage::Outcome::Parked(receipt),
                },
            )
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
    pub(crate) fn answer_waiters(&mut self, turn: &mut Turn<'_>, waiters: Vec<Parked>) {
        let failure = binding::Failure::from(turn.life.refused());
        for parked in waiters {
            let parked = parked.ended(failure.clone());
            self.handled(turn, |handlers, cx| {
                handlers.step(cx, Input::Refused(Box::new(parked)))
            });
        }
    }

    /// docs/spec/storage/outbox.md, Parked; docs/spec/runtime/kernel.yaml, Loaded, Gated
    pub(crate) fn lay(
        &mut self,
        turn: &mut Turn<'_>,
        (call, account): (CallId, Option<&Account>),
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
        self.lay_under(turn, (call, account), request, durable, &parked)
    }

    /// docs/spec/mutations/online.yaml, Crossed
    pub(crate) fn crossed(
        &mut self,
        turn: &mut Turn<'_>,
        call: CallId,
        request: &CallRequest,
        ran: &mut Ran,
    ) {
        if !turn.out.crossed(call)
            || !self
                .handlers
                .as_ref()
                .is_some_and(|handlers| handlers.seals(&request.name, &request.args))
        {
            return;
        }
        #[cfg(feature = "counters")]
        if ran.unvouched() && matches!(ran.done, Done::Threw(_)) {
            let durable = turn.out.durable_of(call).map(str::to_owned);
            self.counters.replaced.push((call, durable));
        }
        ran.crossed();
    }

    /// docs/spec/fields/sealed.yaml, Laid
    pub(crate) fn seal_stored(
        &mut self,
        turn: &mut Turn<'_>,
        (name, author): (&str, &Author),
        args: &mut Value,
        work: &mut dyn FnMut(&storage::Step<'_>, &Value) -> Result<(), storage::StorageError>,
    ) -> Result<(), binding::Failure> {
        let (handlers, sealer, entropy) =
            (self.handlers.as_ref(), &mut self.sealer, &mut self.sealing);
        let mut stored = Err(binding::Failure::from(StorageError::Ended));
        Broken::held(turn.own(
            Asked::Somebody,
            |slots| &mut slots.stored,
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
    pub(crate) fn lay_under(
        &mut self,
        turn: &mut Turn<'_>,
        (call, account): (CallId, Option<&Account>),
        request: &CallRequest,
        durable: String,
        parked: &storage::Outcome,
    ) -> bool {
        let Some(mut args) = self.objected(turn, call, request) else {
            return false;
        };
        let waited = storage::Waited {
            witness: turn.out.witness(call),
            landed: request.landed,
        };
        let author = self.calls.author(&request.stand, account);
        let sealing = (request.name.as_str(), &author);
        if let Err(failure) = self.seal_stored(turn, sealing, &mut args, &mut |step, args| {
            step.lifecycle()
                .outbox()
                .wait(&durable, (&request.name, args), (parked, waited))
        }) {
            self.settle(turn, call, CoreAnswer::Failed { failure });
            return false;
        }
        turn.out.give(
            durable.clone(),
            Given {
                account: account.cloned(),
                args: request.args.clone(),
                stand: request.stand.clone(),
            },
        );
        turn.out.laid(call, durable, args);
        true
    }

    /// docs/spec/runtime/kernel.yaml, Decided; docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/storage/end.md, Failed
    pub(crate) fn hands(
        &mut self,
        turn: &mut Turn<'_>,
        call: CallId,
        request: &CallRequest,
        ran: &mut Ran,
    ) -> Handed {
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
        let waited = turn.out.waited(call).is_some();
        let asked = if waited {
            Asked::Nobody
        } else {
            Asked::Somebody
        };
        let sealer = &mut self.sealer;
        let mut keyless = Ok(false);
        let read = turn.own(
            asked,
            |slots| &mut slots.handed,
            |step| {
                #[cfg(feature = "counters")]
                storage::owed("handed")?;
                keyless = handlers.keyless((step, sealer), &request.name, &args);
                Ok(())
            },
        );
        if let Err(error) = Broken::held(read) {
            if waited {
                return Handed::Waits;
            }
            ran.ends(Done::Unread(error.unwrap_or(StorageError::Ended)));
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

    /// docs/spec/runtime/kernel.yaml, Decided; docs/spec/mutations/online.yaml, Deployment, Offline, Unheld, Own
    pub(crate) fn decides(&self, request: &CallRequest, ran: &Ran) -> bool {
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
            && !ran.members()
            && !request.internal
            && request.job.is_none()
            && !crate::sealer::Sealer::marked(&request.args)
            && self
                .handlers
                .as_ref()
                .is_some_and(|handlers| handlers.replicated(&request.name))
    }

    /// docs/spec/runtime/kernel.yaml, Decided; docs/spec/mutations/online.yaml, Offline
    pub(crate) fn defer(
        &mut self,
        turn: &mut Turn<'_>,
        call: CallId,
        request: CallRequest,
        arrival: Arrival,
        account: Option<Account>,
    ) {
        let Some(args) = self.objected(turn, call, &request) else {
            return;
        };
        let Some((durable, _)) = self
            .handlers
            .as_mut()
            .and_then(|handlers| handlers.push(&request.name))
        else {
            return self.settle(turn, call, answer_of(Ran::unready().into_parts().done));
        };
        let receipt = request.replay.as_ref().map(crate::hosted::kept);
        let waited = turn.out.waited(call).map(str::to_owned);
        let witness = turn.out.witness(call);
        let stored = turn.stored(&mut |step| {
            let high = step
                .writes()
                .last()?
                .map_or_default(storage::CommitSeq::cast_signed);
            let forward = storage::Forward {
                replica: step.identity().own()?,
                receipt: receipt.clone(),
            };
            let forwarded = storage::Forwarded { barrier: high };
            step.lifecycle().outbox().forward(
                (&durable, waited.as_deref()),
                (&request.name, &args),
                &forward,
                (forwarded, witness),
            )?;
            Ok((high, forward.replica))
        });
        let (barrier, replica) = match stored {
            Ok(stored) => stored,
            Err(error) => return self.unstored(turn, call, error),
        };
        #[cfg(feature = "counters")]
        self.counters
            .handed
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
        self.bar(turn, call);
        turn.out.forward(call, durable);
        let replicated = self.replicated(&request);
        self.calls
            .defer(call, request, arrival, (account, replicated));
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    pub(crate) fn objected(
        &mut self,
        turn: &mut Turn<'_>,
        call: CallId,
        request: &CallRequest,
    ) -> Option<Value> {
        if let Ok(args @ Value::Object(_)) = Value::decode(&request.args) {
            return Some(args);
        }
        self.settle(turn, call, not_object());
        None
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned, Mapped
    pub(crate) fn hosted_action(
        &mut self,
        turn: &mut Turn<'_>,
        call: CallId,
        request: CallRequest,
    ) {
        match Value::decode(&request.args) {
            Ok(args @ Value::Object(_)) => {
                let provider = crate::provider_of(&request.stand);
                self.hosted.ask(call, request.name, args, provider);
            }
            _ => self.settle(turn, call, not_object()),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned, Mapped
    pub(crate) fn hosted_watch(&mut self, turn: &mut Turn<'_>, watch: u32, request: &CallRequest) {
        if let Ok(args @ Value::Object(_)) = Value::decode(&request.args) {
            self.hosted.watch(watch, request, args);
        } else {
            let at = self.watches.at();
            turn.out.publish(
                (turn.store, &mut turn.budget.broken, &mut self.sealer),
                watch,
                at,
                Some(not_object()),
            );
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned, Mapped; docs/spec/mutations/online.yaml, Barrier; docs/spec/runtime/tabs.yaml, Hosted
    pub(crate) fn hosted_mutation(
        &mut self,
        turn: &mut Turn<'_>,
        call: CallId,
        request: CallRequest,
    ) {
        let Some(args) = self.objected(turn, call, &request) else {
            return;
        };
        match turn.receipted(&request) {
            Ok(Some(answer)) => self.settle(turn, call, answer),
            Ok(None) => {
                let barrier = match turn.stored(&mut |step| step.writes().last()) {
                    Ok(last) => last.map_or_default(storage::CommitSeq::cast_signed),
                    Err(error) => return self.unstored(turn, call, error),
                };
                let provider = crate::provider_of(&request.stand);
                let receipt = request.replay.as_ref().map(crate::hosted::kept);
                let asked = crate::hosted::Asked::new(call, request.name, args, provider);
                self.hosted.mutate(asked.kept(receipt), barrier);
                self.bar(turn, call);
            }
            Err(error) => self.unstored(turn, call, error),
        }
    }

    /// docs/spec/errors/codes.yaml, Storage
    pub(crate) fn unstored(
        &mut self,
        turn: &mut Turn<'_>,
        call: CallId,
        error: storage::StorageError,
    ) {
        self.settle(
            turn,
            call,
            CoreAnswer::Failed {
                failure: binding::Failure::from(error),
            },
        );
    }
}

impl Turn<'_> {
    /// docs/spec/runtime/tabs.yaml, Receipt
    pub(crate) fn receipted(
        &mut self,
        request: &CallRequest,
    ) -> Result<Option<CoreAnswer>, storage::StorageError> {
        let Some(replay) = request.replay.as_ref().filter(|replay| replay.carried) else {
            return Ok(None);
        };
        let held = self.stored(&mut |store| {
            store
                .writes()
                .receipt()
                .read(&replay.owner, &replay.mutation_id)
        })?;
        Ok(held.map(|record| answer_of(crate::handlers::answered(record))))
    }
}
