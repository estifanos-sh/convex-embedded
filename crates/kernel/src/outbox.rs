//! The one queue of what the core hands its host, in the order the core released it: the answers
//! to the host's calls and the effects for its performers. It alone builds a `settle` and a
//! `publish` (`.ast-grep/rules/outbox-only.yml`), so no answer can overtake what was released
//! before it, and no commit is settled before the watches of its caller's client that owe a run
//! for it have published (docs/spec/queries/watches.yaml, Landed). It is not the store's outbox
//! of unsent writes (`crates/storage/src/outbox.rs`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use binding::{CallRequest, CoreAnswer, CoreEffect, HostFailure, Stand, Writer};
use storage::EmbeddedStore;

use crate::edits;
use crate::fan::{FIRST, Fan, Named};
use crate::journal::REPLAYED;
use crate::sealer::{Sealer, Withheld};
use crate::spans::{Spans, Trace};

/// A client of the core: the provider its host numbered, as its calls stand and its subscribers
/// were made (`fan.rs`), 0 for one that stands as none.
type Client = u32;

/// A settlement held for the watches that owe an answer for its commit or an earlier change.
type Held = (u64, u32, CoreAnswer, On);

/// Where a settled commit was made: in the device's store, or on the deployment, which answered it.
pub(crate) enum On {
    Device(Option<String>),
    Deployment,
}

/// docs/spec/storage/durability.md, Marker
struct Mark {
    op: u32,
    name: String,
    count: u32,
}

impl Mark {
    fn effect(&self) -> CoreEffect {
        CoreEffect::Mark {
            op: self.op,
            name: self.name.clone(),
            count: self.count,
        }
    }
}

/// docs/spec/storage/durability.md, Marker
type Queued = Box<Writer<'static>>;

/// docs/spec/storage/durability.md, Marker
enum Hold {
    Free(Queued),
    Asked {
        asked: Mark,
        held: Queued,
    },
    Behind {
        asked: Mark,
        held: Queued,
        next: Mark,
        after: Queued,
    },
    Failed {
        failed: Mark,
        held: Queued,
    },
}

impl Default for Hold {
    fn default() -> Self {
        Self::Free(Box::default())
    }
}

#[derive(Default)]
pub struct Outbox {
    released: Writer<'static>,
    hold: Hold,
    /// docs/spec/queries/watches.yaml, Landed: what each client's turns released, which leaves at
    /// a turn's end once none of that client's watches owes a run; under `None`, the settlements
    /// of calls no client made, which leave once nothing of any client's waits.
    waiting: BTreeMap<Option<Client>, Writer<'static>>,
    /// The answer each watch of the core's own found for its call, by watch, settled with the
    /// answers that wait; a run again before then replaces it, and one that loads withdraws it.
    found: BTreeMap<u32, (u32, CoreAnswer)>,
    /// The landing each client was last handed.
    stamps: BTreeMap<Client, u64>,
    /// The landing the last `landed` effect named.
    stamped: Option<u64>,
    /// The client of each call a client made, until it settles.
    callers: BTreeMap<u32, Client>,
    /// Each watch that owes an answer, with the commit sequence of the first change it owes one
    /// for and the clients it reached when it came to owe it.
    owed: BTreeMap<u32, (u64, Vec<Client>)>,
    /// The sequences the watches owe, counted: the least is the oldest change any watch owes.
    oldest: BTreeMap<u64, usize>,
    /// The sequences each client's watches owe, counted, a client with none absent.
    owing: BTreeMap<Client, BTreeMap<u64, usize>>,
    /// The settlements of commits some watch of their client's still owes an answer for, by
    /// client, each in the order of their sequences.
    held: BTreeMap<Option<Client>, VecDeque<Held>>,
    pushed: BTreeMap<String, bool>,
    /// docs/spec/storage/end.md, Watches
    replays: BTreeMap<String, (u32, CoreAnswer)>,
    /// The core's own watches whose first answer settles a query call, by the watch, with the call.
    firsts: BTreeMap<u32, u32>,
    /// The core's own watches that answered their call, which the core lets go of.
    answered: Vec<u32>,
    /// The host's subscribers of each watch, whom its publications reach.
    pub(crate) fan: Fan,
    /// The calls whose settlement the scope waits for (`scope.rs`), and those settled since asked.
    tracked: BTreeSet<u32>,
    ended: Vec<u32>,
    joined: BTreeMap<u32, Vec<(u32, CallRequest)>>,
    unjoined: Vec<(u32, CallRequest)>,
    /// The store ended for good: no watch runs again and no landing is read, so nothing waits.
    over: bool,
    /// docs/spec/fields/sealed.yaml, Delivered: what opens each answer's sealed values before it
    /// leaves, and holds one whose key loads.
    pub(crate) sealer: Sealer,
    /// docs/spec/sync/status.yaml, Observed
    pub(crate) spans: Spans,
}

impl Outbox {
    /// docs/spec/sync/status.yaml, Observed
    pub(crate) fn traced(&mut self) -> Option<Trace<'_>> {
        match &mut self.spans {
            Spans::Off => None,
            Spans::On(traced) => Some(Trace {
                traced,
                out: &mut self.released,
            }),
        }
    }

    /// The call `call`, made standing as `stand`, is its client's.
    pub(crate) fn call(&mut self, call: u32, stand: &Stand) {
        let client = match stand {
            Stand::Provider { provider } => *provider,
            Stand::Any => 0,
            Stand::Partition { .. } => return,
        };
        self.callers.insert(call, client);
    }

    /// docs/spec/queries/watches.yaml, Landed: an answer of `client`'s, or what it released
    /// behind one, waits for a turn's end where none of its watches owes a run; what else it
    /// releases leaves at once, behind the landing it was last handed. What no client's waits
    /// behind whatever waits.
    fn hand(&mut self, effect: &CoreEffect, client: Option<Client>, answers: bool) {
        if self.over {
            sized(effect, &mut self.released);
            return;
        }
        let waits = match client {
            Some(client) => {
                answers
                    || self.waiting.contains_key(&Some(client))
                    || !self.stamps.contains_key(&client)
            }
            None => !self.waiting.is_empty(),
        };
        if waits {
            sized(effect, self.waiting.entry(client).or_default());
            return;
        }
        if let Some(at) = client.and_then(|client| self.stamps.get(&client).copied()) {
            self.lead(at);
        }
        sized(effect, &mut self.released);
    }

    /// Names `at` as the landing of what is released after it, unless the last `landed` did.
    fn lead(&mut self, at: u64) {
        if self.stamped != Some(at) {
            self.stamped = Some(at);
            CoreEffect::Landed {
                at: i64::try_from(at).unwrap_or(i64::MAX),
            }
            .encode(&mut self.released);
        }
    }

    /// The clients `watch` reaches: its subscribers', or the client of the call a watch of the
    /// core's own answers.
    fn reached(&self, watch: u32) -> Vec<Client> {
        if watch & FIRST == 0 {
            let mut clients: Vec<Client> = self.fan.clients(watch).collect();
            clients.sort_unstable();
            clients.dedup();
            clients
        } else {
            self.firsts
                .get(&watch)
                .and_then(|call| self.callers.get(call))
                .copied()
                .into_iter()
                .collect()
        }
    }

    /// The oldest change a watch reaching `client` owes an answer for, any watch's for `None`.
    fn least(&self, client: Option<Client>) -> Option<u64> {
        let oldest = match client {
            None => &self.oldest,
            Some(client) => self.owing.get(&client)?,
        };
        oldest.keys().next().copied()
    }

    /// docs/spec/queries/watches.yaml, Landed: at a turn's end, what waited of each client none
    /// of whose watches owes a run leaves behind the landing the store stands at, every answer of
    /// one version of it; a landing the store cannot read leaves everything waiting.
    pub(crate) fn flush(&mut self, store: &EmbeddedStore) {
        if self.waiting.is_empty() {
            return;
        }
        let mut read = Err(storage::StorageError::Ended);
        let ran = store.job(&mut |store| read = store.fields().landed());
        let Ok(landed) = ran.and(read) else {
            return;
        };
        let leaving: Vec<Client> = self
            .waiting
            .keys()
            .filter_map(|client| *client)
            .filter(|client| !self.owing.contains_key(client))
            .collect();
        for client in leaving {
            self.stamps.insert(client, landed);
            self.leave(Some(client), Some(landed));
        }
        if self.waiting.keys().all(Option::is_none) {
            self.leave(None, None);
        }
    }

    /// Releases what waited of `client`, behind `landed`, then settles the calls its watches of
    /// the core's own found answers for.
    fn leave(&mut self, client: Option<Client>, landed: Option<u64>) {
        let Some(waiting) = self.waiting.remove(&client) else {
            return;
        };
        if let Some(landed) = landed {
            self.lead(landed);
        }
        let waited = waiting.finish();
        self.released.reserve(waited.len());
        self.released.raw(&waited);
        let found: Vec<u32> = self
            .found
            .iter()
            .filter(|(_, (call, _))| self.callers.get(call).copied() == client)
            .map(|(watch, _)| *watch)
            .collect();
        for watch in found {
            if let Some((call, answer)) = self.found.remove(&watch) {
                self.firsts.remove(&watch);
                self.answered.push(watch);
                self.delivered(call, answer);
            }
        }
    }

    /// Answers the host's call `call`. The core's own replay of an input is answered to no host:
    /// a refusal of one is traced.
    pub fn settle(&mut self, call: u32, answer: CoreAnswer) {
        if call == REPLAYED {
            self.delivered(call, answer);
            return;
        }
        let Some(Withheld::Settle { answer, .. }) =
            self.sealer.deliver(Withheld::Settle { call, answer })
        else {
            return;
        };
        self.delivered(call, answer);
    }

    /// Answers the host's call `call` with what the sealer already delivered: a found answer was
    /// opened as its watch published it.
    fn delivered(&mut self, call: u32, answer: CoreAnswer) {
        if call == REPLAYED {
            if let CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure } = answer {
                CoreEffect::Trace {
                    span: "store.reopen".to_owned(),
                    error: failure.message,
                }
                .encode(&mut self.released);
            }
            return;
        }
        if self.tracked.remove(&call) {
            self.ended.push(call);
        }
        if let Some(joined) = self.joined.remove(&call) {
            if matches!(answer, CoreAnswer::Left) {
                self.unjoined.extend(joined);
            } else {
                for (replay, _) in joined {
                    let settle = CoreEffect::Settle {
                        call: replay,
                        answer: answer.clone(),
                    };
                    let client = self.callers.remove(&replay);
                    self.hand(&settle, client, false);
                }
            }
        }
        if let Some(mut trace) = self.traced() {
            trace.settled(call, &answer);
        }
        let client = self.callers.remove(&call);
        self.hand(&CoreEffect::Settle { call, answer }, client, false);
    }

    pub(crate) fn join(&mut self, original: u32, call: u32, request: CallRequest) {
        self.joined
            .entry(original)
            .or_default()
            .push((call, request));
    }

    pub(crate) fn unjoined(&mut self) -> Vec<(u32, CallRequest)> {
        std::mem::take(&mut self.unjoined)
    }

    /// The scope waits for the settlement of `call`.
    pub(crate) fn track(&mut self, call: u32) {
        self.tracked.insert(call);
    }

    /// The tracked calls settled since the last ask.
    pub(crate) fn ended(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.ended)
    }

    /// Answers the host's call `call` for a commit at `at` made `on` the device or the
    /// deployment: at once when no watch of its client's owes an answer for it or an earlier
    /// change, else once every one has answered.
    pub(crate) fn settle_at(&mut self, call: u32, answer: CoreAnswer, at: u64, on: On) {
        let client = self.callers.get(&call).copied();
        if self.least(client).is_none_or(|oldest| oldest > at) {
            self.settle(call, answer);
        } else {
            if let On::Device(Some(mutation)) = &on {
                self.pushed.insert(mutation.clone(), false);
            }
            self.held
                .entry(client)
                .or_default()
                .push_back((at, call, answer, on));
        }
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn effect(&mut self, effect: &CoreEffect) {
        match effect {
            CoreEffect::Mark { op, name, count } => {
                let mark = Mark {
                    op: *op,
                    name: name.clone(),
                    count: *count,
                };
                self.hold = match std::mem::take(&mut self.hold) {
                    Hold::Free(held) | Hold::Failed { held, .. } => {
                        sized(effect, &mut self.released);
                        Hold::Asked { asked: mark, held }
                    }
                    Hold::Asked { asked, held } => Hold::Behind {
                        asked,
                        held,
                        next: mark,
                        after: Box::default(),
                    },
                    Hold::Behind {
                        asked, held, after, ..
                    } => Hold::Behind {
                        asked,
                        held,
                        next: mark,
                        after,
                    },
                };
            }
            CoreEffect::Transmit { link, bytes, .. } => {
                if let Some(mut trace) = self.traced() {
                    trace.transmitted(*link, bytes.len());
                }
                self.wait(effect);
            }
            CoreEffect::Unlink { .. } => self.wait(effect),
            _ => sized(effect, &mut self.released),
        }
    }

    /// docs/spec/storage/durability.md, Marker
    fn wait(&mut self, effect: &CoreEffect) {
        self.hold = match std::mem::take(&mut self.hold) {
            Hold::Free(mut held) => {
                sized(effect, &mut held);
                Hold::Free(held)
            }
            Hold::Asked { asked, mut held } => {
                sized(effect, &mut held);
                Hold::Asked { asked, held }
            }
            Hold::Behind {
                asked,
                held,
                next,
                mut after,
            } => {
                sized(effect, &mut after);
                Hold::Behind {
                    asked,
                    held,
                    next,
                    after,
                }
            }
            Hold::Failed { failed, mut held } => {
                sized(effect, &mut held);
                sized(&failed.effect(), &mut self.released);
                Hold::Asked {
                    asked: failed,
                    held,
                }
            }
        };
    }

    /// docs/spec/storage/durability.md, Marker
    pub(crate) fn marked(&mut self, op: u32, failure: Option<HostFailure>) {
        let (Hold::Asked { asked, .. } | Hold::Behind { asked, .. }) = &self.hold else {
            return;
        };
        if asked.op != op {
            return;
        }
        if let Some(failure) = failure {
            sized(
                &CoreEffect::Trace {
                    span: "marker".to_owned(),
                    error: failure.message,
                },
                &mut self.released,
            );
            self.hold = match std::mem::take(&mut self.hold) {
                Hold::Asked { asked, held } => Hold::Failed {
                    failed: asked,
                    held,
                },
                Hold::Behind {
                    mut held,
                    next,
                    after,
                    ..
                } => {
                    held.raw(&(*after).finish());
                    sized(&next.effect(), &mut self.released);
                    Hold::Asked { asked: next, held }
                }
                hold @ (Hold::Free(_) | Hold::Failed { .. }) => hold,
            };
            return;
        }
        self.hold = match std::mem::take(&mut self.hold) {
            Hold::Asked { held, .. } => Hold::Free(held),
            Hold::Behind {
                held, next, after, ..
            } => {
                self.released.raw(&(*held).finish());
                sized(&next.effect(), &mut self.released);
                Hold::Asked {
                    asked: next,
                    held: after,
                }
            }
            hold @ (Hold::Free(_) | Hold::Failed { .. }) => hold,
        };
    }

    /// The watch owes an answer for the changes from `at` on.
    pub(crate) fn owe(&mut self, watch: u32, at: u64) {
        let clients = match self.owed.remove(&watch) {
            Some((owed, clients)) if owed <= at => {
                self.owed.insert(watch, (owed, clients));
                return;
            }
            Some((owed, clients)) => {
                self.count(owed, &clients, false);
                clients
            }
            None => self.reached(watch),
        };
        self.count(at, &clients, true);
        self.owed.insert(watch, (at, clients));
    }

    /// `client` subscribed to `watch`: while the watch owes, what that client is released waits for
    /// its run as what its other clients are released does.
    pub(crate) fn reach(&mut self, watch: u32, client: Client) {
        let Some((owed, clients)) = self.owed.get_mut(&watch) else {
            return;
        };
        if clients.contains(&client) {
            return;
        }
        clients.push(client);
        let owed = *owed;
        Self::counted(self.owing.entry(client).or_default(), owed, true);
    }

    /// The client `client` is gone: no watch's run holds what it is released, and what waits of
    /// it leaves now.
    pub(crate) fn depart(&mut self, client: Client) {
        for (_, clients) in self.owed.values_mut() {
            clients.retain(|reached| *reached != client);
        }
        self.owing.remove(&client);
        for (_, call, answer, on) in self.held.remove(&Some(client)).into_iter().flatten() {
            if let On::Device(Some(mutation)) = on {
                self.pushed.remove(&mutation);
            }
            self.settle(call, answer);
        }
        self.leave(Some(client), None);
        self.stamps.remove(&client);
    }

    /// The watch answered at or after every change it owed: its publication, if it moved (the
    /// sequence it stands at and its answer, `None` while it loads), leaves first, then every
    /// settlement no watch still precedes.
    pub(crate) fn answer(&mut self, watch: u32, publication: Option<(i64, Option<CoreAnswer>)>) {
        if let Some((at, answer)) = publication {
            self.publish(watch, at, answer);
        }
        self.pay(watch);
    }

    /// Publishes the answer of a watch that owes none for any commit: the deployment's result of
    /// its query. A watch of the core's own settles its call with its first answer instead
    /// (docs/spec/queries/watches.yaml, Shared).
    pub(crate) fn publish(&mut self, watch: u32, at: i64, answer: Option<CoreAnswer>) {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("publish");
        let answer = if let Some(answer) = answer {
            #[cfg(feature = "counters")]
            let delivering = storage::Phase::enter("publish sealer deliver");
            let delivered = self.sealer.deliver(Withheld::Publish { watch, at, answer });
            #[cfg(feature = "counters")]
            drop(delivering);
            let Some(Withheld::Publish { answer, .. }) = delivered else {
                return;
            };
            Some(answer)
        } else {
            self.sealer.supersede(watch);
            None
        };
        if let Some(call) = self.firsts.get(&watch).copied() {
            match answer {
                Some(answer) => {
                    self.found.insert(watch, (call, answer));
                    let client = self.callers.get(&call).copied();
                    self.waiting.entry(client).or_default();
                }
                None => {
                    self.found.remove(&watch);
                }
            }
            return;
        }
        let Some((subscribers, held)) = self.fan.reach(watch) else {
            return;
        };
        let mut shape = None;
        let edits = match (held, &answer) {
            (Some((previous, Some(mut held))), Some(CoreAnswer::Returned { value })) => {
                let edits = edits::between(previous, &mut held, value);
                shape = edits.is_some().then_some(held);
                edits
            }
            _ => None,
        };
        let (answer, edited, edits, puts, named) = if let Some((edits, puts, dropped)) = edits {
            let put = edits::named_files(&puts);
            (
                None,
                answer,
                Some(edits),
                Some(puts),
                Named::Edited { put, dropped },
            )
        } else {
            let named = match &answer {
                Some(CoreAnswer::Returned { value }) => edits::named_files(value),
                _ => Vec::new(),
            };
            (answer, None, None, None, Named::Whole(named))
        };
        let mut by: BTreeMap<Client, Vec<u32>> = BTreeMap::new();
        for subscriber in subscribers {
            by.entry(self.fan.client(subscriber))
                .or_default()
                .push(subscriber);
        }
        let answered = answer.is_some() || edits.is_some();
        let mut moved = self.fan.name(watch, named, &by);
        let mut effect = CoreEffect::Publish {
            watch,
            subscribers: Vec::new(),
            at,
            answer,
            edits,
            puts,
            owed: None,
        };
        for (client, reached) in by {
            let leases = moved.remove(&client).unwrap_or_default();
            self.lease(client, leases.held, Vec::new());
            if let CoreEffect::Publish {
                subscribers, owed, ..
            } = &mut effect
            {
                *subscribers = reached;
                *owed = leases.owed;
            }
            self.hand(&effect, Some(client), true);
            if let (Some(mut trace), CoreEffect::Publish { subscribers, .. }) =
                (self.traced(), &effect)
            {
                for subscriber in subscribers {
                    trace.published(*subscriber, answered);
                }
            }
            self.lease(client, Vec::new(), leases.released);
        }
        let CoreEffect::Publish { answer, .. } = effect else {
            return;
        };
        self.fan.published(watch, at, answer.or(edited), shape);
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed: a keyring answer moved, so each delivery a key held
    /// back is delivered again.
    pub(crate) fn unsealed(&mut self) {
        for waiting in self.sealer.unheld() {
            match waiting {
                Withheld::Publish { watch, at, answer } => self.publish(watch, at, Some(answer)),
                Withheld::Settle { call, answer } => self.settle(call, answer),
            }
        }
    }

    /// docs/spec/queries/watches.yaml, Urls
    fn lease(&mut self, client: Client, held: Vec<String>, released: Vec<String>) {
        if held.is_empty() && released.is_empty() {
            return;
        }
        self.hand(&CoreEffect::Urls { held, released }, Some(client), true);
    }

    /// Hands each client what the subscribers that joined or left moved of its local URLs.
    pub(crate) fn leases(&mut self) {
        for (client, leases) in self.fan.moved() {
            self.lease(client, leases.held, leases.released);
        }
    }

    /// Hands `subscriber`, which just joined a watch or holds no answer of it
    /// (docs/spec/queries/watches.yaml, Unheld), the answer that watch last published.
    pub(crate) fn joined(&mut self, subscriber: u32) {
        if let Some((watch, at, answer)) = self.fan.held(subscriber) {
            let effect = CoreEffect::Publish {
                watch,
                subscribers: vec![subscriber],
                at,
                answer: Some(answer),
                edits: None,
                puts: None,
                owed: self.fan.owe(subscriber),
            };
            self.hand(&effect, Some(self.fan.client(subscriber)), true);
            if let Some(mut trace) = self.traced() {
                trace.published(subscriber, true);
            }
        }
    }

    /// Hands `subscriber` loading in place of the store's answer of a watch that reads the
    /// deployment's copy from now on (docs/spec/queries/watches.yaml, Joined; Principle 4).
    pub(crate) fn rescoped(&mut self, subscriber: u32) {
        if let Some((watch, at)) = self.fan.forget(subscriber) {
            let effect = CoreEffect::Publish {
                watch,
                subscribers: vec![subscriber],
                at,
                answer: None,
                edits: None,
                puts: None,
                owed: self.fan.owe(subscriber),
            };
            self.hand(&effect, Some(self.fan.client(subscriber)), true);
        }
    }

    /// The core's own watch `watch` answers the query call `call` with its first answer.
    pub(crate) fn first(&mut self, watch: u32, call: u32) {
        self.firsts.insert(watch, call);
    }

    /// The core's own watches that answered their calls since the last ask.
    pub(crate) fn answered(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.answered)
    }

    /// The core's own watch answering `call`, which no longer waits for it.
    pub(crate) fn abandon(&mut self, call: u32) -> Option<u32> {
        let watch = self
            .firsts
            .iter()
            .find_map(|(watch, waiting)| (*waiting == call).then_some(*watch))?;
        self.firsts.remove(&watch);
        self.found.remove(&watch);
        Some(watch)
    }

    /// Lets go of every watch of the core's own, with the call each still owes an answer.
    pub(crate) fn carry_firsts(&mut self) -> BTreeMap<u32, u32> {
        self.found.clear();
        std::mem::take(&mut self.firsts)
    }

    /// Answers every call a watch of the core's own still owes with `answer`: the store closes.
    /// Answers those watches, which the core lets go of.
    pub(crate) fn end_firsts(&mut self, answer: &CoreAnswer) -> Vec<u32> {
        self.found.clear();
        let firsts = std::mem::take(&mut self.firsts);
        for call in firsts.values() {
            self.settle(*call, answer.clone());
        }
        firsts.into_keys().collect()
    }

    /// The watch owes nothing: it answered, or is gone. Only the settlements of the clients it
    /// reached, and of calls no client made, can leave.
    pub(crate) fn pay(&mut self, watch: u32) {
        let Some((owed, clients)) = self.owed.remove(&watch) else {
            return;
        };
        self.count(owed, &clients, false);
        let reached = clients.into_iter().map(Some).chain(std::iter::once(None));
        for client in reached {
            let least = self.least(client);
            let mut leaving = Vec::new();
            if let Some(held) = self.held.get_mut(&client) {
                while held
                    .front()
                    .is_some_and(|(at, ..)| least.is_none_or(|oldest| oldest > *at))
                {
                    leaving.extend(held.pop_front());
                }
                if held.is_empty() {
                    self.held.remove(&client);
                }
            }
            for (_, call, answer, on) in leaving {
                if let On::Device(Some(mutation)) = on {
                    self.pushed.remove(&mutation);
                }
                self.settle(call, answer);
            }
        }
    }

    /// docs/spec/storage/end.md, Watches
    pub(crate) fn pay_all(&mut self, ended: &CoreAnswer) {
        self.lose(ended);
        self.end_replays(ended);
        self.owed.clear();
        self.oldest.clear();
        self.owing.clear();
        self.pushed.clear();
        for (_, call, answer, _) in std::mem::take(&mut self.held).into_values().flatten() {
            self.settle(call, answer);
        }
    }

    /// The store ended for good, closed or not reopened: no watch publishes again and no landing
    /// is read, so every held settlement leaves with its answer and every client's waiting
    /// release unled, and what the core hands from now on leaves at once
    /// (docs/spec/storage/close.md, Drained).
    pub(crate) fn end(&mut self) {
        self.over = true;
        let waiting: Vec<Option<Client>> = self.waiting.keys().copied().collect();
        for client in waiting {
            self.leave(client, None);
        }
        self.owed.clear();
        self.oldest.clear();
        self.owing.clear();
        self.pushed.clear();
        for (_, call, answer, _) in std::mem::take(&mut self.held).into_values().flatten() {
            self.settle(call, answer);
        }
    }

    /// docs/spec/storage/end.md, Watches
    pub(crate) fn lose(&mut self, ended: &CoreAnswer) {
        let mut kept = std::mem::take(&mut self.held);
        for held in kept.values_mut() {
            for (at, call, mut answer, on) in std::mem::take(held) {
                match &on {
                    On::Device(Some(mutation)) if self.pushed.get(mutation) == Some(&false) => {
                        self.pushed.remove(mutation);
                        self.replays.insert(mutation.clone(), (call, answer));
                        continue;
                    }
                    On::Device(None) => answer.clone_from(ended),
                    On::Device(Some(_)) | On::Deployment => {}
                }
                held.push_back((at, call, answer, on));
            }
        }
        kept.retain(|_, held| !held.is_empty());
        self.held = kept;
    }

    /// docs/spec/storage/end.md, Watches
    pub(crate) fn replayed(&mut self, mutation: &str, refusal: Option<CoreAnswer>, at: u64) {
        if let Some(settled) = self.pushed.get_mut(mutation) {
            *settled = true;
        }
        if let Some((call, answer)) = self.replays.remove(mutation) {
            self.settle_at(call, refusal.unwrap_or(answer), at, On::Deployment);
        }
    }

    pub(crate) fn end_replays(&mut self, ended: &CoreAnswer) {
        for (call, _) in std::mem::take(&mut self.replays).into_values() {
            self.settle(call, ended.clone());
        }
    }

    fn count(&mut self, at: u64, clients: &[Client], owing: bool) {
        Self::counted(&mut self.oldest, at, owing);
        for client in clients {
            let oldest = self.owing.entry(*client).or_default();
            Self::counted(oldest, at, owing);
            if oldest.is_empty() {
                self.owing.remove(client);
            }
        }
    }

    fn counted(oldest: &mut BTreeMap<u64, usize>, at: u64, owing: bool) {
        if owing {
            *oldest.entry(at).or_default() += 1;
        } else if let Some(count) = oldest.get_mut(&at) {
            *count -= 1;
            if *count == 0 {
                oldest.remove(&at);
            }
        }
    }

    /// Everything released since the last exchange, encoded in order.
    #[must_use]
    #[inline(never)]
    pub fn release(&mut self) -> Vec<u8> {
        if let Hold::Free(held) = &mut self.hold {
            let bytes = std::mem::take(&mut **held).finish();
            self.released.reserve(bytes.len());
            self.released.raw(&bytes);
        }
        std::mem::take(&mut self.released).finish()
    }
}

/// `effect` encoded onto `out`, its room reserved first: an answer larger than what `out` holds is
/// allocated once at its size, never doubled into.
pub(crate) fn sized(effect: &CoreEffect, out: &mut Writer<'static>) {
    let mut measured = Writer::measure();
    effect.encode(&mut measured);
    out.reserve(measured.size());
    effect.encode(out);
}
