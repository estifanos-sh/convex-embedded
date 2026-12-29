//! docs/spec/sync/remote.yaml, Routed; docs/spec/sync/hosted.yaml, Logs

use std::collections::VecDeque;

use super::{
    ActionEnd, Answered, Driver, Named, Next, Output, Signed,
    dispatch::Heard,
    identity::{Identity, contract_failure, function_result_error},
    link::{Received, Session},
    ops::Waiter,
    reset::Stands,
};
use crate::TickEvent;
use crate::{
    RemoteError, RemoteResult, RemoteTick,
    store::Access::Partition,
    sync::{
        Answered as Response, Asked, FunctionResult, SerializedArgs, SessionRequestSeqNumber,
        Timestamp, UdfPath, Value,
    },
};

/// docs/spec/sync/hosted.yaml, Logs; docs/spec/sync/remote.yaml, Routed
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Call(u64),
    Queries(Vec<u64>),
    Record {
        mutation: String,
        worker: Option<String>,
    },
    Page(String),
}

/// docs/spec/sync/remote.yaml, Tabled
enum Addressee {
    Gone,
    Hosted {
        call: u64,
    },
    /// docs/spec/sync/reset.md, Held
    Held {
        waiter: Waiter,
        path: UdfPath,
        args: SerializedArgs,
    },
    Waiter(Waiter),
}

impl Driver {
    /// docs/spec/sync/remote.yaml, Routed
    pub(super) fn received(
        &mut self,
        received: &mut Received,
        logs: &mut VecDeque<(Route, crate::sync::Logged)>,
    ) -> RemoteResult<Next> {
        while let Some((route, _)) = logs.front_mut() {
            if let Route::Record { mutation, worker } = route {
                *worker = self
                    .session
                    .store
                    .step(Partition, |store| Ok(store.writes().author(mutation)?))?;
            }
            if let Some((route, logged)) = logs.pop_front() {
                self.session.out.push(Output::Log { route, logged });
            }
        }
        Ok(match std::mem::replace(received, Received::Nothing) {
            Received::Answered(answered) => self.answered(answered)?,
            Received::Transition => {
                if let Some(refused) = self.session.contract_refused() {
                    return Err(refused);
                }
                Next::Transition
            }
            Received::Refused => Next::Refresh,
            Received::Nothing => Next::Stamp,
        })
    }

    /// docs/spec/sync/hosted.yaml, Printed
    pub(super) fn heard(&mut self) -> VecDeque<(Route, crate::sync::Logged)> {
        let mut logs = VecDeque::new();
        for heard in self.session.base.take_heard() {
            let waiting = match heard.asked {
                Asked::Request(request) => self.session.ops.waiting(request),
                Asked::Query(_) => None,
            };
            let queries = match heard.asked {
                Asked::Query(query) => self.hosted.sharing(query),
                Asked::Request(_) => Vec::new(),
            };
            let page = match heard.asked {
                Asked::Query(query) => self.reads.named(query),
                Asked::Request(_) => None,
            };
            let named = match page {
                Some(page) => heard.held(page),
                None => heard.named(),
            };
            let route = match (waiting, named.mutation, named.page) {
                (_, Some(mutation), _) => Route::Record {
                    mutation,
                    worker: None,
                },
                (Some(Waiter::Mutation { call } | Waiter::Action { call }), None, _) => {
                    Route::Call(call)
                }
                (_, None, Some(page)) => Route::Page(page),
                _ if !queries.is_empty() => Route::Queries(queries),
                _ => continue,
            };
            logs.push_back((route, named.logged));
        }
        logs
    }

    fn addressee(&mut self, request: SessionRequestSeqNumber) -> Addressee {
        let Some(waiter) = self.session.ops.answered(request) else {
            return Addressee::Gone;
        };
        let refused = self.session.base.refused(request);
        match (waiter, refused) {
            (Waiter::Mutation { call }, _) => Addressee::Hosted { call },
            (waiter, Some((path, args))) => Addressee::Held { waiter, path, args },
            (waiter, None) => Addressee::Waiter(waiter),
        }
    }

    /// docs/spec/sync/remote.yaml, Tabled
    fn answered(&mut self, answered: Response) -> RemoteResult<Next> {
        let Response {
            request_id,
            result,
            ts,
        } = answered;
        Ok(match self.addressee(request_id) {
            Addressee::Gone => Next::Stamp,
            Addressee::Hosted { call } => {
                self.hosted.answered(&mut self.session, call, result, ts);
                Next::Stamp
            }
            Addressee::Held { waiter, path, args } => {
                // docs/spec/sync/push.yaml, Resent
                if matches!(waiter, Waiter::Push) {
                    self.pushes.held();
                }
                self.session.ops.hold(waiter, path, args)?;
                Next::Stamp
            }
            Addressee::Waiter(waiter) => Next::Routed((waiter, result, ts)),
        })
    }

    /// docs/spec/sync/remote.yaml, Tabled
    /// docs/spec/sync/pages.yaml, Watch; docs/spec/queries/watches.yaml, Landed
    pub(super) fn landed(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        // docs/spec/sync/auth/switch.yaml, Paused
        if !matches!(self.identity, Identity::Accepted) {
            return Ok(());
        }
        let Session {
            base,
            store,
            clock,
            out,
            ..
        } = &mut self.session;
        let reads = &mut self.reads;
        let now = *clock;
        let landed = store.step(Partition, |step| reads.transition(base, step, now))?;
        if let Some((mut landed, brought)) = landed {
            let paged = &mut self.paged;
            paged.take(&std::mem::take(&mut landed.carried))?;
            paged.brought.extend(brought);
            paged.moved.extend(std::mem::take(&mut landed.named));
            // docs/spec/sync/pages.yaml, Hidden
            self.pushes.hidden.append(&mut landed.released.hidden);
            // docs/spec/sync/peers.yaml, Switched
            tick.events.extend(
                std::mem::take(&mut landed.switched)
                    .into_iter()
                    .map(TickEvent::Paged),
            );
            out.push(Output::Landed(landed));
            // docs/spec/sync/remote.yaml, Keyless
            self.pushes.hear(Heard::Held);
            self.pushes.hear(Heard::Paged);
        }
        Ok(())
    }

    pub(super) fn transition(&mut self) -> Next {
        let results = self.session.base.latest_results();
        if let Some((subscriber, waiter)) = self.session.ops.unparked(results) {
            return Next::Subscriber(subscriber, waiter, true);
        }
        if let Some((subscriber, waiter)) = self.session.ops.ready(results) {
            return Next::Subscriber(subscriber, waiter, false);
        }
        self.hosted.transitioned(&mut self.session);
        Next::Stamp
    }

    pub(super) fn subscriber(
        &mut self,
        subscriber: crate::sync::SubscriberId,
        waiter: Waiter,
        parked: bool,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Next> {
        let identity = matches!(
            waiter,
            Waiter::Identity { .. } | Waiter::Stamp | Waiter::Epoch
        );
        if matches!(waiter, Waiter::Identity { .. }) {
            self.identified(subscriber, tick)?;
        }
        let results = self.session.base.latest_results();
        if identity && Session::reset_named(results.get(&subscriber)) {
            let stamp = results.stamp(&subscriber).unwrap_or_default();
            let stalled = Session::stalled(results.get(&subscriber));
            let waiter = if matches!(waiter, Waiter::Epoch) {
                Waiter::Stamp
            } else {
                waiter
            };
            self.reset_read(parked, stalled)?;
            self.session.ops.park(subscriber, waiter, stamp);
            return Ok(Next::Transition);
        }
        if identity {
            self.unreset()?;
        }
        let results = self.session.base.latest_results();
        if let Waiter::Identity { call } = waiter {
            if let Some(cause) = Session::failing(results.get(&subscriber)) {
                let stamp = results.stamp(&subscriber).unwrap_or_default();
                self.session.ops.park(subscriber, waiter, stamp);
                self.answer(call, Ok(Answered::Failed(cause)));
                return Ok(Next::Transition);
            }
            if let Some(mismatch) = Session::mismatched(results.get(&subscriber)) {
                let stamp = results.stamp(&subscriber).unwrap_or_default();
                self.session.ops.park(subscriber, waiter, stamp);
                self.identity.mismatch();
                self.answer(call, Err(mismatch));
                return Ok(Next::Transition);
            }
        } else if identity && let Some(mismatch) = Session::mismatched(results.get(&subscriber)) {
            return Err(mismatch);
        }
        if identity {
            let result = results.get(&subscriber);
            match self.session.epoch_stands(result)? {
                Stands::Held => {}
                Stands::Moved | Stands::Foreign => return Err(RemoteError::Epoch),
            }
        }
        // docs/spec/sync/reset.md, Identity, Adopted
        let kept = identity && !self.session.ops.watching();
        let result = if kept {
            let stamp = results.stamp(&subscriber).unwrap_or_default();
            let result = results.get(&subscriber).cloned();
            self.session.ops.park(subscriber, Waiter::Epoch, stamp);
            if let Some(result) = result {
                return Ok(Next::Stood(waiter, result));
            }
            None
        } else {
            self.session.base.take(subscriber)
        };
        Ok(result.map_or(Next::Transition, |result| {
            Self::continued_step(waiter, result)
        }))
    }

    pub(super) fn continued_step(waiter: Waiter, result: FunctionResult) -> Next {
        match waiter {
            Waiter::Identity { call } => Next::Adopt(call, result),
            _ => Next::Continued(waiter, result),
        }
    }

    pub(super) fn continued(
        &mut self,
        waiter: Waiter,
        result: FunctionResult,
        at: Option<Timestamp>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        match (&mut self.identity, waiter) {
            // docs/spec/sync/remote.yaml, Identified
            (Identity::Unaccepted { .. }, Waiter::Push) => return Ok(()),
            // docs/spec/sync/auth/switch.yaml, Paused
            (Identity::Paused { held, .. } | Identity::Unaccepted { held, .. }, Waiter::Upload) => {
                held.push((waiter, result, at));
                return Ok(());
            }
            _ => {}
        }
        match waiter {
            Waiter::Push => {
                self.pushes.answered(result, at);
                // docs/spec/sync/keys.yaml, Borne
                let landed = self.session.borne.landed();
                self.keyrings.unanswered(landed);
            }
            Waiter::Lookup { call, count } => self.looked(call, count, &result, tick)?,
            Waiter::Upload => {
                if let Some(signed) = Signed::of(&self.identity) {
                    self.uploads
                        .answered(signed, &mut self.session, result, tick)?;
                }
            }
            Waiter::Action { call } => {
                self.answer(call, Ok(Answered::Action(ActionEnd::Answered(result))));
            }
            Waiter::Mutation { call } => {
                self.answer(call, Ok(Answered::Mutation(ActionEnd::Answered(result))));
            }
            Waiter::Reset => self.reset_answered(&result, tick),
            Waiter::Directory => self.directory.answered(&result, tick),
            Waiter::Keyring { id } => self.keyrings.answered(id, &result),
            Waiter::Carry => self.carries.answered(&result),
            // docs/spec/sync/remote.yaml, Identified
            Waiter::Stamp | Waiter::Epoch if self.authenticating() => {}
            Waiter::Stamp | Waiter::Epoch => {
                if let Some(signed) = Signed::of(&self.identity) {
                    self.pushes.resend(signed, &mut self.session)?;
                }
                self.hosted.stood(&mut self.session);
            }
            Waiter::Identity { .. } => {
                return Err(RemoteError::protocol(
                    "a mutation answer names an identity query",
                ));
            }
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(super) fn lookup(&mut self, call: u64, rows: &[(String, String)]) -> RemoteResult<()> {
        let asked = rows
            .iter()
            .map(|(table, row)| crate::envelope::Row { table, row_id: row })
            .collect();
        let (function, args) =
            crate::protocol::pull(crate::envelope::PullRequest::Lookup { rows: asked })?;
        let count = u32::try_from(rows.len()).unwrap_or(u32::MAX);
        self.session
            .query(Waiter::Lookup { call, count }, function, args)?;
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Looked
    fn looked(
        &mut self,
        call: u64,
        count: u32,
        result: &FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let FunctionResult::Value(value) = result else {
            if let Some(error) = contract_failure(crate::protocol::LOOKUP, result) {
                return Err(error);
            }
            let failure = function_result_error(crate::protocol::LOOKUP, result);
            tick.notice(failure.cause());
            self.answer(call, Err(failure));
            return Ok(());
        };
        let looked = crate::fields::Spans::exact(value.bytes(), "lookup answer", &["looked"])?
            .array("looked")?;
        if looked.len() != usize::try_from(count).unwrap_or(usize::MAX) {
            return Err(RemoteError::protocol(
                "a lookup answer names another count of rows",
            ));
        }
        let named = looked
            .into_iter()
            .map(|named| match Value::decode(named) {
                Ok(Value::String(lineage)) => Ok(Named::Lineage(lineage)),
                Ok(Value::Null) => Ok(Named::Unnamed),
                Ok(refused @ Value::Object(_)) => match refused.get("refused") {
                    Some(Value::String(words)) => Ok(Named::Refused(words.clone())),
                    _ => Err(RemoteError::protocol("a lookup answer names a non-id")),
                },
                _ => Err(RemoteError::protocol("a lookup answer names a non-id")),
            })
            .collect::<RemoteResult<Vec<_>>>()?;
        self.answer(call, Ok(Answered::Looked(named)));
        Ok(())
    }
}
