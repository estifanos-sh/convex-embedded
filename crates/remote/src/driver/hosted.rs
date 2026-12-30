//! docs/spec/sync/hosted.yaml, Resolved; docs/spec/sync/push.yaml, Forward

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::sync::{
    ConvexError, FunctionResult, QueryId, SessionRequestSeqNumber, SubscriberId, SyncClient,
    Timestamp, UdfPath,
};
use crate::{ConvexArgs, RemoteError, RemoteResult};

use super::link::{Lost, Session};
use super::ops::Waiter;
use super::{ActionEnd, Answered, Output};

/// docs/spec/sync/remote.yaml, Called
#[derive(Default)]
pub(crate) struct Hosted {
    /// docs/spec/sync/remote.yaml, Called
    queries: BTreeMap<u64, (SubscriberId, Option<u64>)>,
    /// docs/spec/sync/remote.yaml, Called
    wired: BTreeMap<QueryId, BTreeSet<u64>>,
    /// docs/spec/sync/remote.yaml, Called
    stamp: u64,
    /// docs/spec/sync/remote.yaml, Called
    landing: Vec<(u64, Timestamp, FunctionResult)>,
    /// docs/spec/sync/push.yaml, Forward
    forwards: BTreeMap<u64, Forward>,
}

/// docs/spec/sync/push.yaml, Forward
enum Forward {
    Sent,
    /// docs/spec/patterns.yaml, Subject
    Unbound,
    /// docs/spec/sync/reset.md, Pushed
    Moved,
    /// docs/spec/sync/reset.md, Pushed, Foreign
    Unnamed,
}

impl Hosted {
    /// docs/spec/sync/remote.yaml, Called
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
                session.out.push(Output::Results(vec![(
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
            session.out.push(Output::Results(vec![(query, result)]));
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

    /// docs/spec/sync/remote.yaml, Called
    pub(crate) fn sharing(&self, query: QueryId) -> Vec<u64> {
        self.wired
            .get(&query)
            .map_or_else(Vec::new, |queries| queries.iter().copied().collect())
    }

    /// docs/spec/runtime/tabs.yaml, Hosted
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

    /// docs/spec/sync/remote.yaml, Called
    pub(crate) fn forwarded(&mut self, call: u64) {
        self.forwards.insert(call, Forward::Sent);
    }

    /// docs/spec/sync/reset.md, Pushed
    pub(crate) fn unnamed(&mut self, call: u64) {
        self.forwards.insert(call, Forward::Unnamed);
    }

    /// docs/spec/patterns.yaml, Subject
    pub(crate) fn rebind(&mut self, session: &mut Session) {
        self.again(session, |forward| matches!(forward, Forward::Unbound));
    }

    /// docs/spec/sync/reset.md, Pushed, Held
    pub(crate) fn stood(&mut self, session: &mut Session) {
        self.again(session, |forward| {
            matches!(forward, Forward::Moved | Forward::Unnamed)
        });
    }

    fn again(&mut self, session: &mut Session, freed: impl Fn(&Forward) -> bool) {
        self.forwards.retain(|call, forward| {
            let answer = match forward {
                _ if !freed(forward) => return true,
                Forward::Unnamed => Err(RemoteError::Closed),
                Forward::Sent | Forward::Unbound | Forward::Moved => Ok(Answered::Unbound),
            };
            session.out.push(Output::Answered {
                call: *call,
                answer,
            });
            false
        });
    }

    /// docs/spec/sync/push.yaml, Forward
    pub(crate) fn lost(&mut self, session: &mut Session) {
        let Some(Lost { request, .. }) = session.lost else {
            return;
        };
        let Some(Waiter::Mutation { call }) = session.ops.waiting(request) else {
            return;
        };
        if self.forwards.remove(&call).is_none() {
            return;
        }
        let Some(Lost { limit, .. }) = session.lost.take() else {
            return;
        };
        session.base.forget(request);
        session.ops.answered(request);
        session.out.push(Output::Answered {
            call,
            answer: Ok(Answered::Mutation(ActionEnd::Answered(exceeded(&limit)))),
        });
    }

    /// docs/spec/sync/remote.yaml, Called
    pub(crate) fn answered(
        &mut self,
        session: &mut Session,
        call: u64,
        result: FunctionResult,
        ts: Option<Timestamp>,
    ) {
        if self.forwards.remove(&call).is_some() {
            if told(&result, "unbound") {
                self.forwards.insert(call, Forward::Unbound);
                return;
            }
            if told(&result, "moved") {
                session.base.moved();
                self.forwards.insert(call, Forward::Moved);
                return;
            }
        }
        match ts {
            Some(ts) if matches!(result, FunctionResult::Value(_)) => {
                self.landing.push((call, ts, result));
            }
            _ => session.out.push(Output::Answered {
                call,
                answer: Ok(Answered::Mutation(ActionEnd::Answered(result))),
            }),
        }
    }

    /// docs/spec/sync/remote.yaml, Called
    pub(crate) const fn landing(&self) -> bool {
        !self.landing.is_empty()
    }

    /// docs/spec/sync/hosted.yaml, Resolved
    pub(crate) fn land(&mut self, session: &mut Session, through: Timestamp) {
        let landing = std::mem::take(&mut self.landing);
        for (call, ts, result) in landing {
            if ts <= through {
                session.out.push(Output::Answered {
                    call,
                    answer: Ok(Answered::Mutation(ActionEnd::Answered(result))),
                });
            } else {
                self.landing.push((call, ts, result));
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Called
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
            session.out.push(Output::Results(moved));
        }
    }

    /// docs/spec/sync/remote.yaml, Ended
    pub(crate) fn ended(&mut self, session: &mut Session) {
        self.rebind(session);
        self.stood(session);
        self.forwards.clear();
        for (call, _, result) in std::mem::take(&mut self.landing) {
            session.out.push(Output::Answered {
                call,
                answer: Ok(Answered::Mutation(ActionEnd::Answered(result))),
            });
        }
        self.returned(session);
    }

    /// docs/spec/patterns.yaml, Subject
    pub(crate) fn returned(&mut self, session: &mut Session) {
        for (request, call) in session.ops.hosted_mutations() {
            let sent = session.base.handed(request);
            session.base.forget(request);
            session.untaken.remove(&request);
            if let Some(Forward::Sent) = self.forwards.get(&call) {
                self.forwards.remove(&call);
            }
            session.out.push(Output::Answered {
                call,
                answer: Ok(Answered::Unanswered { request, sent }),
            });
        }
    }
}

/// docs/spec/patterns.yaml, Subject; docs/spec/sync/reset.md, Pushed
fn told(result: &FunctionResult, name: &str) -> bool {
    let FunctionResult::Value(returned) = result else {
        return false;
    };
    matches!(returned.value(), Ok(value::Value::Object(answer))
        if answer.get(name) == Some(&value::Value::Boolean(true)))
}

/// docs/spec/sync/remote.yaml, Called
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
