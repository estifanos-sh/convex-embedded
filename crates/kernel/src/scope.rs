//! The workers of one storage scope, as the core of its leader sees them (docs/spec/runtime/tabs.yaml, Judge). A
//! host's workers are pipes: each carries its page's requests to the term it follows and, when a
//! term ends, every request it has not settled to the next, with what it knows of each (whether
//! it reached a term before). Every decision is made here, on the leader's one thread: whose term
//! stands, what each carried request's fate is, which answers the store keeps as receipts and
//! when they go. Nothing here waits: a worker's end, a lock's release, is an input.

use std::collections::{BTreeMap, BTreeSet};

use binding::{Carried, Failure, Fate, Replay, Replays};

/// The term this core leads: its fence and the worker that holds it.
struct Term {
    fence: String,
    leader: String,
}

/// A worker this term serves, or one whose receipts the store keeps from an earlier term.
#[derive(Default)]
struct Worker {
    provider: Option<u32>,
    /// The leader's own worker, whose calls never cross a pair: its answers are kept only for the
    /// mutations it carried from a term before.
    local: bool,
    /// The mutations it carried under their receipts, not yet called again.
    replays: BTreeSet<String>,
    /// The mutations whose answers this term keeps as its receipts, until it acknowledges them.
    kept: BTreeSet<String>,
    /// Its calls that keep a receipt and have not settled.
    running: u32,
    gone: bool,
    /// The host was asked to tell its end.
    attended: bool,
}

/// An attach judged: the fate of each request carried, and the mutations whose receipts stay.
pub(crate) struct Judged {
    pub(crate) fates: Vec<Fate>,
    pub(crate) kept: Vec<String>,
    /// Whether the host is to tell this worker's end.
    pub(crate) attend: bool,
}

#[derive(Default)]
pub(crate) struct Scope {
    term: Option<Term>,
    workers: BTreeMap<String, Worker>,
    /// The calls that keep a receipt, by call, with the worker that keeps it.
    running: BTreeMap<u32, String>,
}

impl Scope {
    /// The term `fence` of `leader` begins. Each worker a receipt names (`owners`) is attended:
    /// its receipts go once it ends, at once for one already gone. Answers the workers to attend.
    pub(crate) fn begin(
        &mut self,
        fence: String,
        leader: String,
        owners: Vec<String>,
    ) -> Vec<String> {
        let mut attended = Vec::new();
        for owner in owners {
            if owner == leader || self.workers.contains_key(&owner) {
                continue;
            }
            self.workers.insert(
                owner.clone(),
                Worker {
                    attended: true,
                    ..Worker::default()
                },
            );
            attended.push(owner);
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

    /// `worker` attaches as `provider`, carrying `carried`: each request's fate, and the receipts
    /// it still awaits, which alone stay.
    pub(crate) fn attach(
        &mut self,
        worker: &str,
        provider: u32,
        local: bool,
        held: bool,
        reset: bool,
        carried: &[Carried],
    ) -> Judged {
        let entry = self.workers.entry(worker.to_owned()).or_default();
        let attend = !local && !entry.attended;
        entry.attended |= attend;
        entry.provider = Some(provider);
        entry.local = local;
        entry.gone = false;
        let mut kept = Vec::new();
        let fates = carried
            .iter()
            .map(|request| {
                let fate = fate(request, held, reset);
                if let (Fate::Receipt, Some(mutation)) = (fate, &request.mutation_id) {
                    entry.replays.insert(mutation.clone());
                    kept.push(mutation.clone());
                }
                fate
            })
            .collect();
        kept.sort_unstable();
        Judged {
            fates,
            kept,
            attend,
        }
    }

    /// Whether the answer of the mutation `replay` names, asked as call `call`, is kept as its
    /// worker's receipt: a worker that crossed a pair may replay any, the leader's own only those
    /// it carried from a term before. Answers the replay the call runs under.
    pub(crate) fn receipt(&mut self, call: u32, replay: Option<Replay>) -> Option<Replay> {
        let replay = replay?;
        let worker = self.workers.get_mut(&replay.owner)?;
        if worker.gone || worker.local && !worker.replays.remove(&replay.mutation_id) {
            return None;
        }
        worker.replays.remove(&replay.mutation_id);
        worker.kept.insert(replay.mutation_id.clone());
        worker.running += 1;
        self.running.insert(call, replay.owner.clone());
        Some(replay)
    }

    /// The call `call` settled: answers the worker whose receipts go now, one that ended while it
    /// ran.
    pub(crate) fn settled(&mut self, call: u32) -> Option<String> {
        let owner = self.running.remove(&call)?;
        let worker = self.workers.get_mut(&owner)?;
        worker.running = worker.running.saturating_sub(1);
        if worker.gone && worker.running == 0 {
            self.workers.remove(&owner);
            return Some(owner);
        }
        None
    }

    /// `worker` handed its page these answers: the receipts this term keeps of them go.
    pub(crate) fn ack(&mut self, worker: &str, mutation_ids: Vec<String>) -> Vec<String> {
        let Some(entry) = self.workers.get_mut(worker) else {
            return Vec::new();
        };
        mutation_ids
            .into_iter()
            .filter(|mutation| entry.kept.remove(mutation))
            .collect()
    }

    /// The provider `worker` attaches as now, while it is attached.
    pub(crate) fn provider(&self, worker: &str) -> Option<u32> {
        self.workers.get(worker)?.provider
    }

    /// `worker` ended, after every call it made: answers the provider that retires, and whether
    /// its receipts go now, with no call that keeps one running.
    pub(crate) fn gone(&mut self, worker: &str) -> (Option<u32>, bool) {
        let Some(entry) = self.workers.get_mut(worker) else {
            return (None, false);
        };
        let provider = entry.provider.take();
        entry.gone = true;
        entry.replays.clear();
        let clear = entry.running == 0;
        if clear {
            self.workers.remove(worker);
        }
        (provider, clear)
    }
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
#[inline(never)]
fn superseded() -> Failure {
    Failure::coded(
        "EMBEDDED_RUNTIME",
        "A newer browser leader term superseded this runtime.",
    )
}

#[cold]
#[inline(never)]
fn conflicting() -> Failure {
    Failure::coded(
        "EMBEDDED_RUNTIME",
        "Conflicting browser leader sessions used the same durable term.",
    )
}
