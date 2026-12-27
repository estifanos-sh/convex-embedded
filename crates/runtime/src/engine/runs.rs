use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;

use super::state::{Body, Failed};
use crate::port::{Effect, Kind, RunId};
use crate::value::{Held, PromiseState};

/// docs/spec/runtime/engine.yaml, Settled
#[derive(Default)]
pub(super) struct Runs {
    records: BTreeMap<RunId, Record>,
    awaiting: FxHashMap<Effect, Awaited>,
    /// docs/spec/runtime/engine.yaml, Unhandled
    unhandled: FxHashMap<usize, RunId>,
    ready: BTreeSet<RunId>,
    /// docs/spec/runtime/engine.yaml, Batched
    deferred: Vec<Deferred>,
    next_effect: u64,
}

/// docs/spec/runtime/engine.yaml, Port, Settled
pub(super) struct Awaited {
    pub(super) run: RunId,
    pub(super) resolve: Held<'static>,
    pub(super) reject: Held<'static>,
}

/// docs/spec/runtime/engine.yaml, Settled
#[derive(Default)]
struct Record {
    /// docs/spec/runtime/engine.yaml, Port
    waiting: u32,
    pending: Option<Unsettled>,
    /// docs/spec/runtime/engine.yaml, Unhandled
    rejected: Vec<Unhandled>,
    /// docs/spec/errors/codes.yaml, Forged
    coded: Vec<Coded>,
    /// docs/spec/runtime/shim.yaml, Timed
    timers: FxHashMap<u64, Held<'static>>,
}

/// docs/spec/runtime/engine.yaml, Settled
pub(super) struct Unsettled {
    pub(super) kind: Kind,
    pub(super) promise: Held<'static>,
    pub(super) spent: u64,
    pub(super) budget: Option<u64>,
}

/// docs/spec/runtime/engine.yaml, Batched
pub(super) struct Deferred {
    pub(super) settle: Held<'static>,
    pub(super) value: Held<'static>,
}

/// docs/spec/runtime/engine.yaml, Unhandled
struct Unhandled {
    body: Body,
    promise: Held<'static>,
    reason: Held<'static>,
}

/// docs/spec/errors/codes.yaml, Forged
pub(super) struct Coded {
    pub(super) error: Held<'static>,
    /// docs/spec/errors/codes.yaml, Rethrown
    pub(super) message: Option<Held<'static>>,
    pub(super) name: Box<str>,
    pub(super) code: Box<str>,
    pub(super) refusal: Option<Box<str>>,
}

impl Record {
    fn empty(&self) -> bool {
        let Self {
            waiting,
            pending,
            rejected,
            coded,
            timers,
        } = self;
        *waiting == 0
            && pending.is_none()
            && rejected.is_empty()
            && coded.is_empty()
            && timers.is_empty()
    }
}

impl Coded {
    /// docs/spec/errors/codes.yaml, Rethrown
    fn carried_by(&self, message: &Held<'_>) -> bool {
        self.message
            .as_ref()
            .is_some_and(|own| own.is_flat_string() && own.identical(message))
    }
}

impl Runs {
    /// docs/spec/runtime/engine.yaml, Unhandled
    pub(super) fn reject(&mut self, run: RunId, body: Body, promise: &Held<'_>, reason: &Held<'_>) {
        self.unhandled.insert(promise.address(), run);
        self.records
            .entry(run)
            .or_default()
            .rejected
            .push(Unhandled {
                body,
                promise: promise.dup().keep(),
                reason: reason.dup().keep(),
            });
    }

    /// docs/spec/runtime/engine.yaml, Unhandled
    pub(super) fn handled(&mut self, promise: &Held<'_>) {
        let address = promise.address();
        let Some(run) = self.unhandled.remove(&address) else {
            return;
        };
        if let Some(record) = self.records.get_mut(&run) {
            record
                .rejected
                .retain(|held| held.promise.address() != address);
        }
        self.prune(run);
    }

    /// docs/spec/runtime/engine.yaml, Unhandled; docs/spec/runtime/modules.yaml, Failed
    pub(super) fn take_rejection(
        &mut self,
        run: RunId,
        from: fn(Body) -> bool,
    ) -> Option<Held<'static>> {
        let record = self.records.get_mut(&run)?;
        let mut first = None;
        for Unhandled {
            promise, reason, ..
        } in record.rejected.extract_if(.., |held| from(held.body))
        {
            self.unhandled.remove(&promise.address());
            first.get_or_insert(reason);
        }
        first
    }

    /// docs/spec/errors/codes.yaml, Forged; docs/spec/runtime/shim.yaml, Timed
    pub(super) fn forget(&mut self, run: RunId) {
        if let Some(record) = self.records.get_mut(&run) {
            record.coded.clear();
            record.timers.clear();
        }
    }

    pub(super) fn prune(&mut self, run: RunId) {
        if self.records.get(&run).is_some_and(Record::empty) {
            self.records.remove(&run);
        }
    }

    /// docs/spec/runtime/shim.yaml, Timed
    pub(super) fn hold(&mut self, run: RunId, id: f64, task: &Held<'_>) {
        self.records
            .entry(run)
            .or_default()
            .timers
            .insert(id.to_bits(), task.dup().keep());
    }

    /// docs/spec/runtime/shim.yaml, Timed
    pub(super) fn timer(&self, run: RunId, id: f64) -> Option<&Held<'static>> {
        self.records.get(&run)?.timers.get(&id.to_bits())
    }

    /// docs/spec/runtime/shim.yaml, Timed
    pub(super) fn release(&mut self, run: RunId, id: f64) {
        if let Some(record) = self.records.get_mut(&run) {
            record.timers.remove(&id.to_bits());
        }
        self.prune(run);
    }

    /// docs/spec/runtime/engine.yaml, Port
    pub(super) fn reserve(&mut self) -> Effect {
        let id = Effect(self.next_effect);
        self.next_effect += 1;
        id
    }

    /// docs/spec/runtime/engine.yaml, Port, Settled
    pub(super) fn wait(&mut self, id: Effect, awaited: Awaited) {
        self.records.entry(awaited.run).or_default().waiting += 1;
        self.awaiting.insert(id, awaited);
    }

    /// docs/spec/runtime/engine.yaml, Port, Settled
    pub(super) fn answered(&mut self, id: Effect) -> Option<(Awaited, Kind, u64, Option<u64>)> {
        let awaited = self.awaiting.remove(&id)?;
        let record = self.records.get_mut(&awaited.run)?;
        record.waiting -= 1;
        let (kind, spent, budget) = record
            .pending
            .as_ref()
            .map_or((Kind::Action, 0, None), |held| {
                (held.kind, held.spent, held.budget)
            });
        Some((awaited, kind, spent, budget))
    }

    /// docs/spec/runtime/engine.yaml, Settled
    pub(super) fn pend(&mut self, run: RunId, unsettled: Unsettled) {
        self.records.entry(run).or_default().pending = Some(unsettled);
    }

    /// docs/spec/runtime/engine.yaml, Settled
    pub(super) fn pending(&mut self, run: RunId) -> Option<&mut Unsettled> {
        self.records.get_mut(&run)?.pending.as_mut()
    }

    /// docs/spec/runtime/engine.yaml, Settled
    pub(super) fn take_pending(&mut self, run: RunId) -> Option<Unsettled> {
        self.records.get_mut(&run)?.pending.take()
    }

    /// docs/spec/runtime/engine.yaml, Settled
    pub(super) fn file(&mut self, run: RunId) {
        self.ready.insert(run);
    }

    /// docs/spec/runtime/engine.yaml, Settled
    pub(super) fn ready(&mut self, again: RunId) -> Vec<RunId> {
        self.ready.insert(again);
        std::mem::take(&mut self.ready)
            .into_iter()
            .filter(|run| {
                self.records.get(run).is_some_and(|record| {
                    record.pending.as_ref().is_some_and(|held| {
                        held.promise.promise_state() != PromiseState::Unsettled
                            || record.waiting == 0
                    })
                })
            })
            .collect()
    }

    /// docs/spec/runtime/engine.yaml, Batched
    pub(super) fn defer(&mut self, deferred: Deferred) {
        self.deferred.push(deferred);
    }

    /// docs/spec/runtime/engine.yaml, Batched
    pub(super) fn batch(&mut self) -> Option<Vec<Deferred>> {
        (!self.deferred.is_empty()).then(|| std::mem::take(&mut self.deferred))
    }

    /// docs/spec/runtime/engine.yaml, Batched
    pub(super) fn recycle(&mut self, mut batch: Vec<Deferred>) {
        batch.clear();
        batch.append(&mut self.deferred);
        self.deferred = batch;
    }

    /// docs/spec/errors/codes.yaml, Forged
    pub(super) fn code(&mut self, run: RunId, coded: Coded) {
        self.records.entry(run).or_default().coded.push(coded);
    }

    /// docs/spec/errors/codes.yaml, Forged
    pub(super) fn built(&self, run: RunId, thrown: &Held<'_>) -> bool {
        self.records.get(&run).is_some_and(|record| {
            record
                .coded
                .iter()
                .any(|coded| coded.error.strict_equals(thrown))
        })
    }

    /// docs/spec/errors/codes.yaml, Forged, Rethrown
    pub(super) fn carried(
        &mut self,
        run: RunId,
        thrown: &Held<'_>,
        current: Option<&str>,
        carrier: Option<&Held<'_>>,
    ) -> Option<Coded> {
        let record = self.records.get_mut(&run)?;
        let at = record.coded.iter().position(|coded| {
            let same = |current: &str| current == &*coded.code;
            carrier.is_some_and(|carrier| coded.carried_by(carrier)) && current.is_none_or(same)
                || current.is_some_and(same) && coded.error.strict_equals(thrown)
        })?;
        Some(record.coded.swap_remove(at))
    }

    /// docs/spec/runtime/engine.yaml, Freed
    pub(super) fn close(&mut self) {
        self.records.clear();
        self.deferred.clear();
        self.awaiting.clear();
    }
}

/// docs/spec/runtime/engine.yaml, Settled, Ended
pub(super) enum Verdict {
    Returned(Held<'static>),
    Threw(Held<'static>),
    Cut(Failed),
    Stalled,
}

/// docs/spec/errors/codes.yaml, Forged
pub(super) enum Origin {
    Carried(Coded),
    Forged,
    Thrown,
}
