//! The deployment's own functions the application calls, run on the replication session's socket
//! and never on the device, so one socket carries all of an application's traffic. An action is
//! Convex's `client.action` (`remote::Command::Action`), which the device never replays. A local id
//! in the arguments of an action, a mutation or a watched query is sent as the hosted id it maps
//! to; an id whose pending write may still map it waits for the commit or the settlement that
//! does, and one that never will is refused `EMBEDDED_DEPENDENCY_FAILED`. With no deployment, or
//! none the session reaches, the action is refused `EMBEDDED_OFFLINE` (docs/laws/errors.md).
//!
//! A query a watch names that the application's pack does not hold joins the session's query set
//! (`remote::Command::Subscribe`) while the store stands in the identity the watch is made as, and
//! each result the deployment sends is the watch's answer. A mutation of the deployment's
//! (`remote::Command::Mutation`) waits for a session as Convex's client waits for its socket, and
//! answers once the session's queries read its commit. A mutation a session's driver ended before
//! its answer goes on the next under the request id it was numbered with, on the store's one
//! session, so the deployment runs it once; a worker that may replay it keeps that number as its
//! receipt, and the replay goes again under it. Only one the store's close took after a socket
//! did is `EMBEDDED_HOSTED_INDETERMINATE`: nothing is left to send it again; one the close took
//! before it was sent answers `EMBEDDED_STORE_ENDED`.

use std::collections::{BTreeMap, BTreeSet};

use binding::{CallRequest, CoreAnswer, Failure, Stand};
use remote::{ActionEnd, RemoteError};
use storage::{EmbeddedStore, StorageError};
use value::{Time, Value};

use crate::handlers::ids;
use crate::{ClientState, Core};

/// Convex's own words for an action whose socket went before its answer came (convex-js
/// `browser/sync/request_manager.ts`, `restart`).
const LOST: &str = "Connection lost while action was in flight";

/// A call of the deployment's function, waiting to be sent. A mutation carries the request id an
/// earlier session's driver numbered it with, which it goes again under, and the receipt a worker
/// that may replay it keeps that number as.
pub(crate) struct Asked {
    call: u32,
    path: String,
    args: Value,
    /// Whether the arguments' local ids were swapped for hosted ones: a mutation goes again as it
    /// was sent, and a worker's replay of one carries the arguments the worker asked with.
    mapped: bool,
    request: Option<u32>,
    receipt: Option<(String, String)>,
}

impl Asked {
    pub(crate) const fn new(call: u32, path: String, args: Value) -> Self {
        Self {
            call,
            path,
            args,
            mapped: false,
            request: None,
            receipt: None,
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
    queries: BTreeMap<u32, Query>,
    /// The watches the running session does not hold: a session started holds none of them.
    unsent: BTreeSet<u32>,
    /// Something happened that may let what waits go: an action or a mutation arrived, a row an
    /// action waits on was mapped or dropped, the session they wait for may have started or
    /// ended, or the deployment or the store's close changed what they wait for.
    stirred: bool,
    /// The calls' epoch the unsent watches were last judged at: a gate or the identity the store
    /// stands in moving since may let one go.
    judged: u32,
    /// The waiting entries `send_hosted` has examined, which the scale gates count.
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
    pub(crate) fn ask(&mut self, call: u32, path: String, args: Value) {
        self.waiting.push(Asked::new(call, path, args));
        self.stirred = true;
    }

    pub(crate) fn stir(&mut self) {
        self.stirred = true;
    }

    /// Whether `send_hosted` has work the last turn's events left it: a stir or a gate moved
    /// after it ran.
    pub(crate) const fn owes(&self, epoch: u32) -> bool {
        self.stirred || self.judged != epoch
    }

    /// `old` is replaced by `new`: the watches made as one are made as the other.
    pub(crate) fn replace(&mut self, old: u32, new: u32) {
        for query in self.queries.values_mut() {
            if matches!(query.stand, Stand::Provider { provider } if provider == old) {
                query.stand = Stand::Provider { provider: new };
            }
        }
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
        if let Parked::Watch(watch) = &parked {
            if held
                .iter()
                .any(|held| matches!(held, Parked::Watch(other) if other == watch))
            {
                return;
            }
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

    /// Takes the deployment's mutation: one a worker may replay keeps the number it is sent
    /// under as that worker's receipt, and a replay of one sent goes again under that number.
    pub(crate) fn mutate(
        &mut self,
        call: u32,
        path: String,
        args: Value,
        request: Option<u32>,
        receipt: Option<(String, String)>,
    ) {
        self.mutations.push(Asked {
            call,
            path,
            args,
            mapped: false,
            request,
            receipt,
        });
        self.stirred = true;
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

    /// The deployment's mutations waiting for a session to carry them.
    pub(crate) fn waiting(&self) -> usize {
        self.mutations.len()
    }

    pub(crate) const fn visits(&self) -> u64 {
        self.visits
    }

    pub(crate) fn quiet(&self) -> bool {
        self.waiting.is_empty()
            && self.sessions.is_empty()
            && self.awaiting.is_empty()
            && self.mutations.is_empty()
    }
}

impl Core {
    /// Sends each waiting action whose ids map on the running session, refusing the ones that
    /// cannot run. One waiting for a session about to start waits for its start. Then the
    /// mutations and the watches' queries the session may now carry.
    pub(crate) fn send_hosted(&mut self, now: Time) {
        let stirred = std::mem::take(&mut self.hosted.stirred);
        let moved =
            std::mem::replace(&mut self.hosted.judged, self.calls.epoch()) != self.calls.epoch();
        if !stirred && !moved {
            return;
        }
        let open = self.is_open();
        let deployed = self.deployed(now);
        if stirred {
            self.send_actions(open, deployed);
            self.send_mutations(open, deployed);
        }
        self.send_queries(open, deployed);
    }

    fn send_actions(&mut self, open: bool, deployed: Deployed) {
        if !open || matches!(deployed, Deployed::None) {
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
            self.hosted.visits += 1;
            if !open {
                self.outbox.settle(asked.call, crate::calls::ended());
                continue;
            }
            if matches!(deployed, Deployed::None) {
                self.outbox.settle(asked.call, undeployed());
                continue;
            }
            let Some(asked) = self.map_args(asked, Parked::Action) else {
                continue;
            };
            let args = asked.args;
            match (&mut self.client, deployed) {
                (_, Deployed::None) => self.outbox.settle(asked.call, undeployed()),
                (ClientState::Active(client), _) if client.running() => {
                    client.action(asked.call, asked.path, args);
                }
                (_, Deployed::Starting) => {
                    self.hosted.sessions.push(Asked { args, ..asked });
                }
                (_, Deployed::Unreachable) => self.outbox.settle(asked.call, unreachable()),
            }
        }
    }

    /// Hands the running session each waiting mutation, in the order they came; with no session
    /// they wait for one, as Convex's client holds a mutation until its socket opens.
    fn send_mutations(&mut self, open: bool, deployed: Deployed) {
        for asked in std::mem::take(&mut self.hosted.mutations) {
            self.hosted.visits += 1;
            if !open {
                self.outbox.settle(asked.call, crate::calls::ended());
                continue;
            }
            if matches!(deployed, Deployed::None) {
                self.outbox.settle(asked.call, undeployed());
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
            self.hosted.visits += 1;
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
                    match mapped(&self.store, &query.args) {
                        Ok(Mapped::Ready(args)) => client.subscribe(watch, path, args),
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
                _ => {
                    self.hosted.unsent.insert(watch);
                }
            }
        }
    }

    /// Whether a deployment is configured, and whether a session to it runs or starts now.
    fn deployed(&mut self, now: Time) -> Deployed {
        if !self.configured() {
            return Deployed::None;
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
}

/// The answer a deployment's function's end is to the call or watch that made it: the
/// deployment's value or error, the error Convex's client gives an action whose socket went, or
/// `EMBEDDED_HOSTED_INDETERMINATE` when the store's close took the socket, or `closing` says what
/// was lost may have committed (docs/laws/errors.md).
pub(crate) fn answer(path: &str, end: Result<ActionEnd, RemoteError>, closing: bool) -> CoreAnswer {
    match end {
        Ok(ActionEnd::Answered(result)) => answered(path, &result, None),
        Ok(ActionEnd::Lost) if closing => indeterminate(),
        Ok(ActionEnd::Lost) => threw(path, LOST.to_owned(), None),
        Err(error) => CoreAnswer::Failed {
            failure: Failure::from(error),
        },
    }
}

/// The answer a deployment's `result` is: a value returned as its encoding, `encoded` when the
/// caller already has it, or the failure it threw.
pub(crate) fn answered(
    path: &str,
    result: &remote::sync::FunctionResult,
    encoded: Option<&[u8]>,
) -> CoreAnswer {
    match result {
        remote::sync::FunctionResult::Value(value) => CoreAnswer::Returned {
            value: encoded.map_or_else(|| value.encode(), <[u8]>::to_vec),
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
        for (table, id) in blocked {
            if store.id().pending(&table, &id)? {
                pending.get_or_insert((table, id));
                continue;
            }
            if store
                .id()
                .read(&table, &id)?
                .is_none_or(|mapping| mapping.convex_id().is_none())
            {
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
    blocked: &mut Vec<(String, String)>,
) -> Result<(), StorageError> {
    match value {
        Value::String(text) => {
            let Some(table) = ids::owner(text) else {
                return Ok(());
            };
            match store.id().read(table, text)? {
                None => {}
                Some(mapping) => match mapping.convex_id() {
                    Some(hosted) => hosted.clone_into(text),
                    None => blocked.push((table.to_owned(), text.clone())),
                },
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
#[inline(never)]
fn undeployed() -> CoreAnswer {
    crate::failed(&Failure::coded(
        "EMBEDDED_OFFLINE",
        "This Convex function requires a configured hosted deployment.",
    ))
}

#[cold]
#[inline(never)]
fn unreachable() -> CoreAnswer {
    crate::failed(&Failure::coded(
        "EMBEDDED_OFFLINE",
        "The deployment is not reachable, so the action cannot run.",
    ))
}

#[cold]
#[inline(never)]
fn unmapped() -> CoreAnswer {
    crate::failed(&Failure::coded(
        "EMBEDDED_DEPENDENCY_FAILED",
        "A local ID will never map to Convex: no pending insert or upload names it.",
    ))
}

#[cold]
#[inline(never)]
fn indeterminate() -> CoreAnswer {
    crate::failed(&Failure::coded(
        "EMBEDDED_HOSTED_INDETERMINATE",
        "The deployment's function did not return a definitive result before its session ended.",
    ))
}
