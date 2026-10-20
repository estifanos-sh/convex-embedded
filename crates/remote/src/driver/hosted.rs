//! The deployment's own queries and mutations the application calls, on the session's socket as
//! Convex's client runs them (convex-js `browser/sync/client.ts`, `request_manager.ts`): a query
//! joins the session's query set and every transition that moves its result hands it on, the
//! results one transition moved together; a mutation goes in request order, is sent again on each
//! new connection while unanswered, and is answered only once a transition reaches the timestamp
//! it committed at, so the queries it changed answer first. The session is the store's one, so a
//! mutation a driver ended before its answer goes again on the next under the same request id,
//! and the deployment runs it once (convex-backend `crates/model/src/session_requests`).

use std::collections::{BTreeMap, BTreeSet};

use crate::sync::{
    FunctionResult, QueryId, SessionRequestSeqNumber, SubscriberId, SyncClient, Timestamp, UdfPath,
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
    /// Mutations the deployment committed, with their answers, until a transition reaches their
    /// timestamps: Convex's `Completed` requests.
    landing: Vec<(u64, Timestamp, FunctionResult)>,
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
                    FunctionResult::ErrorMessage(error.to_string()),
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
        if let Some(result) = results.get(&subscriber) {
            session
                .effects
                .push(Effect::Results(vec![(query, result.clone())]));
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

    /// Sends the host's mutation `call` in request order: under `request` when an earlier driver
    /// of the store's session numbered it, else numbered now, its number kept as `receipt`'s
    /// before any socket takes it.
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
            let request = session.base.mutation(path, args, at);
            if let Some((mutation, owner)) = receipt {
                // Numbered in the store first: a receipt never names a request id a later driver
                // could number again.
                session.number()?;
                session.store.write(|store| {
                    Ok(store
                        .mutation()
                        .receipt()
                        .send(&owner, &mutation, request)?)
                })?;
            }
            request
        };
        session.ops.mutation(request, Waiter::Mutation { call });
        session.need()
    }

    /// The deployment answered the mutation `call`: a failure at once, a commit once a transition
    /// reaches its timestamp.
    pub(crate) fn answered(
        &mut self,
        session: &mut Session,
        call: u64,
        result: FunctionResult,
        ts: Option<Timestamp>,
    ) {
        match ts {
            Some(ts)
                if matches!(result, FunctionResult::Value(_)) && session.base.version().ts < ts =>
            {
                self.landing.push((call, ts, result));
            }
            _ => session.effects.push(Effect::Answer {
                call,
                answer: Ok(Answered::Mutation(ActionEnd::Answered(result))),
            }),
        }
    }

    /// A transition applied: every query of the host's whose result it moved is handed on, all
    /// together, then each mutation whose commit it reached is answered.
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
                if let Some(result) = results.get(subscriber) {
                    *last = stamp;
                    moved.push((*query, result.clone()));
                }
            }
        }
        self.stamp = results.latest();
        if !moved.is_empty() {
            session.effects.push(Effect::Results(moved));
        }
        let reached = session.base.version().ts;
        let landing = std::mem::take(&mut self.landing);
        for (call, ts, result) in landing {
            if ts <= reached {
                session.effects.push(Effect::Answer {
                    call,
                    answer: Ok(Answered::Mutation(ActionEnd::Answered(result))),
                });
            } else {
                self.landing.push((call, ts, result));
            }
        }
    }

    /// The driver ends: a mutation committed is answered with its result, and one unanswered
    /// with its number, for the host to send again under it.
    pub(crate) fn ended(&mut self, session: &mut Session) {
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
