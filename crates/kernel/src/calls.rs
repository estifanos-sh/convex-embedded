//! The application's calls: which may run now and where the store stands while they do. The core
//! runs every call's handler itself, in the order the calls arrived, to its end or until it awaits
//! the host; a call made as a token provider waits until the core admits the identity that provider
//! names, so a call never runs against an identity it was not made as.

use std::collections::BTreeMap;

use binding::{CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use crate::outbox::Outbox;

/// Where the store stands: the partition it holds, and the identity that partition was accepted for.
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

struct Waiting {
    call: u32,
    request: CallRequest,
}

/// The calls blocked on each provider, each under the order it arrived in.
#[derive(Default)]
struct Blocked {
    arrivals: u64,
    by_provider: BTreeMap<u32, BTreeMap<u64, Waiting>>,
    places: BTreeMap<u32, (u32, u64)>,
}

impl Blocked {
    fn push(&mut self, provider: u32, waiting: Waiting) {
        self.arrivals += 1;
        self.places.insert(waiting.call, (provider, self.arrivals));
        self.by_provider
            .entry(provider)
            .or_default()
            .insert(self.arrivals, waiting);
    }

    fn remove(&mut self, call: u32) {
        let Some((provider, at)) = self.places.remove(&call) else {
            return;
        };
        if let Some(waiting) = self.by_provider.get_mut(&provider) {
            waiting.remove(&at);
            if waiting.is_empty() {
                self.by_provider.remove(&provider);
            }
        }
    }

    fn take(&mut self, provider: u32) -> Vec<Waiting> {
        let waiting = self.by_provider.remove(&provider).unwrap_or_default();
        for held in waiting.values() {
            self.places.remove(&held.call);
        }
        waiting.into_values().collect()
    }

    fn drain(&mut self) -> Vec<Waiting> {
        self.places.clear();
        std::mem::take(&mut self.by_provider)
            .into_values()
            .flat_map(BTreeMap::into_values)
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
}

pub(crate) struct Calls {
    stands: Standing,
    /// How many times the store has moved to another partition.
    moves: u32,
    /// How many times what decides whether a call may run, a gate or the partition, has changed.
    epoch: u32,
    gates: BTreeMap<u32, Gate>,
    /// Calls whose provider's identity is not admitted yet.
    blocked: Blocked,
    ready: Vec<Ready>,
    /// The calls judged against a gate or the partition, which the scale gates count.
    visits: u64,
}

impl Calls {
    pub(crate) fn new(stands: Standing) -> Self {
        Self {
            stands,
            moves: 0,
            epoch: 0,
            gates: BTreeMap::new(),
            blocked: Blocked::default(),
            ready: Vec::new(),
            visits: 0,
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
                None => self.arrive(Waiting { call, request }, outbox),
                Some(refused) => outbox.settle(call, refused.clone()),
            },
            CoreInput::Abandon { call } => {
                self.blocked.remove(call);
                self.ready.retain(|ready| ready.call != call);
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
            for waiting in self.blocked.drain() {
                outbox.settle(waiting.call, refused.clone());
            }
        }
        std::mem::take(&mut self.ready)
    }

    /// Whether no call waits to run: the store may close.
    pub(crate) fn quiet(&self) -> bool {
        self.blocked.is_empty() && self.ready.is_empty()
    }

    /// The partition the store stands in.
    pub(crate) fn partition(&self) -> &str {
        self.stands.key.as_str()
    }

    /// Lets go of every call: the core is freed without them.
    pub(crate) fn clear(&mut self) {
        self.blocked = Blocked::default();
        self.ready.clear();
    }

    pub(crate) fn serves(&self, stand: &Stand) -> bool {
        matches!(self.verdict(stand), Verdict::Serve)
    }

    pub(crate) const fn moves(&self) -> u32 {
        self.moves
    }

    pub(crate) const fn epoch(&self) -> u32 {
        self.epoch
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
        self.epoch = self.epoch.wrapping_add(1);
        self.stands = stands;
        moved
    }

    /// Sets whether `provider`'s identity is admitted, and lets the calls waiting on it begin or
    /// be refused.
    pub(crate) fn gate(&mut self, provider: u32, gate: Gate, outbox: &mut Outbox) {
        self.gates.insert(provider, gate);
        self.epoch = self.epoch.wrapping_add(1);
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
        self.epoch = self.epoch.wrapping_add(1);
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

    pub(crate) const fn visits(&self) -> u64 {
        self.visits
    }

    fn arrive(&mut self, waiting: Waiting, outbox: &mut Outbox) {
        self.visits += 1;
        match self.verdict(&waiting.request.stand) {
            Verdict::Serve => self.ready.push(Ready {
                call: waiting.call,
                request: waiting.request,
                identity: self.identity(),
                partition: self.stands.key.clone(),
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
#[inline(never)]
pub(crate) fn offline() -> CoreAnswer {
    crate::failed(&binding::Failure::coded(
        "EMBEDDED_OFFLINE",
        "The token provider names an identity this device has not accepted, and no deployment is configured to accept it.",
    ))
}
