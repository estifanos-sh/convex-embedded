//! docs/spec/runtime/kernel.yaml, Gated

use std::collections::{BTreeMap, BTreeSet};

use super::{Arrival, CallId, Origin, Ready, Ticket};
use crate::identity::Subject;

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
pub(super) enum Held {
    Blocked(u32, Ticket),
    Unbound { ticket: Ticket, orphaned: bool },
    Ready(Ready),
    Unlanded { ticket: Ticket, orphaned: bool },
    Deferred(Ticket),
}

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    Unbound,
    Ready,
    Unlanded,
}

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Queue {
    Blocked(u32),
    All(Kind),
    On(Kind, u32),
    Orphan(Kind, Subject),
    Deferred,
    Renamed,
    Waited,
}

/// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Waited {
    pub provider: bool,
    pub loaded: bool,
    pub deployment: bool,
}

impl Waited {
    pub(super) const fn any(self) -> bool {
        self.provider || self.loaded || self.deployment
    }
}

/// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
#[derive(Debug, Clone, Copy, Default)]
enum Taken {
    #[default]
    Told,
    Owed(Waited),
}

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Default)]
struct Record {
    held: Option<Held>,
    renamed: bool,
    taken: Taken,
}

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/principles.yaml, Cost
#[derive(Default)]
pub(super) struct Records {
    calls: BTreeMap<CallId, Record>,
    due: BTreeSet<(Queue, Arrival, CallId)>,
    owed: usize,
}

const UNORDERED: Arrival = (Origin::Relaunched, 0);

impl Ticket {
    /// docs/spec/runtime/kernel.yaml, Gated
    pub(super) fn providers(&self) -> impl Iterator<Item = u32> + use<> {
        let stand = crate::provider_of(&self.request.stand);
        let unread = self
            .account
            .as_ref()
            .and_then(super::Account::unread)
            .filter(|provider| Some(*provider) != stand);
        stand.into_iter().chain(unread)
    }
}

impl Held {
    pub(super) const fn call(&self) -> CallId {
        match self {
            Self::Blocked(_, ticket)
            | Self::Unbound { ticket, .. }
            | Self::Unlanded { ticket, .. }
            | Self::Deferred(ticket) => ticket.call,
            Self::Ready(ready) => ready.call,
        }
    }

    pub(super) const fn ticket(&self) -> Option<&Ticket> {
        match self {
            Self::Blocked(_, ticket)
            | Self::Unbound { ticket, .. }
            | Self::Unlanded { ticket, .. }
            | Self::Deferred(ticket) => Some(ticket),
            Self::Ready(_) => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/sync/reset.md, Carried
    pub(super) fn into_ticket(self) -> Ticket {
        match self {
            Self::Blocked(_, ticket)
            | Self::Unbound { ticket, .. }
            | Self::Unlanded { ticket, .. }
            | Self::Deferred(ticket) => ticket,
            Self::Ready(ready) => ready.into(),
        }
    }

    fn filed(&self, file: &mut dyn FnMut(Queue, Arrival)) {
        match self {
            Self::Blocked(provider, ticket) => file(Queue::Blocked(*provider), ticket.arrival),
            Self::Unbound { ticket, orphaned } => {
                Self::waits(ticket, Kind::Unbound, *orphaned, file);
            }
            Self::Unlanded { ticket, orphaned } => {
                Self::waits(ticket, Kind::Unlanded, *orphaned, file);
            }
            Self::Ready(ready) => {
                file(Queue::All(Kind::Ready), ready.arrival);
                if let Some(provider) = crate::provider_of(&ready.request.stand) {
                    file(Queue::On(Kind::Ready, provider), ready.arrival);
                }
            }
            Self::Deferred(_) => file(Queue::Deferred, UNORDERED),
        }
    }

    fn waits(ticket: &Ticket, kind: Kind, orphaned: bool, file: &mut dyn FnMut(Queue, Arrival)) {
        file(Queue::All(kind), ticket.arrival);
        for provider in ticket.providers() {
            file(Queue::On(kind, provider), ticket.arrival);
        }
        if let Some(super::Account::Named(subject)) = &ticket.account
            && orphaned
        {
            file(Queue::Orphan(kind, subject.clone()), ticket.arrival);
        }
    }
}

impl Records {
    fn edit(&mut self, call: CallId, edit: &mut dyn FnMut(&mut Record)) {
        let record = self.calls.entry(call).or_default();
        edit(record);
        if record.held.is_none() && !record.renamed && matches!(record.taken, Taken::Told) {
            self.calls.remove(&call);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(super) fn put(&mut self, held: Held) {
        let call = held.call();
        drop(self.lift(call));
        held.filed(&mut |queue, arrival| {
            self.due.insert((queue, arrival, call));
        });
        let mut held = Some(held);
        self.edit(call, &mut |record| record.held = held.take());
    }

    pub(super) fn lift(&mut self, call: CallId) -> Option<Held> {
        let mut held = None;
        if self.calls.contains_key(&call) {
            self.edit(call, &mut |record| held = record.held.take());
        }
        if let Some(held) = &held {
            held.filed(&mut |queue, arrival| {
                self.due.remove(&(queue, arrival, call));
            });
        }
        held
    }

    pub(super) fn get(&self, call: CallId) -> Option<&Held> {
        self.calls.get(&call)?.held.as_ref()
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(super) fn blocked_mut(&mut self, call: CallId) -> Option<&mut Ticket> {
        match self.calls.get_mut(&call)?.held.as_mut()? {
            Held::Blocked(_, ticket) => Some(ticket),
            Held::Unbound { .. } | Held::Ready(_) | Held::Unlanded { .. } | Held::Deferred(_) => {
                None
            }
        }
    }

    pub(super) fn iter(&self, queue: Queue) -> impl Iterator<Item = CallId> + use<'_> {
        self.due
            .range((queue.clone(), UNORDERED, CallId::Relaunched(0))..)
            .take_while(move |(at, ..)| *at == queue)
            .map(|(.., call)| *call)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(super) fn blocked(&self) -> impl Iterator<Item = &Ticket> {
        self.due
            .range((Queue::Blocked(0), UNORDERED, CallId::Relaunched(0))..)
            .take_while(|(at, ..)| matches!(at, Queue::Blocked(_)))
            .filter_map(|(.., call)| self.get(*call)?.ticket())
    }

    pub(super) fn tickets(&self, queue: Queue) -> impl Iterator<Item = &Ticket> {
        self.iter(queue).filter_map(|call| self.get(call)?.ticket())
    }

    pub(super) fn of(&self, queue: Queue) -> Vec<CallId> {
        self.iter(queue).collect()
    }

    pub(super) fn any(&self, queue: Queue) -> bool {
        self.iter(queue).next().is_some()
    }

    pub(super) fn any_blocked(&self) -> bool {
        self.blocked().next().is_some()
    }

    pub(super) fn drain(&mut self, queue: Queue) -> Vec<Held> {
        self.of(queue)
            .into_iter()
            .filter_map(|call| self.lift(call))
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(super) fn drain_blocked(&mut self) -> Vec<Held> {
        self.blocked_calls()
            .into_iter()
            .filter_map(|call| self.lift(call))
            .collect()
    }

    fn blocked_calls(&self) -> Vec<CallId> {
        self.blocked().map(|ticket| ticket.call).collect()
    }

    /// docs/spec/queries/watches.yaml, Taken
    pub(super) fn owe(&mut self, call: CallId) {
        let mut owed = false;
        self.edit(call, &mut |record| {
            if matches!(record.taken, Taken::Told) {
                record.taken = Taken::Owed(Waited::default());
                owed = true;
            }
        });
        self.owed += usize::from(owed);
    }

    pub(super) const fn owes(&self) -> bool {
        self.owed > 0
    }

    pub(super) fn waited(&mut self, call: CallId, step: &dyn Fn(&mut Waited)) {
        if !self.calls.contains_key(&call) {
            return;
        }
        let mut any = false;
        self.edit(call, &mut |record| {
            if let Taken::Owed(waited) = &mut record.taken {
                step(waited);
                any = waited.any();
            }
        });
        let filed = (Queue::Waited, UNORDERED, call);
        if any {
            self.due.insert(filed);
        } else {
            self.due.remove(&filed);
        }
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    pub(super) fn waits(&self, call: CallId) -> Waited {
        match self.calls.get(&call).map(|record| record.taken) {
            Some(Taken::Owed(waited)) => waited,
            Some(Taken::Told) | None => Waited::default(),
        }
    }

    /// docs/spec/queries/watches.yaml, Taken
    pub(super) fn told(&mut self, call: CallId) -> bool {
        if !self.calls.contains_key(&call) {
            return false;
        }
        let mut told = false;
        self.edit(call, &mut |record| {
            told = matches!(record.taken, Taken::Owed(_));
            record.taken = Taken::Told;
        });
        if told {
            self.owed -= 1;
            self.due.remove(&(Queue::Waited, UNORDERED, call));
        }
        told
    }

    /// docs/spec/runtime/calls.yaml, Took; docs/spec/runtime/kernel.yaml, Reopened
    pub(super) fn follow(&mut self, ended: &mut Self) {
        for (call, record) in std::mem::take(&mut ended.calls) {
            if matches!(record.taken, Taken::Owed(_)) {
                self.owe(call);
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Relaid
    pub(super) fn rename(&mut self, call: CallId) {
        self.edit(call, &mut |record| record.renamed = true);
        self.due.insert((Queue::Renamed, UNORDERED, call));
    }

    pub(super) fn renamed(&mut self) -> BTreeSet<CallId> {
        let renamed: BTreeSet<CallId> = self.iter(Queue::Renamed).collect();
        for call in &renamed {
            self.due.remove(&(Queue::Renamed, UNORDERED, *call));
            self.edit(*call, &mut |record| record.renamed = false);
        }
        renamed
    }
}
