//! docs/spec/runtime/kernel.yaml, Gated

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use storage::EmbeddedStore;
use value::Value;

use crate::broken::Broken;
use crate::handlers::{Parked, Unready};
use crate::outbox::Outbox;

/// docs/spec/runtime/kernel.yaml, Gated
pub(crate) struct Tenure {
    pub(crate) key: String,
    pub(crate) identity: Option<Value>,
}

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
    Awaited,
    Admitted,
    Offline,
}

/// docs/spec/runtime/calls.yaml, Took
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    Provider,
    Loaded,
    Deployment,
}

/// docs/spec/fields/sealed.yaml, Looked
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Unasked,
    Asked,
    Mapped,
    Refused,
}

enum Verdict {
    Serve,
    Wait(u32),
    Left,
    Offline,
}

/// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked, Reconcile
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Origin {
    Relaunched,
    Made,
}

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
pub(crate) type Arrival = (Origin, u64);

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CallId {
    Relaunched(u64),
    Made(u32),
}

/// docs/spec/runtime/kernel.yaml, Gated, Awaited
struct Ticket {
    call: CallId,
    request: CallRequest,
    arrival: Arrival,
    /// docs/spec/runtime/kernel.yaml, Awaited, Loaded
    waiter: Option<Parked>,
}

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Default)]
struct Blocked {
    by_provider: BTreeMap<(u32, Arrival), Ticket>,
    places: BTreeMap<CallId, (u32, Arrival)>,
}

impl Blocked {
    fn push(&mut self, provider: u32, waiting: Ticket) {
        self.places
            .insert(waiting.call, (provider, waiting.arrival));
        self.by_provider
            .insert((provider, waiting.arrival), waiting);
    }

    fn withdraw(&mut self, call: CallId) {
        let Some(place) = self.places.get(&call) else {
            return;
        };
        if self
            .by_provider
            .get(place)
            .is_some_and(|waiting| waiting.request.kind == CallKind::Mutation)
        {
            return;
        }
        self.remove(call);
    }

    fn remove(&mut self, call: CallId) {
        if let Some(place) = self.places.remove(&call) {
            self.by_provider.remove(&place);
        }
    }

    fn take(&mut self, provider: u32) -> Vec<Ticket> {
        let keys: Vec<(u32, Arrival)> = self
            .by_provider
            .range((provider, (Origin::Relaunched, 0))..)
            .map(|(key, _)| *key)
            .take_while(|(of, _)| *of == provider)
            .collect();
        let mut taken = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(held) = self.by_provider.remove(&key) {
                self.places.remove(&held.call);
                taken.push(held);
            }
        }
        taken
    }

    fn drain(&mut self) -> Vec<Ticket> {
        self.places.clear();
        std::mem::take(&mut self.by_provider)
            .into_values()
            .collect()
    }

    fn is_empty(&self) -> bool {
        self.places.is_empty()
    }
}

/// docs/spec/runtime/kernel.yaml, Gated
pub(crate) struct Ready {
    pub(crate) call: CallId,
    pub(crate) request: CallRequest,
    pub(crate) identity: Option<Value>,
    pub(crate) partition: String,
    pub(crate) arrival: Arrival,
    /// docs/spec/runtime/kernel.yaml, Awaited, Loaded
    pub(crate) waiter: Option<Parked>,
}

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Default)]
pub(crate) struct Carried {
    pub(crate) calls: Vec<(CallId, CallRequest)>,
    pub(crate) deferred: Vec<(CallId, CallRequest)>,
    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) waiters: Vec<Parked>,
}

pub(crate) struct Calls {
    stands: Tenure,
    /// docs/spec/runtime/kernel.yaml, Gated
    moves: u32,
    /// docs/spec/runtime/kernel.yaml, Gated
    changes: u32,
    gates: BTreeMap<u32, Gate>,
    /// docs/spec/runtime/kernel.yaml, Gated
    blocked: Blocked,
    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    unbound: Vec<Ticket>,
    /// docs/spec/runtime/kernel.yaml, Gated
    bound: Option<u32>,
    ready: Vec<Ready>,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/disclosure.yaml, Behind
    loading: VecDeque<Ticket>,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/mutations/online.yaml, Offline
    deferred: BTreeMap<CallId, Ticket>,
    /// docs/spec/runtime/kernel.yaml, Loaded
    landed: bool,
    /// docs/spec/fields/sealed.yaml, Looked
    looked: BTreeMap<(String, String), Look>,
    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    untaken: BTreeSet<CallId>,
    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    waited: Vec<(CallId, Wait)>,
    /// docs/spec/runtime/kernel.yaml, Gated
    made: u64,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    relaunched: u64,
    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    visits: u64,
    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    recalls: u64,
}

impl Calls {
    pub(crate) fn new(stands: Tenure) -> Self {
        Self {
            stands,
            moves: 0,
            changes: 0,
            gates: BTreeMap::new(),
            blocked: Blocked::default(),
            unbound: Vec::new(),
            bound: None,
            ready: Vec::new(),
            loading: VecDeque::new(),
            deferred: BTreeMap::new(),
            landed: false,
            looked: BTreeMap::new(),
            untaken: BTreeSet::new(),
            waited: Vec::new(),
            made: 0,
            relaunched: 0,
            #[cfg(feature = "counters")]
            visits: 0,
            #[cfg(feature = "counters")]
            recalls: 0,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn take(
        &mut self,
        input: CoreInput,
        refused: Option<&CoreAnswer>,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        if let CoreInput::Call { call, request } = &input
            && request.kind == CallKind::Mutation
        {
            self.untaken.insert(CallId::Made(*call));
        }
        match input {
            CoreInput::Call { call, request } => match refused {
                None => {
                    let arrival = self.made();
                    self.arrive(
                        Ticket {
                            call: CallId::Made(call),
                            request,
                            arrival,
                            waiter: None,
                        },
                        (store, &mut *broken),
                        outbox,
                    );
                }
                Some(refused) => {
                    outbox.settle((store, &mut *broken), CallId::Made(call), refused.clone());
                }
            },
            CoreInput::Abandon { call } => {
                let call = CallId::Made(call);
                self.blocked.withdraw(call);
                self.ready
                    .retain(|ready| ready.call != call || ready.request.kind == CallKind::Mutation);
            }
            _ => {}
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn serve(
        &mut self,
        refused: Option<&CoreAnswer>,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) -> (Vec<Ready>, Vec<Parked>) {
        let mut waiters = Vec::new();
        if let Some(refused) = refused {
            self.unload();
            for waiting in self
                .blocked
                .drain()
                .into_iter()
                .chain(self.unbound.drain(..))
                .chain(self.loading.drain(..))
                .chain(std::mem::take(&mut self.deferred).into_values())
            {
                outbox.settle((store, &mut *broken), waiting.call, refused.clone());
                waiters.extend(waiting.waiter);
            }
        }
        let landed = std::mem::take(&mut self.landed);
        if landed && !self.loading.is_empty() {
            self.unload();
            let arrived = std::mem::take(&mut self.ready);
            for waiting in std::mem::take(&mut self.loading) {
                self.arrive(waiting, (store, &mut *broken), outbox);
            }
            self.ready.extend(arrived);
        }
        (std::mem::take(&mut self.ready), waiters)
    }

    /// docs/spec/runtime/kernel.yaml, Awaited, Loaded; docs/spec/storage/outbox.md, Parked
    pub(crate) fn nest(
        &mut self,
        call: CallId,
        request: CallRequest,
        arrival: Arrival,
        parked: Parked,
    ) {
        self.load(call, request, arrival, Some(parked));
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/sync/reset.md, Carried
    pub(crate) fn carry(&mut self) -> Carried {
        self.unload();
        let mut calls: Vec<Ticket> = self
            .loading
            .drain(..)
            .chain(self.blocked.drain())
            .chain(self.unbound.drain(..))
            .chain(self.ready.drain(..).map(|ready| Ticket {
                call: ready.call,
                request: ready.request,
                arrival: ready.arrival,
                waiter: ready.waiter,
            }))
            .collect();
        calls.sort_unstable_by_key(|waiting| waiting.arrival);
        let mut deferred: Vec<Ticket> = std::mem::take(&mut self.deferred).into_values().collect();
        deferred.sort_unstable_by_key(|waiting| waiting.arrival);
        let mut waiters = Vec::new();
        Carried {
            calls: calls
                .into_iter()
                .map(|waiting| {
                    waiters.extend(waiting.waiter);
                    (waiting.call, waiting.request)
                })
                .collect(),
            deferred: deferred
                .into_iter()
                .map(|waiting| (waiting.call, waiting.request))
                .collect(),
            waiters,
        }
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    pub(crate) fn took(&mut self, settled: &[CallId]) -> u32 {
        let waited = std::mem::take(&mut self.waited);
        if self.untaken.is_empty() {
            return 0;
        }
        #[cfg(feature = "counters")]
        {
            self.visits += u64::try_from(settled.len() + waited.len()).unwrap_or(u64::MAX);
        }
        let before = self.untaken.len();
        for call in settled {
            self.untaken.remove(call);
        }
        for (call, wait) in waited {
            let waits = match wait {
                Wait::Provider => self.blocked.places.contains_key(&call),
                Wait::Loaded | Wait::Deployment => true,
            };
            if waits {
                self.untaken.remove(&call);
            }
        }
        u32::try_from(before - self.untaken.len()).unwrap_or(u32::MAX)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn quiet(&self) -> bool {
        self.blocked.is_empty()
            && self.unbound.is_empty()
            && self.ready.is_empty()
            && self.loading.is_empty()
            && self.deferred.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn load(
        &mut self,
        call: CallId,
        request: CallRequest,
        arrival: Arrival,
        waiter: Option<Parked>,
    ) {
        self.loading.push_back(Ticket {
            call,
            request,
            arrival,
            waiter,
        });
        self.wait(call, Wait::Loaded);
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    fn wait(&mut self, call: CallId, wait: Wait) {
        if self.untaken.contains(&call) {
            self.waited.push((call, wait));
        }
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    fn unload(&mut self) {
        self.waited.retain(|(_, wait)| *wait != Wait::Loaded);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn loading(&self) -> bool {
        !self.loading.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn defer(&mut self, call: CallId, request: CallRequest, arrival: Arrival) {
        self.deferred.insert(
            call,
            Ticket {
                call,
                request,
                arrival,
                waiter: None,
            },
        );
        self.wait(call, Wait::Deployment);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/sync/reset.md, Carried
    pub(crate) fn carried(&mut self, call: CallId, request: CallRequest) {
        let arrival = self.made();
        self.defer(call, request, arrival);
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn made(&mut self) -> Arrival {
        self.made += 1;
        (Origin::Made, self.made)
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn sent(&mut self, call: CallId) {
        self.deferred.remove(&call);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn recall(&mut self, calls: &[CallId]) {
        let mut recalled: Vec<Ticket> = calls
            .iter()
            .filter_map(|call| {
                #[cfg(feature = "counters")]
                {
                    self.recalls += 1;
                }
                self.deferred.remove(call)
            })
            .collect();
        if recalled.is_empty() {
            return;
        }
        recalled.sort_unstable_by_key(|waiting| waiting.arrival);
        let back: BTreeSet<CallId> = recalled.iter().map(|waiting| waiting.call).collect();
        self.waited
            .retain(|(call, wait)| *wait != Wait::Deployment || !back.contains(call));
        for waiting in &recalled {
            self.wait(waiting.call, Wait::Loaded);
        }
        let mut loading = VecDeque::from(recalled);
        loading.append(&mut self.loading);
        self.loading = loading;
        self.landed = true;
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn parks(&mut self, loading: &Unready) -> bool {
        let rows = match loading {
            Unready::Unlanded => return true,
            Unready::Unheld => return false,
            Unready::Unmapped(rows) => rows,
        };
        if rows
            .iter()
            .any(|row| matches!(self.looked.get(row), Some(Look::Mapped | Look::Refused)))
        {
            return false;
        }
        for row in rows {
            self.looked.entry(row.clone()).or_insert(Look::Unasked);
        }
        true
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn unasked(&mut self) -> Vec<(String, String)> {
        let mut rows = Vec::new();
        for (row, looking) in &mut self.looked {
            if *looking == Look::Unasked {
                *looking = Look::Asked;
                rows.push(row.clone());
            }
        }
        rows
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn looked(&mut self, rows: Vec<(String, String)>, mapped: &[bool]) {
        for (row, mapped) in rows.into_iter().zip(mapped) {
            let looking = if *mapped { Look::Mapped } else { Look::Refused };
            self.looked.insert(row, looking);
        }
        self.landed |= !self.loading.is_empty();
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn unlooked(&mut self, rows: Vec<(String, String)>) {
        for row in rows {
            if let Some(looking) = self.looked.get_mut(&row) {
                *looking = Look::Unasked;
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn judged(&mut self) {
        self.looked
            .retain(|_, looking| matches!(looking, Look::Unasked | Look::Asked));
        if self.loading.is_empty() {
            self.looked.clear();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked, Reconcile
    pub(crate) fn reload(&mut self, calls: Vec<(CallId, CallRequest)>) {
        if calls.is_empty() {
            return;
        }
        let mut loading = VecDeque::with_capacity(calls.len() + self.loading.len());
        for (call, request) in calls {
            self.relaunched += 1;
            loading.push_back(Ticket {
                call,
                request,
                arrival: (Origin::Relaunched, self.relaunched),
                waiter: None,
            });
        }
        loading.append(&mut self.loading);
        self.loading = loading;
        self.landed = true;
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn regate(
        &mut self,
        calls: Vec<(CallId, CallRequest)>,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        for (call, request) in calls {
            self.relaunched += 1;
            self.unbound.push(Ticket {
                call,
                request,
                arrival: (Origin::Relaunched, self.relaunched),
                waiter: None,
            });
        }
        if let Some(provider) = self.bound {
            self.bind(provider, (store, broken), outbox);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn bind(
        &mut self,
        provider: u32,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let provider = *self.bound.get_or_insert(provider);
        for mut waiting in std::mem::take(&mut self.unbound) {
            waiting.request.stand = Stand::Provider { provider };
            self.arrive(waiting, (store, &mut *broken), outbox);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn gates(&self, stand: &Stand) -> bool {
        matches!(self.verdict(stand), Verdict::Wait(_))
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn gated(&self) -> impl Iterator<Item = (CallId, &CallRequest)> {
        self.blocked
            .by_provider
            .values()
            .filter(|waiting| waiting.request.kind == CallKind::Mutation)
            .map(|waiting| (waiting.call, &waiting.request))
    }

    /// docs/spec/storage/outbox.md, Parked
    pub(crate) fn unblock(&mut self, call: CallId) {
        self.blocked.remove(call);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn landed(&mut self) {
        self.landed |= !self.loading.is_empty();
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn owed(&self) -> bool {
        self.landed
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn partition(&self) -> &str {
        self.stands.key.as_str()
    }

    pub(crate) fn serves(&self, stand: &Stand) -> bool {
        matches!(self.verdict(stand), Verdict::Serve)
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn refuses(&self, stand: &Stand) -> bool {
        matches!(self.verdict(stand), Verdict::Offline)
    }

    pub(crate) const fn moves(&self) -> u32 {
        self.moves
    }

    pub(crate) const fn changes(&self) -> u32 {
        self.changes
    }

    pub(crate) const fn standing(&self) -> &Tenure {
        &self.stands
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn identity(&self) -> Option<Value> {
        self.stands.identity.clone()
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn stood(&mut self, stands: Tenure) -> bool {
        let moved = self.stands.key != stands.key;
        if moved {
            self.moves = self.moves.wrapping_add(1);
        }
        self.changes = self.changes.wrapping_add(1);
        self.stands = stands;
        moved
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn gate(
        &mut self,
        provider: u32,
        gate: Gate,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        self.gates.insert(provider, gate);
        self.changes = self.changes.wrapping_add(1);
        if gate == Gate::Awaited {
            return;
        }
        for waiting in self.blocked.take(provider) {
            self.arrive(waiting, (store, &mut *broken), outbox);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn forget(
        &mut self,
        provider: u32,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        self.gates.remove(&provider);
        if self.bound == Some(provider) {
            self.bound = None;
        }
        self.changes = self.changes.wrapping_add(1);
        for waiting in self.blocked.take(provider) {
            if outbox.waited(waiting.call).is_some() {
                self.unbound.push(waiting);
            } else {
                self.arrive(waiting, (store, &mut *broken), outbox);
            }
        }
        if !self.unbound.is_empty()
            && let Some(&next) = self.gates.keys().next()
        {
            self.bind(next, (store, broken), outbox);
        }
    }

    fn verdict(&self, stand: &Stand) -> Verdict {
        match stand {
            Stand::Any => Verdict::Serve,
            Stand::Provider { provider } => match self.gates.get(provider) {
                Some(Gate::Admitted) => Verdict::Serve,
                Some(Gate::Awaited) => Verdict::Wait(*provider),
                Some(Gate::Offline) => Verdict::Offline,
                None => Verdict::Left,
            },
            Stand::Partition { key } => {
                if self.stands.key == *key {
                    Verdict::Serve
                } else {
                    Verdict::Left
                }
            }
        }
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn visits(&self) -> u64 {
        self.visits
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn recalls(&self) -> u64 {
        self.recalls
    }

    #[cfg(feature = "counters")]
    fn visit(&mut self) {
        self.visits += 1;
    }

    fn arrive(
        &mut self,
        waiting: Ticket,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        #[cfg(feature = "counters")]
        self.visit();
        match self.verdict(&waiting.request.stand) {
            Verdict::Serve => self.ready.push(Ready {
                call: waiting.call,
                request: waiting.request,
                identity: self.identity(),
                partition: self.stands.key.clone(),
                arrival: waiting.arrival,
                waiter: waiting.waiter,
            }),
            Verdict::Wait(provider) => {
                let call = waiting.call;
                self.blocked.push(provider, waiting);
                self.wait(call, Wait::Provider);
            }
            Verdict::Left => outbox.settle((store, &mut *broken), waiting.call, CoreAnswer::Left),
            // docs/spec/runtime/kernel.yaml, Admitted
            Verdict::Offline => match crate::provider_of(&waiting.request.stand) {
                Some(provider) if outbox.waited(waiting.call).is_some() => {
                    let call = waiting.call;
                    self.blocked.push(provider, waiting);
                    self.wait(call, Wait::Provider);
                }
                _ => outbox.settle((store, &mut *broken), waiting.call, offline()),
            },
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Gauged, Loaded; docs/spec/runtime/calls.yaml, Took
#[cfg(feature = "counters")]
pub struct Untaken {
    calls: Calls,
    count: u32,
}

#[cfg(feature = "counters")]
impl Untaken {
    #[must_use]
    pub fn new(count: u32) -> Self {
        Self {
            calls: Calls::new(Tenure {
                key: String::new(),
                identity: None,
            }),
            count,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gauged, Loaded; docs/spec/runtime/calls.yaml, Took
    pub fn took(&mut self) -> u64 {
        for made in 1..=self.count {
            let call = CallId::Made(made);
            self.calls.untaken.insert(call);
            self.calls
                .load(call, Self::request(), (Origin::Made, u64::from(made)), None);
            self.calls.took(&[]);
        }
        self.calls.visits
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    pub fn reloaded(&mut self) -> bool {
        for made in 1..=self.count {
            let arrival = self.calls.made();
            self.calls
                .load(CallId::Made(made), Self::request(), arrival, None);
        }
        self.calls
            .reload(vec![(CallId::Relaunched(1), Self::request())]);
        let carried = self.calls.carry();
        matches!(carried.calls.first(), Some((CallId::Relaunched(_), _)))
    }

    fn request() -> CallRequest {
        CallRequest {
            kind: CallKind::Mutation,
            name: "notes:create".to_owned(),
            args: Vec::new(),
            stand: Stand::Any,
            internal: false,
            replay: None,
            job: None,
            landed: None,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Gated
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn offline() -> CoreAnswer {
    crate::failed(&unadmitted())
}

/// docs/spec/runtime/kernel.yaml, Gated
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unadmitted() -> binding::Failure {
    binding::Failure::coded(
        "EMBEDDED_OFFLINE",
        "The token provider names an identity this device has not accepted, and no deployment of this build can accept it now.",
    )
}
