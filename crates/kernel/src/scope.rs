//! The workers and clients of one storage scope, as the core of its leader sees them
//! (docs/spec/runtime/tabs.yaml, Judge). A host's workers are pipes: each carries its page's
//! requests to the term it follows and, when a term ends, every request it has not settled to the
//! next, with what it knows of each (whether it reached a term before). A client outlives its
//! workers and owns their receipts. Every decision is made here, on the leader's one thread: whose
//! term stands, what each carried request's fate is, which answers the store keeps as receipts and
//! when they go. Nothing here waits: a worker's end, a lock's release, is an input.

use std::collections::{BTreeMap, BTreeSet};

use binding::{Carried, Failure, Fate, Replay, Replays};

/// The term this core leads: its fence and the worker that holds it.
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
    running: BTreeMap<String, u32>,
    /// The host was asked to tell its end.
    attended: bool,
    /// docs/spec/runtime/tabs.yaml, Superseded
    generation: i64,
}

pub(crate) struct Judged {
    pub(crate) fates: Vec<Fate>,
    pub(crate) attend: bool,
}

/// docs/spec/runtime/tabs.yaml, Receipt.
pub(crate) enum Claim {
    Bare,
    Keeps(Replay),
    Joins(u32),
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
    running: BTreeMap<u32, (String, String)>,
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
            let entry = self.clients.entry(owner.clone()).or_default();
            if !entry.attended {
                entry.attended = true;
                if !matches!(entry.presence, Presence::Ended) {
                    entry.presence = Presence::Carries;
                }
                attended.push(owner);
            }
        }
        self.term = Some(Term { fence, leader });
        attended
    }

    /// The leader heard the term `fence` of `leader`: a newer one, or a second leader of its own
    /// fence, deposes it; an older one, or its own, is a frame still in flight.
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
        (self.clients.get(client)?.generation > generation).then(older)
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
        entry.generation = attaching.generation;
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

    /// docs/spec/runtime/tabs.yaml, Superseded.
    pub(crate) fn receipt(&mut self, call: u32, replay: Option<Replay>) -> Claim {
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

    /// The call `call` settled: answers the client whose receipts go now, one that ended while it
    /// ran. An ended client stays for the term, so a later replay of it is told from one of a
    /// client the term never saw.
    pub(crate) fn settled(&mut self, call: u32) -> Option<String> {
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

    /// The client ended: it stays ended for the term, its receipts going once nothing of it runs,
    /// and only a carrying attach enters it again (docs/spec/runtime/tabs.yaml, Superseded).
    pub(crate) fn ended(&mut self, client: &str) -> bool {
        let entry = self.clients.entry(client.to_owned()).or_default();
        entry.presence = Presence::Ended;
        entry.generation = 0;
        entry.replays.clear();
        entry.running.is_empty()
    }
}

/// A worker carries only its own client's requests, each answered by that client's receipt
/// (docs/spec/runtime/tabs.yaml, Carried): one naming another owner refuses the attach.
pub(crate) fn foreign(client: &str, carried: &[Carried]) -> Option<Failure> {
    carried
        .iter()
        .any(|request| request.owner != client)
        .then(foreign_owner)
}

/// What the term does with one carried request. A request that never reached a term runs as it
/// would have; one that did runs again only where a second run is harmless or its receipt answers
/// it. A source the core took is carried, fresh only where the worker's page held the session; one
/// that never reached a core keeps the freshness the application gave it.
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

/// How the fence `left` stands to `right`: fences are canonical decimals, so the longer is newer.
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
