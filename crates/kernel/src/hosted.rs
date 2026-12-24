//! docs/spec/runtime/kernel.yaml, Sessioned, Mapped; docs/spec/sync/hosted.yaml, Action

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use binding::{CallRequest, CoreAnswer, Failure, Stand};
use remote::{ActionEnd, RemoteError};
use storage::{Carried, EmbeddedStore, Locus, StorageError};
use value::{Time, Value};

use crate::calls::{CallId, Origin};
use crate::{ClientState, Core};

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
}

impl Asked {
    pub(crate) const fn new(
        call: CallId,
        path: String,
        args: Value,
        provider: Option<u32>,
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

    /// docs/spec/sync/auth/partitions.yaml, Unpushed
    fn stays(&self, partition: &str, left: &mut Vec<CallId>) -> bool {
        let leaves = self
            .forward
            .as_ref()
            .is_some_and(|forwarding| forwarding.partition != partition);
        if leaves {
            left.push(self.call);
        }
        !leaves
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

/// docs/spec/runtime/kernel.yaml, Gauged, Mapped
#[cfg(feature = "counters")]
pub struct Abandoned {
    rows: Rows,
    calls: u32,
}

#[cfg(feature = "counters")]
impl Abandoned {
    #[must_use]
    pub fn new(calls: u32) -> Self {
        Self {
            rows: Rows::default(),
            calls,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gauged, Mapped
    pub fn abandon(&mut self) -> u64 {
        let row = ("notes".to_owned(), "minted".to_owned());
        for call in 1..=self.calls {
            let asked = Asked::new(
                CallId::Made(call),
                "actions:echo".to_owned(),
                Value::Null,
                None,
            );
            self.rows.park(row.clone(), Parked::Action(asked));
            self.rows.park(row.clone(), Parked::Watch(call));
        }
        for call in 1..=self.calls {
            self.rows.abandon(CallId::Made(call));
        }
        self.rows.visits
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
            for (call, (durable, _), _) in hosted.relaunch("", batch.map(placed).collect()) {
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
    barriers: VecDeque<(CallId, i64, Origin)>,
    barred: BTreeSet<CallId>,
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
    Deferred(Asked),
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
    Refused,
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
    pub(crate) fn ask(&mut self, call: CallId, path: String, args: Value, provider: Option<u32>) {
        self.waiting
            .insert(call, Asked::new(call, path, args, provider));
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
        partition: &str,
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
                    replay: receipt.clone().map(|(mutation_id, owner)| binding::Replay {
                        mutation_id,
                        owner,
                        carried: true,
                    }),
                    job: None,
                    landed: None,
                },
            ));
            let asked = Asked::new(call, carried.path, carried.args, None)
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
        let ahead = self
            .barriers
            .iter()
            .take_while(|(_, _, origin)| *origin == Origin::Relaunched)
            .count();
        let since = self.barriers.split_off(ahead);
        let mut barriers: Vec<(CallId, i64, Origin)> = self.barriers.drain(..).collect();
        barriers.extend(
            placed
                .iter()
                .map(|(asked, barrier)| (asked.call, *barrier, Origin::Relaunched)),
        );
        barriers.sort_by_key(|(_, barrier, _)| *barrier);
        self.barred
            .extend(placed.iter().map(|(asked, _)| asked.call));
        self.barriers = barriers.into_iter().chain(since).collect();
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

    /// docs/spec/storage/end.md, Corrupt; docs/spec/storage/outbox.md, Damaged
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
        let mut held = false;
        for call in calls {
            held |= self.barred.remove(call);
        }
        while let Some((call, _, _)) = self.barriers.front() {
            if self.barred.contains(call) {
                break;
            }
            self.barriers.pop_front();
        }
        held
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn barrier(&self) -> Option<i64> {
        self.barriers.front().map(|first| first.1)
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
        self.barriers.push_back((asked.call, barrier, asked.origin));
        self.barred.insert(asked.call);
        self.deferred.push((asked, barrier));
        self.stirred = true;
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn unsent(&mut self, mut unsent: Vec<Asked>) {
        if unsent.is_empty() {
            return;
        }
        unsent.append(&mut self.mutations);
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
        self.unsent = self.queries.keys().copied().collect();
        self.ended();
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn refused(&mut self) {
        self.unsent = self.queries.keys().copied().collect();
        self.stirred = true;
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn ended(&mut self) {
        self.waiting.append(&mut self.sessions);
        self.stirred = true;
    }

    pub(crate) fn abandon(&mut self, call: CallId) -> bool {
        self.waiting.remove(&call).is_some()
            || self.sessions.remove(&call).is_some()
            || self.awaiting.abandon(call)
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned; docs/spec/sync/reset.md, Carried
    pub(crate) fn carry(&mut self, ended: &mut Self) {
        self.barred
            .extend(ended.placing.iter().map(|(_, placing)| placing.call()));
        // docs/spec/storage/durability.md, Sent
        let placing = ended.placing.drain(..);
        self.placing
            .extend(placing.map(|(anchor, placing)| match placing {
                Anchored::Deferred(asked) => (anchor, Anchored::Deferred(asked.unfenced())),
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

    /// docs/spec/sync/auth/partitions.yaml, Unpushed; docs/spec/sync/auth/switch.yaml, `PartitionedLane`
    fn leave(&mut self, partition: &str) -> Vec<CallId> {
        #[cfg(feature = "counters")]
        {
            self.visits += (self.mutations.len()
                + self.deferred.len()
                + self.rejoining.len()
                + self.awaiting.parked.len()) as u64;
        }
        let mut left = Vec::new();
        self.mutations
            .retain(|asked| asked.stays(partition, &mut left));
        self.deferred
            .retain(|(asked, _)| asked.stays(partition, &mut left));
        self.rejoining
            .retain(|_, asked| asked.stays(partition, &mut left));
        self.awaiting.parked.retain(|_, row| {
            row.mutations
                .retain(|asked| asked.stays(partition, &mut left));
            !row.is_empty()
        });
        left
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn waiting(&self) -> usize {
        self.mutations.len() + self.deferred.len()
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn visits(&self) -> u64 {
        self.visits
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

impl Core {
    /// docs/spec/runtime/kernel.yaml, Sessioned
    #[inline(never)]
    pub(crate) fn send_hosted(&mut self, now: Time) {
        // docs/spec/runtime/kernel.yaml, Sessioned
        if self.reconciling() || self.copying() || !self.is_open() && self.carrying() {
            return;
        }
        if self.hosted.unplaced() && self.is_open() && self.handlers.is_none() && !self.routing() {
            self.unplaced();
            return;
        }
        let stirred = std::mem::take(&mut self.hosted.stirred);
        let moved = std::mem::replace(&mut self.hosted.judged, self.calls.changes())
            != self.calls.changes();
        if !stirred && !moved {
            return;
        }
        let open = self.is_open();
        let deployed = self.deployed(now);
        if stirred {
            self.send_lookups();
            self.send_actions(open, deployed);
            self.send_deferred(open, deployed);
            self.send_mutations(open, deployed);
        }
        self.send_queries(open, deployed);
    }

    /// docs/spec/fields/sealed.yaml, Looked
    fn send_lookups(&mut self) {
        if let ClientState::Active(client) = &mut self.client
            && client.running()
        {
            for rows in self.calls.unasked() {
                client.lookup(rows);
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn looked(&mut self, looked: Vec<crate::client::Looked>) {
        for (rows, answer) in looked {
            let named = match answer {
                Ok(remote::Answered::Looked(named)) => named,
                Err(RemoteError::Closed | RemoteError::Exited(_)) => {
                    self.calls.unlooked(rows);
                    self.hosted.stir();
                    continue;
                }
                Err(error) if crate::handlers::crossed(&error) => {
                    self.calls.exceeded(rows);
                    self.hosted.keyed();
                    continue;
                }
                _ => vec![remote::Named::Unnamed; rows.len()],
            };
            let maps: Vec<storage::RemoteIdMap> = rows
                .iter()
                .zip(&named)
                .filter_map(|((table, row), named)| match named {
                    remote::Named::Lineage(lineage) => Some(storage::RemoteIdMap {
                        table: table.clone(),
                        server_document_id: row.clone(),
                        local_document_id: lineage.clone(),
                    }),
                    remote::Named::Unnamed | remote::Named::Refused(_) => None,
                })
                .collect();
            let filed = self
                .stored(&mut |step| step.id().name(&maps))
                .map(|mut pairs| {
                    let renamed: Vec<_> = pairs.moved().collect();
                    self.watches
                        .placed(&renamed, &mut self.outbox, &mut self.broken);
                });
            let mapped = rows
                .into_iter()
                .zip(&named)
                .map(|(row, named)| {
                    let lineage = matches!(named, remote::Named::Lineage(_));
                    (row, lineage && filed.is_ok())
                })
                .collect();
            if let Err(error) = filed {
                self.outbox.effect(&binding::CoreEffect::Trace {
                    span: "store.looked".to_owned(),
                    failure: Failure::from(error),
                });
            }
            self.calls.looked(mapped);
            self.hosted.keyed();
        }
    }

    /// docs/spec/sync/hosted.yaml, Ids
    fn send_actions(&mut self, open: bool, deployed: Deployed) {
        if !open || matches!(deployed, Deployed::None | Deployed::Refused) {
            for parked in self.hosted.awaiting.drain() {
                match parked {
                    Parked::Action(asked) => {
                        self.hosted.waiting.insert(asked.call, asked);
                    }
                    Parked::Mutation(asked) => self.hosted.mutations.push(asked),
                    Parked::Watch(watch) => {
                        self.hosted.unsent.insert(watch);
                    }
                }
            }
            let sessions = std::mem::take(&mut self.hosted.sessions);
            self.hosted.waiting.extend(sessions);
        }
        for asked in std::mem::take(&mut self.hosted.waiting).into_values() {
            #[cfg(feature = "counters")]
            self.hosted.visit();
            if self.unsent(open, deployed, &asked) {
                continue;
            }
            let mapped = mapped(
                &mut self.broken,
                &mut self.budgets.hosted,
                &self.store,
                asked.args(),
            );
            let mapped = match mapped {
                Ok(mapped) => mapped,
                Err(error) => {
                    let failure = Failure::from(error);
                    self.settle(asked.call, CoreAnswer::Failed { failure });
                    continue;
                }
            };
            let Some(asked) = self.map_args(asked, mapped, Parked::Action) else {
                continue;
            };
            let (Args::Given(args) | Args::Mapped(args)) = asked.args;
            match (&mut self.client, deployed) {
                (_, Deployed::None) => {
                    self.outbox
                        .settle((&self.store, &mut self.broken), asked.call, undeployed());
                }
                (ClientState::Active(client), _) if client.running() => {
                    client.action(asked.call, asked.path, args, asked.provider);
                }
                (_, Deployed::Reachable) => {
                    self.hosted.sessions.insert(
                        asked.call,
                        Asked {
                            args: Args::Mapped(args),
                            ..asked
                        },
                    );
                }
                (_, Deployed::Unreachable) => {
                    self.outbox
                        .settle((&self.store, &mut self.broken), asked.call, unreachable());
                }
                (_, Deployed::Refused) => {
                    let refusal = self.refusal();
                    self.outbox
                        .settle((&self.store, &mut self.broken), asked.call, refusal);
                }
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/mutations/online.yaml, Barrier; docs/spec/fields/log.yaml, Wedged
    fn send_deferred(&mut self, open: bool, deployed: Deployed) {
        if !open {
            self.hosted.placing.clear();
        }
        if self.hosted.deferred.is_empty() {
            return;
        }
        // docs/spec/mutations/online.yaml, Offline
        if !open || matches!(deployed, Deployed::None | Deployed::Refused) {
            let (mut forwarded, mut waiting) = (Vec::new(), Vec::new());
            for (asked, barrier) in std::mem::take(&mut self.hosted.deferred) {
                // docs/spec/mutations/online.yaml, Offline
                if open && matches!(deployed, Deployed::None) && self.outbox.lays(asked.call) {
                    waiting.push((asked, barrier));
                } else if asked.forward.is_some() {
                    forwarded.push(asked.call);
                } else {
                    self.hosted.mutations.push(asked);
                }
            }
            self.hosted.deferred = waiting;
            if open {
                self.calls.recall(&forwarded);
            }
            return self.unbar(&forwarded);
        }
        // docs/spec/storage/durability.md, Asked, Sent
        let unasked = self.hosted.unasked();
        let held = (&*self.store, &mut self.broken);
        let read = self.hosted.read(held, &mut self.budgets.low, |step| {
            #[cfg(feature = "counters")]
            storage::owed("low")?;
            let (low, _) = step.remote().envelope().span()?;
            let fence = if unasked {
                Some(step.wal().fence_after()?)
            } else {
                None
            };
            Ok((low, fence, step.wal().fences()?))
        });
        let Some((low, fence, fences)) = read else {
            return;
        };
        self.hosted.asked(fence);
        let ready = self
            .hosted
            .deferred
            .iter()
            .take_while(|(asked, barrier)| {
                low.is_none_or(|low| low > *barrier) && asked.synced(fences)
            })
            .count();
        if ready == 0 {
            return;
        }
        let held = (&*self.store, &mut self.broken);
        let unshown = self.hosted.read(held, &mut self.budgets.unshown, |step| {
            #[cfg(feature = "counters")]
            storage::owed("unshown")?;
            step.fields().unshown(1).map(|rows| !rows.is_empty())
        });
        let Some(owed) = unshown else {
            return;
        };
        if owed {
            let Some(wedged) = self.replication.wedged() else {
                return;
            };
            let answer = crate::failed(&Failure {
                refusal: wedged.refusal.clone(),
                ..Failure::coded(&wedged.code, wedged.message.clone())
            });
            let calls: Vec<CallId> = self
                .hosted
                .deferred
                .drain(..ready)
                .map(|(asked, _)| asked.call)
                .collect();
            return self.refuse_unsent(&calls, &answer);
        }
        let sent: Vec<Asked> = self
            .hosted
            .deferred
            .drain(..ready)
            .map(|(asked, _)| asked)
            .collect();
        for asked in &sent {
            self.calls.sent(asked.call);
        }
        self.hosted.mutations.extend(sent);
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    pub(super) fn place_hosted(
        hosted: &mut Hosted,
        store: &storage::Step<'_>,
    ) -> Result<(), StorageError> {
        if hosted.placing.is_empty() {
            return Ok(());
        }
        let envelope = store.remote().envelope();
        let placed = envelope.span().and_then(|(_, high)| {
            hosted
                .placing
                .iter()
                .map(|(anchor, _)| {
                    let seq = match anchor {
                        Some(id) => envelope.seq(id)?,
                        None => None,
                    };
                    Ok(seq.map_or(high, |seq| seq - 1))
                })
                .collect::<Result<Vec<i64>, StorageError>>()
        })?;
        // docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
        let relaunched = |origin: Origin| origin == Origin::Relaunched;
        let ahead = hosted.barriers.iter();
        let ahead = ahead.take_while(|each| relaunched(each.2)).count();
        let since = hosted.barriers.split_off(ahead);
        let mut barriers = Vec::from(std::mem::replace(&mut hosted.barriers, since));
        let ahead = hosted.deferred.iter();
        let ahead = ahead.take_while(|(asked, _)| relaunched(asked.origin));
        let since = hosted.deferred.split_off(ahead.count());
        let mut deferred = std::mem::replace(&mut hosted.deferred, since);
        for ((_, placing), barrier) in std::mem::take(&mut hosted.placing).into_iter().zip(placed) {
            let call = placing.call();
            if hosted.barred.contains(&call) {
                barriers.push((call, barrier, placing.origin()));
            }
            if let Anchored::Deferred(asked) = placing {
                deferred.push((asked, barrier));
            }
        }
        barriers.sort_by_key(|(call, barrier, _)| (*barrier, *call));
        deferred.sort_by_key(|(asked, barrier)| (*barrier, asked.call));
        let mut barriers = VecDeque::from(barriers);
        barriers.append(&mut hosted.barriers);
        hosted.barriers = barriers;
        deferred.append(&mut hosted.deferred);
        hosted.deferred = deferred;
        store.barrier().hold(hosted.barrier());
        hosted.stirred = true;
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    pub(super) fn anchor(&mut self, step: &storage::Step<'_>) -> Result<(), StorageError> {
        let envelope = step.remote().envelope();
        let barred = &self.hosted.barred;
        let named = self
            .hosted
            .barriers
            .iter()
            .filter(|(call, _, _)| barred.contains(call))
            .map(|(call, barrier, origin)| {
                let anchor = envelope.past(*barrier)?.map(|(_, mutation)| mutation);
                Ok((*call, anchor, *origin))
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        self.hosted.barriers.clear();
        let (anchored, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.hosted.deferred)
            .into_iter()
            .partition(|(asked, _)| named.iter().any(|(call, _, _)| *call == asked.call));
        self.hosted.deferred = kept;
        let mut anchored: BTreeMap<CallId, Asked> = anchored
            .into_iter()
            .map(|(asked, _)| (asked.call, asked))
            .collect();
        for (call, anchor, origin) in named {
            let placing = anchored
                .remove(&call)
                .map_or(Anchored::Sent { call, origin }, Anchored::Deferred);
            self.hosted.placing.push((anchor, placing));
        }
        Ok(())
    }

    /// docs/spec/sync/reset.md, Carried; docs/spec/storage/end.md, Corrupt
    pub(super) fn rejoin(&mut self) {
        let calls = self.hosted.rejoin();
        self.unsend(&calls);
    }

    /// docs/spec/storage/end.md, Corrupt
    pub(super) fn unanchored(&mut self) {
        let unkept: Vec<CallId> = std::mem::take(&mut self.hosted.deferred)
            .into_iter()
            .map(|(asked, _)| asked.call)
            .collect();
        self.refuse_unsent(&unkept, &ended());
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    fn unplaced(&mut self) {
        let answer = crate::dispatch::answer_of(crate::handlers::Ran::unready().done);
        let forwarded = self.hosted.unjoin();
        self.refuse_unsent(&forwarded, &answer);
        self.place();
    }

    /// docs/spec/sync/auth/partitions.yaml, Unpushed; docs/spec/sync/auth/switch.yaml, `PartitionedLane`; docs/spec/sync/reset.md, Carried
    pub(crate) fn fence_left(&mut self, unsent: Vec<Asked>) {
        self.hosted.unsent(unsent);
        if self.reopen == crate::Reopen::Held {
            return;
        }
        let left: Vec<CallId> = self
            .hosted
            .leave(self.calls.partition())
            .into_iter()
            .filter(|call| self.outbox.unforward(*call))
            .collect();
        self.refuse_unsent(&left, &CoreAnswer::Left);
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    fn refuse_unsent(&mut self, calls: &[CallId], answer: &CoreAnswer) {
        if calls.is_empty() {
            return;
        }
        for call in calls {
            self.outbox
                .settle((&self.store, &mut self.broken), *call, answer.clone());
        }
        self.unsend(calls);
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    fn unsend(&mut self, calls: &[CallId]) {
        if calls.is_empty() {
            return;
        }
        let refused: BTreeSet<CallId> = calls.iter().copied().collect();
        for call in calls {
            self.calls.sent(*call);
        }
        self.deferred.retain(|(call, ..)| !refused.contains(call));
        self.hosted
            .placing
            .retain(|(_, placing)| !refused.contains(&placing.call()));
        self.unbar(calls);
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/mutations/online.yaml, Barrier
    pub(crate) fn bar(&mut self, call: CallId) {
        self.store.barrier().hold(self.hosted.barrier());
        self.replication.owe();
        self.outbox.track(call);
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn unbar(&mut self, calls: &[CallId]) {
        if self.hosted.answered(calls) {
            self.store.barrier().hold(self.hosted.barrier());
            self.replication.owe();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    fn unsent(&mut self, open: bool, deployed: Deployed, asked: &Asked) -> bool {
        let call = asked.call;
        if !open {
            let answer = unanswered(asked.sent(), self.refused());
            self.outbox
                .settle((&self.store, &mut self.broken), call, answer);
            return true;
        }
        let answer = match deployed {
            // docs/spec/mutations/online.yaml, Offline
            Deployed::None if self.outbox.lays(call) => return false,
            Deployed::None => undeployed(),
            Deployed::Refused => self.refusal(),
            Deployed::Reachable | Deployed::Unreachable => return false,
        };
        self.outbox
            .settle((&self.store, &mut self.broken), call, answer);
        true
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    fn send_mutations(&mut self, open: bool, deployed: Deployed) {
        let mut unsent = std::mem::take(&mut self.hosted.mutations).into_iter();
        while let Some(asked) = unsent.next() {
            #[cfg(feature = "counters")]
            self.hosted.visit();
            if self.unsent(open, deployed, &asked) {
                continue;
            }
            let running = matches!(&self.client, ClientState::Active(client) if client.running());
            if !running {
                self.hosted.mutations.push(asked);
                continue;
            }
            // docs/spec/mutations/online.yaml, Barrier
            let asked = match self.plain(&asked) {
                Plain::Sent => asked,
                Plain::Refused => asked.refusing(remote::Refusal::Sealed),
                Plain::Waits => return self.hosted.hold(asked, unsent),
            };
            let asked = if matches!(asked.args, Args::Mapped(_)) {
                asked
            } else {
                let held = (&*self.store, &mut self.broken);
                let mapped = self.hosted.read(held, &mut self.budgets.mapped, |step| {
                    #[cfg(feature = "counters")]
                    storage::owed("mapped")?;
                    map(step, asked.args())
                });
                let Some(mapped) = mapped else {
                    return self.hosted.hold(asked, unsent);
                };
                let Some(asked) = self.map_args(asked, mapped, Parked::Mutation) else {
                    continue;
                };
                asked
            };
            if let ClientState::Active(client) = &mut self.client {
                let witness = self.outbox.witness(asked.call);
                client.mutation(asked, witness);
            }
        }
    }

    /// docs/spec/mutations/online.yaml, Barrier; docs/spec/fields/sealed.yaml, Unkeyed
    fn plain(&mut self, asked: &Asked) -> Plain {
        if !asked.forwards() {
            return Plain::Sent;
        }
        let seals = self.handlers.as_ref().map(|handlers| {
            handlers.declares(&asked.path) && handlers.seals(&asked.path, &asked.args().encode())
        });
        if seals == Some(false) {
            return Plain::Sent;
        }
        // docs/spec/sync/sealer.yaml, Stood
        self.stand_keys();
        let Some(handlers) = &self.handlers else {
            return Plain::Waits;
        };
        let sealer = &mut self.outbox.sealer;
        let held = (&*self.store, &mut self.broken);
        let keyless = self.hosted.read(held, &mut self.budgets.plain, |step| {
            #[cfg(feature = "counters")]
            storage::owed("plain")?;
            Ok(handlers.keyless((step, sealer), &asked.path, asked.args()))
        });
        let Some(keyless) = keyless else {
            return Plain::Waits;
        };
        match keyless {
            Ok(true) => Plain::Sent,
            Ok(false) => Plain::Refused,
            Err(_) if !self.reaches() => Plain::Waits,
            Err(unsealed) => match unsealed.unready {
                Some(loading) if self.calls.parks(&loading) == crate::calls::Parks::Parked => {
                    self.send_lookups();
                    Plain::Waits
                }
                _ => Plain::Refused,
            },
        }
    }

    /// docs/spec/runtime/kernel.yaml, Mapped
    fn map_args(
        &mut self,
        asked: Asked,
        mapped: Mapped,
        park: fn(Asked) -> Parked,
    ) -> Option<Asked> {
        match mapped {
            Mapped::Ready(args) => Some(asked.with(args)),
            Mapped::Queued(row) => {
                self.hosted.park(row, park(asked));
                None
            }
            Mapped::Unmapped => {
                self.outbox
                    .settle((&self.store, &mut self.broken), asked.call, unmapped());
                None
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    fn send_queries(&mut self, open: bool, deployed: Deployed) {
        if !open {
            return;
        }
        let unsent = std::mem::take(&mut self.hosted.unsent);
        for watch in unsent {
            #[cfg(feature = "counters")]
            self.hosted.visit();
            let Some(query) = self.hosted.queries.get(&watch) else {
                continue;
            };
            match (&mut self.client, deployed) {
                (_, Deployed::None) => {
                    let at = self.watches.at();
                    self.outbox.publish(
                        (&self.store, &mut self.broken),
                        watch,
                        at,
                        Some(undeployed()),
                    );
                }
                (ClientState::Active(client), _)
                    if client.running() && self.calls.serves(&query.stand) =>
                {
                    let path = query.path.clone();
                    let provider = crate::provider_of(&query.stand);
                    match mapped(
                        &mut self.broken,
                        &mut self.budgets.hosted,
                        &self.store,
                        &query.args,
                    ) {
                        Ok(Mapped::Ready(args)) => client.subscribe(watch, path, args, provider),
                        Ok(Mapped::Queued(row)) => self.hosted.park(row, Parked::Watch(watch)),
                        Ok(Mapped::Unmapped) => {
                            let at = self.watches.at();
                            self.outbox.publish(
                                (&self.store, &mut self.broken),
                                watch,
                                at,
                                Some(unmapped()),
                            );
                        }
                        Err(error) => {
                            let at = self.watches.at();
                            let failure = Failure::from(error);
                            self.outbox.publish(
                                (&self.store, &mut self.broken),
                                watch,
                                at,
                                Some(CoreAnswer::Failed { failure }),
                            );
                        }
                    }
                }
                (_, Deployed::Refused) => {
                    let at = self.watches.at();
                    let refusal = self.refusal();
                    self.outbox
                        .publish((&self.store, &mut self.broken), watch, at, Some(refusal));
                }
                _ => {
                    self.hosted.unsent.insert(watch);
                }
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    fn refusal(&self) -> CoreAnswer {
        self.terminal().map_or_else(unreachable, crate::failed)
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    fn deployed(&mut self, now: Time) -> Deployed {
        if !self.configured() {
            return Deployed::None;
        }
        if self.terminal().is_some() {
            return Deployed::Refused;
        }
        let running = matches!(&self.client, ClientState::Active(client) if !client.ended());
        if running || self.startable(now) {
            Deployed::Reachable
        } else {
            Deployed::Unreachable
        }
    }
}

#[derive(Clone, Copy)]
enum Deployed {
    None,
    Reachable,
    Unreachable,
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
fn mapped(
    broken: &mut crate::broken::Broken,
    slot: &mut storage::Owed<()>,
    store: &EmbeddedStore,
    args: &Value,
) -> Result<Mapped, StorageError> {
    let mut result = Err(StorageError::Ended);
    let took = crate::broken::Broken::held(broken.own(
        store,
        crate::broken::Asked::Somebody,
        slot,
        |step| {
            result = map(step, args);
            Ok(())
        },
    ));
    match took {
        Ok(()) => result,
        Err(error) => Err(error.unwrap_or(StorageError::Ended)),
    }
}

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
            if store.id().pending(&table, &filing)? {
                pending.get_or_insert_with(|| (table, filing.into_id()));
                continue;
            }
            let Some(id) = value::RowId::decode(filing.id()) else {
                return Ok(Mapped::Unmapped);
            };
            if store.id().resolve(&table, id)?.hosted().is_none() {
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
            let filing = store.id().resolve(table, id)?;
            if let Locus::Minted { hosted: None, .. } = filing {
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

pub(crate) fn kept(replay: &binding::Replay) -> (String, String) {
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
