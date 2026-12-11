use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{
    inbound::{ServerMessage, StateModification},
    logged::{Asked, Function, Heard},
    outbound::{ClientMessage, Query, QuerySetModification},
    result::{FunctionResult, QueryResults, SubscriberId},
    value::{ConvexError, Value},
    wire::{
        AuthenticationToken, IdentityVersion, LogLinesMessage, QueryId, QuerySetVersion,
        SerializedArgs, SessionRequestSeqNumber, StateVersion, Timestamp, UdfPath,
    },
};

/// One query on the wire, shared by every subscriber to its function and arguments.
struct LocalQuery {
    path: UdfPath,
    args: SerializedArgs,
    subscribers: u32,
    /// The index in the newest subscriber's id; it only grows, so no two subscribers of one
    /// query ever share an id. As wide as the browser module's `usize`.
    issued: u32,
}

/// A mutation's or an action's answer as the deployment gave it: its request id, its result, and
/// the commit timestamp it named (an action names none).
pub struct Answered {
    pub request_id: SessionRequestSeqNumber,
    pub result: FunctionResult,
    pub ts: Option<Timestamp>,
}

struct Action {
    message: ClientMessage,
    at: f64,
    sent: bool,
}

/// The Convex sync protocol as a state machine: it never touches a socket.
///
/// Calls queue the messages they imply, which the owner drains with [`Self::pop_next_message`]
/// and sends; frames the owner receives go to [`Self::receive_message`]. After a new connection
/// opens, [`Self::restart`] queues what re-establishes the session on it.
///
/// Two version chains order the session, and the deployment refuses a message that breaks one:
/// every `ModifyQuerySet` names the query-set version the previous one produced as its base, and
/// every `Authenticate` the identity version the previous one produced. Both start again at zero
/// on each connection. A `Transition` must start at the state version the previous one ended at.
pub struct SyncClient {
    queries: BTreeMap<QueryId, LocalQuery>,
    keys: BTreeMap<(UdfPath, SerializedArgs), QueryId>,
    /// Each function path a query names, as written and canonical, held once for every query
    /// naming it: as many as the application's functions, never one a query.
    paths: BTreeSet<UdfPath>,
    next_query_id: QueryId,
    query_set_version: QuerySetVersion,
    identity_version: IdentityVersion,
    results: QueryResults,
    version: StateVersion,
    /// Each mutation sent and not yet answered, kept whole so a new connection sends it again,
    /// with the wall instant it was requested at.
    mutations: BTreeMap<SessionRequestSeqNumber, (ClientMessage, f64)>,
    /// The mutations handed to a socket: one of them may have run on the deployment.
    handed: BTreeSet<SessionRequestSeqNumber>,
    /// The mutations handed to the open connection, in the order handed, from the first of them
    /// unanswered: Convex's sync worker runs a connection's mutations one at a time in that order
    /// (convex-backend `sync/src/worker.rs`, `buffered(1)`).
    taken: VecDeque<SessionRequestSeqNumber>,
    /// Each mutation the deployment committed, until a transition reaches its timestamp, with the
    /// wall instant it was requested at: Convex's `Completed` requests, which stay in flight so
    /// the client reads its own writes.
    committed: BTreeMap<SessionRequestSeqNumber, (Timestamp, f64)>,
    /// The committed mutations by the timestamp a transition must reach to read them back.
    landing: BTreeSet<(Timestamp, SessionRequestSeqNumber)>,
    /// The mutations the application asked for, which alone Convex's `inflightMutations` counts;
    /// the protocol's own reads and pushes ride the same requests and are not here. Each is in
    /// `mutations` or `committed` until it leaves here too.
    own: BTreeSet<SessionRequestSeqNumber>,
    /// Each action requested and not yet answered, with the wall instant it was requested at and
    /// whether it has been handed to a socket. One never handed over goes on the next connection;
    /// one handed over is never sent again (Convex's `RequestManager.restart`: an action is not
    /// idempotent).
    actions: BTreeMap<SessionRequestSeqNumber, Action>,
    next_request_id: SessionRequestSeqNumber,
    outgoing: VecDeque<ClientMessage>,
    max_observed_timestamp: Option<Timestamp>,
    /// What the last restart sent again and the deployment has not answered since: Convex's
    /// `hasSyncedPastLastReconnect` (`requestsOlderThanRestart`,
    /// `outstandingQueriesOlderThanRestart`, `outstandingAuthOlderThanRestart`).
    older_queries: BTreeSet<QueryId>,
    older_mutations: BTreeSet<SessionRequestSeqNumber>,
    older_auth: bool,
    /// The identity the last `Authenticate` queued on this connection named a user.
    authenticated: bool,
    /// Mutations a new connection does not send again until [`Self::resume`], each with whether
    /// a restart passed it by: their owner made them under an identity the session is moving off.
    withheld: BTreeMap<SessionRequestSeqNumber, bool>,
    /// From [`Self::pause`] until the next `Authenticate` is queued: the mutations and actions
    /// requested meanwhile, which no socket takes before the identity they were made for.
    paused: Option<BTreeSet<SessionRequestSeqNumber>>,
    /// The mutations the deployment refused while its state is reset to this build's contract,
    /// until their owner takes them ([`Self::refused`]) to send again once the reset ends.
    refused: BTreeMap<SessionRequestSeqNumber, (UdfPath, SerializedArgs)>,
    /// A query or mutation was refused while the deployment's state is reset to this build's
    /// contract since [`Self::reset_refused`] last took it.
    reset_refused: bool,
    heard: Vec<Heard>,
    /// docs/spec/sync/pages.yaml, Watch
    parting: BTreeMap<QueryId, u32>,
    parted: Vec<(QueryId, FunctionResult, Timestamp)>,
    /// The in-flight lookups the scale gates count.
    #[cfg(feature = "counters")]
    looks: std::cell::Cell<u64>,
}

impl Default for SyncClient {
    fn default() -> Self {
        Self::new()
    }
}

impl SyncClient {
    #[must_use]
    pub fn new() -> Self {
        Self {
            queries: BTreeMap::new(),
            keys: BTreeMap::new(),
            paths: BTreeSet::new(),
            next_query_id: 0,
            query_set_version: 0,
            identity_version: 0,
            results: QueryResults::default(),
            version: StateVersion::initial(),
            mutations: BTreeMap::new(),
            handed: BTreeSet::new(),
            taken: VecDeque::new(),
            committed: BTreeMap::new(),
            landing: BTreeSet::new(),
            own: BTreeSet::new(),
            actions: BTreeMap::new(),
            next_request_id: 0,
            outgoing: VecDeque::new(),
            max_observed_timestamp: None,
            older_queries: BTreeSet::new(),
            older_mutations: BTreeSet::new(),
            older_auth: false,
            authenticated: false,
            withheld: BTreeMap::new(),
            paused: None,
            refused: BTreeMap::new(),
            reset_refused: false,
            parting: BTreeMap::new(),
            parted: Vec::new(),
            heard: Vec::new(),
            #[cfg(feature = "counters")]
            looks: std::cell::Cell::new(0),
        }
    }

    /// A function's arguments as the one-element argument array the wire carries, written once
    /// at exactly its length.
    pub(crate) fn serialize(args: ::value::Object) -> SerializedArgs {
        SerializedArgs::new(Self::json(args))
    }

    pub(crate) fn json(args: ::value::Object) -> String {
        let args = Value::Object(args);
        let mut json = String::with_capacity(storage::json::size(&args) + 2);
        json.push('[');
        storage::json::write(&args, &mut json);
        json.push(']');
        json
    }

    /// Subscribe to `path` with `args`, adding the query to the set unless an identical one is
    /// already there.
    pub fn subscribe(&mut self, path: UdfPath, args: ::value::Object) -> SubscriberId {
        self.subscribe_serialized(path, Self::serialize(args))
    }

    pub(crate) fn subscribe_serialized(
        &mut self,
        path: UdfPath,
        args: SerializedArgs,
    ) -> SubscriberId {
        let path = self.interned(path);
        let key = (self.interned(path.canonical()), args.clone());
        if let Some((id, query)) = self
            .keys
            .get(&key)
            .and_then(|id| Some((*id, self.queries.get_mut(id)?)))
        {
            query.subscribers += 1;
            query.issued += 1;
            let subscriber = SubscriberId(id, query.issued);
            self.results.subscribers.insert(subscriber);
            return subscriber;
        }
        let id = self.next_query_id;
        self.next_query_id += 1;
        let add = QuerySetModification::Add(Query {
            query_id: id,
            udf_path: path.clone(),
            args: args.clone(),
        });
        self.modify(add);
        self.keys.insert(key, id);
        self.queries.insert(
            id,
            LocalQuery {
                path,
                args,
                subscribers: 1,
                issued: 0,
            },
        );
        let subscriber = SubscriberId(id, 0);
        self.results.subscribers.insert(subscriber);
        subscriber
    }

    /// No later subscriber shares this query: an answer lifted to its digest could not be read.
    pub(crate) fn read_serialized(&mut self, path: UdfPath, args: SerializedArgs) -> SubscriberId {
        let path = self.interned(path);
        let id = self.next_query_id;
        self.next_query_id += 1;
        self.modify(QuerySetModification::Add(Query {
            query_id: id,
            udf_path: path.clone(),
            args: args.clone(),
        }));
        self.queries.insert(
            id,
            LocalQuery {
                path,
                args,
                subscribers: 1,
                issued: 0,
            },
        );
        let subscriber = SubscriberId(id, 0);
        self.results.subscribers.insert(subscriber);
        subscriber
    }

    fn interned(&mut self, path: UdfPath) -> UdfPath {
        if let Some(held) = self.paths.get(path.get()) {
            return held.clone();
        }
        self.paths.insert(path.clone());
        path
    }

    pub(crate) fn share(&mut self, subscriber: SubscriberId) -> Option<SubscriberId> {
        let query = self.queries.get_mut(&subscriber.0)?;
        query.subscribers += 1;
        query.issued += 1;
        let shared = SubscriberId(subscriber.0, query.issued);
        self.results.subscribers.insert(shared);
        Some(shared)
    }

    /// Drop one subscriber, removing its query from the set with the last one. An unknown
    /// subscriber is already gone.
    pub fn unsubscribe(&mut self, subscriber: SubscriberId) {
        self.release(subscriber);
    }

    /// Keeps only a digest of the subscriber's latest result once it has taken it up: a later
    /// result equal to it keeps its stamp, and the value itself is let go. A result another
    /// subscriber shares stays whole for it.
    pub fn settle(&mut self, subscriber: SubscriberId) {
        let alone = self
            .queries
            .get(&subscriber.0)
            .is_some_and(|query| query.subscribers == 1);
        if alone && self.results.subscribers.contains(&subscriber) {
            self.results.settle(subscriber.0);
        }
    }

    /// The subscriber's latest result, handed over and kept only as its digest: moved out while
    /// the subscriber is the query's only one, copied while another still reads it.
    pub fn lift(&mut self, subscriber: SubscriberId) -> Option<FunctionResult> {
        let alone = self
            .queries
            .get(&subscriber.0)
            .is_some_and(|query| query.subscribers == 1);
        if !self.results.subscribers.contains(&subscriber) {
            return None;
        }
        if alone {
            self.results.lift(subscriber.0)
        } else {
            self.results.get(&subscriber).cloned()
        }
    }

    /// Drop a subscriber that holds a result, handing the result over: moved out with the
    /// query's last subscriber, copied while another still reads it. Nothing changes while the
    /// subscriber holds none.
    pub fn take(&mut self, subscriber: SubscriberId) -> Option<FunctionResult> {
        let result = self.results.get(&subscriber)?;
        let query = self.queries.get(&subscriber.0)?;
        let copy = (query.subscribers > 1).then(|| result.clone());
        let removed = self.release(subscriber);
        copy.or(removed)
    }

    /// Drops one subscriber; the query's result when it was the last.
    fn release(&mut self, subscriber: SubscriberId) -> Option<FunctionResult> {
        if !self.results.subscribers.remove(&subscriber) {
            return None;
        }
        let id = subscriber.0;
        let query = self.queries.get_mut(&id)?;
        if query.subscribers > 1 {
            query.subscribers -= 1;
            return None;
        }
        if let Some(query) = self.queries.remove(&id) {
            let key = (query.path.canonical(), query.args);
            if self.keys.get(&key) == Some(&id) {
                self.keys.remove(&key);
            }
        }
        self.older_queries.remove(&id);
        let removed = self.results.remove(id);
        self.modify(QuerySetModification::Remove { query_id: id });
        self.parting.insert(id, self.query_set_version);
        removed
    }

    fn modify(&mut self, modification: QuerySetModification) {
        let base_version = self.query_set_version;
        self.query_set_version += 1;
        if let Some(ClientMessage::ModifyQuerySet {
            new_version,
            modifications,
            ..
        }) = self.outgoing.back_mut()
        {
            *new_version = self.query_set_version;
            modifications.push(modification);
            return;
        }
        self.outgoing.push_back(ClientMessage::ModifyQuerySet {
            base_version,
            new_version: self.query_set_version,
            modifications: vec![modification],
        });
    }

    /// Queue a mutation requested at the wall instant `at`, handing back the request id its answer
    /// will carry.
    pub fn mutation(
        &mut self,
        path: UdfPath,
        args: SerializedArgs,
        at: f64,
    ) -> SessionRequestSeqNumber {
        let request_id = self.next_request_id;
        self.resend(request_id, path, args, at);
        request_id
    }

    /// Queue a mutation under `request_id`, the id an earlier client of the same session sent it
    /// under: the deployment answers it with that request's outcome when it already ran it.
    pub fn resend(
        &mut self,
        request_id: SessionRequestSeqNumber,
        path: UdfPath,
        args: SerializedArgs,
        at: f64,
    ) {
        self.next_request_id = self.next_request_id.max(request_id.saturating_add(1));
        let message = ClientMessage::Mutation {
            request_id,
            udf_path: path,
            args,
        };
        self.request(request_id, &message);
        self.mutations.insert(request_id, (message, at));
    }

    /// The mutation numbered `request` the deployment refused while its state was reset to this
    /// build's contract, taken out: its owner sends it again under a new number, or drops it.
    pub fn refused(
        &mut self,
        request: SessionRequestSeqNumber,
    ) -> Option<(UdfPath, SerializedArgs)> {
        self.refused.remove(&request)
    }

    /// Whether a refusal of a reset to this build's contract arrived since the last call.
    pub fn reset_refused(&mut self) -> bool {
        std::mem::take(&mut self.reset_refused)
    }

    /// Numbers the session's requests from `next`, past every request an earlier client of the
    /// same session numbered.
    pub fn number_from(&mut self, next: SessionRequestSeqNumber) {
        self.next_request_id = self.next_request_id.max(next);
    }

    /// The request id the next request is numbered with.
    #[must_use]
    pub const fn next_request(&self) -> SessionRequestSeqNumber {
        self.next_request_id
    }

    /// Holds the unanswered mutations `requests` back from every new connection until
    /// [`Self::resume`]: one already handed to a socket is answered there, and none goes again
    /// under the identity the session authenticates as next.
    pub fn withhold(&mut self, requests: impl IntoIterator<Item = SessionRequestSeqNumber>) {
        for request in requests {
            if self.mutations.contains_key(&request) {
                self.withheld.entry(request).or_insert(false);
            }
        }
    }

    /// Lets go of the unanswered mutation `request` once the socket it was handed to is gone, which
    /// alone could answer it: no connection sends it again.
    pub fn forget(&mut self, request: SessionRequestSeqNumber) {
        self.mutations.remove(&request);
        self.handed.remove(&request);
        self.trim();
        self.own.remove(&request);
        self.withheld.remove(&request);
        self.older_mutations.remove(&request);
        if let Some(paused) = &mut self.paused {
            paused.remove(&request);
        }
        self.outgoing.retain(|message| {
            !matches!(message, ClientMessage::Mutation { request_id, .. } if *request_id == request)
        });
    }

    /// Lets the withheld mutations go: each a restart passed by, still unanswered, is queued again
    /// in request order, and counts as one that restart sent until the deployment answers it.
    pub fn resume(&mut self) {
        for (request, passed) in std::mem::take(&mut self.withheld) {
            if let Some((message, _)) = self.mutations.get(&request).filter(|_| passed) {
                self.outgoing.push_back(message.clone());
                self.older_mutations.insert(request);
            }
        }
    }

    /// Holds every mutation and action requested from now on until the next `Authenticate` is
    /// queued, which they follow in request order: convex-js pauses its socket from `setAuth`
    /// until the new token is in (`AuthenticationManager.setConfig`, `WebSocketManager.pause`), so
    /// none runs under the identity the application replaced.
    pub fn pause(&mut self) {
        self.paused.get_or_insert_default();
    }

    /// Queues a request's message, or holds it while paused.
    fn request(&mut self, request: SessionRequestSeqNumber, message: &ClientMessage) {
        match &mut self.paused {
            Some(paused) => {
                paused.insert(request);
            }
            None => self.outgoing.push_back(message.clone()),
        }
    }

    /// Ends a pause: what it held is queued, in request order, as convex-js's `RequestManager`
    /// `resume` sends its requests not yet sent.
    fn unpause(&mut self) {
        for request in self.paused.take().into_iter().flatten() {
            if let Some((message, _)) = self.mutations.get(&request) {
                self.outgoing.push_back(message.clone());
            } else if let Some(action) = self.actions.get(&request) {
                self.outgoing.push_back(action.message.clone());
            }
        }
    }

    /// The identity version the last `Authenticate` queued on this connection moves to.
    #[must_use]
    pub const fn identity_version(&self) -> IdentityVersion {
        self.identity_version
    }

    /// Queue an action requested at the wall instant `at`, handing back the request id its answer
    /// will carry. Request ids are one sequence with the mutations', as Convex's client numbers them.
    pub fn action(
        &mut self,
        path: UdfPath,
        args: SerializedArgs,
        at: f64,
    ) -> SessionRequestSeqNumber {
        let request_id = self.next_request_id;
        self.next_request_id += 1;
        let message = ClientMessage::Action {
            request_id,
            udf_path: path,
            args,
        };
        self.request(request_id, &message);
        self.actions.insert(
            request_id,
            Action {
                message,
                at,
                sent: false,
            },
        );
        request_id
    }

    /// Lets go of every action unanswered, as the session's socket went: each with whether it was
    /// handed to that socket, so the deployment may be running it. None is sent again.
    pub fn abandon(&mut self) -> Vec<(SessionRequestSeqNumber, bool)> {
        if self.actions.is_empty() {
            return Vec::new();
        }
        let actions = std::mem::take(&mut self.actions);
        self.outgoing
            .retain(|message| !matches!(message, ClientMessage::Action { .. }));
        actions
            .into_iter()
            .map(|(request_id, action)| {
                self.older_mutations.remove(&request_id);
                (request_id, action.sent)
            })
            .collect()
    }

    /// Queue `token` as the session's identity from the next identity version. Signing out a
    /// session that names no user sends nothing, as convex-js clears auth only `if
    /// (this.syncState.hasAuth())` (`AuthenticationManager.refetchToken`): a new identity version
    /// would have the deployment run every query again for the identity it already holds. What a
    /// pause held follows it.
    pub fn authenticate(&mut self, token: AuthenticationToken) {
        self.identify(token);
        self.unpause();
    }

    fn identify(&mut self, token: AuthenticationToken) {
        let user = matches!(token, AuthenticationToken::User(_));
        if !user && !self.authenticated {
            return;
        }
        self.authenticated = user;
        let base_version = self.identity_version;
        self.identity_version += 1;
        self.outgoing.push_back(ClientMessage::Authenticate {
            base_version,
            token,
        });
    }

    /// Re-establish the session on a new connection: its identity (when `token` names one), the
    /// whole query set as one modification from version zero, and every unanswered mutation in
    /// request order. Whatever was queued for the old connection is dropped, since its versions
    /// name that connection's chains.
    pub fn restart(&mut self, token: Option<AuthenticationToken>) {
        self.outgoing.clear();
        self.taken.clear();
        self.parting.clear();
        self.parted.clear();
        self.identity_version = 0;
        self.older_auth = false;
        self.authenticated = false;
        if let Some(token) = token.filter(|token| *token != AuthenticationToken::None) {
            self.identify(token);
            self.older_auth = true;
            self.paused = None;
        }
        self.older_queries = self.queries.keys().copied().collect();
        for (request, passed) in &mut self.withheld {
            *passed = self.mutations.contains_key(request);
        }
        let paused = self.paused.take();
        let held = |request: &SessionRequestSeqNumber| {
            self.withheld.contains_key(request)
                || paused
                    .as_ref()
                    .is_some_and(|paused| paused.contains(request))
        };
        self.older_mutations = self
            .mutations
            .keys()
            .chain(self.actions.keys())
            .filter(|request| !held(request))
            .copied()
            .collect();
        let modifications = self
            .queries
            .iter()
            .map(|(id, query)| {
                QuerySetModification::Add(Query {
                    query_id: *id,
                    udf_path: query.path.clone(),
                    args: query.args.clone(),
                })
            })
            .collect();
        self.outgoing.push_back(ClientMessage::ModifyQuerySet {
            base_version: 0,
            new_version: 1,
            modifications,
        });
        self.query_set_version = 1;
        self.version = StateVersion::initial();
        let mut mutations = self
            .mutations
            .iter()
            .filter(|(id, _)| !held(id))
            .map(|(id, (message, _))| (*id, message))
            .peekable();
        let mut actions = self
            .actions
            .iter()
            .filter(|(id, action)| !action.sent && !held(id))
            .map(|(id, action)| (*id, &action.message))
            .peekable();
        loop {
            let next = match (mutations.peek(), actions.peek()) {
                (Some((mutation, _)), Some((action, _))) if mutation > action => actions.next(),
                (Some(_), _) => mutations.next(),
                (None, Some(_)) => actions.next(),
                (None, None) => break,
            };
            if let Some((_, message)) = next {
                self.outgoing.push_back(message.clone());
            }
        }
        self.paused = paused;
    }

    /// Whether the deployment has answered everything the last restart sent again: Convex's client
    /// resets its reconnect backoff only then (`WebSocketManager`, `hasSyncedPastLastReconnect`).
    #[must_use]
    pub fn synced(&self) -> bool {
        self.older_queries.is_empty() && self.older_mutations.is_empty() && !self.older_auth
    }

    /// Counts mutation `request` among the application's in flight.
    pub fn claim(&mut self, request: SessionRequestSeqNumber) {
        self.own.insert(request);
    }

    /// The application's mutations sent and not yet read back: Convex's `inflightMutations`, which
    /// counts one until a transition reaches its commit.
    #[must_use]
    pub fn inflight(&self) -> usize {
        self.own.len()
    }

    fn held(&self, request: SessionRequestSeqNumber) -> Option<f64> {
        #[cfg(feature = "counters")]
        self.looks.set(self.looks.get() + 1);
        self.mutations
            .get(&request)
            .map(|(_, at)| *at)
            .or_else(|| self.committed.get(&request).map(|(_, at)| *at))
    }

    /// The in-flight lookups so far, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn looks(&self) -> u64 {
        self.looks.get()
    }

    /// The actions requested and not yet answered: Convex's `inflightActions`.
    #[must_use]
    pub fn actions(&self) -> usize {
        self.actions.len()
    }

    /// The wall instant the oldest mutation or action in flight was requested at: Convex's
    /// `timeOfOldestInflightRequest`. Request ids rise with time, so it is the first of any.
    #[must_use]
    pub fn oldest(&self) -> Option<f64> {
        let mutation = self
            .own
            .iter()
            .find_map(|request| self.held(*request).map(|at| (*request, at)));
        let action = self
            .actions
            .first_key_value()
            .map(|(id, action)| (*id, action.at));
        [mutation, action]
            .into_iter()
            .flatten()
            .min_by_key(|(id, _)| *id)
            .map(|(_, at)| at)
    }

    /// The next message to hand the open socket; an action or a mutation handed over is marked
    /// sent.
    pub fn pop_next_message(&mut self) -> Option<ClientMessage> {
        let message = self.outgoing.pop_front()?;
        match &message {
            ClientMessage::Action { request_id, .. }
                if let Some(action) = self.actions.get_mut(request_id) =>
            {
                action.sent = true;
            }
            ClientMessage::Mutation { request_id, .. } => {
                self.handed.insert(*request_id);
                self.taken.push_back(*request_id);
            }
            _ => {}
        }
        Some(message)
    }

    /// The one request a failure the deployment closed the open connection with can be laid on:
    /// the first mutation handed to it unanswered, the one of its mutations Convex was running,
    /// and none while an action is handed over unanswered, which Convex runs beside it and whose
    /// failure closes the connection too (docs/spec/sync/push.yaml, Closed).
    #[must_use]
    pub fn running(&self) -> Option<SessionRequestSeqNumber> {
        if self.actions.values().any(|action| action.sent) {
            return None;
        }
        self.taken
            .iter()
            .copied()
            .find(|request| self.mutations.contains_key(request))
    }

    /// Drops the answered or forgotten mutations at the front of `taken`.
    fn trim(&mut self) {
        while self
            .taken
            .front()
            .is_some_and(|request| !self.mutations.contains_key(request))
        {
            self.taken.pop_front();
        }
    }

    /// Whether the mutation `request`, unanswered, was ever handed to a socket, so the deployment
    /// may have run it.
    #[must_use]
    pub fn handed(&self, request: SessionRequestSeqNumber) -> bool {
        self.handed.contains(&request)
    }

    #[must_use]
    pub const fn max_observed_timestamp(&self) -> Option<Timestamp> {
        self.max_observed_timestamp
    }

    /// The state version the last applied transition ended at: every result held reflects every
    /// commit at or before its `ts`.
    #[must_use]
    pub const fn version(&self) -> StateVersion {
        self.version
    }

    fn observe(&mut self, ts: Timestamp) {
        self.max_observed_timestamp =
            Some(self.max_observed_timestamp.map_or(ts, |max| max.max(ts)));
    }

    /// Apply one server message, answering the mutation or action it answers, if any. An `Err` carries why
    /// the connection must be restarted.
    pub fn receive_message(&mut self, message: ServerMessage) -> Result<Option<Answered>, String> {
        match message {
            ServerMessage::Transition {
                start_version,
                end_version,
                modifications,
                ..
            } => {
                self.observe(end_version.ts);
                if start_version != self.version {
                    return Err("StartVersionMismatch".to_owned());
                }
                if end_version.identity > start_version.identity {
                    self.older_auth = false;
                }
                self.part(end_version.query_set);
                for modification in modifications {
                    self.apply(modification, end_version);
                }
                self.version = end_version;
                while let Some(&(ts, request_id)) = self.landing.first() {
                    if ts > end_version.ts {
                        break;
                    }
                    self.landing.pop_first();
                    self.committed.remove(&request_id);
                    self.own.remove(&request_id);
                }
            }
            ServerMessage::MutationResponse {
                request_id,
                result,
                ts,
                log_lines,
            } => {
                if let Some(ts) = ts {
                    self.observe(ts);
                }
                let Some((message, at)) = self.mutations.remove(&request_id) else {
                    return Err("Invalid request id from server".to_owned());
                };
                self.log_sent(Function::Mutation, request_id, &message, log_lines);
                if let (
                    FunctionResult::ConvexError(error),
                    ClientMessage::Mutation { udf_path, args, .. },
                ) = (&result, message)
                    && crate::protocol::reset_refusal(error)
                {
                    self.reset_refused = true;
                    self.refused.insert(request_id, (udf_path, args));
                }
                self.handed.remove(&request_id);
                self.trim();
                if let Some(ts) = ts {
                    self.committed.insert(request_id, (ts, at));
                    self.landing.insert((ts, request_id));
                } else {
                    self.own.remove(&request_id);
                }
                self.older_mutations.remove(&request_id);
                return Ok(Some(Answered {
                    request_id,
                    result,
                    ts,
                }));
            }
            ServerMessage::ActionResponse {
                request_id,
                result,
                log_lines,
            } => {
                let Some(action) = self.actions.remove(&request_id) else {
                    return Err("Invalid request id from server".to_owned());
                };
                self.log_sent(Function::Action, request_id, &action.message, log_lines);
                self.older_mutations.remove(&request_id);
                return Ok(Some(Answered {
                    request_id,
                    result,
                    ts: None,
                }));
            }
            ServerMessage::AuthError {
                error_message,
                base_version,
                ..
            } => {
                return Err(format!(
                    "AuthError: {error_message} for identity version {base_version:?}"
                ));
            }
            ServerMessage::FatalError { error_message } => {
                return Err(format!("FatalError: {error_message}"));
            }
            ServerMessage::Ping => {}
            ServerMessage::TransitionChunk { .. } => {
                return Err("Unexpected TransitionChunk message received".to_owned());
            }
        }
        Ok(None)
    }

    /// A result reaches its subscribers only while the query is still in the local set; one the
    /// deployment computed before applying an unsubscribe is kept apart ([`Self::parted`]). A
    /// refusal while the deployment's state is reset to this build's contract reaches none: the
    /// query re-runs when the reset ends, and its subscribers keep what they held until then.
    fn apply(&mut self, modification: StateModification, end: StateVersion) {
        let (query_id, result) = match modification {
            StateModification::QueryUpdated {
                query_id,
                value,
                log_lines,
                ..
            } => {
                self.log_query(query_id, log_lines);
                (query_id, FunctionResult::Value(value))
            }
            StateModification::QueryFailed {
                query_id,
                error_message,
                error_data,
                log_lines,
                ..
            } => {
                self.log_query(query_id, log_lines);
                (
                    query_id,
                    match error_data {
                        Some(data) => FunctionResult::ConvexError(ConvexError {
                            message: error_message,
                            data,
                        }),
                        None => FunctionResult::ErrorMessage(error_message),
                    },
                )
            }
            StateModification::QueryRemoved { query_id } => {
                self.older_queries.remove(&query_id);
                return;
            }
        };
        self.older_queries.remove(&query_id);
        if matches!(&result, FunctionResult::ConvexError(error) if crate::protocol::reset_refusal(error))
        {
            self.reset_refused = true;
            return;
        }
        if self.queries.contains_key(&query_id) {
            self.results.write(query_id, result);
        } else if self.parting.contains_key(&query_id) {
            self.parted.push((query_id, result, end.ts));
        }
    }

    /// docs/spec/sync/pages.yaml, Watch
    fn part(&mut self, through: u32) {
        self.parted.clear();
        self.parting.retain(|_, removed| *removed > through);
    }

    /// The results the last transition carried for queries whose removal it had yet to apply.
    pub fn parted(&mut self) -> Vec<(QueryId, FunctionResult, Timestamp)> {
        std::mem::take(&mut self.parted)
    }

    /// Whether the deployment may still answer `query`, let go of before it applied the removal.
    #[must_use]
    pub fn parting(&self, query: &QueryId) -> bool {
        self.parting.contains_key(query)
    }

    pub fn take_heard(&mut self) -> Vec<Heard> {
        std::mem::take(&mut self.heard)
    }

    fn log_sent(
        &mut self,
        function: Function,
        request: SessionRequestSeqNumber,
        sent: &ClientMessage,
        lines: LogLinesMessage,
    ) {
        if let ClientMessage::Mutation { udf_path, args, .. }
        | ClientMessage::Action { udf_path, args, .. } = sent
        {
            self.heard.extend(Heard::new(
                function,
                Asked::Request(request),
                false,
                udf_path,
                args,
                lines,
            ));
        }
    }

    fn log_query(&mut self, query_id: QueryId, lines: LogLinesMessage) {
        let Some(query) = self.queries.get(&query_id) else {
            return;
        };
        self.heard.extend(Heard::new(
            Function::Query,
            Asked::Query(query_id),
            self.results.holds(query_id),
            &query.path,
            &query.args,
            lines,
        ));
    }

    #[must_use]
    pub const fn latest_results(&self) -> &QueryResults {
        &self.results
    }
}
