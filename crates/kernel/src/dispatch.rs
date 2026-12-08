//! The core runs the application's functions (docs/spec/runtime/handlers.yaml, Owned): a call the
//! store stands where it needs is run to its end in the core's engine, its answer one effect; a
//! watch's query runs here and its answer goes to the host for its subscribers; a scheduled job
//! runs here too.

use binding::{
    CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, FetchReply, FetchRequest, Header,
    HostFailure, Stand,
};
use runtime::Kind;
use value::{Time, Value};

use crate::Core;
use crate::calls::{Calls, Ready};
use crate::client::Client;
use crate::fan::FIRST;
use crate::handlers::{
    Advanced, Call, Commit, Context, Done, Handlers, Options, Pins, Push, Ran, Reads, Wait,
    system_row,
};
use crate::outbox::On;
use crate::schedule::Outcome;
use crate::watches::Lens;

/// The id a scheduled job's run answers under: only one job runs at a time.
const JOB: u32 = u32::MAX;
/// The id a watch's run answers under.
const WATCH: u32 = u32::MAX - 1;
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
    push: Option<(String, Push)>,
    pins: Pins,
) -> Options {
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
        handed: request.landed.and_then(|landed| u64::try_from(landed).ok()),
    }
}

pub(crate) fn answer_of(done: Done) -> CoreAnswer {
    match done {
        Done::Returned(value) => CoreAnswer::Returned { value },
        Done::Threw(failure) => CoreAnswer::Threw { failure: *failure },
        Done::Failed(failure) => CoreAnswer::Failed { failure: *failure },
    }
}

/// A job's failure as convex-backend's `JsError` spells an uncaught one.
fn uncaught(done: &Done) -> String {
    match done {
        Done::Threw(failure) => match &failure.name {
            Some(name) => format!("Uncaught {name}: {}", failure.message),
            None => format!("Uncaught Error: {}", failure.message),
        },
        Done::Failed(failure) => format!("Uncaught Error: {}", failure.message),
        Done::Returned(_) => String::new(),
    }
}

impl Core {
    /// Runs every call the store stands where it needs.
    pub(crate) fn serve_calls(&mut self, now: Time) {
        if self.installing() {
            return;
        }
        self.notice();
        if !self.is_open() && self.carrying() {
            return self.carry_calls();
        }
        let refused = (!self.is_open()).then(|| crate::failed(&self.refused().into()));
        let mut served = self
            .calls
            .serve(refused.as_ref(), &mut self.outbox)
            .into_iter();
        while let Some(ready) = served.next() {
            if ready.request.kind == CallKind::Mutation && self.calls.loading() {
                self.calls.load(ready.call, ready.request, ready.arrival);
                continue;
            }
            self.run_call(now, ready);
            if self.notice() && self.carrying() {
                for rest in served.by_ref() {
                    self.carry_call(rest.call, rest.request);
                }
            }
        }
    }

    /// Whether a mutation refused on a field a held page disclosed that the device has not
    /// reached waits for it: only while the deployment is reachable, which loads it.
    fn waits(&self) -> bool {
        self.phase == crate::Phase::Open && self.reaches()
    }

    fn run_call(&mut self, now: Time, ready: Ready) {
        let Ready {
            call,
            request,
            identity,
            partition,
            arrival,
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
            call,
            &request,
            identity,
            partition,
            Pins::default(),
            None,
        );
        if request.kind == CallKind::Mutation && self.waits() {
            let ran = advanced
                .settled
                .iter()
                .find(|settled| settled.call == call)
                .map(|settled| &settled.ran);
            if ran.is_some_and(|ran| ran.loading) {
                advanced.settled.retain(|settled| settled.call != call);
                self.calls.load(call, request, arrival);
            } else if ran.is_some_and(|ran| self.decides(&request, ran)) {
                advanced.settled.retain(|settled| settled.call != call);
                self.defer(call, request, arrival);
            }
        }
        self.absorb(now, advanced);
    }

    /// Whether the deployment answers the application's call of a replicated mutation whose
    /// device run `ran` ended while the deployment is reachable: online its outcome is the
    /// deployment's run, and a run that threw leaves nothing to replay
    /// (docs/spec/mutations/online.yaml, Deployment). The handler's throw is an application's error,
    /// a `ConvexError` or Convex's refusal of an argument or write; any other code is the device's
    /// own refusal. A field the device holds only as a manifest, met by the handler or by the
    /// commit of a blind write, is the deployment's too: its run reads the field's value
    /// (docs/spec/fields/disclosure.yaml, Forwarded), as is a write of a held field whose chunks
    /// trail the row its run read (docs/spec/fields/base.yaml, Trailing) and a call naming a
    /// hosted row the store does not hold (docs/spec/mutations/online.yaml, Unheld). A call with a
    /// sealed argument never is:
    /// the request holds its plaintext (docs/spec/fields/sealed.yaml, Pending).
    fn decides(&self, request: &CallRequest, ran: &Ran) -> bool {
        const PENDING: Option<&str> = Some("EMBEDDED_PENDING");
        let deployment = ran.unheld
            || match &ran.done {
                Done::Threw(failure) => matches!(
                    failure.code.as_deref(),
                    None | Some("EMBEDDED_INVALID_ARGUMENT") | PENDING
                ),
                Done::Failed(failure) => failure.code.as_deref() == PENDING,
                Done::Returned(_) => false,
            };
        deployment
            && !ran.members
            && !request.internal
            && request.job.is_none()
            && self.handlers.as_ref().is_some_and(|handlers| {
                handlers.replicated(&request.name) && !handlers.seals(&request.name, &request.args)
            })
    }

    /// Hands the call `call` to the deployment, a barrier in the push queue: it is sent once the
    /// pushes queued before it settle, and the pushes queued after it wait for its answer. The
    /// mutations called after it run on the device as ever.
    fn defer(&mut self, call: u32, request: CallRequest, arrival: u64) {
        let Ok(args @ Value::Object(_)) = Value::decode(&request.args) else {
            return self.outbox.settle(call, not_object());
        };
        let barrier = match self.store.remote().envelope().span() {
            Ok((_, high)) => high,
            Err(error) => {
                return self.outbox.settle(
                    call,
                    CoreAnswer::Failed {
                        failure: binding::Failure::from(error),
                    },
                );
            }
        };
        self.hosted.defer(
            call,
            request.name.clone(),
            args,
            crate::provider_of(&request.stand),
            barrier,
            request.replay.as_ref().map(crate::hosted::kept),
        );
        self.bar(call);
        self.calls.defer(call, request, arrival);
    }

    /// Whether the store is being set up for the pack an install named: the calls and watches
    /// that came wait for the functions it installs, as a reopened store's do.
    fn installing(&self) -> bool {
        self.setup.as_ref().is_some_and(|setup| !setup.answered())
    }

    /// Answers the query call `call` (docs/spec/queries/watches.yaml, Call).
    fn first_answer(&mut self, call: u32, request: CallRequest) {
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

    /// Lets go of the core's own watches that answered their calls.
    #[inline(never)]
    pub(crate) fn release_firsts(&mut self) {
        for watch in self.outbox.answered() {
            self.watch(CoreInput::Unwatch { watch });
        }
    }

    /// An action of the deployment's: its arguments, a Convex object, wait to be sent on the
    /// session (`hosted.rs`).
    fn hosted_action(&mut self, call: u32, request: CallRequest) {
        match Value::decode(&request.args) {
            Ok(args @ Value::Object(_)) => {
                let provider = crate::provider_of(&request.stand);
                self.hosted.ask(call, request.name, args, provider);
            }
            _ => self.outbox.settle(call, not_object()),
        }
    }

    /// A watch of the deployment's query: its arguments, a Convex object, join the session's query
    /// set (`hosted.rs`).
    pub(crate) fn hosted_watch(&mut self, watch: u32, request: CallRequest) {
        if let Ok(args @ Value::Object(_)) = Value::decode(&request.args) {
            self.hosted.watch(watch, request, args);
        } else {
            let at = self.watches.at();
            self.outbox.publish(watch, at, Some(not_object()));
        }
    }

    /// A mutation of the deployment's: its arguments, a Convex object, wait for a session to carry
    /// them behind the pushes queued before it, as a deferred mutation's do (`hosted.rs`;
    /// docs/spec/mutations/online.yaml, Barrier). A replay of one its client's receipt holds is
    /// answered from it (docs/spec/runtime/tabs.yaml, Hosted).
    fn hosted_mutation(&mut self, call: u32, request: CallRequest) {
        let Ok(args @ Value::Object(_)) = Value::decode(&request.args) else {
            return self.outbox.settle(call, not_object());
        };
        let held = match request.replay.as_ref().filter(|replay| replay.carried) {
            Some(replay) => self.stored(&mut |store| {
                store
                    .mutation()
                    .receipt()
                    .read(&replay.owner, &replay.mutation_id)
            }),
            None => Ok(None),
        };
        match held {
            Ok(Some(record)) => self
                .outbox
                .settle(call, answer_of(crate::handlers::answered(record))),
            Ok(None) => {
                let barrier = match self.store.remote().envelope().span() {
                    Ok((_, high)) => high,
                    Err(error) => {
                        return self.outbox.settle(
                            call,
                            CoreAnswer::Failed {
                                failure: binding::Failure::from(error),
                            },
                        );
                    }
                };
                let provider = crate::provider_of(&request.stand);
                let receipt = request.replay.as_ref().map(crate::hosted::kept);
                self.hosted
                    .mutate(call, request.name, args, provider, receipt, barrier);
                self.bar(call);
            }
            Err(error) => self.outbox.settle(
                call,
                CoreAnswer::Failed {
                    failure: binding::Failure::from(error),
                },
            ),
        }
    }

    /// Starts `request` as call `call` in the engine; an answer that cannot run it is its own.
    #[expect(
        clippy::too_many_arguments,
        reason = "a call's request, the grant it runs under, and the arguments its watch decoded"
    )]
    fn start_call(
        &mut self,
        now: Time,
        call: u32,
        request: &CallRequest,
        identity: Option<Value>,
        partition: String,
        pins: Pins,
        given: Option<Value>,
    ) -> Advanced {
        let Some(handlers) = self.handlers.as_mut() else {
            return unready(call);
        };
        let token = self.session_token.clone().filter(|_| identity.is_some());
        let push = if request.kind == CallKind::Mutation && request.job.is_none() {
            handlers.push(&request.name)
        } else {
            None
        };
        if let (Some((mutation_id, _)), Some(provider), None) =
            (&push, crate::provider_of(&request.stand), &request.replay)
        {
            self.authoring.insert(call, (mutation_id.clone(), provider));
        }
        let options = options_of(request, identity, partition, token, push, pins);
        let mut cx = Context {
            store: &self.store,
            urls: &mut self.urls,
            now,
            standing: self.calls.partition(),
            sealer: &mut self.outbox.sealer,
            sealing: &mut self.sealing,
        };
        handlers.call(
            &mut cx,
            call,
            &Call {
                name: &request.name,
                kind: kind_of(request.kind),
                args: &request.args,
                options,
            },
            given,
        )
    }

    /// Takes what the engine settled and awaits: each call's answer, in order behind the watches
    /// its commit reached, and the effects the host performs.
    pub(crate) fn absorb(&mut self, now: Time, advanced: Advanced) {
        let Advanced {
            settled,
            waits,
            commits,
        } = advanced;
        for mut commit in commits {
            self.landed(&mut commit);
        }
        for wait in waits {
            self.wait(&wait);
        }
        for settled in settled {
            self.settled(now, settled.call, settled.ran);
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: the record `mutation` committed, and each room it wrote
    /// rows of frames it in this commit.
    fn framed(&mut self, mutation: &str, written: storage::Writes) {
        if !self.peers.rooms.framing() {
            return;
        }
        match self.store.remote().envelope().written(mutation, written) {
            Ok(Some((push, written))) => {
                let (store, sealer) = (&self.store, &self.outbox.sealer);
                let replica = match store.replica().writer_of(push.commit_seq) {
                    Ok(replica) => replica,
                    Err(error) => {
                        self.failure.get_or_insert_with(|| error.into());
                        return;
                    }
                };
                let framed = self.peers.rooms.committed(
                    store,
                    (&push, &written),
                    replica,
                    &|audience, table, row, value| sealer.ours(store, audience, table, row, value),
                );
                if let Err(error) = framed {
                    self.failure.get_or_insert_with(|| error.into());
                }
            }
            Ok(None) => {}
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
            }
        }
    }

    fn landed(&mut self, commit: &mut Commit) -> u64 {
        self.outbox.sealer.committed(
            &self.store,
            commit.pushed.as_deref(),
            &commit.change.rows,
            &commit.removed,
            &commit.moved,
        );
        if let Some(mutation) = commit.pushed.as_deref() {
            self.framed(mutation, commit.written.take().unwrap_or_default());
        }
        if commit.scheduled {
            self.schedule.stale();
        }
        self.replication.owe();
        self.watches.commit(&commit.change, &mut self.outbox)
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

    fn settled(&mut self, now: Time, call: u32, mut ran: Ran) {
        if call == JOB {
            if let Some(commit) = ran.commit.as_mut() {
                self.landed(commit);
            }
            self.job_ended(now, &ran);
            return;
        }
        let Ran { done, commit, .. } = ran;
        if let Some((mutation, provider)) = self.authoring.remove(&call)
            && commit.is_some()
        {
            self.authors.insert(mutation, provider);
        }
        let answer = answer_of(done);
        match commit {
            Some(mut commit) => {
                let at = self.landed(&mut commit);
                self.outbox
                    .settle_at(call, answer, at, On::Device(commit.pushed));
                #[cfg(feature = "counters")]
                self.committed();
            }
            None => self.outbox.settle(call, answer),
        }
    }

    /// The host's answer to a fetch an action awaits.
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
        let Some(handlers) = self.handlers.as_mut() else {
            return;
        };
        let mut cx = Context {
            store: &self.store,
            urls: &mut self.urls,
            now,
            standing: self.calls.partition(),
            sealer: &mut self.outbox.sealer,
            sealing: &mut self.sealing,
        };
        let advanced = handlers.complete(&mut cx, run, effect, &answer);
        self.absorb(now, advanced);
    }

    /// Wakes the actions whose time has come.
    pub(crate) fn wake_actions(&mut self, now: Time) {
        let Some(handlers) = self.handlers.as_mut() else {
            return;
        };
        let mut cx = Context {
            store: &self.store,
            urls: &mut self.urls,
            now,
            standing: self.calls.partition(),
            sealer: &mut self.outbox.sealer,
            sealing: &mut self.sealing,
        };
        let advanced = handlers.wake_due(&mut cx);
        self.absorb(now, advanced);
    }

    /// Runs the watches' queries that owe a run, and publishes what each answers.
    pub(crate) fn run_watches(&mut self, now: Time) {
        // An ended instance answers no watch: the reopened one runs them all.
        self.notice();
        if self.installing() || self.reopening {
            return;
        }
        self.route();
        while let Some(due) = self.watches.next() {
            let outcome = if self.calls.serves(&due.request.stand) {
                let identity = self.calls.identity();
                let partition = self.calls.partition().to_owned();
                let mut advanced = self.start_call(
                    now,
                    WATCH,
                    &due.request,
                    identity,
                    partition,
                    due.pins,
                    due.args,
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
            let lens = lens(self.handlers.as_ref(), &self.calls, self.client.active());
            self.watches
                .ran(due.watch, due.run, outcome, &lens, &mut self.outbox);
        }
    }

    /// Deletes the finished jobs whose retention ended.
    pub(crate) fn expire_jobs(&mut self, now: Time) {
        if self.handlers.is_none() {
            return;
        }
        if let Err(error) = self.schedule.expire(now, &self.store, &self.calls) {
            self.failure.get_or_insert_with(|| error.into());
        }
        self.jobs_written();
    }

    /// Tells the watches the scheduler wrote jobs: the same table change a commit of a job makes.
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
            self.watches.commit(&change, &mut self.outbox);
        }
    }

    /// Leases the next scheduled job due and runs it.
    pub(crate) fn run_job(&mut self, now: Time) {
        if self.handlers.is_none() || !self.is_open() {
            return;
        }
        let leased = match self.schedule.serve(now, &self.store, &self.calls) {
            Ok(leased) => leased,
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
                return;
            }
        };
        self.jobs_written();
        let Some((job, partition)) = leased else {
            return;
        };
        let kind = job.kind;
        let job_id = job.job_id.clone();
        let request = CallRequest {
            kind: match kind {
                storage::ScheduledFunctionKind::Mutation => CallKind::Mutation,
                storage::ScheduledFunctionKind::Action => CallKind::Action,
            },
            name: job.name.clone(),
            args: job.args.encode(),
            stand: Stand::Any,
            internal: true,
            replay: None,
            job: Some(job_id.clone()),
            landed: None,
        };
        let identity = self.calls.identity();
        self.running_job = Some((job_id, kind));
        let advanced = self.start_call(
            now,
            JOB,
            &request,
            identity,
            partition,
            Pins::default(),
            None,
        );
        self.absorb(now, advanced);
    }

    fn job_ended(&mut self, now: Time, ran: &Ran) {
        let Some(job) = self.running_job.take() else {
            return;
        };
        let outcome = match (&ran.done, job.1) {
            (Done::Returned(_), storage::ScheduledFunctionKind::Mutation) => Outcome::Committed,
            (Done::Returned(_), storage::ScheduledFunctionKind::Action) => Outcome::Completed,
            (done, _) => Outcome::Failed(uncaught(done)),
        };
        if let Err(error) = self
            .schedule
            .finished(now, &self.store, &self.calls, &job.0, outcome)
        {
            self.failure.get_or_insert_with(|| error.into());
        }
        self.jobs_written();
    }
}

/// What the watches read an answer with.
pub(crate) fn lens<'a>(
    handlers: Option<&'a Handlers>,
    calls: &'a Calls,
    client: Option<&'a Client>,
) -> Lens<'a> {
    Lens {
        registry: handlers.map(Handlers::registry),
        partition: calls.partition(),
        hashes: handlers.map_or(("", ""), Handlers::hashes),
        client,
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

fn unready(call: u32) -> Advanced {
    let mut advanced = Advanced::default();
    advanced.settled.push(crate::handlers::Settled {
        call,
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
