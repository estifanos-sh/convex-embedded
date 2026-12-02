//! The deployment's own functions the application calls, run on the replication session's socket
//! and never on the device, so one socket carries all of an application's traffic. An action is
//! Convex's `client.action` (`remote::Command::Action`), which the device never replays. A local id
//! in the arguments of an action, a mutation or a watched query is sent as the hosted id it maps
//! to; an id whose pending write may still map it waits for the commit or the settlement that does,
//! and one that never will is refused `EMBEDDED_DEPENDENCY_FAILED`. With no deployment, or none the
//! session reaches, the action is refused `EMBEDDED_OFFLINE` (docs/spec/sync/hosted.yaml, Action).
//!
//! A query a watch names that the application's pack does not hold joins the session's query set
//! (`remote::Command::Subscribe`) while the store stands in the identity the watch is made as, and
//! each result the deployment sends is the watch's answer. A mutation of the deployment's
//! (`remote::Command::Mutation`) waits for a session as Convex's client waits for its socket, and
//! answers once the session's queries read its commit. A mutation a session's driver ended before
//! its answer goes on the next under the request id it was numbered with, on the core's one
//! session, so the deployment runs it once; a client that may replay it keeps a receipt that the
//! session took it, rewritten with the deployment's answer, and a replay of one no answer reached
//! is `EMBEDDED_HOSTED_INDETERMINATE`, as one the store's close took after a socket did: nothing is
//! left to send it again under its request id. One the close took before it was sent answers
//! `EMBEDDED_CLOSED`, and one an ended store took `EMBEDDED_STORE_ENDED`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use binding::{CallRequest, CoreAnswer, Failure, Stand};
use remote::{ActionEnd, RemoteError};
use storage::{EmbeddedStore, Filing, StorageError};
use value::{Time, Value};

use crate::{ClientState, Core};

/// Convex's own words for an action whose socket went before its answer came (convex-js
/// `browser/sync/request_manager.ts`, `restart`).
const LOST: &str = "Connection lost while action was in flight";

/// A call of the deployment's function, waiting to be sent. A mutation carries the request id an
/// earlier driver of the session numbered it with, which it goes again under, and the receipt a
/// client that may replay it keeps.
pub(crate) struct Asked {
    call: u32,
    path: String,
    args: Value,
    /// Whether the arguments' local ids were swapped for hosted ones: a mutation goes again as it
    /// was sent, and a worker's replay of one carries the arguments the worker asked with.
    mapped: bool,
    request: Option<u32>,
    receipt: Option<(String, String)>,
    /// docs/spec/sync/push.yaml, Forward
    forward: bool,
    /// The token provider whose client made the call, which prints the lines of its answer.
    provider: Option<u32>,
}

impl Asked {
    pub(crate) const fn new(call: u32, path: String, args: Value, provider: Option<u32>) -> Self {
        Self {
            call,
            path,
            args,
            provider,
            mapped: false,
            request: None,
            receipt: None,
            forward: false,
        }
    }

    /// The mutation to send again under `request`.
    pub(crate) fn numbered(self, request: u32) -> Self {
        Self {
            request: Some(request),
            ..self
        }
    }

    pub(crate) const fn call(&self) -> u32 {
        self.call
    }

    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) const fn args(&self) -> &Value {
        &self.args
    }

    pub(crate) const fn request(&self) -> Option<u32> {
        self.request
    }

    pub(crate) fn receipt(&self) -> Option<&(String, String)> {
        self.receipt.as_ref()
    }

    pub(crate) const fn forward(&self) -> bool {
        self.forward
    }

    pub(crate) const fn provider(&self) -> Option<u32> {
        self.provider
    }

    /// The call sent with `args`, its local ids swapped for hosted ones.
    fn with(self, args: Value) -> Self {
        Self {
            args,
            mapped: true,
            ..self
        }
    }
}

/// What waits for a row's id to map: an action or a mutation to send, or a watch to subscribe.
enum Parked {
    Action(Asked),
    Mutation(Asked),
    Watch(u32),
}

/// A watch of the deployment's query: what it subscribes, and the identity it is made as.
struct Query {
    path: String,
    args: Value,
    stand: Stand,
}

/// The actions waiting for a session to carry them or for an id of theirs to map, the mutations
/// waiting for a session, and the watches of the deployment's queries.
#[derive(Default)]
pub(crate) struct Hosted {
    waiting: Vec<Asked>,
    /// The calls and watches waiting for an id of theirs to map, by the row, as table and local
    /// id, whose mapping they wait on: only the event that maps or drops that row sends them again.
    awaiting: BTreeMap<(String, String), Vec<Parked>>,
    /// The actions waiting for a session that is stopping or about to start: only a session's
    /// start or end sends them again.
    sessions: Vec<Asked>,
    mutations: Vec<Asked>,
    /// The replicated mutations the deployment answers, whose device run threw while it was
    /// reachable, not sent yet, each with its barrier: the highest commit sequence the device's
    /// queued pushes held when it was called. Each is sent once every push up to its barrier has
    /// settled, so the deployment runs one client's mutations in order.
    deferred: Vec<(Asked, i64)>,
    /// The barrier of every deferred mutation the deployment has not answered, sent or not,
    /// oldest first: the push lane sends no push past the first. One answered behind the first
    /// stays until it comes to the front, so only `barred` names those that hold, and the first
    /// always does.
    barriers: VecDeque<(u32, i64)>,
    barred: BTreeSet<u32>,
    /// The barriers a reopen for a reset of the deployment's state carried, oldest first, each
    /// named by the first push queued past it, or none: the reopened store's outbox replay
    /// numbers the pushes anew, and each barrier is placed once it has (`Core::place`).
    anchors: Vec<(u32, Option<String>)>,
    /// The deferred mutations such a reopen carried unsent, which wait for their barriers' places.
    placing: BTreeMap<u32, Asked>,
    queries: BTreeMap<u32, Query>,
    /// The watches the running session does not hold: a session started holds none of them.
    unsent: BTreeSet<u32>,
    /// Something happened that may let what waits go: an action or a mutation arrived, a row an
    /// action waits on was mapped or dropped, the session they wait for may have started or
    /// ended, or the deployment or the store's close changed what they wait for.
    stirred: bool,
    /// The calls' changes the unsent watches were last judged at: a gate or the identity the store
    /// stands in moving since may let one go.
    judged: u32,
    /// The waiting entries `send_hosted` has examined, which the scale gates count.
    #[cfg(feature = "counters")]
    visits: u64,
}

/// What a call's arguments are once their local ids are swapped for the hosted ids they map to.
enum Mapped {
    Ready(Value),
    /// The row, as table and local id, whose pending write may map it.
    Pending((String, String)),
    Unmapped,
}

impl Hosted {
    pub(crate) fn ask(&mut self, call: u32, path: String, args: Value, provider: Option<u32>) {
        self.waiting.push(Asked::new(call, path, args, provider));
        self.stirred = true;
    }

    pub(crate) fn stir(&mut self) {
        self.stirred = true;
    }

    /// The replicated mutation `call`, which the deployment answers behind the pushes queued up
    /// to commit sequence `barrier`.
    pub(crate) fn defer(
        &mut self,
        call: u32,
        path: String,
        args: Value,
        provider: Option<u32>,
        barrier: i64,
        receipt: Option<(String, String)>,
    ) {
        self.bar(
            Asked {
                forward: true,
                receipt,
                ..Asked::new(call, path, args, provider)
            },
            barrier,
        );
    }

    fn bar(&mut self, asked: Asked, barrier: i64) {
        self.barriers.push_back((asked.call, barrier));
        self.barred.insert(asked.call);
        self.deferred.push((asked, barrier));
        self.stirred = true;
    }

    /// `calls` settled: whether one was a deferred mutation, whose barrier the pushes behind it no
    /// longer wait at.
    pub(crate) fn answered(&mut self, calls: &[u32]) -> bool {
        let mut held = false;
        for call in calls {
            held |= self.barred.remove(call);
        }
        while let Some((call, _)) = self.barriers.front() {
            if self.barred.contains(call) {
                break;
            }
            self.barriers.pop_front();
        }
        held
    }

    /// The commit sequence the push lane sends no push past, while a deferred mutation is
    /// unanswered.
    pub(crate) fn barrier(&self) -> Option<i64> {
        self.barriers.front().map(|first| first.1)
    }

    /// A write of the device settled, an answered record's entries were placed, or the
    /// deployment's reachability moved: a deferred mutation may go, or go back to the device.
    pub(crate) fn settled(&mut self) {
        self.stirred |= !self.deferred.is_empty();
    }

    /// Whether `send_hosted` has work the last turn's events left it: a stir or a gate moved
    /// after it ran.
    pub(crate) const fn owes(&self, changes: u32) -> bool {
        self.stirred || self.judged != changes
    }

    /// The row `id` of `table` was mapped, or dropped: what waits on it is sent again.
    pub(crate) fn mapped(&mut self, table: &str, id: &str) {
        if self.awaiting.is_empty() {
            return;
        }
        if let Some(parked) = self.awaiting.remove(&(table.to_owned(), id.to_owned())) {
            self.unpark(parked);
        }
    }

    fn unpark(&mut self, parked: Vec<Parked>) {
        for parked in parked {
            match parked {
                Parked::Action(asked) => self.waiting.push(asked),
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
        let held = self.awaiting.entry(row).or_default();
        if let Parked::Watch(watch) = &parked
            && held
                .iter()
                .any(|held| matches!(held, Parked::Watch(other) if other == watch))
        {
            return;
        }
        held.push(parked);
    }

    /// An upload completed or was dropped, which writes no row: everything waiting on a file's
    /// id is sent again.
    pub(crate) fn uploaded(&mut self) {
        let start = ("_storage".to_owned(), String::new());
        let files: Vec<(String, String)> = self
            .awaiting
            .range(start..)
            .map(|(file, _)| file)
            .take_while(|(table, _)| table == "_storage")
            .cloned()
            .collect();
        for file in files {
            if let Some(parked) = self.awaiting.remove(&file) {
                self.unpark(parked);
            }
        }
    }

    /// Takes the deployment's mutation, which waits at `barrier` as a deferred one does: one a
    /// client may replay keeps, as that client's receipt, that the session took it.
    pub(crate) fn mutate(
        &mut self,
        call: u32,
        path: String,
        args: Value,
        provider: Option<u32>,
        receipt: Option<(String, String)>,
        barrier: i64,
    ) {
        self.bar(
            Asked {
                receipt,
                ..Asked::new(call, path, args, provider)
            },
            barrier,
        );
    }

    /// The mutations a session ended before sending go on the next, ahead of those that came
    /// after them.
    pub(crate) fn unsent(&mut self, mut unsent: Vec<Asked>) {
        if unsent.is_empty() {
            return;
        }
        unsent.append(&mut self.mutations);
        self.mutations = unsent;
        self.stirred = true;
    }

    /// Takes a watch of the deployment's query.
    pub(crate) fn watch(&mut self, watch: u32, request: CallRequest, args: Value) {
        self.queries.insert(
            watch,
            Query {
                path: request.name,
                args,
                stand: request.stand,
            },
        );
        self.unsent.insert(watch);
        self.stirred = true;
    }

    /// The query call a watch of the deployment's query answers, as the application made it.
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

    /// Lets go of `watch`: whether it was a watch of the deployment's query.
    pub(crate) fn unwatch(&mut self, watch: u32) -> bool {
        self.unsent.remove(&watch);
        self.queries.remove(&watch).is_some()
    }

    /// A session started: it holds none of the watches, and what waited for it may go.
    pub(crate) fn started(&mut self) {
        self.unsent = self.queries.keys().copied().collect();
        self.ended();
    }

    /// Replication ended for good: every watch of the deployment's queries answers why at the next
    /// send, and is subscribed again once a session starts.
    pub(crate) fn refused(&mut self) {
        self.unsent = self.queries.keys().copied().collect();
        self.stirred = true;
    }

    /// A session started or its driver ended: the actions waiting for a session are sent again.
    pub(crate) fn ended(&mut self) {
        self.waiting.append(&mut self.sessions);
        self.stirred = true;
    }

    pub(crate) fn abandon(&mut self, call: u32) {
        self.waiting.retain(|asked| asked.call != call);
        self.sessions.retain(|asked| asked.call != call);
        self.awaiting.retain(|_, parked| {
            parked.retain(|parked| match parked {
                Parked::Action(asked) => asked.call != call,
                Parked::Mutation(_) | Parked::Watch(_) => true,
            });
            !parked.is_empty()
        });
    }

    /// Takes up the actions and mutations `ended` had not answered, for a store a reset of the
    /// deployment's state reopened: each goes as it would have, a mutation under the request id it
    /// was numbered with, and a deferred mutation keeps its place among the device's pushes, its
    /// barrier named by the push after it (docs/spec/sync/reset.md, Carried).
    pub(crate) fn carry(&mut self, ended: &mut Self) {
        self.barred
            .extend(ended.anchors.iter().map(|(call, _)| *call));
        self.anchors.append(&mut ended.anchors);
        self.placing.append(&mut ended.placing);
        self.placing.extend(
            std::mem::take(&mut ended.deferred)
                .into_iter()
                .map(|(asked, _)| (asked.call, asked)),
        );
        let parked = std::mem::take(&mut ended.awaiting).into_values().flatten();
        for parked in parked {
            match parked {
                Parked::Action(asked) => self.waiting.push(asked),
                Parked::Mutation(asked) => self.mutations.push(asked),
                Parked::Watch(_) => {}
            }
        }
        self.waiting.append(&mut ended.waiting);
        self.waiting.append(&mut ended.sessions);
        self.mutations.append(&mut ended.mutations);
        self.stirred = true;
    }

    /// The deployment's mutations waiting for a session to carry them.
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
            && self.placing.is_empty()
    }
}

impl Core {
    /// Sends each waiting action whose ids map on the running session, refusing the ones that
    /// cannot run. One waiting for a session about to start waits for its start. Then the
    /// mutations and the watches' queries the session may now carry.
    #[inline(never)]
    pub(crate) fn send_hosted(&mut self, now: Time) {
        // A carrying stop leaves the stir for the reopened instance, or for the close that ends
        // the carry.
        if !self.is_open() && self.carrying() {
            return;
        }
        if !self.hosted.placing.is_empty()
            && self.is_open()
            && self.handlers.is_none()
            && !self.routing()
        {
            self.unplaced();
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
            self.send_actions(open, deployed);
            self.send_deferred(open, deployed);
            self.send_mutations(open, deployed);
        }
        self.send_queries(open, deployed);
    }

    /// docs/spec/sync/hosted.yaml, Ids
    fn send_actions(&mut self, open: bool, deployed: Deployed) {
        if !open || matches!(deployed, Deployed::None | Deployed::Refused) {
            for parked in std::mem::take(&mut self.hosted.awaiting).into_values() {
                for parked in parked {
                    match parked {
                        Parked::Action(asked) => self.hosted.waiting.push(asked),
                        Parked::Mutation(asked) => self.hosted.mutations.push(asked),
                        Parked::Watch(watch) => {
                            self.hosted.unsent.insert(watch);
                        }
                    }
                }
            }
            let sessions = std::mem::take(&mut self.hosted.sessions);
            self.hosted.waiting.extend(sessions);
        }
        for asked in std::mem::take(&mut self.hosted.waiting) {
            #[cfg(feature = "counters")]
            self.hosted.visit();
            if !open {
                self.outbox
                    .settle(asked.call, crate::failed(&self.refused().into()));
                continue;
            }
            if matches!(deployed, Deployed::None) {
                self.outbox.settle(asked.call, undeployed());
                continue;
            }
            if matches!(deployed, Deployed::Refused) {
                self.outbox.settle(asked.call, self.refusal());
                continue;
            }
            let Some(asked) = self.map_args(asked, Parked::Action) else {
                continue;
            };
            let args = asked.args;
            match (&mut self.client, deployed) {
                (_, Deployed::None) => self.outbox.settle(asked.call, undeployed()),
                (ClientState::Active(client), _) if client.running() => {
                    client.action(asked.call, asked.path, args, asked.provider);
                }
                (_, Deployed::Starting) => {
                    self.hosted.sessions.push(Asked { args, ..asked });
                }
                (_, Deployed::Unreachable) => self.outbox.settle(asked.call, unreachable()),
                (_, Deployed::Refused) => self.outbox.settle(asked.call, self.refusal()),
            }
        }
    }

    /// Hands each deferred mutation to the deployment's once every push up to its barrier has
    /// settled, every record those pushes carried is placed and the store holds no row the
    /// deployment may not show yet, in order, so its run reads each earlier write of the device
    /// (docs/spec/mutations/online.yaml, Barrier). Out of reach before that, a replicated one runs
    /// on the device again, its store then the device's whole truth, and a plain one passes its
    /// barrier as in reach, to wait for a session; a closing store's calls refused it; one ready
    /// but for a wedged field is refused with the wedge (docs/spec/fields/log.yaml, Wedged). A
    /// sent one waits for the deployment's answer as any of its mutations does, and nothing waits
    /// behind it but the pushes past its barrier.
    fn send_deferred(&mut self, open: bool, deployed: Deployed) {
        if !open {
            self.hosted.anchors.clear();
            self.hosted.placing.clear();
        }
        if self.hosted.deferred.is_empty() {
            return;
        }
        let unsendable = !open || matches!(deployed, Deployed::None | Deployed::Refused);
        if unsendable || !self.reaches() {
            let (forwarded, plain): (Vec<_>, Vec<_>) = std::mem::take(&mut self.hosted.deferred)
                .into_iter()
                .partition(|(asked, _)| asked.forward);
            let calls: Vec<u32> = forwarded.iter().map(|(asked, _)| asked.call).collect();
            if open {
                self.calls.recall(&calls);
            }
            if unsendable {
                self.hosted
                    .mutations
                    .extend(plain.into_iter().map(|(asked, _)| asked));
            } else {
                self.hosted.deferred = plain;
            }
            self.unbar(&calls);
            if self.hosted.deferred.is_empty() {
                return;
            }
        }
        let low = match self.store.remote().envelope().span() {
            Ok((low, _)) => low,
            Err(error) => {
                let failure = Failure::from(error);
                for (asked, _) in std::mem::take(&mut self.hosted.deferred) {
                    self.outbox.settle(
                        asked.call,
                        CoreAnswer::Failed {
                            failure: failure.clone(),
                        },
                    );
                }
                return;
            }
        };
        let ready = self
            .hosted
            .deferred
            .iter()
            .take_while(|(_, barrier)| low.is_none_or(|low| low > *barrier))
            .count();
        if ready == 0 {
            return;
        }
        let owed = match self.store.fields().unshown(1) {
            Ok(rows) => !rows.is_empty(),
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
                return;
            }
        };
        if owed {
            let Some(wedged) = self.replication.wedged() else {
                return;
            };
            let answer = crate::failed(&Failure {
                refusal: wedged.refusal.clone(),
                ..Failure::coded(&wedged.code, wedged.message.clone())
            });
            let calls: Vec<u32> = self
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

    /// Places the barriers a reopen carried among the pushes its store's outbox replay queued: each
    /// stands just before the push that followed it, or past every push queued when none did, and
    /// its deferred mutation waits there again (docs/spec/sync/reset.md, Carried).
    pub(crate) fn place(&mut self) {
        if self.hosted.anchors.is_empty() {
            return;
        }
        let envelope = self.store.remote().envelope();
        let placed = envelope.span().and_then(|(_, high)| {
            self.hosted
                .anchors
                .iter()
                .map(|(call, anchor)| {
                    let seq = match anchor {
                        Some(id) => envelope.seq(id)?,
                        None => None,
                    };
                    Ok((*call, seq.map_or(high, |seq| seq - 1)))
                })
                .collect::<Result<Vec<_>, StorageError>>()
        });
        let placed = match placed {
            Ok(placed) => placed,
            Err(error) => {
                let failure = Failure::from(error);
                let unsent: Vec<u32> = self.hosted.placing.keys().copied().collect();
                self.hosted.placing.clear();
                self.refuse_unsent(&unsent, &crate::failed(&failure));
                self.failure.get_or_insert(failure);
                return;
            }
        };
        self.hosted.anchors.clear();
        // The carried barriers are older than any deferred since the reopen, so they stand first.
        let mut barriers = VecDeque::with_capacity(placed.len() + self.hosted.barriers.len());
        let mut deferred = Vec::with_capacity(placed.len() + self.hosted.deferred.len());
        for (call, barrier) in placed {
            if !self.hosted.barred.contains(&call) {
                continue;
            }
            barriers.push_back((call, barrier));
            if let Some(asked) = self.hosted.placing.remove(&call) {
                deferred.push((asked, barrier));
            }
        }
        barriers.append(&mut self.hosted.barriers);
        self.hosted.barriers = barriers;
        deferred.append(&mut self.hosted.deferred);
        self.hosted.deferred = deferred;
        envelope.hold(self.hosted.barrier());
        self.hosted.stirred = true;
    }

    /// Names each barrier by the first push queued past it, before the store a reset of the
    /// deployment's state ended closes (docs/spec/sync/reset.md, Carried). A store that cannot
    /// name them refuses each deferred mutation not yet sent, which could not keep its place, with
    /// its failure; one sent holds every push the reopened store queues until it is answered.
    pub(crate) fn anchor(&mut self) {
        let envelope = self.store.remote().envelope();
        let barred = &self.hosted.barred;
        let named = self
            .hosted
            .barriers
            .iter()
            .filter(|(call, _)| barred.contains(call))
            .map(|(call, barrier)| Ok((*call, envelope.past(*barrier)?)))
            .collect::<Result<Vec<_>, StorageError>>();
        let error = match named {
            Ok(mut named) => return self.hosted.anchors.append(&mut named),
            Err(error) => error,
        };
        let failure = Failure::from(error);
        let unsent: Vec<u32> = std::mem::take(&mut self.hosted.deferred)
            .into_iter()
            .map(|(asked, _)| asked.call)
            .collect();
        self.refuse_unsent(&unsent, &crate::failed(&failure));
        let barred = &self.hosted.barred;
        let held = self
            .hosted
            .barriers
            .iter()
            .filter(|(call, _)| barred.contains(call))
            .map(|(call, _)| (*call, None));
        self.hosted.anchors.extend(held);
        self.failure.get_or_insert(failure);
    }

    /// The carried deferred mutations wait for an install to place them, and none is underway: a
    /// forwarded one is refused as a call made before the pack was installed is, and a plain one,
    /// which needs no pack, is placed among the pushes the store holds, as one called now is
    /// (docs/spec/sync/reset.md, Carried).
    fn unplaced(&mut self) {
        let mut forwarded = Vec::new();
        self.hosted.placing.retain(|call, asked| {
            if asked.forward {
                forwarded.push(*call);
            }
            !asked.forward
        });
        let answer = crate::dispatch::answer_of(crate::handlers::Ran::unready().done);
        self.refuse_unsent(&forwarded, &answer);
        self.place();
    }

    /// Refuses the deferred mutations `calls`, none sent, with `answer`: none waits to be sent,
    /// to be carried or to be placed any longer, and the pushes behind them go on.
    fn refuse_unsent(&mut self, calls: &[u32], answer: &CoreAnswer) {
        if calls.is_empty() {
            return;
        }
        let refused: BTreeSet<u32> = calls.iter().copied().collect();
        for call in calls {
            self.calls.sent(*call);
            self.outbox.settle(*call, answer.clone());
        }
        self.deferred.retain(|(call, _)| !refused.contains(call));
        self.hosted
            .anchors
            .retain(|(call, _)| !refused.contains(call));
        self.unbar(calls);
    }

    /// The mutation `call` the deployment answers stands as a barrier: the push lane sends no push
    /// past it until `call` settles, whatever settles it (docs/spec/mutations/online.yaml, Barrier).
    pub(crate) fn bar(&mut self, call: u32) {
        self.store.remote().envelope().hold(self.hosted.barrier());
        self.replication.owe();
        self.outbox.track(call);
    }

    /// The deferred mutations `calls` settled, or ran on the device again: the push lane holds to
    /// the next barrier, and goes on.
    pub(crate) fn unbar(&mut self, calls: &[u32]) {
        if self.hosted.answered(calls) {
            self.store.remote().envelope().hold(self.hosted.barrier());
            self.replication.owe();
        }
    }

    /// Hands the running session each waiting mutation, in the order they came; with no session
    /// they wait for one, as Convex's client holds a mutation until its socket opens.
    fn send_mutations(&mut self, open: bool, deployed: Deployed) {
        for asked in std::mem::take(&mut self.hosted.mutations) {
            #[cfg(feature = "counters")]
            self.hosted.visit();
            if !open {
                self.outbox
                    .settle(asked.call, crate::failed(&self.refused().into()));
                continue;
            }
            if matches!(deployed, Deployed::None) {
                self.outbox.settle(asked.call, undeployed());
                continue;
            }
            if matches!(deployed, Deployed::Refused) {
                self.outbox.settle(asked.call, self.refusal());
                continue;
            }
            let running = matches!(&self.client, ClientState::Active(client) if client.running());
            if !running {
                self.hosted.mutations.push(asked);
                continue;
            }
            let asked = if asked.mapped {
                asked
            } else {
                let Some(asked) = self.map_args(asked, Parked::Mutation) else {
                    continue;
                };
                asked
            };
            if let ClientState::Active(client) = &mut self.client {
                client.mutation(asked);
            }
        }
    }

    /// `asked` with its arguments' local ids swapped for hosted ones, or `None` once it is parked
    /// on a row whose mapping is pending or answered: it never maps, or the store failed.
    fn map_args(&mut self, asked: Asked, park: fn(Asked) -> Parked) -> Option<Asked> {
        match mapped(&self.store, &asked.args) {
            Ok(Mapped::Ready(args)) => Some(asked.with(args)),
            Ok(Mapped::Pending(row)) => {
                self.hosted.park(row, park(asked));
                None
            }
            Ok(Mapped::Unmapped) => {
                self.outbox.settle(asked.call, unmapped());
                None
            }
            Err(error) => {
                self.outbox.settle(
                    asked.call,
                    CoreAnswer::Failed {
                        failure: Failure::from(error),
                    },
                );
                None
            }
        }
    }

    /// Subscribes, on the running session, each watch it does not hold whose identity the store
    /// stands in; with no deployment each answers `EMBEDDED_OFFLINE`.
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
                    self.outbox.publish(watch, at, Some(undeployed()));
                }
                (ClientState::Active(client), _)
                    if client.running() && self.calls.serves(&query.stand) =>
                {
                    let path = query.path.clone();
                    let provider = crate::provider_of(&query.stand);
                    match mapped(&self.store, &query.args) {
                        Ok(Mapped::Ready(args)) => client.subscribe(watch, path, args, provider),
                        Ok(Mapped::Pending(row)) => self.hosted.park(row, Parked::Watch(watch)),
                        Ok(Mapped::Unmapped) => {
                            let at = self.watches.at();
                            self.outbox.publish(watch, at, Some(unmapped()));
                        }
                        Err(error) => {
                            let at = self.watches.at();
                            let failure = Failure::from(error);
                            self.outbox
                                .publish(watch, at, Some(CoreAnswer::Failed { failure }));
                        }
                    }
                }
                (_, Deployed::Refused) => {
                    let at = self.watches.at();
                    self.outbox.publish(watch, at, Some(self.refusal()));
                }
                _ => {
                    self.hosted.unsent.insert(watch);
                }
            }
        }
    }

    /// What a call or watch that waits on the deployment answers once replication ended for good.
    fn refusal(&self) -> CoreAnswer {
        self.terminal().map_or_else(unreachable, crate::failed)
    }

    /// Whether a deployment is configured, and whether a session to it runs or starts now.
    fn deployed(&mut self, now: Time) -> Deployed {
        if !self.configured() {
            return Deployed::None;
        }
        if self.terminal().is_some() {
            return Deployed::Refused;
        }
        let running = matches!(&self.client, ClientState::Active(client) if !client.ended());
        if running || self.startable(now) {
            Deployed::Starting
        } else {
            Deployed::Unreachable
        }
    }
}

#[derive(Clone, Copy)]
enum Deployed {
    None,
    Starting,
    Unreachable,
    /// Replication ended for good: the deployment cannot speak to this build.
    Refused,
}

/// The answer a deployment's function's end is to the call or watch that made it: the
/// deployment's value or error, the error Convex's client gives an action whose socket went, or
/// `EMBEDDED_HOSTED_INDETERMINATE` when the store's close took the socket, or `closing` says what
/// was lost may have committed (docs/spec/sync/hosted.yaml, Indeterminate).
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

/// The answer a deployment's `result` is: a value returned as its encoding, or the failure it
/// threw.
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

fn threw(path: &str, message: String, data: Option<Value>) -> CoreAnswer {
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

/// `args` with every local id swapped for the hosted id it maps to: `Pending`, with the first such
/// row, while one has a write pending that may map it, `Unmapped` once one has none, so it never
/// will. Mappings only ever appear, so an id that mapped between the reads is read again at once.
fn mapped(store: &EmbeddedStore, args: &Value) -> Result<Mapped, StorageError> {
    let mut result = Err(StorageError::Ended);
    store.job(&mut |store| result = map(store, args))?;
    result
}

fn map(store: &EmbeddedStore, args: &Value) -> Result<Mapped, StorageError> {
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
            return Ok(Mapped::Pending(row));
        }
    }
}

fn swap(
    store: &EmbeddedStore,
    value: &mut Value,
    blocked: &mut Vec<(String, Filing<'static>)>,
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
            if let Filing::Minted { hosted: None, .. } = filing {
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
