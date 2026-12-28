//! docs/spec/runtime/kernel.yaml, Dispatched, Awaited, Recorded; docs/spec/runtime/handlers.yaml, Owned

use std::collections::BTreeMap;

use binding::{
    CallKind, CallRequest, CoreAnswer, CoreEffect, FetchReply, FetchRequest, FetchResult, Header,
    Stand,
};
use value::Value;

use crate::calls::{Account, Arrival, CallId, Parks, Ready, Until};
use crate::client::ClientState;
use crate::handlers::{
    Advanced, Call, Caller, Context, Done, Handlers, Input, Mutation, Parked, Parts, Pins, Pushed,
    Ran, Request, Rerun, Runner, Sent, Unready, Wait,
};
use crate::land::Tail;
use crate::open::Open;
use crate::reconcile::Unsettled;
use crate::turn::Turn;

/// docs/spec/runtime/kernel.yaml, Awaited
#[derive(Default)]
pub(crate) struct Fetches {
    pub(crate) awaiting: BTreeMap<u32, (u64, u64)>,
    pub(crate) next: u32,
    /// docs/spec/runtime/kernel.yaml, Awaited
    runs: u64,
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
pub(crate) fn until(advanced: &mut Advanced, call: CallId, store: bool) -> Until {
    let settled =
        (advanced.settled.iter_mut()).find(|settled| settled.runner == Runner::Call(call));
    settled
        .and_then(|settled| settled.ran.unready.take())
        .map_or(if store { Until::Store } else { Until::Unheld }, Until::Met)
}

/// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
pub(crate) fn unheld(ran: &Ran) -> bool {
    ran.unready.is_some()
        || matches!(&ran.done, Done::Threw(failure) | Done::Failed(failure)
            if failure.code.as_deref() == Some("EMBEDDED_UNHELD"))
}

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
type Laid = (CallId, CallRequest, Arrival, Option<Account>);

impl Open {
    /// docs/spec/runtime/kernel.yaml, Dispatched
    #[expect(
        clippy::too_many_arguments,
        reason = "docs/spec/runtime/kernel.yaml, Dispatched"
    )]
    pub(crate) fn start_call(
        &mut self,
        turn: &mut Turn<'_>,
        runner: Runner,
        request: &CallRequest,
        identity: Option<Value>,
        partition: String,
        pins: Pins,
        given: Option<Value>,
    ) -> Advanced {
        let Some(handlers) = self.handlers.as_mut() else {
            return unready(runner);
        };
        let token = (self.replication.session_token.clone()).filter(|_| identity.is_some());
        let push = if request.kind == CallKind::Mutation && request.job.is_none() {
            handlers.push(&request.name).map(|(minted, push)| {
                match runner.call().and_then(|call| turn.out.waited(call)) {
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
            self.replication
                .authoring
                .insert(call, (mutation_id.id().to_owned(), provider));
        }
        let laid = runner.call().is_some_and(|call| turn.out.reparked(call));
        let crossed = runner.call().is_some_and(|call| turn.out.crossed(call));
        // docs/spec/fields/base.yaml, Restart; docs/spec/storage/outbox.md, Crossed
        let handed = match request.landed.and_then(|landed| u64::try_from(landed).ok()) {
            _ if crossed => storage::Handed::Lost,
            Some(at) => storage::Handed::At(at),
            None => storage::Handed::Unnamed,
        };
        // docs/spec/runtime/meta.yaml, Internal
        let (internal, laid, replay) = match (&request.job, runner) {
            (Some(_), _) => (true, false, None),
            (None, Runner::Watch) => (false, false, None),
            (None, Runner::Call(_) | Runner::Job) => {
                (request.internal, laid, request.replay.clone())
            }
        };
        let (asked, job) = match request.kind {
            CallKind::Query => (Call::Query(pins), None),
            CallKind::Mutation => {
                let sent = Sent {
                    call: replay,
                    handed,
                    push,
                };
                let mutation = Box::new(Mutation::new(sent));
                (Call::Mutation(mutation), request.job.clone())
            }
            CallKind::Action => (Call::Action, request.job.clone()),
        };
        let caller = Caller {
            identity,
            token,
            partition,
        };
        self.lent(turn, |handlers, cx| {
            handlers.step(
                cx,
                Input::Call {
                    runner,
                    request: Request {
                        name: &request.name,
                        args: &request.args,
                        caller,
                        internal,
                        laid,
                        job,
                        call: asked,
                    },
                    given,
                },
            )
        })
        .unwrap_or_else(|| unready(runner))
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(crate) fn absorb(&mut self, turn: &mut Turn<'_>, advanced: Advanced) {
        let Advanced {
            settled,
            waits,
            parked,
            commits,
        } = advanced;
        for commit in commits {
            self.calls.landings.push_back(Tail::new(commit, None));
        }
        for wait in waits {
            self.wait(turn, &wait);
        }
        for settled in settled {
            self.settled(turn, settled.runner, settled.ran);
        }
        self.land(turn);
        for parked in parked {
            self.park(turn, parked, None);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/storage/end.md, Sync
    pub(crate) fn settled(&mut self, turn: &mut Turn<'_>, runner: Runner, ran: Ran) {
        let Parts {
            done,
            commit,
            opened,
            ..
        } = ran.into_parts();
        let commit = commit.map(|commit| *commit);
        let call = match runner {
            Runner::Call(call) => call,
            Runner::Job => {
                if let Some(commit) = commit {
                    self.calls.landings.push_back(Tail::new(commit, None));
                }
                return self.job_ended(turn, done, opened);
            }
            // docs/spec/runtime/kernel.yaml, Watched
            Runner::Watch => return,
        };
        if opened {
            turn.out.seal(call);
        }
        // docs/spec/storage/end.md, Sync
        if let Done::Unsettled(value, pushed) = done {
            self.replication.authoring.remove(&call);
            return self.unsettle(turn, Unsettled::Run(call, value, pushed));
        }
        if let Some((mutation, provider)) = self.replication.authoring.remove(&call)
            && commit.is_some()
        {
            self.replication.authors.insert(mutation, provider);
        }
        let answer = answer_of(done);
        // docs/spec/storage/outbox.md, Parked
        if commit.is_some() || matches!(answer, CoreAnswer::Returned { .. }) {
            turn.out.replaced(call);
        }
        match commit {
            Some(commit) => self
                .calls
                .landings
                .push_back(Tail::new(commit, Some((call, answer)))),
            None => self.settle(turn, call, answer),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited, Loaded; docs/spec/storage/outbox.md, Parked
    pub(crate) fn park(&mut self, turn: &mut Turn<'_>, parked: Parked, ticket: Option<Laid>) {
        let verdict = if turn.life.is_open() && self.waits(turn) {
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
                    self.settle(turn, call, parked.refused());
                }
                return self.handled(turn, |handlers, cx| {
                    handlers.step(cx, Input::Refused(Box::new(parked)))
                });
            }
        };
        self.rouses(&parked.loading);
        let Some((call, request, arrival, account)) = ticket.or_else(|| self.laid(turn, &parked))
        else {
            return self.handled(turn, |handlers, cx| {
                handlers.step(cx, Input::Refused(Box::new(parked)))
            });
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
    pub(crate) fn rouses(&mut self, loading: &Unready) {
        match loading {
            Unready::Unmapped(_) => self.hosted.stir(),
            Unready::Unlanded | Unready::Unheld => {}
            Unready::Dormant { pages, .. } => {
                if let ClientState::Active(client) = &mut self.client {
                    client.command(remote::Command::Wake {
                        pages: pages.clone(),
                    });
                }
            }
        }
    }

    /// docs/spec/mutations/online.yaml, Woken, Roused
    pub(crate) fn woken(&mut self, turn: &mut Turn<'_>) {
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
        let read = turn
            .budget
            .broken
            .read(turn.store, &mut turn.budget.slots.woken, |step| {
                let docs = crate::handlers::ids::docs(rows.iter().copied(), &|table, id| {
                    step.ids().within(table, id)
                })?;
                step.pages().dormant(&docs, &|query| live.covers(query))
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
    pub(crate) fn laid(&mut self, turn: &mut Turn<'_>, parked: &Parked) -> Option<Laid> {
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
            turn,
            (call, None),
            &request,
            durable,
            &storage::Outcome::Parked(None),
        )
        .then(|| (call, request, self.calls.made(), None))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited, Installed
    pub(crate) fn repack(&mut self, turn: &mut Turn<'_>, next: Option<Handlers>) {
        if let Some((last, ended)) = self.handlers.take().map(Handlers::end) {
            self.fetches.runs = last;
            self.absorb(turn, ended);
        }
        self.handlers = next.map(|handlers| handlers.numbered(self.fetches.runs));
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    pub(crate) fn continued(&mut self, turn: &mut Turn<'_>, ready: Ready, parked: Parked) {
        // docs/spec/runtime/kernel.yaml, Loaded
        if self.handlers.is_none() {
            let until = Until::Parked(parked);
            let made = (ready.account, ready.replicated);
            return self
                .calls
                .load(ready.call, ready.request, ready.arrival, until, made);
        }
        match self.handled_with(turn, |handlers, cx| handlers.rerun(cx, parked)) {
            Some(Rerun::Parked(parked)) => {
                self.park(
                    turn,
                    *parked,
                    Some((ready.call, ready.request, ready.arrival, ready.account)),
                );
            }
            Some(Rerun::Answered(answer)) => self.settle(turn, ready.call, answer),
            Some(Rerun::Ended) | None => self.run_call(turn, ready),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn handled(
        &mut self,
        turn: &mut Turn<'_>,
        work: impl FnOnce(&mut Handlers, &mut Context<'_, storage::EmbeddedStore>) -> Advanced,
    ) {
        self.handled_with(turn, |handlers, cx| (work(handlers, cx), ()));
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn handled_with<T>(
        &mut self,
        turn: &mut Turn<'_>,
        work: impl FnOnce(&mut Handlers, &mut Context<'_, storage::EmbeddedStore>) -> (Advanced, T),
    ) -> Option<T> {
        let (advanced, worked) = self.lent(turn, work)?;
        self.absorb(turn, advanced);
        Some(worked)
    }

    /// docs/spec/runtime/kernel.yaml, Owned
    pub(crate) fn lent<T>(
        &mut self,
        turn: &mut Turn<'_>,
        work: impl FnOnce(&mut Handlers, &mut Context<'_, storage::EmbeddedStore>) -> T,
    ) -> Option<T> {
        let handlers = self.handlers.as_mut()?;
        let mut cx = Context {
            store: turn.store,
            urls: &mut self.files.urls,
            now: turn.now,
            standing: self.calls.partition(),
            sealer: &mut self.sealer,
            sealing: &mut self.sealing,
            rooms: &mut self.peers.rooms,
            live: match &self.client {
                ClientState::Active(client) => client.paged(),
                ClientState::Idle(_) => None,
            },
        };
        Some(work(handlers, &mut cx))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn wait(&mut self, turn: &mut Turn<'_>, wait: &Wait) {
        self.fetches.next = self.fetches.next.wrapping_add(1);
        let op = self.fetches.next;
        self.fetches.awaiting.insert(op, (wait.run, wait.effect));
        turn.out.effect(&CoreEffect::Fetch {
            op,
            request: fetch_request(&wait.request),
        });
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn fetched(&mut self, turn: &mut Turn<'_>, op: u32, result: FetchResult) {
        let Some((run, effect)) = self.fetches.awaiting.remove(&op) else {
            return;
        };
        let answer = match result {
            FetchResult::Replied { reply } => Ok(fetch_reply(reply)),
            FetchResult::Failed { failure } => {
                Err(Box::new(binding::Failure::plain(failure.message)).into())
            }
        };
        self.handled(turn, |handlers, cx| {
            handlers.step(
                cx,
                Input::Completed {
                    run,
                    effect,
                    answer,
                },
            )
        });
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn wake_actions(&mut self, turn: &mut Turn<'_>) {
        self.handled(turn, |handlers, cx| handlers.step(cx, Input::Woke));
    }
}
