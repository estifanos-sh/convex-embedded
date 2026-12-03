//! The deployment's own queries and mutations the application calls, on the session's socket as
//! Convex's client runs them (convex-js `browser/sync/client.ts`, `request_manager.ts`): a query
//! joins the session's query set and every transition that moves its result hands it on, the
//! results one transition moved together; a mutation goes in request order, is sent again on each
//! new connection while unanswered, and is answered only once the device reads the timestamp it
//! committed at (docs/spec/sync/hosted.yaml, Resolved), so the queries it changed answer first.
//! The session is the core's one, so a mutation a driver ended before its answer goes again on the
//! next under the same request id, and the deployment runs it once (convex-backend
//! `crates/model/src/session_requests`). A forward is the one mutation a close naming a limit is
//! laid on rather than sent again (docs/spec/sync/push.yaml, Forward).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::sync::{
    ConvexError, FunctionResult, QueryId, SessionRequestSeqNumber, SubscriberId, SyncClient,
    Timestamp, UdfPath,
};
use crate::{ConvexArgs, RemoteResult};

use super::ops::Waiter;
use super::session::Session;
use super::{ActionEnd, Answered, Effect};

/// The host's queries and its mutations waiting for the transition that reads them back.
#[derive(Default)]
pub(crate) struct Hosted {
    /// Each query the host subscribed, by the id it named it with, and the stamp of the result
    /// last handed on for it.
    queries: BTreeMap<u64, (SubscriberId, Option<u64>)>,
    /// The host's queries by the query on the wire they share.
    wired: BTreeMap<QueryId, BTreeSet<u64>>,
    /// The newest result stamp handed on.
    stamp: u64,
    /// Mutations the deployment committed, with their answers, until the device reads their
    /// timestamps: Convex's `Completed` requests.
    landing: Vec<(u64, Timestamp, FunctionResult)>,
    /// The calls sent as forwards, until answered (docs/spec/sync/push.yaml, Forward).
    forwards: BTreeSet<u64>,
}

impl Hosted {
    /// Adds the host's query `query` to the query set; a result the set already holds for it is
    /// handed on at once.
    pub(crate) fn subscribe(
        &mut self,
        session: &mut Session,
        query: u64,
        path: &str,
        args: ConvexArgs,
    ) -> RemoteResult<()> {
        self.unsubscribe(session, query);
        let path = match path.parse::<UdfPath>() {
            Ok(path) => path,
            Err(error) => {
                session.effects.push(Effect::Results(vec![(
                    query,
                    Arc::new(FunctionResult::ErrorMessage(error.to_string())),
                )]));
                return Ok(());
            }
        };
        let subscriber = session.base.subscribe(path, args);
        self.wired
            .entry(subscriber.query())
            .or_default()
            .insert(query);
        let results = session.base.latest_results();
        let stamp = results.stamp(&subscriber);
        if let Some(result) = results.shared(&subscriber) {
            session.effects.push(Effect::Results(vec![(query, result)]));
        }
        self.queries.insert(query, (subscriber, stamp));
        session.need()
    }

    pub(crate) fn unsubscribe(&mut self, session: &mut Session, query: u64) {
        let Some((subscriber, _)) = self.queries.remove(&query) else {
            return;
        };
        if let Some(sharing) = self.wired.get_mut(&subscriber.query()) {
            sharing.remove(&query);
            if sharing.is_empty() {
                self.wired.remove(&subscriber.query());
            }
        }
        session.base.unsubscribe(subscriber);
    }

    /// The host's queries sharing the wire query `query`.
    pub(crate) fn sharing(&self, query: QueryId) -> Vec<u64> {
        self.wired
            .get(&query)
            .map_or_else(Vec::new, |queries| queries.iter().copied().collect())
    }

    /// Sends the host's mutation `call` in request order: under `request` when an earlier driver
    /// of the core's session numbered it, else numbered now, `receipt` kept as the first socket
    /// takes it (docs/spec/runtime/tabs.yaml, Hosted).
    pub(crate) fn mutation(
        session: &mut Session,
        call: u64,
        path: UdfPath,
        args: ConvexArgs,
        request: Option<SessionRequestSeqNumber>,
        receipt: Option<(String, String)>,
    ) -> RemoteResult<()> {
        let args = SyncClient::serialize(args);
        let at = session.clock.wall_ms();
        let request = if let Some(request) = request {
            session.base.resend(request, path, args, at);
            request
        } else {
            session.base.mutation(path, args, at)
        };
        if let Some(receipt) = receipt {
            session.untaken.insert(request, receipt);
        }
        session.base.claim(request);
        session.ops.mutation(request, Waiter::Mutation { call });
        session.need()
    }

    /// The host's mutation `call` goes as a forward.
    pub(crate) fn forwarded(&mut self, call: u64) {
        self.forwards.insert(call);
    }

    /// docs/spec/sync/push.yaml, Forward: a close naming one of Convex's limits laid on a forward,
    /// the first mutation the socket was handed still unanswered with no action unanswered beside
    /// it, refuses the forward `limitExceeded` rather than send it again: the run crosses the limit
    /// again on every socket. A close laid on any other call is left to its lane.
    pub(crate) fn lost(&mut self, session: &mut Session) {
        let Some((_, request)) = session.lost else {
            return;
        };
        let Some(Waiter::Mutation { call }) = session.ops.waiting(request) else {
            return;
        };
        if !self.forwards.remove(&call) {
            return;
        }
        let Some((limit, _)) = session.lost.take() else {
            return;
        };
        session.base.forget(request);
        session.ops.answered(request);
        session.effects.push(Effect::Answer {
            call,
            answer: Ok(Answered::Mutation(ActionEnd::Answered(exceeded(&limit)))),
        });
    }

    /// The deployment answered the mutation `call`: a failure at once, a commit once the device
    /// reads its timestamp (`land`).
    pub(crate) fn answered(
        &mut self,
        session: &mut Session,
        call: u64,
        result: FunctionResult,
        ts: Option<Timestamp>,
    ) {
        self.forwards.remove(&call);
        match ts {
            Some(ts) if matches!(result, FunctionResult::Value(_)) => {
                self.landing.push((call, ts, result));
            }
            _ => session.effects.push(Effect::Answer {
                call,
                answer: Ok(Answered::Mutation(ActionEnd::Answered(result))),
            }),
        }
    }

    /// Whether a mutation the deployment committed waits for the device to read its commit.
    pub(crate) const fn landing(&self) -> bool {
        !self.landing.is_empty()
    }

    /// Answers each mutation whose commit the device reads at `through`
    /// (docs/spec/sync/hosted.yaml, Resolved).
    pub(crate) fn land(&mut self, session: &mut Session, through: Timestamp) {
        let landing = std::mem::take(&mut self.landing);
        for (call, ts, result) in landing {
            if ts <= through {
                session.effects.push(Effect::Answer {
                    call,
                    answer: Ok(Answered::Mutation(ActionEnd::Answered(result))),
                });
            } else {
                self.landing.push((call, ts, result));
            }
        }
    }

    /// A transition applied: every query of the host's whose result it moved is handed on, all
    /// together.
    pub(crate) fn transitioned(&mut self, session: &mut Session) {
        let results = session.base.latest_results();
        let mut moved = Vec::new();
        for wire in results.since(self.stamp) {
            let Some(queries) = self.wired.get(&wire) else {
                continue;
            };
            for query in queries {
                let Some((subscriber, last)) = self.queries.get_mut(query) else {
                    continue;
                };
                let stamp = results.stamp(subscriber);
                if stamp == *last {
                    continue;
                }
                if let Some(result) = results.shared(subscriber) {
                    *last = stamp;
                    moved.push((*query, result));
                }
            }
        }
        self.stamp = results.latest();
        if !moved.is_empty() {
            session.effects.push(Effect::Results(moved));
        }
    }

    /// The driver ends: a mutation committed is answered with its result, and one unanswered
    /// with its number, for the host to send again under it.
    pub(crate) fn ended(&mut self, session: &mut Session) {
        self.forwards.clear();
        for (call, _, result) in std::mem::take(&mut self.landing) {
            session.effects.push(Effect::Answer {
                call,
                answer: Ok(Answered::Mutation(ActionEnd::Answered(result))),
            });
        }
        for (request, call) in session.ops.hosted_mutations() {
            let sent = session.base.handed(request);
            session.effects.push(Effect::Answer {
                call,
                answer: Ok(Answered::Unanswered { request, sent }),
            });
        }
    }
}

/// The refusal of a forward whose socket closed naming `limit`, as the deployment refuses a run that
/// crosses one: `EMBEDDED_INADMISSIBLE` `limitExceeded` (docs/spec/errors/codes.yaml).
#[cold]
#[optimize(size)]
#[inline(never)]
fn exceeded(limit: &str) -> FunctionResult {
    let message =
        format!("{limit}: the deployment closed the socket as the call crossed a Convex limit");
    let mut data = value::Object::new();
    data.insert(
        "code",
        value::Value::String("EMBEDDED_INADMISSIBLE".to_owned()),
    );
    data.insert("refusal", value::Value::String("limitExceeded".to_owned()));
    data.insert("message", value::Value::String(message.clone()));
    FunctionResult::ConvexError(ConvexError {
        message,
        data: value::Value::Object(data),
    })
}
