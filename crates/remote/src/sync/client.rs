//! docs/spec/sync/link.yaml, Driven, Chains, Requests, Results

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use storage::json::{Json, Raw};
use storage::{WIRE_ENDPOINT_PUSH, WIRE_RECORD_TAG};

use super::{
    AuthenticationToken, ClientMessage, ConvexError, FunctionResult, IdentityVersion,
    LogLinesMessage, Query, QueryId, QuerySetModification, QuerySetVersion, Returned,
    SerializedArgs, ServerMessage, SessionRequestSeqNumber, StateModification, StateVersion,
    Timestamp, UdfPath, Value,
};
use crate::protocol::{WRITE_MODULE, reset_refusal};

/// docs/spec/sync/link.yaml, Results
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubscriberId(pub(crate) QueryId, pub(crate) u32);

impl SubscriberId {
    #[must_use]
    pub const fn query(self) -> QueryId {
        self.0
    }
}

/// docs/spec/sync/link.yaml, Results
#[derive(Debug)]
struct Held {
    stamp: u64,
    digest: [u8; 32],
    result: Option<Arc<FunctionResult>>,
}

/// docs/spec/sync/link.yaml, Results
#[derive(Debug, Default)]
pub struct QueryResults {
    results: BTreeMap<QueryId, Held>,
    subscribers: BTreeSet<SubscriberId>,
    stamps: u64,
    stamped: BTreeMap<u64, QueryId>,
}

impl QueryResults {
    #[must_use]
    pub fn get(&self, subscriber: &SubscriberId) -> Option<&FunctionResult> {
        self.held(*subscriber)?.result.as_deref()
    }

    #[must_use]
    pub fn shared(&self, subscriber: &SubscriberId) -> Option<Arc<FunctionResult>> {
        self.held(*subscriber)?.result.as_ref().map(Arc::clone)
    }

    #[must_use]
    pub fn stamp(&self, subscriber: &SubscriberId) -> Option<u64> {
        self.held(*subscriber).map(|held| held.stamp)
    }

    #[must_use]
    pub const fn latest(&self) -> u64 {
        self.stamps
    }

    pub fn since(&self, stamp: u64) -> impl Iterator<Item = QueryId> + '_ {
        self.stamped
            .range(stamp.saturating_add(1)..)
            .map(|(_, query)| *query)
    }

    fn held(&self, subscriber: SubscriberId) -> Option<&Held> {
        if !self.subscribers.contains(&subscriber) {
            return None;
        }
        self.results.get(&subscriber.0)
    }

    fn readers(&self, query: QueryId) -> impl Iterator<Item = &SubscriberId> {
        self.subscribers
            .range(SubscriberId(query, 0)..=SubscriberId(query, u32::MAX))
    }

    fn write(&mut self, query: QueryId, result: FunctionResult) {
        let digest = result.digest();
        if self
            .results
            .get(&query)
            .is_some_and(|held| held.digest == digest)
        {
            return;
        }
        self.stamps += 1;
        self.stamped.insert(self.stamps, query);
        let held = Held {
            stamp: self.stamps,
            digest,
            result: Some(Arc::new(result)),
        };
        if let Some(before) = self.results.insert(query, held) {
            self.stamped.remove(&before.stamp);
        }
    }

    fn take(&mut self, query: QueryId) -> Option<FunctionResult> {
        self.results
            .get_mut(&query)?
            .result
            .take()
            .map(Arc::unwrap_or_clone)
    }

    fn remove(&mut self, query: QueryId) -> Option<FunctionResult> {
        let held = self.results.remove(&query)?;
        self.stamped.remove(&held.stamp);
        held.result.map(Arc::unwrap_or_clone)
    }
}

#[derive(Clone, Copy)]
enum Reader {
    Subscribers {
        issued: u32,
    },
    /// docs/spec/sync/pages.yaml, Transport
    Page,
}

struct LocalQuery {
    path: UdfPath,
    args: SerializedArgs,
    /// docs/spec/queries/pagination.yaml, Journal
    journal: Option<String>,
    reader: Reader,
}

/// docs/spec/sync/pages.yaml, Transport
#[derive(Debug)]
pub(crate) enum Read {
    Updated(Box<str>),
    Failed {
        message: String,
        data: Option<Value>,
    },
}

pub struct Answered {
    pub request_id: SessionRequestSeqNumber,
    pub result: FunctionResult,
    pub ts: Option<Timestamp>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Sent {
    #[default]
    Never,
    Earlier,
    Here(u64),
}

struct Request {
    path: UdfPath,
    args: SerializedArgs,
    at: f64,
    sent: Sent,
}

impl Request {
    fn mutation(&self, request_id: SessionRequestSeqNumber) -> ClientMessage {
        ClientMessage::Mutation {
            request_id,
            udf_path: self.path.clone(),
            args: self.args.clone(),
        }
    }

    fn action(&self, request_id: SessionRequestSeqNumber) -> ClientMessage {
        ClientMessage::Action {
            request_id,
            udf_path: self.path.clone(),
            args: self.args.clone(),
        }
    }
}

enum Withheld {
    Unpassed,
    Passed,
}

/// docs/spec/sync/auth/switch.yaml, Paused
#[derive(Default)]
enum Told {
    #[default]
    Current,
    Owed(BTreeSet<SessionRequestSeqNumber>),
}

/// docs/spec/sync/push.yaml, Resent
#[derive(Default)]
struct Alone {
    request: Option<SessionRequestSeqNumber>,
    token: Option<AuthenticationToken>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Owed {
    Auth,
    Query(QueryId),
    Request(SessionRequestSeqNumber),
}

/// docs/spec/sync/link.yaml, Driven, Chains
#[derive(Default)]
pub struct SyncClient {
    queries: BTreeMap<QueryId, LocalQuery>,
    keys: BTreeMap<(UdfPath, SerializedArgs), QueryId>,
    paths: BTreeSet<UdfPath>,
    next_query_id: QueryId,
    query_set_version: QuerySetVersion,
    identity_version: IdentityVersion,
    authenticated: bool,
    version: StateVersion,
    max_observed_timestamp: Option<Timestamp>,
    results: QueryResults,
    mutations: BTreeMap<SessionRequestSeqNumber, Request>,
    actions: BTreeMap<SessionRequestSeqNumber, Request>,
    next_request_id: SessionRequestSeqNumber,
    sends: u64,
    own: BTreeMap<SessionRequestSeqNumber, f64>,
    landing: BTreeSet<(Timestamp, SessionRequestSeqNumber)>,
    outgoing: VecDeque<ClientMessage>,
    /// docs/spec/sync/remote.yaml, Clocked
    older: BTreeSet<Owed>,
    withheld: BTreeMap<SessionRequestSeqNumber, Withheld>,
    told: Told,
    alone: Option<Alone>,
    /// docs/spec/sync/reset.md, Refused
    refused: BTreeMap<SessionRequestSeqNumber, (UdfPath, SerializedArgs)>,
    /// docs/spec/sync/reset.md, Refused
    reset_refused: bool,
    /// docs/spec/sync/reset.md, Unanswered
    refused_pages: BTreeSet<QueryId>,
    heard: Vec<Heard>,
    /// docs/spec/sync/pages.yaml, Transport
    read: Vec<(QueryId, Read)>,
}

impl SyncClient {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn serialize(args: ::value::Object) -> SerializedArgs {
        let args = Value::Object(args);
        let mut json = String::with_capacity(storage::json::size(&args) + 2);
        json.push('[');
        storage::json::write(&args, &mut json);
        json.push(']');
        SerializedArgs::new(json)
    }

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
        if let Some(&id) = self.keys.get(&key)
            && let Some(shared) = self.share(id)
        {
            return shared;
        }
        let subscriber = self.read_serialized(path, args, None);
        self.keys.insert(key, subscriber.0);
        subscriber
    }

    /// docs/spec/queries/pagination.yaml, Journal
    pub(crate) fn read_serialized(
        &mut self,
        path: UdfPath,
        args: SerializedArgs,
        journal: Option<String>,
    ) -> SubscriberId {
        let reader = Reader::Subscribers { issued: 0 };
        let subscriber = SubscriberId(self.add(path, args, journal, reader), 0);
        self.results.subscribers.insert(subscriber);
        subscriber
    }

    /// docs/spec/sync/pages.yaml, Watch
    pub(crate) fn watch(
        &mut self,
        path: UdfPath,
        args: SerializedArgs,
        journal: Option<String>,
    ) -> QueryId {
        self.add(path, args, journal, Reader::Page)
    }

    /// docs/spec/sync/pages.yaml, Watch
    pub(crate) fn unwatch(&mut self, id: QueryId) {
        if self.queries.remove(&id).is_some() {
            self.older.remove(&Owed::Query(id));
            self.refused_pages.remove(&id);
            self.modify(QuerySetModification::Remove { query_id: id });
        }
    }

    /// docs/spec/sync/reset.md, Unanswered
    pub(crate) fn refused_page(&self, id: QueryId) -> bool {
        self.refused_pages.contains(&id)
    }

    pub(crate) fn take_read(&mut self) -> Vec<(QueryId, Read)> {
        std::mem::take(&mut self.read)
    }

    fn add(
        &mut self,
        path: UdfPath,
        args: SerializedArgs,
        journal: Option<String>,
        reader: Reader,
    ) -> QueryId {
        let path = self.interned(path);
        let id = self.next_query_id;
        self.next_query_id += 1;
        self.modify(QuerySetModification::Add(Query {
            query_id: id,
            udf_path: path.clone(),
            args: args.clone(),
            journal: journal.clone(),
        }));
        let query = LocalQuery {
            path,
            args,
            journal,
            reader,
        };
        self.queries.insert(id, query);
        id
    }

    fn interned(&mut self, path: UdfPath) -> UdfPath {
        if let Some(held) = self.paths.get(path.get()) {
            return held.clone();
        }
        self.paths.insert(path.clone());
        path
    }

    fn share(&mut self, id: QueryId) -> Option<SubscriberId> {
        let Reader::Subscribers { issued } = &mut self.queries.get_mut(&id)?.reader else {
            return None;
        };
        *issued += 1;
        let shared = SubscriberId(id, *issued);
        self.results.subscribers.insert(shared);
        Some(shared)
    }

    fn alone_on_query(&self, subscriber: SubscriberId) -> bool {
        self.results.readers(subscriber.0).nth(1).is_none()
    }

    pub fn unsubscribe(&mut self, subscriber: SubscriberId) {
        self.release(subscriber);
    }

    pub fn settle(&mut self, subscriber: SubscriberId) {
        if self.results.subscribers.contains(&subscriber) && self.alone_on_query(subscriber) {
            self.results.take(subscriber.0);
        }
    }

    pub fn lift(&mut self, subscriber: SubscriberId) -> Option<FunctionResult> {
        if !self.results.subscribers.contains(&subscriber) {
            None
        } else if self.alone_on_query(subscriber) {
            self.results.take(subscriber.0)
        } else {
            self.results.get(&subscriber).cloned()
        }
    }

    pub fn take(&mut self, subscriber: SubscriberId) -> Option<FunctionResult> {
        let result = self.results.get(&subscriber)?;
        let copy = (!self.alone_on_query(subscriber)).then(|| result.clone());
        let removed = self.release(subscriber);
        copy.or(removed)
    }

    fn release(&mut self, subscriber: SubscriberId) -> Option<FunctionResult> {
        let id = subscriber.0;
        if !self.results.subscribers.remove(&subscriber)
            || self.results.readers(id).next().is_some()
        {
            return None;
        }
        let query = self.queries.remove(&id)?;
        let key = (query.path.canonical(), query.args);
        if self.keys.get(&key) == Some(&id) {
            self.keys.remove(&key);
        }
        self.older.remove(&Owed::Query(id));
        let removed = self.results.remove(id);
        self.modify(QuerySetModification::Remove { query_id: id });
        removed
    }

    /// docs/spec/sync/driver.yaml, Modified
    fn modify(&mut self, modification: QuerySetModification) {
        // docs/spec/sync/push.yaml, Resent
        if self.alone() {
            return;
        }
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

    pub fn resend(
        &mut self,
        request_id: SessionRequestSeqNumber,
        path: UdfPath,
        args: SerializedArgs,
        at: f64,
    ) {
        self.next_request_id = self.next_request_id.max(request_id.saturating_add(1));
        let sent = self
            .mutations
            .get(&request_id)
            .map_or_default(|held| held.sent);
        let request = Request {
            path,
            args,
            at,
            sent,
        };
        self.mutations.insert(request_id, request);
        self.queue(request_id);
    }

    pub fn action(
        &mut self,
        path: UdfPath,
        args: SerializedArgs,
        at: f64,
    ) -> SessionRequestSeqNumber {
        let request_id = self.next_request_id;
        self.next_request_id += 1;
        let request = Request {
            path,
            args,
            at,
            sent: Sent::Never,
        };
        self.actions.insert(request_id, request);
        self.queue(request_id);
        request_id
    }

    fn queue(&mut self, request: SessionRequestSeqNumber) {
        if self.alone.is_none() {
            self.send(request);
        }
    }

    /// docs/spec/sync/auth/switch.yaml, Paused
    fn send(&mut self, request: SessionRequestSeqNumber) {
        match &mut self.told {
            Told::Owed(held) => {
                held.insert(request);
            }
            Told::Current => {
                if let Some(mutation) = self.mutations.get(&request) {
                    self.outgoing.push_back(mutation.mutation(request));
                } else if let Some(action) = self.actions.get(&request) {
                    self.outgoing.push_back(action.action(request));
                }
            }
        }
    }

    /// docs/spec/sync/reset.md, Refused
    pub fn refused(
        &mut self,
        request: SessionRequestSeqNumber,
    ) -> Option<(UdfPath, SerializedArgs)> {
        self.refused.remove(&request)
    }

    /// docs/spec/sync/reset.md, Refused
    pub fn reset_refused(&mut self) -> bool {
        std::mem::take(&mut self.reset_refused)
    }

    /// docs/spec/sync/reset.md, Pushed, Restamped
    pub(crate) const fn moved(&mut self) {
        self.reset_refused = true;
    }

    pub fn number_from(&mut self, next: SessionRequestSeqNumber) {
        self.next_request_id = self.next_request_id.max(next);
    }

    #[must_use]
    pub const fn next_request(&self) -> SessionRequestSeqNumber {
        self.next_request_id
    }

    pub fn withhold(&mut self, requests: impl IntoIterator<Item = SessionRequestSeqNumber>) {
        for request in requests {
            if self.mutations.contains_key(&request) {
                self.withheld.entry(request).or_insert(Withheld::Unpassed);
            }
        }
    }

    pub fn resume(&mut self) {
        for (request, withheld) in std::mem::take(&mut self.withheld) {
            if let (Withheld::Passed, Some(_)) = (withheld, self.mutations.get(&request)) {
                self.send(request);
                self.older.insert(Owed::Request(request));
            }
        }
    }

    /// docs/spec/sync/auth/switch.yaml, Paused
    pub(crate) fn withheld(&self, request: SessionRequestSeqNumber) -> bool {
        self.withheld.contains_key(&request)
    }

    pub fn forget(&mut self, request: SessionRequestSeqNumber) {
        self.mutations.remove(&request);
        self.own.remove(&request);
        self.withheld.remove(&request);
        self.older.remove(&Owed::Request(request));
        self.outgoing.retain(|message| {
            !matches!(message, ClientMessage::Mutation { request_id, .. } if *request_id == request)
        });
    }

    /// docs/spec/sync/auth/switch.yaml, Paused
    pub fn pause(&mut self) {
        if let Told::Current = self.told {
            let mut held = BTreeSet::new();
            self.outgoing.retain(|message| match message {
                ClientMessage::Mutation { request_id, .. }
                | ClientMessage::Action { request_id, .. } => {
                    if !self.withheld.contains_key(request_id) {
                        held.insert(*request_id);
                    }
                    false
                }
                ClientMessage::Connect { .. }
                | ClientMessage::ModifyQuerySet { .. }
                | ClientMessage::Authenticate { .. } => true,
            });
            self.told = Told::Owed(held);
        }
    }

    /// docs/spec/sync/push.yaml, Resent
    pub fn leave(&mut self) {
        self.alone.get_or_insert_default().request = None;
    }

    /// docs/spec/sync/push.yaml, Resent
    #[must_use]
    pub const fn alone(&self) -> bool {
        self.alone.is_some()
    }

    /// docs/spec/sync/auth/switch.yaml, Stale
    #[must_use]
    pub const fn unsent(&self) -> bool {
        matches!(self.alone, Some(Alone { token: Some(_), .. }))
    }

    /// docs/spec/sync/push.yaml, Resent
    pub fn carry(&mut self, carried: SessionRequestSeqNumber) {
        let Some(alone) = &mut self.alone else {
            return;
        };
        alone.request = Some(carried);
        self.send(carried);
        self.older.insert(Owed::Request(carried));
    }

    /// docs/spec/sync/push.yaml, Resent
    pub fn rejoin(&mut self) {
        let Some(Alone { request, token }) = self.alone.take() else {
            return;
        };
        if let Some(token) = token {
            self.identify(token);
            self.told = Told::Current;
        }
        self.reestablish(request);
    }

    fn reestablish(&mut self, carried: Option<SessionRequestSeqNumber>) {
        let modifications = self
            .queries
            .iter()
            .map(|(id, query)| {
                QuerySetModification::Add(Query {
                    query_id: *id,
                    udf_path: query.path.clone(),
                    args: query.args.clone(),
                    journal: query.journal.clone(),
                })
            })
            .collect();
        self.outgoing.push_back(ClientMessage::ModifyQuerySet {
            base_version: 0,
            new_version: 1,
            modifications,
        });
        self.query_set_version = 1;
        self.older
            .extend(self.queries.keys().map(|id| Owed::Query(*id)));
        let held =
            |id: &SessionRequestSeqNumber| carried == Some(*id) || self.withheld.contains_key(id);
        let mutations = self.mutations.keys().filter(|id| !held(id));
        let actions = self
            .actions
            .iter()
            .filter(|(id, action)| action.sent == Sent::Never && !held(id))
            .map(|(id, _)| id);
        let replayed: BTreeSet<_> = mutations.chain(actions).copied().collect();
        self.older
            .extend(replayed.iter().map(|id| Owed::Request(*id)));
        for request in replayed {
            self.send(request);
        }
    }

    /// docs/spec/sync/link.yaml, Chains
    pub fn restart(&mut self, token: Option<AuthenticationToken>) {
        self.outgoing.clear();
        self.older.clear();
        for mutation in self.mutations.values_mut() {
            if matches!(mutation.sent, Sent::Here(_)) {
                mutation.sent = Sent::Earlier;
            }
        }
        self.identity_version = 0;
        self.authenticated = false;
        self.version = StateVersion::default();
        if token.is_some() {
            self.told = Told::Current;
        }
        if let Some(token) = token.filter(|token| *token != AuthenticationToken::None) {
            self.identify(token);
            self.older.insert(Owed::Auth);
            // docs/spec/sync/auth/switch.yaml, Stale
            if let Some(alone) = &mut self.alone {
                alone.token = None;
            }
        }
        for (request, withheld) in &mut self.withheld {
            *withheld = if self.mutations.contains_key(request) {
                Withheld::Passed
            } else {
                Withheld::Unpassed
            };
        }
        // docs/spec/sync/push.yaml, Resent
        let Some(alone) = &self.alone else {
            self.reestablish(None);
            return;
        };
        self.query_set_version = 0;
        if let Some(request) = alone.request
            && !self.withheld.contains_key(&request)
            && self.mutations.contains_key(&request)
        {
            self.send(request);
            self.older.insert(Owed::Request(request));
        }
    }

    pub fn authenticate(&mut self, token: AuthenticationToken) {
        // docs/spec/sync/push.yaml, Resent
        if let Some(alone) = &mut self.alone {
            alone.token = Some(token);
            return;
        }
        self.identify(token);
        if let Told::Owed(held) = std::mem::take(&mut self.told) {
            for request in held {
                self.send(request);
            }
        }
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

    #[must_use]
    pub const fn identity_version(&self) -> IdentityVersion {
        self.identity_version
    }

    pub fn abandon(&mut self) -> Vec<(SessionRequestSeqNumber, bool)> {
        if self.actions.is_empty() {
            return Vec::new();
        }
        self.outgoing
            .retain(|message| !matches!(message, ClientMessage::Action { .. }));
        std::mem::take(&mut self.actions)
            .into_iter()
            .map(|(request, action)| {
                self.older.remove(&Owed::Request(request));
                (request, action.sent != Sent::Never)
            })
            .collect()
    }

    /// docs/spec/sync/remote.yaml, Called
    pub(crate) fn sever(&mut self) -> Vec<SessionRequestSeqNumber> {
        self.actions
            .extract_if(.., |_, action| action.sent != Sent::Never)
            .map(|(request, _)| {
                self.older.remove(&Owed::Request(request));
                request
            })
            .collect()
    }

    /// docs/spec/sync/remote.yaml, Clocked
    #[must_use]
    pub fn synced(&self) -> bool {
        self.older.is_empty()
    }

    pub fn claim(&mut self, request: SessionRequestSeqNumber) {
        if let Some(mutation) = self.mutations.get(&request) {
            self.own.insert(request, mutation.at);
        }
    }

    #[must_use]
    pub fn inflight(&self) -> usize {
        self.own.len()
    }

    #[must_use]
    pub fn actions(&self) -> usize {
        self.actions.len()
    }

    #[must_use]
    pub fn oldest(&self) -> Option<f64> {
        let mutation = self.own.first_key_value().map(|(id, at)| (*id, *at));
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

    pub(crate) fn next_message(&self) -> Option<&ClientMessage> {
        self.outgoing.front()
    }

    pub fn pop_next_message(&mut self) -> Option<ClientMessage> {
        let message = self.outgoing.pop_front()?;
        let request = match &message {
            ClientMessage::Mutation { request_id, .. } => self.mutations.get_mut(request_id),
            ClientMessage::Action { request_id, .. } => self.actions.get_mut(request_id),
            ClientMessage::Connect { .. }
            | ClientMessage::ModifyQuerySet { .. }
            | ClientMessage::Authenticate { .. } => None,
        };
        if let Some(request) = request
            && !matches!(request.sent, Sent::Here(_))
        {
            self.sends += 1;
            request.sent = Sent::Here(self.sends);
        }
        Some(message)
    }

    /// docs/spec/sync/push.yaml, Lost
    #[must_use]
    pub fn running(&self) -> Option<SessionRequestSeqNumber> {
        if self
            .actions
            .values()
            .any(|action| action.sent != Sent::Never)
        {
            return None;
        }
        self.mutations
            .iter()
            .filter_map(|(request, mutation)| match mutation.sent {
                Sent::Here(order) => Some((order, *request)),
                Sent::Never | Sent::Earlier => None,
            })
            .min()
            .map(|(_, request)| request)
    }

    /// docs/spec/sync/push.yaml, Resent
    pub(crate) fn carried(&self, request: SessionRequestSeqNumber) -> bool {
        self.mutations
            .get(&request)
            .is_some_and(|mutation| matches!(mutation.sent, Sent::Here(_)))
    }

    #[must_use]
    pub fn handed(&self, request: SessionRequestSeqNumber) -> bool {
        self.mutations
            .get(&request)
            .is_some_and(|mutation| mutation.sent != Sent::Never)
    }

    #[must_use]
    pub const fn max_observed_timestamp(&self) -> Option<Timestamp> {
        self.max_observed_timestamp
    }

    #[must_use]
    pub const fn version(&self) -> StateVersion {
        self.version
    }

    fn observe(&mut self, ts: Timestamp) {
        self.max_observed_timestamp = self.max_observed_timestamp.max(Some(ts));
    }

    /// docs/spec/sync/link.yaml, Chains
    pub fn receive_message(&mut self, message: ServerMessage) -> Result<Option<Answered>, String> {
        match message {
            ServerMessage::Transition {
                start_version,
                end_version,
                modifications,
            } => {
                self.observe(end_version.ts);
                if start_version != self.version {
                    return Err("StartVersionMismatch".to_owned());
                }
                if end_version.identity > start_version.identity {
                    self.older.remove(&Owed::Auth);
                }
                for modification in modifications {
                    self.apply(modification)?;
                }
                self.version = end_version;
                while let Some(&(ts, request)) = self.landing.first()
                    && ts <= end_version.ts
                {
                    self.landing.pop_first();
                    self.own.remove(&request);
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
                let Some(mutation) = self.mutations.remove(&request_id) else {
                    return Err("Invalid request id from server".to_owned());
                };
                self.log_sent(Function::Mutation, request_id, &mutation, log_lines);
                if let FunctionResult::ConvexError(error) = &result
                    && !self.own.contains_key(&request_id)
                    && reset_refusal(&error.data)
                {
                    self.reset_refused = true;
                    self.refused
                        .insert(request_id, (mutation.path, mutation.args));
                }
                if let Some(ts) = ts {
                    self.landing.insert((ts, request_id));
                } else {
                    self.own.remove(&request_id);
                }
                self.older.remove(&Owed::Request(request_id));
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
                self.log_sent(Function::Action, request_id, &action, log_lines);
                self.older.remove(&Owed::Request(request_id));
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

    #[must_use]
    pub fn journal(&self, query_id: QueryId) -> Option<&str> {
        self.queries.get(&query_id)?.journal.as_deref()
    }

    fn answered_query(
        &mut self,
        query_id: QueryId,
        log_lines: LogLinesMessage,
        journal: Option<String>,
    ) -> Option<Reader> {
        self.older.remove(&Owed::Query(query_id));
        let query = self.queries.get_mut(&query_id)?;
        query.journal = journal;
        self.heard.extend(Heard::new(
            Function::Query,
            Asked::Query(query_id),
            &query.path,
            &query.args,
            log_lines,
        ));
        Some(query.reader)
    }

    /// docs/spec/sync/link.yaml, Results
    fn apply(&mut self, modification: StateModification) -> Result<(), String> {
        match modification {
            StateModification::QueryUpdated {
                query_id,
                value,
                log_lines,
                journal,
            } => match self.answered_query(query_id, log_lines, journal) {
                Some(Reader::Page) => {
                    self.refused_pages.remove(&query_id);
                    self.read.push((query_id, Read::Updated(value)));
                }
                Some(Reader::Subscribers { .. }) => {
                    let value = Returned::read(&value).map_err(|error| error.to_string())?;
                    self.results.write(query_id, FunctionResult::Value(value));
                }
                None => {}
            },
            StateModification::QueryFailed {
                query_id,
                error_message: message,
                log_lines,
                journal,
                error_data,
            } => {
                let Some(reader) = self.answered_query(query_id, log_lines, journal) else {
                    return Ok(());
                };
                let error = error_data.map(|data| ConvexError {
                    message: message.clone(),
                    data,
                });
                match (reader, error) {
                    (Reader::Subscribers { .. }, Some(error)) => {
                        self.results
                            .write(query_id, FunctionResult::ConvexError(error));
                    }
                    (Reader::Subscribers { .. }, None) => {
                        self.results
                            .write(query_id, FunctionResult::ErrorMessage(message));
                    }
                    (Reader::Page, Some(error)) if reset_refusal(&error.data) => {
                        self.reset_refused = true;
                        self.refused_pages.insert(query_id);
                    }
                    (Reader::Page, error) => {
                        self.refused_pages.remove(&query_id);
                        let data = error.map(|error| error.data);
                        self.read.push((query_id, Read::Failed { message, data }));
                    }
                }
            }
            StateModification::QueryRemoved { query_id } => {
                self.older.remove(&Owed::Query(query_id));
                self.refused_pages.remove(&query_id);
            }
        }
        Ok(())
    }

    pub fn take_heard(&mut self) -> Vec<Heard> {
        std::mem::take(&mut self.heard)
    }

    fn log_sent(
        &mut self,
        function: Function,
        request: SessionRequestSeqNumber,
        sent: &Request,
        lines: LogLinesMessage,
    ) {
        self.heard.extend(Heard::new(
            function,
            Asked::Request(request),
            &sent.path,
            &sent.args,
            lines,
        ));
    }

    #[must_use]
    pub const fn latest_results(&self) -> &QueryResults {
        &self.results
    }
}

/// docs/spec/sync/hosted.yaml, Logs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    Query,
    Mutation,
    Action,
}

/// docs/spec/sync/hosted.yaml, Logs
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Logged {
    pub function: Function,
    pub path: String,
    pub lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Request(SessionRequestSeqNumber),
    Query(QueryId),
}

/// docs/spec/sync/hosted.yaml, Logs
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    function: Function,
    pub asked: Asked,
    path: UdfPath,
    args: SerializedArgs,
    lines: Vec<String>,
}

/// docs/spec/sync/hosted.yaml, Logs
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub logged: Logged,
    pub mutation: Option<String>,
    pub page: Option<String>,
}

impl Heard {
    fn new(
        function: Function,
        asked: Asked,
        path: &UdfPath,
        args: &SerializedArgs,
        lines: LogLinesMessage,
    ) -> Option<Self> {
        (!lines.0.is_empty()).then(|| Self {
            function,
            asked,
            path: path.clone(),
            args: args.clone(),
            lines: lines.0,
        })
    }

    /// docs/spec/sync/hosted.yaml, Logs
    #[must_use]
    pub fn held(self, (function, key): (String, String)) -> Named {
        Named {
            page: Some(key),
            ..Self::whole(self.function, function, self.lines)
        }
    }

    fn whole(function: Function, path: String, lines: Vec<String>) -> Named {
        Named {
            logged: Logged {
                function,
                path,
                lines,
            },
            mutation: None,
            page: None,
        }
    }

    /// docs/spec/sync/hosted.yaml, Logs
    #[must_use]
    pub fn named(self) -> Named {
        let path = self.path.get();
        if let Some(function) = path
            .strip_prefix(WRITE_MODULE)
            .and_then(|path| path.strip_prefix('/'))
        {
            let lines = self
                .lines
                .into_iter()
                .map(|line| Self::untagged(&line).unwrap_or(line))
                .collect();
            return Named {
                mutation: Self::seed(self.args.get()),
                ..Self::whole(self.function, function.to_owned(), lines)
            };
        }
        let path = (path == WIRE_ENDPOINT_PUSH)
            .then(|| Self::functions(self.args.get()))
            .flatten()
            .filter(|names| !names.is_empty())
            .map_or_else(|| path.to_owned(), |names| names.join(", "));
        Self::whole(self.function, path, self.lines)
    }

    /// docs/spec/sync/hosted.yaml, Logs
    fn untagged(line: &str) -> Option<String> {
        let (level, message) = line.split_once("] ")?;
        ["", "Timer '"].into_iter().find_map(|lead| {
            let tagged = message.strip_prefix(lead)?.strip_prefix('\'')?;
            let (_, rest) = tagged.strip_prefix(WIRE_RECORD_TAG)?.split_once('\'')?;
            let rest = rest.trim_prefix(' ');
            Some(format!("{level}] {lead}{rest}"))
        })
    }

    fn member<'a>(
        object: &BTreeMap<String, &'a Raw>,
        name: &str,
    ) -> Option<BTreeMap<String, &'a Raw>> {
        storage::json::object(object.get(name)?.get()).ok()
    }

    fn string(object: &BTreeMap<String, &Raw>, key: &str) -> Option<String> {
        match storage::json::read(object.get(key)?.get()) {
            Ok(Json::String(text)) => Some(text),
            _ => None,
        }
    }

    fn argument(text: &str) -> Option<BTreeMap<String, &Raw>> {
        let call = storage::json::array(text).ok()?;
        storage::json::object(call.first()?.get()).ok()
    }

    fn functions(text: &str) -> Option<Vec<String>> {
        let request = Self::member(&Self::argument(text)?, "request")?;
        let mut names = Vec::new();
        let mut name = |object: &BTreeMap<String, &Raw>| {
            if let Some(name) = Self::string(object, "functionName")
                && !names.contains(&name)
            {
                names.push(name);
            }
        };
        name(&request);
        if let Some(opens) = request.get("opens") {
            for open in storage::json::array(opens.get()).ok()? {
                name(&storage::json::object(open.get()).ok()?);
            }
        }
        Some(names)
    }

    /// docs/spec/sync/push.yaml, Sent
    fn seed(text: &str) -> Option<String> {
        let write = Self::member(&Self::argument(text)?, "embeddedWrite")?;
        let record = Self::member(&Self::member(&write, "push")?, "record")?;
        Self::string(&record, "seed")
    }
}
