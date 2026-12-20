//! docs/spec/runtime/kernel.yaml, Gated

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use storage::EmbeddedStore;
use value::Value;

use crate::broken::Broken;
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

enum Verdict {
    Serve,
    Wait(u32),
    Left,
    Offline,
}

/// docs/spec/runtime/kernel.yaml, Gated
struct Ticket {
    call: u32,
    request: CallRequest,
    arrival: u64,
}

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Default)]
struct Blocked {
    by_provider: BTreeMap<(u32, u64), Ticket>,
    places: BTreeMap<u32, (u32, u64)>,
}

impl Blocked {
    fn push(&mut self, provider: u32, waiting: Ticket) {
        self.places
            .insert(waiting.call, (provider, waiting.arrival));
        self.by_provider
            .insert((provider, waiting.arrival), waiting);
    }

    fn withdraw(&mut self, call: u32) {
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
        if let Some(place) = self.places.remove(&call) {
            self.by_provider.remove(&place);
        }
    }

    fn take(&mut self, provider: u32) -> Vec<Ticket> {
        let keys: Vec<(u32, u64)> = self
            .by_provider
            .range((provider, 0)..=(provider, u64::MAX))
            .map(|(key, _)| *key)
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
    pub(crate) call: u32,
    pub(crate) request: CallRequest,
    pub(crate) identity: Option<Value>,
    pub(crate) partition: String,
    pub(crate) arrival: u64,
}

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Default)]
pub(crate) struct Carried {
    pub(crate) calls: Vec<(u32, CallRequest)>,
    pub(crate) deferred: Vec<(u32, CallRequest)>,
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
    ready: Vec<Ready>,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/disclosure.yaml, Behind
    loading: VecDeque<Ticket>,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/mutations/online.yaml, Offline
    deferred: BTreeMap<u32, Ticket>,
    /// docs/spec/runtime/kernel.yaml, Loaded
    landed: bool,
    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    untaken: BTreeSet<u32>,
    /// docs/spec/runtime/kernel.yaml, Gated
    arrivals: u64,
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
            ready: Vec::new(),
            loading: VecDeque::new(),
            deferred: BTreeMap::new(),
            landed: false,
            untaken: BTreeSet::new(),
            arrivals: 0,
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
            self.untaken.insert(*call);
        }
        match input {
            CoreInput::Call { call, request } => match refused {
                None => {
                    self.arrivals += 1;
                    let arrival = self.arrivals;
                    self.arrive(
                        Ticket {
                            call,
                            request,
                            arrival,
                        },
                        (store, &mut *broken),
                        outbox,
                    );
                }
                Some(refused) => outbox.settle((store, &mut *broken), call, refused.clone()),
            },
            CoreInput::Abandon { call } => {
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
    ) -> Vec<Ready> {
        if let Some(refused) = refused {
            for waiting in self
                .blocked
                .drain()
                .into_iter()
                .chain(self.loading.drain(..))
                .chain(std::mem::take(&mut self.deferred).into_values())
            {
                outbox.settle((store, &mut *broken), waiting.call, refused.clone());
            }
        }
        if std::mem::take(&mut self.landed) && !self.loading.is_empty() {
            let arrived = std::mem::take(&mut self.ready);
            for waiting in std::mem::take(&mut self.loading) {
                self.arrive(waiting, (store, &mut *broken), outbox);
            }
            self.ready.extend(arrived);
        }
        std::mem::take(&mut self.ready)
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/sync/reset.md, Carried
    pub(crate) fn carry(&mut self) -> Carried {
        let mut calls: Vec<Ticket> = self
            .loading
            .drain(..)
            .chain(self.blocked.drain())
            .chain(self.ready.drain(..).map(|ready| Ticket {
                call: ready.call,
                request: ready.request,
                arrival: ready.arrival,
            }))
            .collect();
        calls.sort_unstable_by_key(|waiting| waiting.arrival);
        let mut deferred: Vec<Ticket> = std::mem::take(&mut self.deferred).into_values().collect();
        deferred.sort_unstable_by_key(|waiting| waiting.arrival);
        Carried {
            calls: calls
                .into_iter()
                .map(|waiting| (waiting.call, waiting.request))
                .collect(),
            deferred: deferred
                .into_iter()
                .map(|waiting| (waiting.call, waiting.request))
                .collect(),
        }
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    pub(crate) fn took(&mut self, settled: &[u32]) -> u32 {
        if self.untaken.is_empty() {
            return 0;
        }
        let settled: BTreeSet<u32> = settled.iter().copied().collect();
        let loading: BTreeSet<u32> = self.loading.iter().map(|waiting| waiting.call).collect();
        let (blocked, deferred) = (&self.blocked, &self.deferred);
        let before = self.untaken.len();
        self.untaken.retain(|call| {
            !settled.contains(call)
                && !blocked.places.contains_key(call)
                && !loading.contains(call)
                && !deferred.contains_key(call)
        });
        u32::try_from(before - self.untaken.len()).unwrap_or(u32::MAX)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn quiet(&self) -> bool {
        self.blocked.is_empty()
            && self.ready.is_empty()
            && self.loading.is_empty()
            && self.deferred.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn load(&mut self, call: u32, request: CallRequest, arrival: u64) {
        self.loading.push_back(Ticket {
            call,
            request,
            arrival,
        });
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn loading(&self) -> bool {
        !self.loading.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn defer(&mut self, call: u32, request: CallRequest, arrival: u64) {
        self.deferred.insert(
            call,
            Ticket {
                call,
                request,
                arrival,
            },
        );
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/sync/reset.md, Carried
    pub(crate) fn carried(&mut self, call: u32, request: CallRequest) {
        self.arrivals += 1;
        let arrival = self.arrivals;
        self.defer(call, request, arrival);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn sent(&mut self, call: u32) {
        self.deferred.remove(&call);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn recall(&mut self, calls: &[u32]) {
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
        let mut loading = VecDeque::from(recalled);
        loading.append(&mut self.loading);
        self.loading = loading;
        self.landed = true;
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
        self.changes = self.changes.wrapping_add(1);
        for waiting in self.blocked.take(provider) {
            self.arrive(waiting, (store, &mut *broken), outbox);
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
            }),
            Verdict::Wait(provider) => self.blocked.push(provider, waiting),
            Verdict::Left => outbox.settle((store, &mut *broken), waiting.call, CoreAnswer::Left),
            Verdict::Offline => outbox.settle((store, &mut *broken), waiting.call, offline()),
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
