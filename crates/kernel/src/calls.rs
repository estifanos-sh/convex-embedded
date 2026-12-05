//! The application's calls: which may run now and where the store stands while they do. The core
//! runs every call's handler itself, in the order the calls arrived, to its end or until it awaits
//! the host; a call made as a token provider waits until the core admits the identity that provider
//! names, so a call never runs against an identity it was not made as.

use std::collections::{BTreeMap, VecDeque};

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use crate::outbox::Outbox;

/// Where the store stands: the partition it holds, and the identity that partition was accepted
/// for.
pub(crate) struct Standing {
    pub(crate) key: String,
    pub(crate) identity: Option<Value>,
}

/// Whether the identity a token provider names is admitted: its calls wait for it, run, or are
/// refused offline.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
    Waiting,
    Admitted,
    Offline,
}

enum Verdict {
    Serve,
    Wait(u32),
    Left,
    Offline,
}

/// A call waiting to run, and its place among the calls in the order they arrived.
struct Waiting {
    call: u32,
    request: CallRequest,
    arrival: u64,
}

/// The calls blocked on each provider, each under the order it arrived in.
#[derive(Default)]
struct Blocked {
    by_provider: BTreeMap<(u32, u64), Waiting>,
    places: BTreeMap<u32, (u32, u64)>,
}

impl Blocked {
    fn push(&mut self, provider: u32, waiting: Waiting) {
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

    fn take(&mut self, provider: u32) -> Vec<Waiting> {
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

    fn drain(&mut self) -> Vec<Waiting> {
        self.places.clear();
        std::mem::take(&mut self.by_provider)
            .into_values()
            .collect()
    }

    fn is_empty(&self) -> bool {
        self.places.is_empty()
    }
}

/// A call the store stands where it needs: the core runs it now.
pub(crate) struct Ready {
    pub(crate) call: u32,
    pub(crate) request: CallRequest,
    pub(crate) identity: Option<Value>,
    pub(crate) partition: String,
    pub(crate) arrival: u64,
}

/// What a reopen carries of the calls not yet run: those it runs again, in the order they
/// arrived, and the mutations the deployment answers, which keep their place among the device's
/// pushes rather than run again.
#[derive(Default)]
pub(crate) struct Carried {
    pub(crate) calls: Vec<(u32, CallRequest)>,
    pub(crate) deferred: Vec<(u32, CallRequest)>,
}

pub(crate) struct Calls {
    stands: Standing,
    /// How many times the store has moved to another partition.
    moves: u32,
    /// How many times what decides whether a call may run, a gate or the partition, has changed.
    changes: u32,
    gates: BTreeMap<u32, Gate>,
    /// Calls whose provider's identity is not admitted yet.
    blocked: Blocked,
    ready: Vec<Ready>,
    /// The mutations refused on a field a held page disclosed that the device has not reached,
    /// oldest first, and every mutation that came after them, which runs only behind them: each
    /// is judged and runs again once a field lands or the deployment's reachability moves
    /// (docs/spec/fields/disclosure.yaml, Behind).
    loading: VecDeque<Waiting>,
    /// The mutations the deployment answers that it has not been sent yet, by call: each runs on
    /// the device again, in the order they arrived, once the deployment is out of reach
    /// (docs/spec/mutations/online.yaml, Offline). No mutation waits behind them.
    deferred: BTreeMap<u32, Waiting>,
    /// A field may have landed, or reachability moved, since the loading mutations last ran.
    landed: bool,
    /// How many calls have arrived: each call's place in their order.
    arrivals: u64,
    /// The calls judged against a gate or the partition, which the scale gates count.
    #[cfg(feature = "counters")]
    visits: u64,
    /// The deferred calls the recalls examined, which the scale gates count.
    #[cfg(feature = "counters")]
    recalls: u64,
}

impl Calls {
    pub(crate) fn new(stands: Standing) -> Self {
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
            arrivals: 0,
            #[cfg(feature = "counters")]
            visits: 0,
            #[cfg(feature = "counters")]
            recalls: 0,
        }
    }

    /// Takes one of the host's inputs that concerns the calls; any other is not theirs. A call
    /// after the store began to close is refused: what the application asked before it still runs.
    pub(crate) fn take(
        &mut self,
        input: CoreInput,
        refused: Option<&CoreAnswer>,
        outbox: &mut Outbox,
    ) {
        match input {
            CoreInput::Call { call, request } => match refused {
                None => {
                    self.arrivals += 1;
                    let arrival = self.arrivals;
                    self.arrive(
                        Waiting {
                            call,
                            request,
                            arrival,
                        },
                        outbox,
                    );
                }
                Some(refused) => outbox.settle(call, refused.clone()),
            },
            CoreInput::Abandon { call } => {
                self.blocked.withdraw(call);
                self.ready
                    .retain(|ready| ready.call != call || ready.request.kind == CallKind::Mutation);
            }
            _ => {}
        }
    }

    /// The calls to run now. Once the store is closing, the calls still waiting for a partition
    /// that nothing can now enter are refused.
    pub(crate) fn serve(
        &mut self,
        refused: Option<&CoreAnswer>,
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
                outbox.settle(waiting.call, refused.clone());
            }
        }
        if std::mem::take(&mut self.landed) && !self.loading.is_empty() {
            let arrived = std::mem::take(&mut self.ready);
            for waiting in std::mem::take(&mut self.loading) {
                self.arrive(waiting, outbox);
            }
            self.ready.extend(arrived);
        }
        std::mem::take(&mut self.ready)
    }

    /// Lets go of every call not yet run, for the instance a reset of the deployment's state
    /// reopens to take (docs/spec/sync/reset.md, Carried).
    pub(crate) fn carry(&mut self) -> Carried {
        let mut calls: Vec<Waiting> = self
            .loading
            .drain(..)
            .chain(self.blocked.drain())
            .chain(self.ready.drain(..).map(|ready| Waiting {
                call: ready.call,
                request: ready.request,
                arrival: ready.arrival,
            }))
            .collect();
        calls.sort_unstable_by_key(|waiting| waiting.arrival);
        let mut deferred: Vec<Waiting> = std::mem::take(&mut self.deferred).into_values().collect();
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

    /// Whether no call waits to run: the store may close.
    pub(crate) fn quiet(&self) -> bool {
        self.blocked.is_empty()
            && self.ready.is_empty()
            && self.loading.is_empty()
            && self.deferred.is_empty()
    }

    /// `call` waits for a field a held page disclosed to land, or runs behind one that does.
    pub(crate) fn load(&mut self, call: u32, request: CallRequest, arrival: u64) {
        self.loading.push_back(Waiting {
            call,
            request,
            arrival,
        });
    }

    /// Whether a mutation waits for a field to land: every mutation after it runs behind it.
    pub(crate) fn loading(&self) -> bool {
        !self.loading.is_empty()
    }

    /// `call` waits to be sent to the deployment, which answers it.
    pub(crate) fn defer(&mut self, call: u32, request: CallRequest, arrival: u64) {
        self.deferred.insert(
            call,
            Waiting {
                call,
                request,
                arrival,
            },
        );
    }

    /// `call`, a mutation the deployment answers that a reopen carried unsent, waits to be sent
    /// again (docs/spec/sync/reset.md, Carried).
    pub(crate) fn carried(&mut self, call: u32, request: CallRequest) {
        self.arrivals += 1;
        let arrival = self.arrivals;
        self.defer(call, request, arrival);
    }

    /// `call` waits to be sent no more: it went to the deployment, and only its answer ends it
    /// now, or it was refused.
    pub(crate) fn sent(&mut self, call: u32) {
        self.deferred.remove(&call);
    }

    /// The deployment went out of reach before `calls` were sent to it: each runs on the device
    /// again.
    pub(crate) fn recall(&mut self, calls: &[u32]) {
        let mut recalled: Vec<Waiting> = calls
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

    /// A field may have landed, or the deployment's reachability moved: the loading mutations run
    /// again.
    pub(crate) fn landed(&mut self) {
        self.landed |= !self.loading.is_empty();
    }

    /// Whether the loading mutations owe a run.
    pub(crate) fn owed(&self) -> bool {
        self.landed
    }

    /// The partition the store stands in.
    pub(crate) fn partition(&self) -> &str {
        self.stands.key.as_str()
    }

    /// Lets go of every call: the core is freed without them.
    pub(crate) fn clear(&mut self) {
        self.blocked = Blocked::default();
        self.ready.clear();
        self.loading.clear();
        self.deferred.clear();
    }

    pub(crate) fn serves(&self, stand: &Stand) -> bool {
        matches!(self.verdict(stand), Verdict::Serve)
    }

    /// docs/spec/sync/auth/admit.yaml, First
    pub(crate) fn refuses(&self, stand: &Stand) -> bool {
        matches!(self.verdict(stand), Verdict::Offline)
    }

    pub(crate) const fn moves(&self) -> u32 {
        self.moves
    }

    pub(crate) const fn changes(&self) -> u32 {
        self.changes
    }

    pub(crate) const fn standing(&self) -> &Standing {
        &self.stands
    }

    /// The identity the store stands in, as the partition it holds was accepted for.
    pub(crate) fn identity(&self) -> Option<Value> {
        self.stands.identity.clone()
    }

    /// The store stands in `stands`; whether that is another partition than it stood in.
    pub(crate) fn stood(&mut self, stands: Standing) -> bool {
        let moved = self.stands.key != stands.key;
        if moved {
            self.moves = self.moves.wrapping_add(1);
        }
        self.changes = self.changes.wrapping_add(1);
        self.stands = stands;
        moved
    }

    /// Sets whether `provider`'s identity is admitted, and lets the calls waiting on it begin or
    /// be refused.
    pub(crate) fn gate(&mut self, provider: u32, gate: Gate, outbox: &mut Outbox) {
        self.gates.insert(provider, gate);
        self.changes = self.changes.wrapping_add(1);
        if gate == Gate::Waiting {
            return;
        }
        for waiting in self.blocked.take(provider) {
            self.arrive(waiting, outbox);
        }
    }

    /// `provider` is gone: what waited on it is judged again, and is left.
    pub(crate) fn forget(&mut self, provider: u32, outbox: &mut Outbox) {
        self.gates.remove(&provider);
        self.changes = self.changes.wrapping_add(1);
        for waiting in self.blocked.take(provider) {
            self.arrive(waiting, outbox);
        }
    }

    fn verdict(&self, stand: &Stand) -> Verdict {
        match stand {
            Stand::Any => Verdict::Serve,
            Stand::Provider { provider } => match self.gates.get(provider) {
                Some(Gate::Admitted) => Verdict::Serve,
                Some(Gate::Waiting) => Verdict::Wait(*provider),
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

    fn arrive(&mut self, waiting: Waiting, outbox: &mut Outbox) {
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
            Verdict::Left => outbox.settle(waiting.call, CoreAnswer::Left),
            Verdict::Offline => outbox.settle(waiting.call, offline()),
        }
    }
}

/// A call made as a provider naming an identity this device has not accepted, with no deployment
/// configured to accept it, is refused as any work that needs the deployment is.
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn offline() -> CoreAnswer {
    crate::failed(&unadmitted())
}

/// What [`offline`] refuses with, which a watch made as that provider answers too.
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unadmitted() -> binding::Failure {
    binding::Failure::coded(
        "EMBEDDED_OFFLINE",
        "The token provider names an identity this device has not accepted, and no deployment is configured to accept it.",
    )
}
