use std::collections::{BTreeMap, VecDeque};

use futures_channel::oneshot;

use super::{
    inbound::{ServerMessage, StateModification},
    outbound::{ClientMessage, Query, QuerySetModification},
    result::{FunctionResult, QueryResults, SubscriberId},
    value::{ConvexError, Value},
    wire::{
        AuthenticationToken, IdentityVersion, QueryId, QuerySetVersion, SerializedArgs,
        SessionRequestSeqNumber, StateVersion, Timestamp, UdfPath,
    },
};

/// One query on the wire, shared by every subscriber to its function and arguments.
struct LocalQuery {
    id: QueryId,
    path: UdfPath,
    args: SerializedArgs,
    subscribers: usize,
    /// The index in the newest subscriber's id; it only grows, so no two subscribers of one
    /// query ever share an id.
    issued: usize,
}

/// A mutation sent and not yet answered, kept whole so a new connection can send it again.
struct Pending {
    message: ClientMessage,
    result: oneshot::Sender<FunctionResult>,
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
    /// Keyed by canonical path and encoded arguments, so two spellings of one call share a query.
    queries: BTreeMap<(String, SerializedArgs), LocalQuery>,
    keys: BTreeMap<QueryId, (String, SerializedArgs)>,
    next_query_id: QueryId,
    query_set_version: QuerySetVersion,
    identity_version: IdentityVersion,
    results: QueryResults,
    version: StateVersion,
    mutations: BTreeMap<SessionRequestSeqNumber, Pending>,
    next_request_id: SessionRequestSeqNumber,
    outgoing: VecDeque<ClientMessage>,
    max_observed_timestamp: Option<Timestamp>,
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
            next_query_id: 0,
            query_set_version: 0,
            identity_version: 0,
            results: QueryResults::default(),
            version: StateVersion::initial(),
            mutations: BTreeMap::new(),
            next_request_id: 0,
            outgoing: VecDeque::new(),
            max_observed_timestamp: None,
        }
    }

    /// A function's arguments as the one-element argument array the wire carries, written once
    /// at exactly its length.
    fn args(args: BTreeMap<String, Value>) -> SerializedArgs {
        let args = Value::Object(args);
        let mut json = String::with_capacity(storage::json::size(&args) + 2);
        json.push('[');
        storage::json::write(&args, &mut json);
        json.push(']');
        SerializedArgs::new(json)
    }

    /// Subscribe to `path` with `args`, adding the query to the set unless an identical one is
    /// already there.
    pub fn subscribe(&mut self, path: UdfPath, args: BTreeMap<String, Value>) -> SubscriberId {
        let args = Self::args(args);
        let key = (path.canonical(), args.clone());
        if let Some(query) = self.queries.get_mut(&key) {
            query.subscribers += 1;
            query.issued += 1;
            let subscriber = SubscriberId(query.id, query.issued);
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
        self.keys.insert(id, key.clone());
        self.queries.insert(
            key,
            LocalQuery {
                id,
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
            .keys
            .get(&subscriber.0)
            .and_then(|key| self.queries.get(key))
            .is_some_and(|query| query.subscribers == 1);
        if alone && self.results.subscribers.contains(&subscriber) {
            self.results.settle(subscriber.0);
        }
    }

    /// Drop a subscriber that holds a result, handing the result over: moved out with the
    /// query's last subscriber, copied while another still reads it. Nothing changes while the
    /// subscriber holds none.
    pub fn take(&mut self, subscriber: SubscriberId) -> Option<FunctionResult> {
        let result = self.results.get(&subscriber)?;
        let query = self.queries.get(self.keys.get(&subscriber.0)?)?;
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
        let query = self.queries.get_mut(self.keys.get(&id)?)?;
        if query.subscribers > 1 {
            query.subscribers -= 1;
            return None;
        }
        if let Some(key) = self.keys.remove(&id) {
            self.queries.remove(&key);
        }
        let removed = self.results.remove(id);
        self.modify(QuerySetModification::Remove { query_id: id });
        removed
    }

    fn modify(&mut self, modification: QuerySetModification) {
        let base_version = self.query_set_version;
        self.query_set_version += 1;
        self.outgoing.push_back(ClientMessage::ModifyQuerySet {
            base_version,
            new_version: self.query_set_version,
            modifications: vec![modification],
        });
    }

    /// Queue a mutation, handing back the request id its response will carry.
    pub fn mutation_with_request_id(
        &mut self,
        path: UdfPath,
        args: BTreeMap<String, Value>,
    ) -> (SessionRequestSeqNumber, oneshot::Receiver<FunctionResult>) {
        let request_id = self.next_request_id;
        self.next_request_id += 1;
        let message = ClientMessage::Mutation {
            request_id,
            udf_path: path,
            args: Self::args(args),
        };
        let (result, receiver) = oneshot::channel();
        self.outgoing.push_back(message.clone());
        self.mutations
            .insert(request_id, Pending { message, result });
        (request_id, receiver)
    }

    /// Queue `token` as the session's identity from the next identity version.
    pub fn authenticate(&mut self, token: AuthenticationToken) {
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
        self.identity_version = 0;
        if let Some(token) = token.filter(|token| *token != AuthenticationToken::None) {
            self.authenticate(token);
        }
        let modifications = self
            .queries
            .values()
            .map(|query| {
                QuerySetModification::Add(Query {
                    query_id: query.id,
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
        self.outgoing.extend(
            self.mutations
                .values()
                .map(|pending| pending.message.clone()),
        );
    }

    pub fn pop_next_message(&mut self) -> Option<ClientMessage> {
        self.outgoing.pop_front()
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

    /// Apply one server message. An `Err` carries why the connection must be restarted.
    pub fn receive_message(&mut self, message: ServerMessage) -> Result<(), String> {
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
                for modification in modifications {
                    self.apply(modification);
                }
                self.version = end_version;
            }
            ServerMessage::MutationResponse {
                request_id,
                result,
                ts,
                ..
            } => {
                if let Some(ts) = ts {
                    self.observe(ts);
                }
                let Some(pending) = self.mutations.remove(&request_id) else {
                    return Err("Invalid request id from server".to_owned());
                };
                pending.result.send(result).ok();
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
        Ok(())
    }

    /// A result reaches its subscribers only while the query is still in the local set; one the
    /// deployment computed before learning of an unsubscribe is dropped.
    fn apply(&mut self, modification: StateModification) {
        let (query_id, result) = match modification {
            StateModification::QueryUpdated {
                query_id, value, ..
            } => (query_id, FunctionResult::Value(value)),
            StateModification::QueryFailed {
                query_id,
                error_message,
                error_data,
                ..
            } => (
                query_id,
                match error_data {
                    Some(data) => FunctionResult::ConvexError(ConvexError {
                        message: error_message,
                        data,
                    }),
                    None => FunctionResult::ErrorMessage(error_message),
                },
            ),
            StateModification::QueryRemoved { .. } => return,
        };
        if self.keys.contains_key(&query_id) {
            self.results.write(query_id, result);
        }
    }

    #[must_use]
    pub const fn latest_results(&self) -> &QueryResults {
        &self.results
    }
}
