//! docs/spec/runtime/kernel.yaml, Sessioned, Mapped; docs/spec/sync/remote.yaml, Called

use std::collections::{BTreeMap, BTreeSet};

use binding::{CallRequest, CoreAnswer, Failure, Stand};
use remote::{ActionEnd, RemoteError};
use storage::{Carried, EmbeddedStore, Locus, StorageError};
use value::Value;

use crate::barriers::Barriers;
use crate::calls::{CallId, Origin};
use crate::identity::{Heard, Identity, Subject};

mod send;

/// docs/spec/runtime/kernel.yaml, Sessioned
const LOST: &str = "Connection lost while action was in flight";

/// docs/spec/runtime/kernel.yaml, Sessioned; docs/spec/storage/end.md, Corrupt
#[derive(Clone, Copy)]
enum Numbered {
    Unsent(u32),
    Sent(u32),
}

/// docs/spec/runtime/kernel.yaml, Mapped
enum Args {
    Given(Value),
    Mapped(Value),
}

/// docs/spec/runtime/kernel.yaml, Mapped
pub(crate) struct Asked {
    call: CallId,
    path: String,
    args: Args,
    /// docs/spec/runtime/kernel.yaml, Sessioned; docs/spec/storage/end.md, Corrupt
    request: Option<Numbered>,
    receipt: Option<(String, String)>,
    forward: Option<Box<remote::Forward>>,
    /// docs/spec/runtime/kernel.yaml, Sessioned
    provider: Option<u32>,
    /// docs/spec/mutations/online.yaml, Offline; docs/spec/storage/outbox.md, Reconcile
    origin: Origin,
    /// docs/spec/storage/durability.md, Sent
    fence: Option<u64>,
    /// docs/spec/patterns.yaml, Subject
    maker: Maker,
    /// docs/spec/patterns.yaml, Readable
    at: f64,
}

/// docs/spec/patterns.yaml, Subject
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Maker {
    Under((u32, u32)),
    As(Option<Subject>),
}

enum Hand {
    Waits,
    Goes,
    Left,
}

impl Maker {
    /// docs/spec/patterns.yaml, Subject
    fn hand(&mut self, identity: &Identity, speaks: Option<&Self>) -> Hand {
        if let Self::Under(source) = *self {
            match identity.heard(source) {
                Heard::Replaced => return Hand::Left,
                Heard::Unread => return Hand::Waits,
                Heard::Named(account) => *self = Self::As(account.cloned()),
            }
        }
        match speaks {
            None => Hand::Waits,
            Some(speaks) if speaks == self => Hand::Goes,
            Some(_) => Hand::Left,
        }
    }
}

impl Asked {
    pub(crate) fn new(
        call: CallId,
        path: String,
        args: Value,
        provider: Option<u32>,
        (maker, at): (Maker, f64),
    ) -> Self {
        Self {
            call,
            path,
            args: Args::Given(args),
            provider,
            request: None,
            receipt: None,
            forward: None,
            origin: Origin::Made,
            fence: None,
            maker,
            at,
        }
    }

    /// docs/spec/mutations/online.yaml, Offline; docs/spec/storage/outbox.md, Reconcile
    pub(crate) fn arrived(self, origin: Origin) -> Self {
        Self { origin, ..self }
    }

    /// docs/spec/runtime/tabs.yaml, Receipt
    pub(crate) fn kept(self, receipt: Option<(String, String)>) -> Self {
        Self { receipt, ..self }
    }

    /// docs/spec/mutations/online.yaml, Offline
    pub(crate) fn forwarded(self, forwarding: remote::Forward) -> Self {
        Self {
            forward: Some(Box::new(forwarding)),
            ..self
        }
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub(crate) fn refusing(self, refusal: remote::Refusal) -> Self {
        let forward = self.forward.map(|forward| {
            Box::new(remote::Forward {
                sends: remote::Sends::Refusal(refusal),
                ..*forward
            })
        });
        Self {
            args: Args::Mapped(Value::Object(value::Object::new())),
            request: None,
            forward,
            ..self
        }
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub(crate) fn forwards(&self) -> bool {
        self.forward
            .as_ref()
            .is_some_and(|forward| matches!(forward.sends, remote::Sends::Call))
    }

    /// docs/spec/storage/durability.md, Sent
    fn synced(&self, fences: u64) -> bool {
        self.forward.is_none() || self.fence.is_some_and(|fence| fence <= fences)
    }

    /// docs/spec/storage/durability.md, Sent
    fn unfenced(self) -> Self {
        Self {
            fence: None,
            ..self
        }
    }

    /// docs/spec/patterns.yaml, Subject
    fn stays(
        &mut self,
        identity: &Identity,
        speaks: Option<&Maker>,
        left: &mut Vec<(CallId, bool)>,
    ) -> bool {
        let leaves = matches!(self.maker.hand(identity, speaks), Hand::Left);
        if leaves {
            left.push((self.call, self.sent() && self.forward.is_none()));
        }
        !leaves
    }

    /// docs/spec/patterns.yaml, Subject
    pub(crate) fn goes(&self, speaks: Option<&Maker>) -> bool {
        speaks == Some(&self.maker)
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn numbered(self, request: u32, sent: bool) -> Self {
        Self {
            request: Some(if sent {
                Numbered::Sent(request)
            } else {
                Numbered::Unsent(request)
            }),
            ..self
        }
    }

    pub(crate) fn unnumbered(self) -> Self {
        Self {
            request: None,
            ..self
        }
    }

    pub(crate) const fn call(&self) -> CallId {
        self.call
    }

    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) const fn args(&self) -> &Value {
        match &self.args {
            Args::Given(args) | Args::Mapped(args) => args,
        }
    }

    pub(crate) fn request(&self) -> Option<u32> {
        self.request
            .map(|(Numbered::Unsent(request) | Numbered::Sent(request))| request)
    }

    /// docs/spec/storage/end.md, Corrupt
    fn sent(&self) -> bool {
        matches!(self.request, Some(Numbered::Sent(_)))
    }

    pub(crate) fn receipt(&self) -> Option<&(String, String)> {
        self.receipt.as_ref()
    }

    pub(crate) fn forward(&self) -> Option<&remote::Forward> {
        self.forward.as_deref()
    }

    pub(crate) const fn provider(&self) -> Option<u32> {
        self.provider
    }

    /// docs/spec/runtime/kernel.yaml, Mapped
    fn with(self, args: Value) -> Self {
        Self {
            args: Args::Mapped(args),
            ..self
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Mapped
enum Parked {
    Action(Asked),
    Mutation(Asked),
    Watch(u32),
}

/// docs/spec/runtime/kernel.yaml, Sessioned
struct Query {
    path: String,
    args: Value,
    stand: Stand,
}

/// docs/spec/runtime/kernel.yaml, Mapped
#[derive(Default)]
struct Row {
    actions: BTreeMap<CallId, Asked>,
    mutations: Vec<Asked>,
    watches: BTreeSet<u32>,
}

impl Row {
    fn is_empty(&self) -> bool {
        self.actions.is_empty() && self.mutations.is_empty() && self.watches.is_empty()
    }

    fn parked(self) -> impl Iterator<Item = Parked> {
        self.actions
            .into_values()
            .map(Parked::Action)
            .chain(self.mutations.into_iter().map(Parked::Mutation))
            .chain(self.watches.into_iter().map(Parked::Watch))
    }
}

/// docs/spec/runtime/kernel.yaml, Mapped
#[derive(Default)]
struct Rows {
    parked: BTreeMap<(String, String), Row>,
    /// docs/spec/runtime/kernel.yaml, Mapped
    actions: BTreeMap<CallId, (String, String)>,
    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    visits: u64,
}

impl Rows {
    fn is_empty(&self) -> bool {
        self.parked.is_empty()
    }

    fn park(&mut self, row: (String, String), parked: Parked) {
        let held = self.parked.entry(row.clone()).or_default();
        #[cfg(feature = "counters")]
        if matches!(parked, Parked::Watch(_)) {
            self.visits += 1;
        }
        match parked {
            Parked::Action(asked) => {
                self.actions.insert(asked.call, row);
                held.actions.insert(asked.call, asked);
            }
            Parked::Mutation(asked) => held.mutations.push(asked),
            Parked::Watch(watch) => {
                held.watches.insert(watch);
            }
        }
    }

    fn take(&mut self, row: &(String, String)) -> Option<impl Iterator<Item = Parked> + use<>> {
        let held = self.parked.remove(row)?;
        for call in held.actions.keys() {
            self.actions.remove(call);
        }
        Some(held.parked())
    }

    fn drain(&mut self) -> impl Iterator<Item = Parked> + use<> {
        self.actions.clear();
        std::mem::take(&mut self.parked)
            .into_values()
            .flat_map(Row::parked)
    }

    fn abandon(&mut self, call: CallId) -> bool {
        let Some(row) = self.actions.remove(&call) else {
            return false;
        };
        let Some(held) = self.parked.get_mut(&row) else {
            return false;
        };
        #[cfg(feature = "counters")]
        {
            self.visits += 1;
        }
        let withdrawn = held.actions.remove(&call).is_some();
        if held.is_empty() {
            self.parked.remove(&row);
        }
        withdrawn
    }
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/storage/end.md, Corrupt
#[cfg(feature = "counters")]
pub struct Kept {
    calls: u32,
}

#[cfg(feature = "counters")]
impl Kept {
    #[must_use]
    pub const fn new(calls: u32) -> Self {
        Self { calls }
    }

    /// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/storage/end.md, Corrupt
    #[must_use]
    pub fn relaunch(&self) -> (u64, u32) {
        let mutation = |at: u32| format!("m{at:08}");
        let mut hosted = Hosted::default();
        for at in 0..self.calls {
            let asked = Asked::new(
                CallId::Made(at),
                "reads:claim".to_owned(),
                Value::Null,
                None,
                (Maker::As(None), 0.0),
            )
            .forwarded(remote::Forward {
                mutation: mutation(at),
                replica: storage::Replica {
                    id: [0; 16],
                    key: None,
                },
                partition: String::new(),
                sends: remote::Sends::Call,
            });
            hosted.rejoining.insert(mutation(at), asked);
            let since = Asked::new(
                CallId::Made(self.calls + at),
                "reads:claim".to_owned(),
                Value::Null,
                None,
                (Maker::As(None), 0.0),
            );
            hosted.mutate(since, 0);
        }
        let forward = storage::Forward {
            replica: storage::Replica {
                id: [0; 16],
                key: None,
            },
            receipt: None,
        };
        let placed = |at: u32| {
            let carried = Carried {
                id: mutation(at),
                path: "reads:claim".to_owned(),
                args: Value::Null,
                inserts: Vec::new(),
                images: Vec::new(),
                sealed: Vec::new(),
                allocated: storage::outbox::Allocated::default(),
                seals: storage::Seals::default(),
                outcome: storage::Outcome::Forwarded(forward.clone()),
                cut: false,
            };
            (
                carried,
                forward.clone(),
                (
                    storage::Forwarded { barrier: 0 },
                    storage::Witness::Uncrossed,
                ),
            )
        };
        let half = self.calls / 2;
        let mut joined = 0;
        for batch in [0..half, half..self.calls] {
            for (call, (durable, _), _) in
                hosted.relaunch(("", Maker::As(None), 0.0), batch.map(placed).collect())
            {
                if matches!(call, CallId::Made(at) if mutation(at) == durable) {
                    joined += 1;
                }
            }
        }
        (hosted.visits, joined)
    }
}

/// docs/spec/runtime/kernel.yaml, Sessioned
#[derive(Default)]
pub(crate) struct Hosted {
    waiting: BTreeMap<CallId, Asked>,
    /// docs/spec/runtime/kernel.yaml, Mapped
    awaiting: Rows,
    /// docs/spec/runtime/kernel.yaml, Sessioned
    sessions: BTreeMap<CallId, Asked>,
    mutations: Vec<Asked>,
    /// docs/spec/runtime/kernel.yaml, Barred
    deferred: Vec<(Asked, i64)>,
    /// docs/spec/runtime/kernel.yaml, Barred
    barriers: Barriers,
    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    placing: Vec<(Option<String>, Anchored)>,
    /// docs/spec/storage/end.md, Corrupt
    rejoining: BTreeMap<String, Asked>,
    /// docs/spec/mutations/online.yaml, Offline
    relaunches: u64,
    queries: BTreeMap<u32, Query>,
    /// docs/spec/runtime/kernel.yaml, Sessioned
    unsent: BTreeSet<u32>,
    /// docs/spec/runtime/kernel.yaml, Sessioned
    stirred: bool,
    /// docs/spec/runtime/kernel.yaml, Sessioned
    judged: u32,
    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    visits: u64,
}

/// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
enum Anchored {
    Deferred(Box<Asked>),
    Sent { call: CallId, origin: Origin },
}

impl Anchored {
    const fn call(&self) -> CallId {
        match self {
            Self::Deferred(asked) => asked.call,
            Self::Sent { call, .. } => *call,
        }
    }

    const fn origin(&self) -> Origin {
        match self {
            Self::Deferred(asked) => asked.origin,
            Self::Sent { origin, .. } => *origin,
        }
    }
}

/// docs/spec/mutations/online.yaml, Barrier
enum Plain {
    Sent,
    Refused(remote::Refusal),
    /// docs/spec/fields/sealed.yaml, Unkeyed, Looked
    Waits,
}

/// docs/spec/runtime/kernel.yaml, Mapped
enum Mapped {
    Ready(Value),
    /// docs/spec/runtime/kernel.yaml, Mapped
    Queued((String, String)),
    Unmapped,
}

impl Hosted {
    pub(crate) fn ask(
        &mut self,
        call: CallId,
        path: String,
        args: Value,
        provider: Option<u32>,
        made: (Maker, f64),
    ) {
        self.waiting
            .insert(call, Asked::new(call, path, args, provider, made));
        self.stirred = true;
    }

    pub(crate) fn stir(&mut self) {
        self.stirred = true;
    }

    /// docs/spec/mutations/online.yaml, Barrier; docs/spec/storage/end.md, Failed
    fn read<P>(
        &mut self,
        (store, broken): (&EmbeddedStore, &mut crate::broken::Broken),
        slot: &mut storage::Owed<()>,
        read: impl FnOnce(&storage::Step<'_>) -> Result<P, StorageError>,
    ) -> Option<P> {
        let landed = broken.read(store, slot, read);
        self.stirred |= matches!(slot, storage::Owed::Again { .. });
        landed
    }

    /// docs/spec/mutations/online.yaml, Barrier
    fn hold(&mut self, asked: Asked, behind: impl Iterator<Item = Asked>) {
        self.mutations.push(asked);
        self.mutations.extend(behind);
    }

    /// docs/spec/mutations/online.yaml, Offline; docs/spec/storage/outbox.md, Parked
    pub(crate) const fn relaunched(&mut self) -> CallId {
        self.relaunches += 1;
        CallId::Relaunched(self.relaunches)
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/mutations/online.yaml, Offline
    pub(crate) fn relaunch(
        &mut self,
        (partition, maker, at): (&str, Maker, f64),
        waiting: Vec<(
            Carried,
            storage::Forward,
            (storage::Forwarded, storage::Witness),
        )>,
    ) -> Vec<(CallId, (String, storage::Witness), CallRequest)> {
        let mut placed: Vec<(Asked, i64)> = Vec::with_capacity(waiting.len());
        let mut requests = Vec::with_capacity(waiting.len());
        for (carried, forward, (forwarded, witness)) in waiting {
            let (call, request) = match self.rejoining.remove(&carried.id) {
                Some(asked) => (asked.call, asked.request),
                None => (self.relaunched(), None),
            };
            let receipt = forward.receipt;
            requests.push((
                call,
                (carried.id.clone(), witness),
                CallRequest {
                    kind: binding::CallKind::Mutation,
                    name: carried.path.clone(),
                    args: carried.args.encode(),
                    stand: Stand::Any,
                    internal: false,
                    replay: receipt
                        .clone()
                        .map(|(mutation_id, owner)| storage::RunCall {
                            mutation_id,
                            owner,
                            carried: true,
                        }),
                    job: None,
                    landed: None,
                },
            ));
            let made = (maker.clone(), at);
            let asked = Asked::new(call, carried.path, carried.args, None, made)
                .arrived(Origin::Relaunched)
                .kept(receipt)
                .forwarded(remote::Forward {
                    mutation: carried.id,
                    replica: forward.replica,
                    partition: partition.to_owned(),
                    sends: remote::Sends::Call,
                });
            // docs/spec/sync/reset.md, Carried
            placed.push((Asked { request, ..asked }, forwarded.barrier));
        }
        // docs/spec/mutations/online.yaml, Offline; docs/spec/storage/outbox.md, Reconcile
        for (asked, _) in &placed {
            self.barriers.owe(asked.call);
        }
        let relaunched = placed
            .iter()
            .map(|(asked, barrier)| (asked.call, *barrier, Origin::Relaunched));
        self.barriers.place(relaunched);
        let ahead = self
            .deferred
            .iter()
            .take_while(|(asked, _)| asked.origin == Origin::Relaunched)
            .count();
        let since = self.deferred.split_off(ahead);
        self.deferred.append(&mut placed);
        self.deferred.sort_by_key(|(_, barrier)| *barrier);
        self.deferred.extend(since);
        #[cfg(feature = "counters")]
        {
            self.visits += (self.barriers.len() + self.deferred.len()) as u64;
        }
        self.stirred = true;
        requests
    }

    /// docs/spec/storage/end.md, Corrupt
    pub(crate) fn rejoins(&self, durable: &str) -> bool {
        self.rejoining.contains_key(durable)
    }

    /// docs/spec/storage/end.md, Corrupt; docs/spec/storage/outbox.md, Rot
    pub(crate) fn unread(&mut self, partition: &str) -> Vec<CallId> {
        let mut unread = Vec::new();
        self.rejoining.retain(|_, asked| {
            let elsewhere = asked
                .forward
                .as_ref()
                .is_some_and(|forward| forward.partition != partition);
            if !elsewhere {
                unread.push(asked.call);
            }
            elsewhere
        });
        unread
    }

    /// docs/spec/sync/reset.md, Carried; docs/spec/storage/end.md, Corrupt
    fn rejoin(&mut self) -> Vec<CallId> {
        let forwards = |asked: &mut Asked| asked.forward.is_some();
        let mut held: Vec<Asked> = self.mutations.extract_if(.., forwards).collect();
        let deferred = self.deferred.extract_if(.., |(asked, _)| forwards(asked));
        held.extend(deferred.map(|(asked, _)| asked));
        self.awaiting.parked.retain(|_, row| {
            held.extend(row.mutations.extract_if(.., forwards));
            !row.is_empty()
        });
        let mut calls = Vec::with_capacity(held.len());
        for asked in held {
            if let Some(forward) = &asked.forward {
                calls.push(asked.call);
                self.rejoining.insert(forward.mutation.clone(), asked);
            }
        }
        calls
    }

    /// docs/spec/storage/end.md, Corrupt
    pub(crate) fn unjoin(&mut self) -> Vec<CallId> {
        std::mem::take(&mut self.rejoining)
            .into_values()
            .map(|asked| asked.call)
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn answered(&mut self, calls: &[CallId]) -> bool {
        self.barriers.answered(calls)
    }

    /// docs/spec/sync/reset.md, Carried
    fn unplace(&mut self, named: Vec<(CallId, Option<String>, Origin)>) {
        self.barriers.unplace();
        let calls: BTreeSet<CallId> = named.iter().map(|(call, _, _)| *call).collect();
        let (anchored, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.deferred)
            .into_iter()
            .partition(|(asked, _)| calls.contains(&asked.call));
        self.deferred = kept;
        let mut anchored: BTreeMap<CallId, Asked> = anchored
            .into_iter()
            .map(|(asked, _)| (asked.call, asked))
            .collect();
        for (call, anchor, origin) in named {
            let placing = anchored
                .remove(&call)
                .map(Box::new)
                .map_or(Anchored::Sent { call, origin }, Anchored::Deferred);
            self.placing.push((anchor, placing));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn unnamed(&mut self) {
        let queued = self.barriers.queued();
        let named = queued.map(|(call, _, origin)| (call, None, origin));
        let named = named.collect();
        self.unplace(named);
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn barrier(&self) -> Option<i64> {
        self.barriers.first()
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn barred(&mut self) -> bool {
        self.barriers.moved()
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub(crate) const fn unbarred(&mut self) {
        self.barriers.untold();
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn settled(&mut self) {
        self.stirred |= !self.deferred.is_empty();
    }

    /// docs/spec/mutations/online.yaml, Barrier; docs/spec/fields/sealed.yaml, Unkeyed
    pub(crate) fn keyed(&mut self) {
        self.stirred |= self.forwards();
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub(crate) fn forwards(&self) -> bool {
        self.mutations.iter().any(Asked::forwards)
    }

    /// docs/spec/storage/durability.md, Sent
    fn unasked(&self) -> bool {
        let unasked = |(asked, _): &&(Asked, i64)| asked.fence.is_none();
        let forward = |(asked, _): &(Asked, i64)| asked.forward.is_some();
        self.deferred.iter().take_while(unasked).any(forward)
            || self.deferred.iter().rev().take_while(unasked).any(forward)
    }

    /// docs/spec/storage/durability.md, Asked, Sent
    fn asked(&mut self, fence: Option<u64>) {
        let Some(fence) = fence else {
            return;
        };
        let name = |(asked, _): &mut (Asked, i64)| {
            let unasked = asked.fence.is_none();
            if unasked {
                asked.fence = Some(fence);
            }
            unasked
        };
        let ahead = self
            .deferred
            .iter_mut()
            .map_while(|each| name(each).then_some(()));
        ahead.for_each(drop);
        let behind = self
            .deferred
            .iter_mut()
            .rev()
            .map_while(|each| name(each).then_some(()));
        behind.for_each(drop);
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) const fn owes(&self, changes: u32) -> bool {
        self.stirred || self.judged != changes
    }

    /// docs/spec/runtime/kernel.yaml, Mapped
    pub(crate) fn mapped(&mut self, table: &str, id: &str) {
        if self.awaiting.is_empty() {
            return;
        }
        if let Some(parked) = self.awaiting.take(&(table.to_owned(), id.to_owned())) {
            self.unpark(parked);
        }
    }

    fn unpark(&mut self, parked: impl Iterator<Item = Parked>) {
        for parked in parked {
            match parked {
                Parked::Action(asked) => {
                    self.waiting.insert(asked.call, asked);
                }
                Parked::Mutation(asked) => self.mutations.push(asked),
                Parked::Watch(watch) => {
                    if self.queries.contains_key(&watch) {
                        self.unsent.insert(watch);
                    }
                }
            }
        }
        self.stirred = true;
    }

    fn park(&mut self, row: (String, String), parked: Parked) {
        self.awaiting.park(row, parked);
    }

    /// docs/spec/runtime/kernel.yaml, Mapped
    pub(crate) fn uploaded(&mut self) {
        let start = ("_storage".to_owned(), String::new());
        let files: Vec<(String, String)> = self
            .awaiting
            .parked
            .range(start..)
            .map(|(file, _)| file)
            .take_while(|(table, _)| table == "_storage")
            .cloned()
            .collect();
        for file in files {
            if let Some(parked) = self.awaiting.take(&file) {
                self.unpark(parked);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned, Barred; docs/spec/mutations/online.yaml, Offline
    pub(crate) fn mutate(&mut self, asked: Asked, barrier: i64) {
        self.barriers.push(asked.call, barrier, asked.origin);
        self.deferred.push((asked, barrier));
        self.stirred = true;
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn unsent(&mut self, mut unsent: Vec<Asked>) {
        if unsent.is_empty() {
            return;
        }
        unsent.append(&mut self.mutations);
        // docs/spec/patterns.yaml, Subject
        unsent.sort_by_key(|asked| asked.call);
        self.mutations = unsent;
        self.stirred = true;
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn watch(&mut self, watch: u32, request: &CallRequest, args: Value) {
        self.queries.insert(
            watch,
            Query {
                path: request.name.clone(),
                args,
                stand: request.stand.clone(),
            },
        );
        self.unsent.insert(watch);
        self.stirred = true;
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn request(&self, watch: u32) -> Option<CallRequest> {
        let query = self.queries.get(&watch)?;
        Some(CallRequest {
            kind: binding::CallKind::Query,
            name: query.path.clone(),
            args: query.args.encode(),
            stand: query.stand.clone(),
            internal: false,
            replay: None,
            job: None,
            landed: None,
        })
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn unwatch(&mut self, watch: u32) -> bool {
        self.unsent.remove(&watch);
        self.queries.remove(&watch).is_some()
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn started(&mut self) {
        self.barriers.untold();
        self.unsent = self.queries.keys().copied().collect();
        self.stir();
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn refused(&mut self) {
        self.unsent = self.queries.keys().copied().collect();
        self.stirred = true;
    }

    /// docs/spec/patterns.yaml, Subject
    pub(crate) fn told(&mut self) {
        self.waiting.append(&mut self.sessions);
        self.stirred = true;
    }

    /// docs/spec/patterns.yaml, Subject
    pub(crate) fn returned(&mut self, actions: Vec<Asked>) {
        if actions.is_empty() {
            return;
        }
        self.sessions
            .extend(actions.into_iter().map(|asked| (asked.call, asked)));
        self.stirred = true;
    }

    pub(crate) fn abandon(&mut self, call: CallId) -> bool {
        self.waiting.remove(&call).is_some()
            || self.sessions.remove(&call).is_some()
            || self.awaiting.abandon(call)
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned; docs/spec/sync/reset.md, Carried
    pub(crate) fn carry(&mut self, ended: &mut Self) {
        self.barriers.carry(&mut ended.barriers);
        // docs/spec/storage/durability.md, Sent
        let placing = ended.placing.drain(..);
        self.placing
            .extend(placing.map(|(anchor, placing)| match placing {
                Anchored::Deferred(asked) => {
                    (anchor, Anchored::Deferred(Box::new(asked.unfenced())))
                }
                sent @ Anchored::Sent { .. } => (anchor, sent),
            }));
        let deferred = ended.deferred.drain(..);
        self.deferred
            .extend(deferred.map(|(asked, at)| (asked.unfenced(), at)));
        self.rejoining.append(&mut ended.rejoining);
        for parked in ended.awaiting.drain() {
            match parked {
                Parked::Action(asked) => {
                    self.waiting.insert(asked.call, asked);
                }
                Parked::Mutation(asked) => self.mutations.push(asked),
                Parked::Watch(_) => {}
            }
        }
        self.waiting.append(&mut ended.waiting);
        self.waiting.append(&mut ended.sessions);
        self.mutations.append(&mut ended.mutations);
        self.relaunches = self.relaunches.max(ended.relaunches);
        self.stirred = true;
    }

    /// docs/spec/patterns.yaml, Subject
    fn leave(&mut self, identity: &Identity, speaks: Option<&Maker>) -> Vec<(CallId, bool)> {
        #[cfg(feature = "counters")]
        {
            self.visits += (self.mutations.len()
                + self.deferred.len()
                + self.rejoining.len()
                + self.awaiting.parked.len()
                + self.waiting.len()
                + self.sessions.len()
                + self.placing.len()) as u64;
        }
        let mut left = Vec::new();
        let mut stays = |asked: &mut Asked| asked.stays(identity, speaks, &mut left);
        self.mutations.retain_mut(&mut stays);
        self.deferred.retain_mut(|(asked, _)| stays(asked));
        self.rejoining.retain(|_, asked| stays(asked));
        let Rows {
            parked, actions, ..
        } = &mut self.awaiting;
        parked.retain(|_, row| {
            row.actions.retain(|call, asked| {
                stays(asked) || {
                    actions.remove(call);
                    false
                }
            });
            row.mutations.retain_mut(&mut stays);
            !row.is_empty()
        });
        self.waiting.retain(|_, asked| stays(asked));
        self.sessions.retain(|_, asked| stays(asked));
        self.placing.retain_mut(|(_, placing)| match placing {
            Anchored::Deferred(asked) => stays(asked),
            Anchored::Sent { .. } => true,
        });
        left
    }

    /// docs/spec/patterns.yaml, Readable
    pub(crate) fn waiting(&self) -> (usize, usize) {
        (
            self.mutations.len() + self.deferred.len(),
            self.sessions.len(),
        )
    }

    /// docs/spec/patterns.yaml, Readable
    pub(crate) fn oldest(&self) -> Option<f64> {
        self.mutations
            .iter()
            .chain(self.deferred.iter().map(|(asked, _)| asked))
            .chain(self.sessions.values())
            .map(|asked| asked.at)
            .reduce(f64::min)
    }

    #[cfg(feature = "counters")]
    fn visit(&mut self) {
        self.visits += 1;
    }

    pub(crate) fn quiet(&self) -> bool {
        self.waiting.is_empty()
            && self.sessions.is_empty()
            && self.awaiting.is_empty()
            && self.mutations.is_empty()
            && self.deferred.is_empty()
            && !self.placing()
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    fn placing(&self) -> bool {
        self.placing
            .iter()
            .any(|(_, placing)| matches!(placing, Anchored::Deferred(_)))
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    fn unplaced(&self) -> bool {
        !self.rejoining.is_empty() || self.placing()
    }
}

#[derive(Clone, Copy)]
enum Deployed {
    None,
    Reachable,
    /// docs/spec/runtime/kernel.yaml, Sessioned
    Refused,
}

/// docs/spec/runtime/kernel.yaml, Sessioned; docs/spec/sync/hosted.yaml, Indeterminate, Wait
pub(crate) fn answer(path: &str, end: Result<ActionEnd, RemoteError>, closing: bool) -> CoreAnswer {
    match end {
        Ok(ActionEnd::Answered(result)) => answered(path, &result),
        Ok(ActionEnd::Lost) if closing => indeterminate(),
        Ok(ActionEnd::Lost) => threw(path, LOST.to_owned(), None),
        Err(error) => CoreAnswer::Failed {
            failure: Failure::from(error),
        },
    }
}

/// docs/spec/runtime/kernel.yaml, Sessioned
pub(crate) fn answered(path: &str, result: &remote::sync::FunctionResult) -> CoreAnswer {
    match result {
        remote::sync::FunctionResult::Value(_) => CoreAnswer::Returned {
            value: result.encoded().unwrap_or_default(),
        },
        remote::sync::FunctionResult::ConvexError(error) => {
            threw(path, error.message.clone(), Some(error.data.clone()))
        }
        remote::sync::FunctionResult::ErrorMessage(message) => threw(path, message.clone(), None),
    }
}

pub(crate) fn threw(path: &str, message: String, data: Option<Value>) -> CoreAnswer {
    CoreAnswer::Threw {
        failure: Failure {
            code: None,
            refusal: None,
            message,
            name: None,
            data,
            path: Some(path.to_owned()),
        },
    }
}

/// docs/spec/runtime/kernel.yaml, Mapped
fn map(store: &storage::Step<'_>, args: &Value) -> Result<Mapped, StorageError> {
    loop {
        let mut swapped = args.clone();
        let mut blocked = Vec::new();
        swap(store, &mut swapped, &mut blocked)?;
        if blocked.is_empty() {
            return Ok(Mapped::Ready(swapped));
        }
        let mut moved = false;
        let mut pending = None;
        for (table, filing) in blocked {
            if store.ids().pending(&table, filing.id())? {
                pending.get_or_insert_with(|| (table, filing.into_id()));
                continue;
            }
            let Some(id) = value::RowId::decode(filing.id()) else {
                return Ok(Mapped::Unmapped);
            };
            if store.ids().resolve(&table, id)?.hosted().is_none() {
                return Ok(Mapped::Unmapped);
            }
            moved = true;
        }
        if let (false, Some(row)) = (moved, pending) {
            return Ok(Mapped::Queued(row));
        }
    }
}

fn swap(
    store: &storage::Step<'_>,
    value: &mut Value,
    blocked: &mut Vec<(String, Locus<'static>)>,
) -> Result<(), StorageError> {
    match value {
        Value::String(text) => {
            let Some(id) = value::RowId::decode(text) else {
                return Ok(());
            };
            let Some(table) = id.table() else {
                return Ok(());
            };
            // docs/spec/sync/hosted.yaml, Ids
            let minted = matches!(id, value::RowId::Minted { .. });
            let filing = store.ids().resolve(table, id)?;
            let lost = minted && table == "_storage" && matches!(filing, Locus::Unbound { .. });
            if lost || matches!(filing, Locus::Minted { hosted: None, .. }) {
                blocked.push((table.to_owned(), filing.into_owned()));
            } else if let Some(hosted) = filing.hosted() {
                *text = hosted;
            }
        }
        Value::Array(items) => {
            for item in items {
                swap(store, item, blocked)?;
            }
        }
        Value::Object(fields) => {
            for field in fields.values_mut() {
                swap(store, field, blocked)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn undeployed() -> CoreAnswer {
    crate::failed(&Failure::coded(
        "EMBEDDED_OFFLINE",
        "This Convex function requires a configured hosted deployment.",
    ))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unreachable() -> CoreAnswer {
    crate::failed(&Failure::coded(
        "EMBEDDED_OFFLINE",
        "The deployment is not reachable, so the action cannot run.",
    ))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unmapped() -> CoreAnswer {
    crate::failed(&Failure::coded(
        "EMBEDDED_DEPENDENCY_FAILED",
        "A local ID will never map to Convex: no pending insert or upload names it.",
    ))
}

/// docs/spec/storage/end.md, Corrupt; docs/spec/storage/close.md, Settled
pub(crate) fn unanswered(sent: bool, refused: StorageError) -> CoreAnswer {
    if sent {
        indeterminate()
    } else {
        crate::failed(&refused.into())
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn indeterminate() -> CoreAnswer {
    crate::failed(&lost())
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn lost() -> Failure {
    Failure::coded(
        "EMBEDDED_HOSTED_INDETERMINATE",
        "The deployment's function did not return a definitive result before its session ended.",
    )
}

pub(crate) fn kept(replay: &storage::RunCall) -> (String, String) {
    (replay.mutation_id.clone(), replay.owner.clone())
}

/// docs/spec/storage/end.md, Corrupt
#[cold]
#[optimize(size)]
#[inline(never)]
fn ended() -> CoreAnswer {
    CoreAnswer::Failed {
        failure: Failure::from(StorageError::Ended),
    }
}
