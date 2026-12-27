//! docs/spec/runtime/kernel.yaml, Fenced; docs/spec/runtime/tabs.yaml, Judge

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use binding::{Carried, CoreAnswer, Failure, Fate, Replays};
use storage::RunCall;
use storage::{EmbeddedStore, Owed, StorageError};

use crate::broken::{Broken, Took};
use crate::calls::CallId;

/// docs/spec/runtime/kernel.yaml, Fenced
#[derive(Default)]
pub(crate) struct Tabs {
    pub(crate) scope: Scope,
    pub(crate) receipts: Receipts,
}

/// docs/spec/runtime/kernel.yaml, Fenced
struct Term {
    fence: String,
    leader: String,
}

struct Worker {
    client: String,
    provider: u32,
}

/// docs/spec/runtime/tabs.yaml, Superseded
#[derive(Default, Clone, Copy)]
enum Presence {
    #[default]
    Plain,
    Carries,
    Ended,
}

#[derive(Default)]
struct Client {
    presence: Presence,
    provider: Option<u32>,
    replays: BTreeSet<String>,
    running: BTreeMap<String, CallId>,
    /// docs/spec/runtime/kernel.yaml, Fenced
    attended: bool,
    /// docs/spec/runtime/tabs.yaml, Superseded
    generation: Option<i64>,
}

pub(crate) struct Judged {
    pub(crate) fates: Vec<Fate>,
    pub(crate) attend: bool,
}

/// docs/spec/runtime/tabs.yaml, Receipt
pub(crate) enum Claim {
    Bare,
    Keeps(RunCall),
    Joins(CallId),
}

pub(crate) struct Attachment<'a> {
    pub(crate) worker: &'a str,
    pub(crate) client: &'a str,
    pub(crate) generation: i64,
    pub(crate) provider: u32,
    pub(crate) carries: bool,
    pub(crate) held: bool,
    pub(crate) reset: bool,
    pub(crate) carried: &'a [Carried],
}

#[derive(Default)]
pub(crate) struct Scope {
    term: Option<Term>,
    workers: BTreeMap<String, Worker>,
    clients: BTreeMap<String, Client>,
    running: BTreeMap<CallId, (String, String)>,
    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    visits: u64,
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/tabs.yaml, Suspended
#[cfg(feature = "counters")]
pub struct Rejoined {
    calls: u32,
}

#[cfg(feature = "counters")]
impl Rejoined {
    #[must_use]
    pub const fn new(calls: u32) -> Self {
        Self { calls }
    }

    /// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/mutations/online.yaml, Offline
    #[must_use]
    pub fn rejoin(&self) -> (u64, u32) {
        let mutation = |at: u32| format!("m{at:08}");
        let mut scope = Scope::default();
        for at in 0..self.calls {
            scope.relaunched(
                CallId::Relaunched(u64::from(at)),
                (mutation(at), "tab".to_owned()),
            );
        }
        scope.begin("f".to_owned(), "l".to_owned(), vec!["tab".to_owned()]);
        let mut joined = 0;
        for at in 0..self.calls {
            let replay = RunCall {
                mutation_id: mutation(at),
                owner: "tab".to_owned(),
                carried: true,
            };
            if matches!(scope.receipt(CallId::Made(at), Some(replay)), Claim::Joins(original) if original == CallId::Relaunched(u64::from(at)))
            {
                joined += 1;
            }
        }
        (scope.visits, joined)
    }
}

impl Scope {
    pub(crate) fn begin(
        &mut self,
        fence: String,
        leader: String,
        owners: Vec<String>,
    ) -> Vec<String> {
        let mut attended = Vec::new();
        for owner in owners {
            if self.attend(&owner) {
                attended.push(owner);
            }
        }
        self.term = Some(Term { fence, leader });
        attended
    }

    /// docs/spec/runtime/tabs.yaml, Carried
    pub(crate) fn attend(&mut self, client: &str) -> bool {
        let entry = self.clients.entry(client.to_owned()).or_default();
        if entry.attended {
            return false;
        }
        entry.attended = true;
        if !matches!(entry.presence, Presence::Ended) {
            entry.presence = Presence::Carries;
        }
        true
    }

    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) fn heard(&self, fence: &str, leader: &str) -> Option<Failure> {
        let term = self.term.as_ref()?;
        match newer(fence, &term.fence) {
            std::cmp::Ordering::Greater => Some(superseded()),
            std::cmp::Ordering::Equal if leader != term.leader => Some(conflicting()),
            _ => None,
        }
    }

    /// docs/spec/runtime/tabs.yaml, Superseded
    pub(crate) fn superseded(&self, client: &str, generation: i64) -> Option<Failure> {
        (self.clients.get(client)?.generation? > generation).then(older)
    }

    pub(crate) fn attach(&mut self, attaching: &Attachment<'_>) -> Judged {
        self.workers.insert(
            attaching.worker.to_owned(),
            Worker {
                client: attaching.client.to_owned(),
                provider: attaching.provider,
            },
        );
        let entry = self.clients.entry(attaching.client.to_owned()).or_default();
        let attend = attaching.carries && !entry.attended;
        entry.attended |= attend;
        entry.presence = match (attaching.carries, entry.presence) {
            (true, _) => Presence::Carries,
            (false, Presence::Ended) => Presence::Ended,
            (false, Presence::Plain | Presence::Carries) => Presence::Plain,
        };
        entry.provider = Some(attaching.provider);
        entry.generation = Some(attaching.generation);
        let fates = attaching
            .carried
            .iter()
            .map(|request| {
                let fate = fate(request, attaching.held, attaching.reset);
                if let (Fate::Receipt, Some(mutation)) = (fate, &request.mutation_id) {
                    entry.replays.insert(mutation.clone());
                }
                fate
            })
            .collect();
        Judged { fates, attend }
    }

    /// docs/spec/runtime/tabs.yaml, Superseded
    pub(crate) fn receipt(&mut self, call: CallId, replay: Option<RunCall>) -> Claim {
        let Some(mut replay) = replay else {
            return Claim::Bare;
        };
        let Some(client) = self.clients.get_mut(&replay.owner) else {
            return Claim::Bare;
        };
        if !matches!(client.presence, Presence::Carries) {
            return Claim::Bare;
        }
        replay.carried |= client.replays.remove(&replay.mutation_id);
        #[cfg(feature = "counters")]
        {
            self.visits += u64::from(replay.carried);
        }
        if replay.carried
            && let Some(original) = client.running.get(&replay.mutation_id)
        {
            return Claim::Joins(*original);
        }
        client.running.insert(replay.mutation_id.clone(), call);
        self.running
            .insert(call, (replay.owner.clone(), replay.mutation_id.clone()));
        Claim::Keeps(replay)
    }

    /// docs/spec/runtime/tabs.yaml, Suspended; docs/spec/mutations/online.yaml, Offline
    pub(crate) fn relaunched(&mut self, call: CallId, (mutation, owner): (String, String)) {
        self.clients
            .entry(owner.clone())
            .or_default()
            .running
            .insert(mutation.clone(), call);
        self.running.insert(call, (owner, mutation));
    }

    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) fn settled(&mut self, call: CallId) -> Option<String> {
        let (owner, mutation) = self.running.remove(&call)?;
        let client = self.clients.get_mut(&owner)?;
        client.running.remove(&mutation);
        (matches!(client.presence, Presence::Ended) && client.running.is_empty()).then_some(owner)
    }

    pub(crate) fn provider(&self, client: &str) -> Option<u32> {
        self.clients.get(client)?.provider
    }

    pub(crate) fn gone(&mut self, worker: &str) -> Option<u32> {
        let Worker { client, provider } = self.workers.remove(worker)?;
        if let Some(entry) = self.clients.get_mut(&client)
            && entry.provider == Some(provider)
        {
            entry.provider = None;
        }
        Some(provider)
    }

    /// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/runtime/tabs.yaml, Superseded
    pub(crate) fn ended(&mut self, client: &str) -> bool {
        let entry = self.clients.entry(client.to_owned()).or_default();
        entry.presence = Presence::Ended;
        entry.generation = None;
        entry.replays.clear();
        entry.running.is_empty()
    }
}

/// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/runtime/tabs.yaml, Carried
pub(crate) fn foreign(client: &str, carried: &[Carried]) -> Option<Failure> {
    carried
        .iter()
        .any(|request| request.owner != client)
        .then(foreign_owner)
}

/// docs/spec/runtime/kernel.yaml, Fenced
pub(crate) fn fate(request: &Carried, held: bool, reset: bool) -> Fate {
    match request.kind {
        Replays::Install => {
            if held || !request.sent && request.fresh {
                Fate::Fresh
            } else {
                Fate::Carried
            }
        }
        Replays::Reset if reset => Fate::Done,
        Replays::Mutation if request.sent && request.mutation_id.is_some() => Fate::Receipt,
        Replays::Unsafe | Replays::Mutation if request.sent => Fate::Indeterminate,
        Replays::Safe | Replays::Watch | Replays::Reset | Replays::Mutation | Replays::Unsafe => {
            Fate::Run
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Fenced
fn newer(left: &str, right: &str) -> std::cmp::Ordering {
    left.len().cmp(&right.len()).then_with(|| left.cmp(right))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn foreign_owner() -> Failure {
    Failure::coded(
        "EMBEDDED_RUNTIME",
        "A worker carried a request of another client than its own.",
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn older() -> Failure {
    Failure::coded(
        "EMBEDDED_RUNTIME",
        "A newer worker of this ConvexEmbeddedClient already attached.",
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn superseded() -> Failure {
    Failure::coded(
        "EMBEDDED_RUNTIME",
        "A newer browser leader term superseded this runtime.",
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn conflicting() -> Failure {
    Failure::coded(
        "EMBEDDED_RUNTIME",
        "Conflicting browser leader sessions used the same durable term.",
    )
}
/// docs/spec/runtime/kernel.yaml, Fenced
pub(crate) enum Receipt {
    Ack {
        client: String,
        mutations: Vec<String>,
    },
    Keep {
        client: String,
        mutations: Vec<String>,
    },
    Clear {
        client: String,
    },
    Answer {
        client: String,
        mutation: String,
        answer: CoreAnswer,
    },
    /// docs/spec/runtime/kernel.yaml, Acked
    Named {
        names: Vec<storage::Named>,
    },
    Flush,
}

impl Receipt {
    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) const fn answer(client: String, mutation: String, answer: CoreAnswer) -> Self {
        Self::Answer {
            client,
            mutation,
            answer,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/storage/lifecycle.yaml, Owed
#[derive(Default)]
pub(crate) struct Receipts {
    unwritten: VecDeque<Owed<Receipt>>,
}

impl Receipts {
    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) fn owe(&mut self, receipt: Receipt) {
        self.unwritten.push_back(Owed::Fresh(receipt));
    }

    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) fn owed(&self) -> bool {
        !self.unwritten.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/storage/end.md, Failed
    pub(crate) fn write(&mut self, store: &EmbeddedStore, broken: &mut Broken) {
        while let Some(owed) = self.unwritten.pop_front() {
            match broken.step(store, owed, &mut (), |receipt, (), step| {
                written(step, receipt)
            }) {
                Took::Landed(..) => {}
                Took::Owed(owed) | Took::Refused { owed, .. } => {
                    return self.unwritten.push_front(owed);
                }
                Took::Answer(_) | Took::Broke => return,
            }
        }
    }
}

fn written(store: &storage::Step<'_>, receipt: &Receipt) -> Result<(), StorageError> {
    let mutation = store.mutation();
    let held = mutation.receipt();
    match receipt {
        Receipt::Ack { client, mutations } => held.ack(client, mutations),
        Receipt::Keep { client, mutations } => held.keep(client, mutations),
        Receipt::Clear { client } => held.clear(client),
        Receipt::Answer {
            client,
            mutation,
            answer,
        } => crate::handlers::keep(store, client, mutation, answer),
        Receipt::Named { names } => store.fields().named(names),
        Receipt::Flush => held.flush(),
    }
}
