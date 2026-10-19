//! The core runs the application's functions (`docs/laws/engine.md`): a call the store stands
//! where it needs is run to its end in the core's engine, its answer one effect; a watch's query
//! runs here and its answer goes to the host for its subscribers; a scheduled job runs here too.

use binding::{
    CallKind, CallRequest, CoreAnswer, CoreEffect, FetchReply, FetchRequest, Header, Pin,
    Pins as WirePins, ReadReport, ReadSet, Stand,
};
use script::Kind;
use value::{Time, Value};

use crate::calls::Ready;
use crate::handlers::{Advanced, Call, Context, Done, Options, Pins, Push, Ran, Reads, Wait};
use crate::schedule::Outcome;
use crate::Core;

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

fn pins_of(pins: Option<&WirePins>) -> Pins {
    let mut out = Pins::default();
    if let Some(pins) = pins {
        for Pin { key, end } in &pins.ends {
            out.ends.insert(key.clone(), end.clone());
        }
        for Pin { key, end } in &pins.starts {
            out.starts.insert(key.clone(), end.clone());
        }
    }
    out
}

fn options_of(
    request: &CallRequest,
    identity: Option<Value>,
    partition: String,
    token: Option<String>,
    hashes: (&str, &str),
) -> Options {
    Options {
        internal: request.internal,
        replay: request
            .replay
            .as_ref()
            .map(|replay| (replay.mutation_id.clone(), replay.owner.clone())),
        push: request.push.as_ref().map(|push| {
            (
                push.mutation_id.clone(),
                Push {
                    function: push.function.clone(),
                    seed: push.seed.clone(),
                    schema_hash: hashes.0.to_owned(),
                    module_graph_hash: hashes.1.to_owned(),
                },
            )
        }),
        job: request.job.clone(),
        pins: pins_of(request.pins.as_ref()),
        token,
        partition,
        identity,
    }
}

fn answer_of(done: Done) -> CoreAnswer {
    match done {
        Done::Returned(value) => CoreAnswer::Returned { value },
        Done::Threw(failure) => CoreAnswer::Threw { failure },
        Done::Rejected {
            mutation_id,
            error,
            data,
        } => CoreAnswer::Rejected {
            mutation_id,
            error,
            data,
        },
        Done::Failed(message) => CoreAnswer::Failed { message },
    }
}

fn report_of(reads: Reads) -> ReadReport {
    ReadReport {
        set: reads.set,
        pages: reads
            .pages
            .into_iter()
            .map(|page| binding::PagedRead {
                key: page.key,
                continue_cursor: page.continue_cursor,
                is_done: page.is_done,
                pinned: page.pinned,
                fields: page.fields,
                scope: page.scope,
            })
            .collect(),
        anchors: reads.anchors,
        waiting: reads.waiting,
        foreign: reads.foreign,
        misses: reads.misses,
    }
}

fn empty_report() -> ReadReport {
    ReadReport {
        set: ReadSet {
            whole: Vec::new(),
            docs: Vec::new(),
            disclosed: Vec::new(),
            points: Vec::new(),
            windows: Vec::new(),
        },
        pages: Vec::new(),
        anchors: Vec::new(),
        waiting: false,
        foreign: false,
        misses: Vec::new(),
    }
}

/// A job's failure as convex-backend's `JsError` spells an uncaught one.
fn uncaught(done: &Done) -> String {
    match done {
        Done::Threw(failure) => {
            let parsed: serde_json::Value =
                serde_json::from_str(failure).unwrap_or(serde_json::Value::Null);
            let text = |name: &str| parsed.get(name).and_then(serde_json::Value::as_str);
            match (text("name"), text("message")) {
                (Some(name), Some(message)) => format!("Uncaught {name}: {message}"),
                _ => format!("Uncaught {failure}"),
            }
        }
        Done::Failed(message) => format!("Uncaught Error: {message}"),
        Done::Rejected { mutation_id, .. } => {
            format!("Uncaught Error: mutation {mutation_id} was settled without being applied")
        }
        Done::Returned(_) => String::new(),
    }
}

impl Core {
    /// Runs every call the store stands where it needs.
    pub(crate) fn serve_calls(&mut self, now: Time) {
        let open = self.is_open();
        for ready in self.calls.serve(open, &mut self.outbox) {
            self.run_call(now, ready);
        }
    }

    fn run_call(&mut self, now: Time, ready: Ready) {
        let Ready {
            call,
            request,
            identity,
            partition,
        } = ready;
        let advanced = self.start_call(now, call, &request, identity, partition);
        self.absorb(now, advanced);
    }

    /// Starts `request` as call `call` in the engine; an answer that cannot run it is its own.
    fn start_call(
        &mut self,
        now: Time,
        call: u32,
        request: &CallRequest,
        identity: Option<Value>,
        partition: String,
    ) -> Advanced {
        let Some(handlers) = self.handlers.as_mut() else {
            return unready(call);
        };
        let token = self.session_token.clone().filter(|_| identity.is_some());
        let options = options_of(request, identity, partition, token, handlers.hashes());
        let mut cx = Context {
            store: &self.store,
            urls: &mut self.urls,
            now,
            standing: self.calls.partition(),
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
        for commit in commits {
            if commit.scheduled {
                self.schedule.stale();
            }
            self.watches.commit(&commit.change, &mut self.outbox);
        }
        for wait in waits {
            self.wait(&wait);
        }
        for settled in settled {
            self.settled(now, settled.call, settled.ran);
        }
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

    fn settled(&mut self, now: Time, call: u32, ran: Ran) {
        if call == JOB {
            self.job_ended(now, &ran);
            return;
        }
        let Ran { done, commit, .. } = ran;
        let answer = answer_of(done);
        match commit {
            Some(commit) => {
                if commit.scheduled {
                    self.schedule.stale();
                }
                let at = self.watches.commit(&commit.change, &mut self.outbox);
                self.outbox.settle_at(call, answer, at);
            }
            None => self.outbox.settle(call, answer),
        }
    }

    /// The host's answer to a fetch an action awaits.
    pub(crate) fn fetched(
        &mut self,
        now: Time,
        op: u32,
        reply: Option<FetchReply>,
        failure: Option<String>,
    ) {
        let Some((run, effect)) = self.awaiting.remove(&op) else {
            return;
        };
        let answer = match (reply, failure) {
            (Some(reply), None) => Ok(fetch_reply(reply)),
            (_, failure) => Err(failure.unwrap_or_else(|| "fetch failed".to_owned()).into()),
        };
        let Some(handlers) = self.handlers.as_mut() else {
            return;
        };
        let mut cx = Context {
            store: &self.store,
            urls: &mut self.urls,
            now,
            standing: self.calls.partition(),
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
        };
        let advanced = handlers.wake_due(&mut cx);
        self.absorb(now, advanced);
    }

    /// Runs the watches' queries that owe a run, and hands each answer to the host.
    pub(crate) fn run_watches(&mut self, now: Time) {
        for due in self.watches.due() {
            let (answer, reads) = if self.calls.serves(&due.request.stand) {
                let identity = self.calls.identity();
                let partition = self.calls.partition().to_owned();
                let mut advanced = self.start_call(now, WATCH, &due.request, identity, partition);
                match advanced.settled.pop() {
                    Some(settled) => {
                        let Ran {
                            done,
                            reads,
                            commit,
                        } = settled.ran;
                        debug_assert!(commit.is_none());
                        let reads = reads.map_or_else(empty_report, report_of);
                        (answer_of(done), reads)
                    }
                    None => (CoreAnswer::Left, empty_report()),
                }
            } else {
                (CoreAnswer::Left, empty_report())
            };
            self.watches.read(due.watch, due.run, reads.set.clone());
            self.outbox.effect(&CoreEffect::Evaluated {
                watch: due.watch,
                run: due.run,
                answer,
                reads,
            });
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
            push: None,
            job: Some(job_id.clone()),
            pins: None,
        };
        let identity = self.calls.identity();
        self.running_job = Some((job_id, kind));
        let advanced = self.start_call(now, JOB, &request, identity, partition);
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
