use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::{RemoteError, RemoteResult};

use super::{
    chunks::{Chunks, Said, Settled, Source},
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

/// docs/spec/sync/link.yaml, Results
struct LocalQuery {
    path: UdfPath,
    args: SerializedArgs,
    subscribers: u32,
    /// docs/spec/sync/link.yaml, Results
    issued: u32,
    /// docs/spec/queries/pagination.yaml, Journal
    journal: Option<String>,
    /// docs/spec/errors/codes.yaml, Forged
    own: bool,
}

/// docs/spec/sync/link.yaml, Requests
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

/// docs/spec/sync/link.yaml, Driven, Chains
pub struct SyncClient {
    queries: BTreeMap<QueryId, LocalQuery>,
    keys: BTreeMap<(UdfPath, SerializedArgs), QueryId>,
    /// docs/spec/sync/link.yaml, Results
    paths: BTreeSet<UdfPath>,
    next_query_id: QueryId,
    query_set_version: QuerySetVersion,
    identity_version: IdentityVersion,
    results: QueryResults,
    /// docs/spec/sync/pages.yaml, Chunked
    chunks: Chunks,
    version: StateVersion,
    /// docs/spec/sync/link.yaml, Requests
    mutations: BTreeMap<SessionRequestSeqNumber, (ClientMessage, f64)>,
    /// docs/spec/sync/link.yaml, Requests
    handed: BTreeSet<SessionRequestSeqNumber>,
    /// docs/spec/sync/link.yaml, Requests
    taken: VecDeque<SessionRequestSeqNumber>,
    /// docs/spec/sync/link.yaml, Requests
    committed: BTreeMap<SessionRequestSeqNumber, (Timestamp, f64)>,
    /// docs/spec/sync/link.yaml, Requests
    landing: BTreeSet<(Timestamp, SessionRequestSeqNumber)>,
    /// docs/spec/sync/link.yaml, Requests
    own: BTreeSet<SessionRequestSeqNumber>,
    /// docs/spec/sync/link.yaml, Requests
    actions: BTreeMap<SessionRequestSeqNumber, Action>,
    next_request_id: SessionRequestSeqNumber,
    outgoing: VecDeque<ClientMessage>,
    max_observed_timestamp: Option<Timestamp>,
    /// docs/spec/sync/link.yaml, Requests; docs/spec/sync/remote.yaml, Clocked
    older_queries: BTreeSet<QueryId>,
    older_mutations: BTreeSet<SessionRequestSeqNumber>,
    older_auth: bool,
    /// docs/spec/sync/link.yaml, Requests
    authenticated: bool,
    /// docs/spec/sync/link.yaml, Requests
    withheld: BTreeMap<SessionRequestSeqNumber, bool>,
    hold: Hold,
    /// docs/spec/sync/link.yaml, Requests; docs/spec/sync/reset.md, Refused
    refused: BTreeMap<SessionRequestSeqNumber, (UdfPath, SerializedArgs)>,
    /// docs/spec/sync/link.yaml, Requests; docs/spec/sync/reset.md, Refused
    reset_refused: bool,
    heard: Vec<Heard>,
    /// docs/spec/sync/link.yaml, Counted
    #[cfg(feature = "counters")]
    looks: std::cell::Cell<u64>,
}

/// docs/spec/sync/link.yaml, Requests
#[derive(Default)]
enum Hold {
    #[default]
    Open,
    Paused(BTreeSet<SessionRequestSeqNumber>),
    /// docs/spec/sync/push.yaml, Resent
    Alone {
        request: Option<SessionRequestSeqNumber>,
        paused: Option<BTreeSet<SessionRequestSeqNumber>>,
        token: Option<AuthenticationToken>,
    },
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
            chunks: Chunks::default(),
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
            hold: Hold::Open,
            refused: BTreeMap::new(),
            reset_refused: false,
            heard: Vec::new(),
            #[cfg(feature = "counters")]
            looks: std::cell::Cell::new(0),
        }
    }

    /// docs/spec/sync/link.yaml, Written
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

    /// docs/spec/sync/link.yaml, Results
    pub fn subscribe(&mut self, path: UdfPath, args: ::value::Object) -> SubscriberId {
        self.subscribe_serialized(path, Self::serialize(args))
    }

    /// docs/spec/sync/remote.yaml, Called; docs/spec/errors/codes.yaml, Forged
    pub(crate) fn hosted(&mut self, path: UdfPath, args: ::value::Object) -> SubscriberId {
        let subscriber = self.subscribe(path, args);
        if let Some(query) = self.queries.get_mut(&subscriber.0) {
            query.own = true;
        }
        subscriber
    }

    pub(crate) fn subscribe_serialized(
        &mut self,
        path: UdfPath,
        args: SerializedArgs,
    ) -> SubscriberId {
        let path = self.interned(path);
        let key = (self.interned(path.canonical()), args.clone());
        if let Some(shared) = self
            .keys
            .get(&key)
            .copied()
            .and_then(|id| self.share(SubscriberId(id, 0)))
        {
            return shared;
        }
        let subscriber = self.read_serialized(path, args, None);
        self.keys.insert(key, subscriber.0);
        subscriber
    }

    /// docs/spec/sync/link.yaml, Results
    /// docs/spec/queries/pagination.yaml, Journal
    pub(crate) fn read_serialized(
        &mut self,
        path: UdfPath,
        args: SerializedArgs,
        journal: Option<String>,
    ) -> SubscriberId {
        let subscriber = SubscriberId(self.add(path, args, journal), 0);
        self.results.subscribers.insert(subscriber);
        subscriber
    }

    fn add(&mut self, path: UdfPath, args: SerializedArgs, journal: Option<String>) -> QueryId {
        let path = self.interned(path);
        let id = self.next_query_id;
        self.next_query_id += 1;
        self.modify(QuerySetModification::Add(Query {
            query_id: id,
            udf_path: path.clone(),
            args: args.clone(),
            journal: journal.clone(),
        }));
        self.queries.insert(
            id,
            LocalQuery {
                path,
                args,
                subscribers: 1,
                issued: 0,
                journal,
                own: false,
            },
        );
        id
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

    /// docs/spec/sync/link.yaml, Results
    pub fn unsubscribe(&mut self, subscriber: SubscriberId) {
        self.release(subscriber);
    }

    /// docs/spec/sync/link.yaml, Results
    pub fn settle(&mut self, subscriber: SubscriberId) {
        let alone = self
            .queries
            .get(&subscriber.0)
            .is_some_and(|query| query.subscribers == 1);
        if alone && self.results.subscribers.contains(&subscriber) {
            self.results.settle(subscriber.0);
        }
    }

    /// docs/spec/sync/link.yaml, Results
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

    /// docs/spec/sync/link.yaml, Results
    pub fn take(&mut self, subscriber: SubscriberId) -> Option<FunctionResult> {
        let result = self.results.get(&subscriber)?;
        let query = self.queries.get(&subscriber.0)?;
        let copy = (query.subscribers > 1).then(|| result.clone());
        let removed = self.release(subscriber);
        copy.or(removed)
    }

    /// docs/spec/sync/link.yaml, Results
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
        if let Some(query) = self.queries.get(&id) {
            let key = (query.path.canonical(), query.args.clone());
            if self.keys.get(&key) == Some(&id) {
                self.keys.remove(&key);
            }
        }
        for later in self.chunks.release(id) {
            self.drop_query(later);
        }
        self.drop_query(id)
    }

    fn drop_query(&mut self, id: QueryId) -> Option<FunctionResult> {
        self.queries.remove(&id);
        self.older_queries.remove(&id);
        let removed = self.results.remove(id);
        self.modify(QuerySetModification::Remove { query_id: id });
        removed
    }

    /// docs/spec/sync/pages.yaml, Chunked
    fn chunked(
        &mut self,
        query_id: QueryId,
        result: FunctionResult,
    ) -> Option<(QueryId, FunctionResult)> {
        let source = match self.chunks.of(query_id) {
            Some(source) => source,
            None if self
                .queries
                .get(&query_id)
                .is_some_and(|query| Chunks::reads(&query.path)) =>
            {
                (query_id, Source::Own)
            }
            None => return Some((query_id, result)),
        };
        self.chunks.stage(source, result);
        None
    }

    /// docs/spec/sync/pages.yaml, Chunked
    fn settled(&mut self) {
        let mut chunks = std::mem::take(&mut self.chunks);
        let settled = chunks.settle(&mut |read, count, drawn| self.together(read, count, drawn));
        self.chunks = chunks;
        for Settled {
            read,
            dropped,
            says,
        } in settled
        {
            for query in dropped {
                self.drop_query(query);
            }
            if !self.queries.contains_key(&read) {
                continue;
            }
            match says {
                Said::Waits => {}
                Said::Stands => self.results.stands(read),
                Said::Lands(result) => self.results.write(read, result),
            }
        }
    }

    /// docs/spec/sync/pages.yaml, Chunked
    fn together(
        &mut self,
        read: QueryId,
        count: usize,
        drawn: &super::chunks::Drawn,
    ) -> RemoteResult<Vec<QueryId>> {
        let query = self
            .queries
            .get(&read)
            .ok_or_else(|| RemoteError::protocol("a read's chunks outlived the read"))?;
        let (path, args, journal) = (
            query.path.clone(),
            query.args.clone(),
            query.journal.clone(),
        );
        (0..count)
            .map(|at| {
                let chunk = Self::serialize(Chunks::args(&args, at, drawn)?);
                Ok(self.add(path.clone(), chunk, journal.clone()))
            })
            .collect()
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

    /// docs/spec/sync/link.yaml, Requests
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

    /// docs/spec/sync/link.yaml, Requests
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

    /// docs/spec/sync/link.yaml, Requests; docs/spec/sync/reset.md, Refused
    pub fn refused(
        &mut self,
        request: SessionRequestSeqNumber,
    ) -> Option<(UdfPath, SerializedArgs)> {
        self.refused.remove(&request)
    }

    /// docs/spec/sync/link.yaml, Requests; docs/spec/sync/reset.md, Refused
    pub fn reset_refused(&mut self) -> bool {
        std::mem::take(&mut self.reset_refused)
    }

    /// docs/spec/sync/reset.md, Pushed, Restamped
    pub(crate) const fn moved(&mut self) {
        self.reset_refused = true;
    }

    /// docs/spec/sync/link.yaml, Requests
    pub fn number_from(&mut self, next: SessionRequestSeqNumber) {
        self.next_request_id = self.next_request_id.max(next);
    }

    /// docs/spec/sync/link.yaml, Requests
    #[must_use]
    pub const fn next_request(&self) -> SessionRequestSeqNumber {
        self.next_request_id
    }

    /// docs/spec/sync/link.yaml, Requests
    pub fn withhold(&mut self, requests: impl IntoIterator<Item = SessionRequestSeqNumber>) {
        for request in requests {
            if self.mutations.contains_key(&request) {
                self.withheld.entry(request).or_insert(false);
            }
        }
    }

    /// docs/spec/sync/link.yaml, Requests
    pub fn forget(&mut self, request: SessionRequestSeqNumber) {
        self.mutations.remove(&request);
        self.handed.remove(&request);
        self.trim();
        self.own.remove(&request);
        self.withheld.remove(&request);
        self.older_mutations.remove(&request);
        if let Hold::Paused(paused)
        | Hold::Alone {
            paused: Some(paused),
            ..
        } = &mut self.hold
        {
            paused.remove(&request);
        }
        self.outgoing.retain(|message| {
            !matches!(message, ClientMessage::Mutation { request_id, .. } if *request_id == request)
        });
    }

    /// docs/spec/sync/link.yaml, Requests
    pub fn resume(&mut self) {
        for (request, passed) in std::mem::take(&mut self.withheld) {
            if let Some((message, _)) = self.mutations.get(&request).filter(|_| passed) {
                self.outgoing.push_back(message.clone());
                self.older_mutations.insert(request);
            }
        }
    }

    /// docs/spec/sync/link.yaml, Requests
    pub fn pause(&mut self) {
        match &mut self.hold {
            Hold::Open => self.hold = Hold::Paused(BTreeSet::new()),
            Hold::Alone { paused, .. } => {
                paused.get_or_insert_default();
            }
            Hold::Paused(_) => {}
        }
    }

    /// docs/spec/sync/link.yaml, Requests
    fn request(&mut self, request: SessionRequestSeqNumber, message: &ClientMessage) {
        match &mut self.hold {
            Hold::Open => self.outgoing.push_back(message.clone()),
            Hold::Paused(paused)
            | Hold::Alone {
                paused: Some(paused),
                ..
            } => {
                paused.insert(request);
            }
            Hold::Alone { paused: None, .. } => {}
        }
    }

    /// docs/spec/sync/link.yaml, Requests
    fn unpause(&mut self) {
        match &mut self.hold {
            Hold::Paused(paused) => {
                let paused = std::mem::take(paused);
                self.hold = Hold::Open;
                for request in paused {
                    self.send(request);
                }
            }
            Hold::Open | Hold::Alone { .. } => {}
        }
    }

    fn send(&mut self, request: SessionRequestSeqNumber) {
        if let Some((message, _)) = self.mutations.get(&request) {
            self.outgoing.push_back(message.clone());
        } else if let Some(action) = self.actions.get(&request) {
            self.outgoing.push_back(action.message.clone());
        }
    }

    /// docs/spec/sync/push.yaml, Resent
    pub fn leave(&mut self) {
        self.hold = match std::mem::take(&mut self.hold) {
            Hold::Paused(paused) => Hold::Alone {
                request: None,
                paused: Some(paused),
                token: None,
            },
            Hold::Alone { paused, token, .. } => Hold::Alone {
                request: None,
                paused,
                token,
            },
            Hold::Open => Hold::Alone {
                request: None,
                paused: None,
                token: None,
            },
        };
    }

    /// docs/spec/sync/push.yaml, Resent
    #[must_use]
    pub const fn alone(&self) -> bool {
        matches!(self.hold, Hold::Alone { .. })
    }

    /// docs/spec/sync/auth/switch.yaml, Stale
    #[must_use]
    pub const fn unsent(&self) -> bool {
        matches!(self.hold, Hold::Alone { token: Some(_), .. })
    }

    /// docs/spec/sync/push.yaml, Resent
    pub fn carry(&mut self, carried: SessionRequestSeqNumber) {
        if let Hold::Alone {
            request, paused, ..
        } = &mut self.hold
        {
            *request = Some(carried);
            if let Some(paused) = paused {
                paused.remove(&carried);
            }
            self.send(carried);
            self.older_mutations.insert(carried);
        }
    }

    /// docs/spec/sync/push.yaml, Resent
    pub fn rejoin(&mut self) {
        let Hold::Alone {
            request,
            paused,
            token,
        } = std::mem::take(&mut self.hold)
        else {
            return;
        };
        if let Some(token) = token {
            self.identify(token);
        }
        self.older_queries = self.queries.keys().copied().collect();
        self.outgoing.push_back(self.query_set());
        self.query_set_version = 1;
        let held = |id: &SessionRequestSeqNumber| {
            Some(*id) == request
                || self.withheld.contains_key(id)
                || paused.as_ref().is_some_and(|paused| paused.contains(id))
        };
        let replayed = self.replayed(&held);
        self.older_mutations
            .extend(replayed.iter().map(|(id, _)| *id));
        self.outgoing
            .extend(replayed.into_iter().map(|(_, message)| message));
        self.hold = paused.map_or(Hold::Open, Hold::Paused);
    }

    fn query_set(&self) -> ClientMessage {
        ClientMessage::ModifyQuerySet {
            base_version: 0,
            new_version: 1,
            modifications: self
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
                .collect(),
        }
    }

    /// docs/spec/sync/link.yaml, Chains
    fn replayed(
        &self,
        held: &dyn Fn(&SessionRequestSeqNumber) -> bool,
    ) -> Vec<(SessionRequestSeqNumber, ClientMessage)> {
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
        let mut replayed = Vec::new();
        loop {
            let next = match (mutations.peek(), actions.peek()) {
                (Some((mutation, _)), Some((action, _))) if mutation > action => actions.next(),
                (Some(_), _) => mutations.next(),
                (None, Some(_)) => actions.next(),
                (None, None) => break,
            };
            replayed.extend(next.map(|(id, message)| (id, message.clone())));
        }
        replayed
    }

    /// docs/spec/sync/link.yaml, Chains
    #[must_use]
    pub const fn identity_version(&self) -> IdentityVersion {
        self.identity_version
    }

    /// docs/spec/sync/link.yaml, Requests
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

    /// docs/spec/sync/link.yaml, Requests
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

    /// docs/spec/sync/link.yaml, Requests
    pub fn authenticate(&mut self, token: AuthenticationToken) {
        // docs/spec/sync/push.yaml, Resent
        if let Hold::Alone {
            paused,
            token: held,
            ..
        } = &mut self.hold
        {
            *held = Some(token);
            *paused = None;
            return;
        }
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

    /// docs/spec/sync/link.yaml, Chains
    pub fn restart(&mut self, token: Option<AuthenticationToken>) {
        self.outgoing.clear();
        self.taken.clear();
        self.results.take_stood();
        self.identity_version = 0;
        self.older_auth = false;
        self.authenticated = false;
        if let Some(token) = token.filter(|token| *token != AuthenticationToken::None) {
            self.identify(token);
            self.older_auth = true;
            match &mut self.hold {
                Hold::Paused(_) => self.hold = Hold::Open,
                // docs/spec/sync/auth/switch.yaml, Stale
                Hold::Alone {
                    paused,
                    token: held,
                    ..
                } => {
                    *paused = None;
                    *held = None;
                }
                Hold::Open => {}
            }
        }
        for (request, passed) in &mut self.withheld {
            *passed = self.mutations.contains_key(request);
        }
        self.version = StateVersion::initial();
        let replayed: Vec<_> = match &self.hold {
            // docs/spec/sync/push.yaml, Resent
            Hold::Alone { request, .. } => {
                self.older_queries.clear();
                self.query_set_version = 0;
                request
                    .iter()
                    .filter_map(|id| {
                        self.mutations
                            .get(id)
                            .map(|(message, _)| (*id, message.clone()))
                    })
                    .collect()
            }
            Hold::Open | Hold::Paused(_) => {
                self.older_queries = self.queries.keys().copied().collect();
                self.outgoing.push_back(self.query_set());
                self.query_set_version = 1;
                let paused = match &self.hold {
                    Hold::Paused(paused) => Some(paused),
                    Hold::Open | Hold::Alone { .. } => None,
                };
                self.replayed(&|id| {
                    self.withheld.contains_key(id)
                        || paused.is_some_and(|paused| paused.contains(id))
                })
            }
        };
        self.older_mutations = replayed.iter().map(|(id, _)| *id).collect();
        self.outgoing
            .extend(replayed.into_iter().map(|(_, message)| message));
    }

    /// docs/spec/sync/link.yaml, Requests; docs/spec/sync/remote.yaml, Clocked
    #[must_use]
    pub fn synced(&self) -> bool {
        self.older_queries.is_empty() && self.older_mutations.is_empty() && !self.older_auth
    }

    /// docs/spec/sync/link.yaml, Requests
    pub fn claim(&mut self, request: SessionRequestSeqNumber) {
        self.own.insert(request);
    }

    /// docs/spec/sync/link.yaml, Requests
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

    /// docs/spec/sync/link.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn looks(&self) -> u64 {
        self.looks.get()
    }

    /// docs/spec/sync/link.yaml, Requests
    #[must_use]
    pub fn actions(&self) -> usize {
        self.actions.len()
    }

    /// docs/spec/sync/link.yaml, Requests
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

    /// docs/spec/sync/link.yaml, Requests
    pub(crate) fn next_message(&self) -> Option<&ClientMessage> {
        self.outgoing.front()
    }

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

    /// docs/spec/sync/push.yaml, Lost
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

    /// docs/spec/sync/link.yaml, Requests
    fn trim(&mut self) {
        while self
            .taken
            .front()
            .is_some_and(|request| !self.mutations.contains_key(request))
        {
            self.taken.pop_front();
        }
    }

    /// docs/spec/sync/link.yaml, Requests
    #[must_use]
    pub fn handed(&self, request: SessionRequestSeqNumber) -> bool {
        self.handed.contains(&request)
    }

    #[must_use]
    pub const fn max_observed_timestamp(&self) -> Option<Timestamp> {
        self.max_observed_timestamp
    }

    /// docs/spec/sync/link.yaml, Chains
    #[must_use]
    pub const fn version(&self) -> StateVersion {
        self.version
    }

    fn observe(&mut self, ts: Timestamp) {
        self.max_observed_timestamp =
            Some(self.max_observed_timestamp.map_or(ts, |max| max.max(ts)));
    }

    /// docs/spec/sync/link.yaml, Chains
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
                for modification in modifications {
                    self.apply(modification);
                }
                self.settled();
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
                    && !self.own.contains(&request_id)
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

    /// docs/spec/queries/pagination.yaml, Journal
    fn journaled(&mut self, query_id: QueryId, journal: Option<String>) {
        if let Some(query) = self.queries.get_mut(&query_id) {
            query.journal = journal;
        }
    }

    /// docs/spec/queries/pagination.yaml, Journal
    #[must_use]
    pub fn journal(&self, query_id: QueryId) -> Option<&str> {
        self.queries.get(&query_id)?.journal.as_deref()
    }

    /// docs/spec/sync/link.yaml, Results
    fn apply(&mut self, modification: StateModification) {
        let (query_id, result) = match modification {
            StateModification::QueryUpdated {
                query_id,
                value,
                log_lines,
                journal,
            } => {
                self.log_query(query_id, log_lines);
                self.journaled(query_id, journal);
                (query_id, FunctionResult::Value(value))
            }
            StateModification::QueryFailed {
                query_id,
                error_message,
                error_data,
                log_lines,
                journal,
            } => {
                self.log_query(query_id, log_lines);
                self.journaled(query_id, journal);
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
        let embedded = self.queries.get(&query_id).is_some_and(|query| !query.own);
        if embedded
            && matches!(&result, FunctionResult::ConvexError(error) if crate::protocol::reset_refusal(error))
        {
            self.reset_refused = true;
            return;
        }
        if let Some((query_id, result)) = self.chunked(query_id, result)
            && self.queries.contains_key(&query_id)
        {
            self.results.write(query_id, result);
        }
    }

    /// docs/spec/sync/link.yaml, Results
    pub(crate) fn take_stood(&mut self) -> BTreeSet<QueryId> {
        self.results.take_stood()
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
