use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    future,
    sync::{Arc, Mutex},
    time::Duration,
};

use convex_sync_types::{
    ClientMessage, LogLinesMessage, QuerySetModification, ServerMessage, StateModification,
    StateVersion,
};
use futures_util::{future::BoxFuture, FutureExt};
use tokio::sync::{mpsc, oneshot, Notify};

use super::{
    dispatch::{InflightPush, ReplayLane},
    history::{
        append_causal_effects, append_checkpoint_chunks, apply_merge_history_page, MergeFetch,
        MergePlan,
    },
    session::{function_result_error, parse_identity_response},
    subscription::{
        ActiveRemoteWrite, PendingRemoteWrite, PullSubscription, RemoteWrite, WriteQueue,
    },
    verdict::{rejected_target_should_retain, rejected_write_targets, AuthoritativeLocalAddress},
    RemoteCommand, RemoteDriver, RemoteExit, RemoteScope, RemoteSubscription, WriteAdmission,
};
use crate::push::{PushEnvelope, PushOutcome};
use crate::{
    config::{RemoteConfig, RemoteFunction},
    pull,
    store::{NativeStore, SystemClock},
    transport::{
        ConnectRequest, HostIngress, HostIngressReceiver, RemoteTransport, TransportEvent,
    },
    RemoteError, RemotePending, RemoteResult, RemoteTick,
};
use convex::{base_client::FunctionResult, ConvexError, Value};

fn active_write(
    future: crate::RemoteStoreFuture<storage::RemotePageWriteResult>,
    pending: PendingRemoteWrite,
) -> ActiveRemoteWrite {
    ActiveRemoteWrite {
        future,
        pull_changes: pending.pull_changes,
        result: pending.result,
        subscription: pending.subscription,
    }
}

type TraceDriver = RemoteDriver;

impl RemoteDriver {
    fn db(&self) -> std::sync::Arc<storage::EmbeddedStore> {
        self.session
            .store
            .embedded()
            .expect("driver tests run over the in-process store")
    }

    fn settle(&mut self) -> RemoteResult<RemoteTick> {
        self.pushes.settle(&mut self.session)
    }

    async fn dispatch(&mut self) -> RemoteResult<RemoteTick> {
        self.pushes.dispatch(&mut self.session).await
    }

    async fn receive_once(&mut self, timeout: Duration) -> RemoteResult<RemoteTick> {
        self.session.receive_once(&mut self.pushes, timeout).await
    }

    fn base(&mut self) -> &mut convex::base_client::BaseConvexClient {
        &mut self.session.base
    }

    async fn enqueue_result(
        &mut self,
        result: convex::base_client::FunctionResult,
        subscription: &str,
    ) -> RemoteResult<RemoteTick> {
        self.subscriptions
            .enqueue_result(&mut self.session, &mut self.pushes, result, subscription)
            .await
    }
}

fn plan(driver: &RemoteDriver, merge: &pull::PullMerge) -> RemoteResult<MergePlan> {
    let store = driver.db();
    let local = store
        .id()
        .local()
        .read(&merge.table, &merge.id)
        .unwrap()
        .and_then(|local_id| {
            store
                .merge()
                .manifest()
                .read(&storage::FieldAt::new(
                    &merge.table,
                    &local_id,
                    &merge.field,
                ))
                .unwrap()
        });
    super::history::plan(merge, local.as_ref())
}

fn test_driver(
    store: Arc<storage::EmbeddedStore>,
    transport: impl RemoteTransport + Send + 'static,
) -> RemoteDriver {
    RemoteDriver::open(
        RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
        NativeStore::new(store),
        transport,
        SystemClock::default(),
        crate::upload::HttpRemoteUploader::new(Duration::from_secs(30)),
    )
}

#[test]
fn identity_response_preserves_authenticated_provenance_and_refuses_invalid_snapshots() {
    let corpus: serde_json::Value = serde_json::from_slice(include_bytes!(
        "../../../../protocol/merge/identity/vectors.json"
    ))
    .unwrap();
    let baseline = corpus["identityKeys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "baseline")
        .unwrap();
    let snapshot = serde_json::json!({"tokenIdentifier": baseline["tokenIdentifier"], "subject": "alpha", "issuer": "https://issuer.example"});
    let accepted = parse_identity_response(&serde_json::json!({"identity": snapshot, "identityKey": "existing-namespace", "contractId": storage::CURRENT_WIRE_CONTRACT_ID}), &[storage::CURRENT_WIRE_CONTRACT_ID]).unwrap();
    assert_eq!(accepted.identity_key, "existing-namespace");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(accepted.identity_json.as_deref().unwrap())
            .unwrap(),
        snapshot
    );
    for identity in [
        serde_json::json!({"identityKey": baseline["rawHex"]}),
        serde_json::json!({"tokenIdentifier": 1}),
        serde_json::json!({"tokenIdentifier": "x".repeat(1025)}),
        serde_json::json!([]),
    ] {
        assert!(parse_identity_response(&serde_json::json!({"identity": identity, "identityKey": "existing-namespace", "contractId": storage::CURRENT_WIRE_CONTRACT_ID}), &[storage::CURRENT_WIRE_CONTRACT_ID]).is_err());
    }
}

#[test]
fn identity_response_accepts_only_the_current_contract() {
    let authenticated = parse_identity_response(
        &serde_json::json!({
            "identity": null,
            "identityKey": "deadbeef",
            "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        }),
        &[storage::CURRENT_WIRE_CONTRACT_ID],
    )
    .unwrap();
    assert_eq!(authenticated.identity_key, "deadbeef");
    assert_eq!(authenticated.identity_json, None);

    let unauthenticated = parse_identity_response(
        &serde_json::json!({
            "identity": null,
            "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        }),
        &[storage::CURRENT_WIRE_CONTRACT_ID],
    )
    .unwrap();
    assert_eq!(
        unauthenticated.identity_key,
        crate::config::EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY
    );
    assert_eq!(unauthenticated.identity_json, None);

    for response in [
        serde_json::json!({
            "identity": null,
            "identityKey": "deadbeef",
        }),
        serde_json::json!({
            "identity": null,
            "identityKey": "deadbeef",
            "contractId": "sha256:unknown-contract",
        }),
    ] {
        assert!(matches!(
            parse_identity_response(&response, &[storage::CURRENT_WIRE_CONTRACT_ID]),
            Err(RemoteError::DeploymentMismatch(_))
        ));
    }
}

#[test]
fn authoritative_settlement_recovers_the_durable_local_address_from_the_prepared_envelope() {
    let store = test_store("remote-authoritative-structural-address.db");
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let driver = test_driver(store, TraceTransport { trace });
    let mut queued = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    queued.after_images.push(crate::push::RevisionCandidate {
        table: "issues".to_owned(),
        row_id: "issues|11111111111111111111111111111111".to_owned(),
        content: crate::push::RevisionContent::Value(serde_json::json!({ "title": "updated" })),
    });
    let mut prepared = queued.clone();
    prepared.after_images[0].row_id = "j575pnjjhzf95ze91djp5v26b188xreb".to_owned();
    let response = crate::push::PushResponse {
        mutation_id: "edit".to_owned(),
        verdict: crate::push::PushVerdict::Applied,
        reason: None,
        inserts: vec![],
        schedules: vec![],
        uploads: vec![],
        revisions: vec![],
        merge: vec![],
        authoritative: vec![],
    };

    assert_eq!(
        super::verdict::local_id_for_authoritative(
            &driver.db(),
            &queued,
            &prepared,
            &response,
            "issues",
            "j575pnjjhzf95ze91djp5v26b188xreb",
        )
        .unwrap(),
        AuthoritativeLocalAddress::Matched("issues|11111111111111111111111111111111".to_owned())
    );

    prepared.after_images.clear();
    assert_eq!(
        super::verdict::local_id_for_authoritative(
            &driver.db(),
            &queued,
            &prepared,
            &response,
            "issues",
            "j575pnjjhzf95ze91djp5v26b188xreb",
        )
        .unwrap(),
        AuthoritativeLocalAddress::SoleDurable(
            "issues|11111111111111111111111111111111".to_owned()
        )
    );

    queued.after_images.clear();
    assert_eq!(
        super::verdict::local_id_for_authoritative(
            &driver.db(),
            &queued,
            &prepared,
            &response,
            "issues",
            "j575pnjjhzf95ze91djp5v26b188xreb",
        )
        .unwrap(),
        AuthoritativeLocalAddress::AdoptHosted
    );
}

#[test]
fn authoritative_settlement_rejects_one_durable_address_for_two_hosted_rows() {
    let store = test_store("remote-authoritative-ambiguous-address.db");
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let driver = test_driver(store, TraceTransport { trace });
    let mut queued = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    queued.after_images.push(crate::push::RevisionCandidate {
        table: "issues".to_owned(),
        row_id: "issues|11111111111111111111111111111111".to_owned(),
        content: crate::push::RevisionContent::Value(serde_json::json!({ "title": "updated" })),
    });
    let mut prepared = queued.clone();
    prepared.after_images.clear();
    let response = crate::push::PushResponse {
        mutation_id: "edit".to_owned(),
        verdict: crate::push::PushVerdict::Applied,
        reason: None,
        inserts: vec![],
        schedules: vec![],
        uploads: vec![],
        revisions: vec![],
        merge: vec![],
        authoritative: [
            ("j575pnjjhzf95ze91djp5v26b188xreb", "one"),
            ("k175pnjjhzf95ze91djp5v26b188xreb", "two"),
        ]
        .into_iter()
        .map(|(row_id, title)| crate::push::AuthoritativeChange::Put {
            table: "issues".to_owned(),
            row_id: row_id.to_owned(),
            fields: serde_json::json!({ "title": title }),
            plain_hash: format!("plain:{title}"),
        })
        .collect(),
    };

    let error = super::verdict::authoritative_projections(
        &driver.db(),
        &queued,
        &prepared,
        &response,
        1,
        None,
    )
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("ambiguous durable local address"));
}

struct WaitingTransport {
    waited: Arc<Notify>,
}

#[derive(Default)]
struct TransportTrace {
    auto_respond_to_mutations: bool,
    connect_failures: usize,
    connects: usize,
    events: VecDeque<TransportEvent>,
    mutation_settlements: VecDeque<FunctionResult>,
    query_results: VecDeque<Value>,
    sent: Vec<ClientMessage>,
    state_version: Option<StateVersion>,
    /// Host waits this transport has issued. A wait is issued when `receive_wait` builds its
    /// future, so a caller that drops the future without reading it loses the event.
    waits_issued: usize,
}

struct TraceTransport {
    trace: Arc<Mutex<TransportTrace>>,
}

impl RemoteTransport for TraceTransport {
    fn connect(&mut self, _request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        let mut trace = self
            .trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        trace.connects += 1;
        if trace.connect_failures > 0 {
            trace.connect_failures -= 1;
            return future::ready(Err(RemoteError::Transport(
                "injected connect failure".to_owned(),
            )))
            .boxed();
        }
        future::ready(Ok(())).boxed()
    }

    fn send(&mut self, message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        let mut trace = self
            .trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let request_id = match &message {
            ClientMessage::Mutation { request_id, .. } if trace.auto_respond_to_mutations => {
                Some(*request_id)
            }
            _ => None,
        };
        let query_set = match &message {
            ClientMessage::ModifyQuerySet {
                base_version,
                modifications,
                new_version,
            } => Some((
                *base_version,
                *new_version,
                modifications
                    .iter()
                    .filter_map(|modification| match modification {
                        QuerySetModification::Add(query) => Some(query.query_id),
                        QuerySetModification::Remove { .. } => None,
                    })
                    .collect::<Vec<_>>(),
            )),
            _ => None,
        };
        trace.sent.push(message);
        if let Some(request_id) = request_id {
            let settlement = trace
                .mutation_settlements
                .pop_front()
                .unwrap_or(FunctionResult::Value(Value::Null));
            let start = trace.state_version.unwrap_or_else(StateVersion::initial);
            let (events, end) = covering_mutation_events_after(start, request_id, settlement);
            trace.state_version = Some(end);
            trace.events.extend(events);
        }
        if let Some((base_version, new_version, query_ids)) =
            query_set.filter(|_| trace.state_version.is_some() || !trace.query_results.is_empty())
        {
            let start = trace.state_version.unwrap_or_else(StateVersion::initial);
            debug_assert_eq!(start.query_set, base_version);
            let end = StateVersion {
                query_set: new_version,
                ts: start.ts.succ().expect("test timestamp should advance"),
                ..start
            };
            let modifications = query_ids
                .into_iter()
                .filter_map(|query_id| {
                    trace
                        .query_results
                        .pop_front()
                        .map(|result| StateModification::QueryUpdated {
                            query_id,
                            value: result,
                            log_lines: LogLinesMessage(Vec::new()),
                            journal: None,
                        })
                })
                .collect();
            trace.state_version = Some(end);
            trace
                .events
                .push_back(TransportEvent::ServerMessage(ServerMessage::Transition {
                    start_version: start,
                    end_version: end,
                    modifications,
                    client_clock_skew: None,
                    server_ts: None,
                }));
        }
        future::ready(Ok(())).boxed()
    }

    fn receive(&mut self, _timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let event = self
            .trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .events
            .pop_front()
            .unwrap_or(TransportEvent::Timeout);
        future::ready(Ok(event)).boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let event = {
            let mut trace = self
                .trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            trace.waits_issued += 1;
            trace.events.pop_front()
        };
        match event {
            Some(event) => future::ready(Ok(event)).boxed(),
            None => future::pending().boxed(),
        }
    }

    /// Wakes immediately rather than after `delay`. An arm is advisory, and the actor arms
    /// before it waits, so the wake is already queued by the time it looks.
    fn arm_wake(&mut self, _delay: Duration) {
        self.trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .events
            .push_back(TransportEvent::Wake);
    }

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Ok(())).boxed()
    }
}

/// The wasm transport's arrangement as a driver-level double: the host offers frames into a
/// Rust-owned channel, and `receive_wait` is exactly that channel's cancel-safe read.
struct IngressTransport {
    signals: HostIngressReceiver,
}

impl RemoteTransport for IngressTransport {
    fn connect(&mut self, _request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        self.signals.reset();
        future::ready(Ok(())).boxed()
    }

    fn send(&mut self, _message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Ok(())).boxed()
    }

    fn receive(&mut self, _timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let event = self
            .signals
            .try_next_event()
            .unwrap_or(Ok(TransportEvent::Timeout));
        future::ready(event).boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        async move { self.signals.next_event().await }.boxed()
    }

    fn arm_wake(&mut self, _delay: Duration) {}

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Ok(())).boxed()
    }
}

fn test_store(name: &str) -> Arc<storage::EmbeddedStore> {
    let path = storage::testkit::Scratch::path(name);
    let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    store.setup(&storage::testkit::schema()).unwrap();
    store
}

fn empty_pull_result() -> storage::RemotePageWriteResult {
    storage::RemotePageWriteResult {
        projection: storage::AuthoritativeApplyResult {
            committed: Vec::new(),
            reroots: Vec::new(),
        },
        projection_deleted: 0,
        merge: Vec::new(),
        result_changed: None,
    }
}

fn replay_envelope_json(mutation_id: &str, commit_seq: i64) -> String {
    serde_json::json!({
        "mutationId": mutation_id,
        "commitSeq": commit_seq,
        "clientRuntime": {
            "schemaHash": "local",
            "moduleGraphHash": "local",
            "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        },
        "functionName": "documents:write",
        "args": {},
        "resultHash": "result",
        "idPaths": [],
        "mutationTime": 1,
        "randomSeed": "seed",
        "localInserts": [],
        "localSchedules": [],
        "inserts": [],
        "reads": [],
        "schedules": [],
        "uploads": [],
        "afterImages": [],
        "merge": [],
        "revisionCheckpoints": [],
    })
    .to_string()
}

fn empty_remote_write(subscription: &str) -> RemoteWrite {
    let page = storage::RemotePageWrite {
        subscription: subscription.to_owned(),
        members: Vec::new(),
        projections: Vec::new(),
        merge: Vec::new(),
        blobs: Vec::new(),
        cursor: None,
        received_time: 0,
        result: None,
    };
    let receipt = WriteQueue::receipt(&page).unwrap();
    RemoteWrite::Page(page, receipt)
}

fn covering_mutation_events(
    request_id: convex_sync_types::SessionRequestSeqNumber,
    result: FunctionResult,
) -> [TransportEvent; 2] {
    covering_mutation_events_after(StateVersion::initial(), request_id, result).0
}

fn covering_mutation_events_after(
    start: StateVersion,
    request_id: convex_sync_types::SessionRequestSeqNumber,
    result: FunctionResult,
) -> ([TransportEvent; 2], StateVersion) {
    let end = StateVersion {
        ts: start.ts.succ().expect("test timestamp should advance"),
        ..start
    };
    (
        [
            TransportEvent::ServerMessage(ServerMessage::MutationResponse {
                request_id,
                result: result.into(),
                ts: Some(end.ts),
                log_lines: LogLinesMessage(Vec::new()),
            }),
            TransportEvent::ServerMessage(ServerMessage::Transition {
                start_version: start,
                end_version: end,
                modifications: Vec::new(),
                client_clock_skew: None,
                server_ts: None,
            }),
        ],
        end,
    )
}

fn applied_push_result(mutation_id: &str) -> FunctionResult {
    FunctionResult::Value(Value::Object(BTreeMap::from([
        (
            "mutationId".to_owned(),
            Value::String(mutation_id.to_owned()),
        ),
        ("outcome".to_owned(), Value::String("applied".to_owned())),
        ("result".to_owned(), Value::Null),
        ("inserts".to_owned(), Value::Array(Vec::new())),
        ("schedules".to_owned(), Value::Array(Vec::new())),
        ("uploads".to_owned(), Value::Array(Vec::new())),
        ("revisions".to_owned(), Value::Array(Vec::new())),
        ("merge".to_owned(), Value::Array(Vec::new())),
        ("authoritative".to_owned(), Value::Array(Vec::new())),
    ])))
}

fn merge_envelope_json(mutation_id: &str, commit_seq: i64, _base_seq: i64) -> String {
    let payload = Vec::new();
    serde_json::json!({
        "mutationId": mutation_id,
        "commitSeq": commit_seq,
        "clientRuntime": {
            "schemaHash": "local",
            "moduleGraphHash": "local",
            "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        },
        "functionName": "documents:write",
        "args": {},
        "resultHash": "result",
        "idPaths": [],
        "mutationTime": 1,
        "randomSeed": "seed",
        "localInserts": [],
        "localSchedules": [],
        "inserts": [],
        "reads": [],
        "schedules": [],
        "uploads": [],
        "afterImages": [],
        "merge": [{
            "effectId": format!("{mutation_id}:effect"),
            "table": "documents",
            "rowId": "documents|row",
            "field": "body",
            "kind": "text",
            "payload": serde_json::Value::from(Value::Bytes(payload.clone())),
            "hash": crate::codec::sha256_hex(&payload),
            "actorId": "00000000000000000000000000000001",
            "intent": { "op": "splice", "index": 0, "delete": 0, "insert": "" },
        }],
        "revisionCheckpoints": [],
    })
    .to_string()
}

fn rebase_push_result(mutation_id: &str) -> FunctionResult {
    FunctionResult::Value(Value::Object(BTreeMap::from([
        (
            "mutationId".to_owned(),
            Value::String(mutation_id.to_owned()),
        ),
        ("outcome".to_owned(), Value::String("rebase".to_owned())),
        ("error".to_owned(), settlement_error("EMBEDDED_REBASE")),
        ("inserts".to_owned(), Value::Array(Vec::new())),
        ("schedules".to_owned(), Value::Array(Vec::new())),
        ("uploads".to_owned(), Value::Array(Vec::new())),
        ("revisions".to_owned(), Value::Array(Vec::new())),
        ("merge".to_owned(), Value::Array(Vec::new())),
        ("authoritative".to_owned(), Value::Array(Vec::new())),
    ])))
}

fn conflict_push_result(mutation_id: &str) -> FunctionResult {
    FunctionResult::Value(Value::Object(BTreeMap::from([
        (
            "mutationId".to_owned(),
            Value::String(mutation_id.to_owned()),
        ),
        ("outcome".to_owned(), Value::String("conflict".to_owned())),
        ("error".to_owned(), settlement_error("EMBEDDED_CONFLICT")),
        ("inserts".to_owned(), Value::Array(Vec::new())),
        ("schedules".to_owned(), Value::Array(Vec::new())),
        ("uploads".to_owned(), Value::Array(Vec::new())),
        ("revisions".to_owned(), Value::Array(Vec::new())),
        ("merge".to_owned(), Value::Array(Vec::new())),
        ("authoritative".to_owned(), Value::Array(Vec::new())),
    ])))
}

fn rejected_push_result(mutation_id: &str, code: &str) -> FunctionResult {
    FunctionResult::Value(Value::Object(BTreeMap::from([
        (
            "mutationId".to_owned(),
            Value::String(mutation_id.to_owned()),
        ),
        ("outcome".to_owned(), Value::String("rejected".to_owned())),
        ("error".to_owned(), settlement_error(code)),
        ("inserts".to_owned(), Value::Array(Vec::new())),
        ("schedules".to_owned(), Value::Array(Vec::new())),
        ("uploads".to_owned(), Value::Array(Vec::new())),
        ("revisions".to_owned(), Value::Array(Vec::new())),
        ("merge".to_owned(), Value::Array(Vec::new())),
        ("authoritative".to_owned(), Value::Array(Vec::new())),
    ])))
}

fn settlement_error(code: &str) -> Value {
    Value::Object(BTreeMap::from([(
        "code".to_owned(),
        Value::String(code.to_owned()),
    )]))
}

fn mutation_reuse_result(outcome: &str) -> FunctionResult {
    FunctionResult::ConvexError(ConvexError {
        message: "Mutation ID was reused with a different replay fingerprint.".to_owned(),
        data: Value::Object(BTreeMap::from([
            (
                "code".to_owned(),
                Value::String("EMBEDDED_MUTATION_ID_REUSE".to_owned()),
            ),
            ("priorOutcome".to_owned(), Value::String(outcome.to_owned())),
        ])),
    })
}

async fn wait_for_actor_trace(
    trace: &Arc<Mutex<Vec<&'static str>>>,
    expected: &[&'static str],
    message: &'static str,
) {
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_slice()
                == expected
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect(message);
}

impl RemoteTransport for WaitingTransport {
    fn connect(&mut self, _request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        async { Ok(()) }.boxed()
    }

    fn send(
        &mut self,
        _message: convex_sync_types::ClientMessage,
    ) -> BoxFuture<'_, RemoteResult<()>> {
        async { Ok(()) }.boxed()
    }

    fn receive(&mut self, _timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        async { Ok(TransportEvent::Timeout) }.boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let waited = Arc::clone(&self.waited);
        async move {
            waited.notify_one();
            future::pending().await
        }
        .boxed()
    }

    fn arm_wake(&mut self, _delay: Duration) {}

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        async { Ok(()) }.boxed()
    }
}

#[test]
fn protocol_mismatch_application_error_has_a_terminal_category() {
    let result = FunctionResult::ConvexError(ConvexError {
        message: "Embedded protocol 5 is not supported.".to_owned(),
        data: Value::Object(BTreeMap::from([(
            "code".to_owned(),
            Value::String("EMBEDDED_PROTOCOL_MISMATCH".to_owned()),
        )])),
    });

    assert!(matches!(
        function_result_error("embedded:pull", &result),
        RemoteError::DeploymentMismatch(message)
            if message.contains("Embedded protocol 5 is not supported")
    ));
}

#[test]
fn a_plain_application_error_is_never_retirement() {
    assert!(matches!(
        function_result_error(
            "embedded:push",
            &FunctionResult::ErrorMessage(
                "Embedded remote client has been permanently retired.".to_owned(),
            ),
        ),
        RemoteError::Protocol(_)
    ));
    assert!(matches!(
        function_result_error(
            "embedded:push",
            &FunctionResult::ErrorMessage("some other failure".to_owned()),
        ),
        RemoteError::Protocol(_)
    ));
}

#[test]
fn rejected_targets_include_merge_only_rows_and_deduplicate_mixed_rows() {
    let mut envelope = crate::push::PushEnvelope {
        mutation_id: "mutation".to_owned(),
        replay_id: "mutation".to_owned(),
        logical_fingerprint: "logical".to_owned(),
        commit_seq: 1,
        runtime: crate::push::RuntimeWireIdentity {
            schema_hash: "schema".to_owned(),
            module_graph_hash: "modules".to_owned(),
            contract_id: "sha256:unknown-contract".to_owned(),
        },
        function: "documents:write".to_owned(),
        args: serde_json::Value::Null,
        result_hash: "result".to_owned(),
        id_paths: Vec::new(),
        mutation_time_hlc: 1.0,
        rng_seed: "seed".to_owned(),
        id_allocations: Vec::new(),
        local_schedule_ids: Vec::new(),
        inserts: Vec::new(),
        read_set: Vec::new(),
        schedules: Vec::new(),
        uploads: Vec::new(),
        after_images: Vec::new(),
        merge: Vec::new(),
        revision_checkpoints: Vec::new(),
    };
    envelope.after_images.push(crate::push::RevisionCandidate {
        table: "documents".to_owned(),
        row_id: "documents|mixed".to_owned(),
        content: crate::push::RevisionContent::Value(serde_json::json!({ "title": "mixed" })),
    });
    envelope.after_images.push(crate::push::RevisionCandidate {
        table: "documents".to_owned(),
        row_id: "documents|plain".to_owned(),
        content: crate::push::RevisionContent::Value(serde_json::json!({ "title": "plain" })),
    });
    envelope.merge.extend([
        crate::push::MergeEffect {
            effect_id: "effect-mixed".to_owned(),
            actor_id: "00000000000000000000000000000001".to_owned(),
            table: "documents".to_owned(),
            row_id: "documents|mixed".to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            payload: vec![1],
            hash: String::new(),
            intent: serde_json::json!({}),
        },
        crate::push::MergeEffect {
            effect_id: "effect-merge".to_owned(),
            actor_id: "00000000000000000000000000000001".to_owned(),
            table: "documents".to_owned(),
            row_id: "documents|merge".to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            payload: vec![2],
            hash: String::new(),
            intent: serde_json::json!({}),
        },
    ]);

    assert_eq!(
        rejected_write_targets(&envelope),
        BTreeSet::from([
            ("documents", "documents|merge"),
            ("documents", "documents|mixed"),
            ("documents", "documents|plain"),
        ]),
    );
    let plain = ("documents", "documents|plain");
    let merge = ("documents", "documents|merge");
    let none = BTreeMap::new();
    let revised = BTreeMap::from([(
        (plain.0.to_owned(), plain.1.to_owned()),
        "rev:plain".to_owned(),
    )]);
    assert!(!rejected_target_should_retain(
        &envelope, &none, plain, false
    ));
    assert!(rejected_target_should_retain(
        &envelope, &none, merge, false
    ));
    assert!(rejected_target_should_retain(
        &envelope, &revised, plain, false
    ));
    assert!(rejected_target_should_retain(&envelope, &none, plain, true));
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one linear scenario reads best unsplit"
)]
async fn authored_watch_change_adds_before_remove_and_rebase_retains_subscription() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let mut driver = test_driver(test_store("remote-subscription-order.db"), transport);
    driver.session.connected = true;

    let old = RemoteSubscription {
        pull_fn: "issues:old".to_owned(),
        pull_args: serde_json::json!({}),
        result_cache_key: String::new(),
        cursor: None,
    };
    let old_key = super::remote_subscription_key(&old).unwrap();
    let old_args = crate::pull::args(&driver.session.config.runtime, &old.pull_args)
        .expect("old pull args should encode");
    let old_id = driver.base().subscribe(
        crate::protocol::pull_function().unwrap().into_udf_path(),
        old_args,
    );
    driver.subscriptions.active.push(PullSubscription {
        last_result: None,
        last_failed_result: None,
        key: old_key,
        subscriber_id: old_id,
        cursor: None,
    });
    driver.subscriptions.scope = RemoteScope {
        subscriptions: vec![old],
    };
    driver.session.flush_outbound().await.unwrap();
    trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .clear();

    let new = RemoteSubscription {
        pull_fn: "issues:new".to_owned(),
        pull_args: serde_json::json!({}),
        result_cache_key: String::new(),
        cursor: None,
    };
    let new_key = super::remote_subscription_key(&new).unwrap();
    driver
        .scope_write(RemoteScope {
            subscriptions: vec![new.clone()],
        })
        .unwrap();
    let (added, _) = driver
        .subscriptions
        .subscribe_missing(&mut driver.session, &mut driver.pushes)
        .await
        .unwrap();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].0, new_key);
    driver
        .subscriptions
        .remove_retired(&mut driver.session)
        .unwrap();
    driver
        .subscriptions
        .start_next_write(&driver.session, &driver.pushes, WriteAdmission::Next);
    driver.session.flush_outbound().await.unwrap();

    let retiring = driver
        .subscriptions
        .writes
        .active
        .as_ref()
        .expect("the retired subscription's delete is the active write");
    assert!(retiring.result.is_none());

    let operations = trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .iter()
        .flat_map(|message| match message {
            ClientMessage::ModifyQuerySet { modifications, .. } => modifications
                .iter()
                .map(|modification| match modification {
                    QuerySetModification::Add(_) => "add",
                    QuerySetModification::Remove { .. } => "remove",
                })
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect::<Vec<_>>();
    assert_eq!(operations, vec!["add", "remove"]);

    driver
        .drive_remote_write(WriteAdmission::Next)
        .await
        .unwrap();

    trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .clear();
    let retained = driver.subscriptions.active[0].subscriber_id;
    driver.pushes.replay = driver.pushes.replay.wait_for_remote_write();
    driver.session.flush_outbound().await.unwrap();
    assert_eq!(driver.subscriptions.active[0].subscriber_id, retained);
    assert!(trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .is_empty());
}

#[tokio::test]
async fn reconnect_resends_each_query_and_mutation_once() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let mut driver = test_driver(test_store("remote-reconnect.db"), transport);
    driver.session.connected = true;
    let path = "issues:read".parse().unwrap();
    let subscriber_id = driver.base().subscribe(path, BTreeMap::new());
    driver.subscriptions.active.push(PullSubscription {
        last_result: None,
        last_failed_result: None,
        key: "issues".to_owned(),
        subscriber_id,
        cursor: None,
    });
    let path = "issues:write".parse().unwrap();
    let _mutation = driver.base().mutation(path, BTreeMap::new());
    driver.session.flush_outbound().await.unwrap();
    {
        let mut trace = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        trace.sent.clear();
        trace.connects = 0;
    }

    assert!(driver
        .session
        .reconnect("test reconnect".to_owned())
        .await
        .unwrap());
    driver.session.flush_outbound().await.unwrap();
    let trace = trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(driver.subscriptions.active[0].subscriber_id, subscriber_id);
    assert_eq!(trace.connects, 1);
    assert_eq!(
        trace
            .sent
            .iter()
            .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
            .count(),
        1
    );
    assert_eq!(
        trace
            .sent
            .iter()
            .flat_map(|message| match message {
                ClientMessage::ModifyQuerySet { modifications, .. } => modifications.iter(),
                _ => [].iter(),
            })
            .filter(|modification| matches!(modification, QuerySetModification::Add(_)))
            .count(),
        1
    );
}

#[tokio::test]
async fn reconnect_auth_gate_blocks_resend_until_token_refresh_succeeds() {
    use std::sync::atomic::{AtomicBool, Ordering};

    use convex::{base_client::AuthTokenFetcher, AuthenticationToken};

    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let fetch_ok = Arc::new(AtomicBool::new(true));
    let fetch_ok_closure = Arc::clone(&fetch_ok);
    let fetcher: AuthTokenFetcher = Box::new(move |_force_refresh| {
        let ok = fetch_ok_closure.load(Ordering::SeqCst);
        async move {
            if ok {
                Ok(AuthenticationToken::User("jwt".to_owned()))
            } else {
                Err(anyhow::anyhow!("token fetch failed"))
            }
        }
        .boxed()
    });
    let mut driver = test_driver(
        test_store("remote-reconnect-auth.db"),
        TraceTransport {
            trace: Arc::clone(&trace),
        },
    );
    driver.session.config.auth = crate::config::RemoteAuth::Fetcher(Arc::new(fetcher));
    driver.session.connected = true;
    let path = "issues:read".parse().unwrap();
    let subscriber_id = driver.base().subscribe(path, BTreeMap::new());
    driver.subscriptions.active.push(PullSubscription {
        last_result: None,
        last_failed_result: None,
        key: "issues".to_owned(),
        subscriber_id,
        cursor: None,
    });
    let path = "issues:write".parse().unwrap();
    let _mutation = driver.base().mutation(path, BTreeMap::new());
    driver.session.flush_outbound().await.unwrap();

    let mutation_count = |trace: &TransportTrace| {
        trace
            .sent
            .iter()
            .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
            .count()
    };
    let query_add_count = |trace: &TransportTrace| {
        trace
            .sent
            .iter()
            .flat_map(|message| match message {
                ClientMessage::ModifyQuerySet { modifications, .. } => modifications.iter(),
                _ => [].iter(),
            })
            .filter(|modification| matches!(modification, QuerySetModification::Add(_)))
            .count()
    };

    {
        let mut trace = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        trace.sent.clear();
        trace.connects = 0;
    }
    fetch_ok.store(false, Ordering::SeqCst);
    assert!(!driver
        .session
        .reconnect("auth gate".to_owned())
        .await
        .unwrap());
    driver.session.flush_outbound().await.unwrap();
    assert!(!driver.session.connected);
    {
        let trace = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(trace.connects, 1);
        assert_eq!(mutation_count(&trace), 0);
        assert_eq!(query_add_count(&trace), 0);
    }

    {
        let mut trace = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        trace.sent.clear();
        trace.connects = 0;
    }
    fetch_ok.store(true, Ordering::SeqCst);
    assert!(driver
        .session
        .reconnect("auth gate".to_owned())
        .await
        .unwrap());
    driver.session.flush_outbound().await.unwrap();
    assert!(driver.session.connected);
    {
        let trace = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(trace.connects, 1);
        assert_eq!(mutation_count(&trace), 1);
        assert_eq!(query_add_count(&trace), 1);
    }
}

#[tokio::test]
async fn a_ready_pull_reports_no_scope_after_the_initial_page_write() {
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        query_results: VecDeque::from([Value::try_from(serde_json::json!({
            "members": [],
            "changes": [],
            "merge": [],
        }))
        .unwrap()]),
        state_version: Some(StateVersion::initial()),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let mut driver = test_driver(test_store("remote-browser-initial-pending.db"), transport);
    driver.session.connected = true;
    driver
        .scope_write(RemoteScope {
            subscriptions: vec![RemoteSubscription {
                pull_fn: "documents:read".to_owned(),
                pull_args: serde_json::json!({}),
                result_cache_key: String::new(),
                cursor: None,
            }],
        })
        .unwrap();

    let tick = driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();

    assert_eq!(tick.pull_snapshots, 1);
    assert_eq!(tick.pending, Some(RemotePending::default()));
}

/// An evicted hosted cursor boundary settles only its own subscription. Other subscriptions,
/// settlement writes, and the push lane continue in the same turn; the evicted cursor is not
/// scanned again.
#[tokio::test]
async fn a_vanished_cursor_boundary_settles_only_its_own_subscription() {
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        query_results: VecDeque::from([
            Value::try_from(serde_json::json!({
                "members": [],
                "changes": [],
                "merge": [],
            }))
            .unwrap(),
            Value::try_from(serde_json::json!({
                "found": false,
                "cursor": null,
                "isDone": true,
            }))
            .unwrap(),
        ]),
        state_version: Some(StateVersion::initial()),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let mut driver = test_driver(test_store("remote-vanished-cursor-boundary.db"), transport);
    driver.session.connected = true;
    let neighbour = RemoteSubscription {
        pull_fn: "documents:list".to_owned(),
        pull_args: serde_json::json!({}),
        result_cache_key: String::new(),
        cursor: None,
    };
    let evicted = RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({ "after": null }),
        result_cache_key: String::new(),
        cursor: Some(super::RemoteCursor {
            path: "/after".to_owned(),
            boundary: serde_json::json!("documents|deadbeef"),
        }),
    };
    let neighbour_key = super::remote_subscription_key(&neighbour).unwrap();
    let evicted_key = super::remote_subscription_key(&evicted).unwrap();
    driver
        .scope_write(RemoteScope {
            subscriptions: vec![neighbour, evicted],
        })
        .unwrap();

    let tick = driver
        .pull_ready_interruptible(false, || false)
        .await
        .expect("a dead boundary must not fail the turn every other lane shares");

    assert_eq!(
        tick.pull_snapshots, 1,
        "the neighbouring subscription still commits its page in the same turn",
    );
    assert_eq!(
        driver
            .subscriptions
            .active
            .iter()
            .map(|active| active.key.clone())
            .collect::<Vec<_>>(),
        vec![neighbour_key],
        "only the subscription whose boundary vanished is left unsubscribed",
    );
    assert_eq!(tick.pull_diagnostics, 1);
    let reported = tick.pull_error.expect("the dead boundary reports itself");
    assert!(
        reported.starts_with("EMBEDDED_REPLICATION: "),
        "a replication fault no narrower registered code names settles under the residual: {reported}",
    );
    assert!(
        reported.contains("hosted cursor boundary was not found"),
        "the reason travels in the message: {reported}",
    );
    assert_eq!(
        tick.pending.as_ref().map(|pending| pending.scope),
        Some(1),
        "the unresolved subscription stays owed, and only it",
    );
    assert!(driver
        .subscriptions
        .cursor_boundary_missing
        .contains(&evicted_key));
    let scanned = pull_queries_issued(&trace);

    let second = driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();

    assert_eq!(
        second.pull_diagnostics, 0,
        "a boundary that is gone is reported once, not on every tick",
    );
    assert_eq!(second.pull_error, None);
    assert_eq!(
        pull_queries_issued(&trace),
        scanned,
        "a held boundary puts no further scan page on the wire",
    );
}

/// `local_progress` is the only thing standing between a resident actor's ingress-driven turn and
/// the upload lane's round trip. `false` must skip [`RemoteDriver::drain_uploads`] outright — not
/// merely find nothing to do — so the branch is pinned against an upload the lane cannot possibly
/// complete: entering it is observable, skipping it is silent.
#[tokio::test]
async fn a_ready_pull_enters_the_upload_lane_only_on_local_progress() {
    let store = test_store("remote-ready-pull-upload-lane.db");
    store
        .upload()
        .write(&storage::PendingUpload {
            local_storage_id: "_storage|11111111111111111111111111111111".to_owned(),
            sha256: "0".repeat(64),
            size: 4,
            content_type: None,
            lease: storage::UploadLease::Pending,
            created_time: 0,
            updated_time: 0,
        })
        .unwrap();
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        state_version: Some(StateVersion::initial()),
        ..TransportTrace::default()
    }));
    let mut driver = test_driver(Arc::clone(&store), TraceTransport { trace });
    driver.session.connected = true;

    let skipped = driver
        .pull_ready_interruptible(false, || false)
        .await
        .expect("no local progress means the upload lane is never entered");
    assert_eq!(
        skipped.pending.as_ref().map(|pending| pending.uploads),
        Some(1),
        "the queued upload is still owed, untouched",
    );

    let error = driver
        .pull_ready_interruptible(true, || false)
        .await
        .expect_err("local progress enters the lane, which reaches this upload's missing bytes");
    assert!(
        error.to_string().contains("missing local blob bytes"),
        "the lane got as far as reading the blob: {error}",
    );
}

#[tokio::test]
async fn a_resident_actor_serves_commands_through_its_handle_until_it_is_closed() {
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        query_results: VecDeque::from([Value::try_from(serde_json::json!({
            "members": [],
            "changes": [],
            "merge": [],
        }))
        .unwrap()]),
        state_version: Some(StateVersion::initial()),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let mut driver = test_driver(test_store("remote-resident-handle.db"), transport);
    driver.session.connected = true;
    let handle = driver.handle();
    let actor = tokio::spawn(driver.run(|_| {}));

    handle
        .queue_scope_write(RemoteScope {
            subscriptions: vec![RemoteSubscription {
                pull_fn: "documents:read".to_owned(),
                pull_args: serde_json::json!({}),
                result_cache_key: String::new(),
                cursor: None,
            }],
        })
        .unwrap();
    let tick = handle.pull_ready(false).await.unwrap();
    assert_eq!(tick.pull_snapshots, 1);
    assert_eq!(tick.pending, Some(RemotePending::default()));

    handle.close().await.unwrap();
    actor.await.unwrap().unwrap();
    assert!(matches!(
        handle.pull_ready(false).await,
        Err(RemoteError::Closed)
    ));
}

/// A clock the test advances by hand, so idle windows are exact rather than slept through.
#[derive(Clone, Default)]
struct StepClock(Arc<std::sync::atomic::AtomicU64>);

impl StepClock {
    fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, std::sync::atomic::Ordering::SeqCst);
    }
}

impl crate::RemoteClock for StepClock {
    fn monotonic_ms(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn now_ms(&self) -> RemoteResult<i64> {
        Ok(i64::try_from(self.monotonic_ms()).unwrap_or(i64::MAX))
    }
}

#[tokio::test]
async fn a_ready_pull_settles_the_final_replay_and_reports_replica_progress_once_idle() {
    let store = test_store("remote-browser-settlement-pending.db");
    storage::testkit::envelope_write(&store, "settled", 1, &replay_envelope_json("settled", 1), 1)
        .unwrap();

    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        mutation_settlements: VecDeque::from([applied_push_result("settled")]),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let clock = StepClock::default();
    let mut driver = RemoteDriver::open(
        RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
        NativeStore::new(store),
        transport,
        clock.clone(),
        crate::upload::HttpRemoteUploader::new(Duration::from_secs(30)),
    );
    driver.session.connected = true;
    let pushed = driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    assert_eq!(
        pushed.pending,
        Some(RemotePending {
            inflight: 1,
            mutations: 1,
            ..RemotePending::default()
        })
    );
    assert_eq!(pushed.push_attempted, 1);

    let tick = driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();

    assert_eq!(tick.push_accepted, 1);
    assert_eq!(tick.pending, Some(RemotePending::default()));
    let request_ids = |trace: &Arc<Mutex<TransportTrace>>| {
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .filter_map(|message| match message {
                ClientMessage::Mutation { request_id, .. } => Some(*request_id),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // The push carried consumed sequence 0 and its own settlement is now consumed; the lane
    // just settled, so the report waits for it to go idle.
    assert_eq!(request_ids(&trace), vec![0]);
    assert_eq!(driver.pushes.last_reported_consumed_seq, Some(0));

    clock.advance(super::PROGRESS_IDLE_MS - 1);
    driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    assert_eq!(request_ids(&trace), vec![0]);

    clock.advance(1);
    driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    assert_eq!(request_ids(&trace), vec![0, 1]);
    driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    assert_eq!(request_ids(&trace), vec![0, 1]);
    assert_eq!(driver.pushes.last_reported_consumed_seq, Some(1));
}

#[tokio::test]
async fn a_progress_report_on_the_wire_never_holds_up_a_push_settlement() {
    let store = test_store("remote-progress-inflight-settles-push.db");
    storage::testkit::envelope_write(&store, "settled", 1, &replay_envelope_json("settled", 1), 1)
        .unwrap();
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        mutation_settlements: VecDeque::from([applied_push_result("settled")]),
        ..TransportTrace::default()
    }));
    let mut driver = RemoteDriver::open(
        RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
        NativeStore::new(store),
        TraceTransport {
            trace: Arc::clone(&trace),
        },
        SystemClock::default(),
        crate::upload::HttpRemoteUploader::new(Duration::from_secs(30)),
    );
    driver.session.connected = true;
    let pushed = driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    assert_eq!(pushed.push_attempted, 1);
    trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .auto_respond_to_mutations = false;
    driver
        .pushes
        .dispatch_progress(&mut driver.session, false)
        .unwrap();
    assert!(driver.pushes.progress.is_some());

    let tick = driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    assert_eq!(tick.push_accepted, 1);
    assert_eq!(tick.settlements.len(), 1);
    assert!(driver.pushes.progress.is_some());
    assert_eq!(driver.pushes.last_reported_consumed_seq, Some(0));
}

/// A replay goes straight to its replicated mutation, which settles it in one hosted call. When
/// that call fails it settled nothing, so the same envelope is re-sent through the push endpoint,
/// whose call survives the failure and settles it; the hosted round trip spans both.
#[tokio::test]
async fn a_direct_replay_that_fails_is_settled_through_the_push_endpoint() {
    let store = test_store("remote-direct-replay-fallback.db");
    storage::testkit::envelope_write(&store, "settled", 1, &replay_envelope_json("settled", 1), 1)
        .unwrap();
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        mutation_settlements: VecDeque::from([
            FunctionResult::ConvexError(convex::ConvexError {
                message: "witness moved".to_owned(),
                data: Value::Null,
            }),
            applied_push_result("settled"),
        ]),
        ..TransportTrace::default()
    }));
    let clock = StepClock::default();
    let mut driver = RemoteDriver::open(
        RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
        NativeStore::new(store),
        TraceTransport {
            trace: Arc::clone(&trace),
        },
        clock.clone(),
        crate::upload::HttpRemoteUploader::new(Duration::from_secs(30)),
    );
    driver.session.connected = true;
    let pushed = driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    assert_eq!(pushed.push_attempted, 1);
    clock.advance(40);

    let tick = driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    assert_eq!(tick.push_accepted, 1);
    assert_eq!(tick.settlements.len(), 1);
    assert!(
        tick.push_hosted_ms_max >= 40,
        "the round trip is measured from the direct dispatch"
    );

    let sent = trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .iter()
        .filter_map(|message| match message {
            ClientMessage::Mutation {
                request_id,
                udf_path,
                args,
                ..
            } => Some((
                *request_id,
                udf_path.to_string(),
                serde_json::from_str::<serde_json::Value>(args.get()).unwrap(),
            )),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].0, 0);
    assert_eq!(sent[0].1, "documents:write");
    let replay = &sent[0].2[0]["embeddedReplay"];
    assert!(
        replay.is_object(),
        "the direct call carries the replay under the reserved argument"
    );
    assert!(replay.get("kind").is_none() && replay.get("functionName").is_none());
    assert!(replay.get("args").is_none() && replay.get("afterImages").is_some());
    assert_eq!(sent[1].0, 1);
    assert_eq!(sent[1].1, "embedded:push");
    assert_eq!(sent[1].2[0]["request"]["kind"], "mutation");
}

#[tokio::test]
async fn a_failed_consumed_progress_report_is_retried() {
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        mutation_settlements: VecDeque::from([FunctionResult::Value(Value::String(
            "not null".to_owned(),
        ))]),
        ..TransportTrace::default()
    }));
    let mut driver = RemoteDriver::open(
        RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
        NativeStore::new(test_store("remote-browser-progress-retry.db")),
        TraceTransport {
            trace: Arc::clone(&trace),
        },
        SystemClock::default(),
        crate::upload::HttpRemoteUploader::new(Duration::from_secs(30)),
    );
    driver.session.connected = true;

    driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    assert!(driver
        .pull_ready_interruptible(false, || false)
        .await
        .is_err());
    assert_eq!(driver.pushes.last_reported_consumed_seq, None);
    driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    assert_eq!(driver.pushes.last_reported_consumed_seq, Some(0));

    let request_count = trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .iter()
        .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
        .count();
    assert_eq!(request_count, 2);
}

#[tokio::test]
async fn an_advanced_consumed_sequence_is_reported_again() {
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        ..TransportTrace::default()
    }));
    let mut driver = RemoteDriver::open(
        RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
        NativeStore::new(test_store("remote-browser-progress-advance.db")),
        TraceTransport {
            trace: Arc::clone(&trace),
        },
        SystemClock::default(),
        crate::upload::HttpRemoteUploader::new(Duration::from_secs(30)),
    );
    driver.session.connected = true;
    storage::testkit::envelope_write(
        &driver.db(),
        "advanced",
        1,
        &replay_envelope_json("advanced", 1),
        1,
    )
    .unwrap();

    driver
        .pushes
        .await_progress(&mut driver.session)
        .await
        .expect("the initial consumed sequence should be reported");
    driver
        .db()
        .remote()
        .settlement()
        .write(&storage::RemoteSettlementWrite {
            mutation_id: "advanced".to_owned(),
            expected_commit_seq: 1,
            now_ms: 2,
            outcome: storage::RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                schedules: Vec::new(),
                projections: Vec::new(),
                merge: Vec::new(),
            },
        })
        .unwrap();
    driver
        .pushes
        .await_progress(&mut driver.session)
        .await
        .expect("an advanced consumed sequence should be reported");

    let consumed_sequences = trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .iter()
        .filter_map(|message| match message {
            ClientMessage::Mutation { args, .. } => {
                serde_json::from_str::<serde_json::Value>(args.get())
                    .ok()
                    .and_then(|args| {
                        args.as_array()?
                            .first()?
                            .get("request")?
                            .get("consumedSeq")
                            .cloned()
                    })
                    .and_then(|consumed| Value::try_from(consumed).ok())
                    .and_then(|value| match value {
                        Value::Int64(sequence) => Some(sequence),
                        _ => None,
                    })
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(consumed_sequences, vec![0, 1]);
}

#[tokio::test]
async fn replay_lane_dispatches_ready_prefix_before_any_response() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-replay-lane.db");
    storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
        .unwrap();
    storage::testkit::envelope_write(&store, "second", 2, &replay_envelope_json("second", 2), 2)
        .unwrap();
    let mut driver = test_driver(store, transport);
    driver.session.connected = true;

    let pushed = driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();

    assert_eq!(pushed.push_attempted, 2);
    assert_eq!(
        pushed.pending,
        Some(RemotePending {
            inflight: 2,
            mutations: 2,
            ..RemotePending::default()
        })
    );
    assert_eq!(driver.pushes.inflight.len(), 2);
    let request_ids = trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .iter()
        .filter_map(|message| match message {
            ClientMessage::Mutation { request_id, .. } => Some(*request_id),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(request_ids, vec![0, 1]);
}

#[tokio::test]
async fn a_queued_command_stops_the_push_phase_before_it_dispatches() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let store = test_store("remote-push-yield.db");
    storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
        .unwrap();
    let mut driver = test_driver(store, transport);
    driver.session.connected = true;

    let yielded = driver.push_after_remote_write(&mut || true).await.unwrap();

    assert_eq!(yielded.push_attempted, 0);
    assert!(driver.pushes.inflight.is_empty());

    let resumed = driver.push_after_remote_write(&mut || false).await.unwrap();

    assert_eq!(resumed.push_attempted, 1);
}

#[test]
fn replay_lane_does_not_settle_a_later_response_before_the_durable_front() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let store = test_store("remote-replay-reverse-response.db");
    storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
        .unwrap();
    storage::testkit::envelope_write(&store, "second", 2, &replay_envelope_json("second", 2), 2)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    let first = PushEnvelope::decode(&replay_envelope_json("first", 1)).unwrap();
    let second = PushEnvelope::decode(&replay_envelope_json("second", 2)).unwrap();
    let (first_send, first_result) = oneshot::channel();
    let (second_send, second_result) = oneshot::channel();
    driver.pushes.inflight.extend([
        InflightPush {
            request_id: 0,
            envelope: Box::new(first),
            direct: false,
            result: first_result,
            sent_at: 0,
            consumed_seq: 0,
        },
        InflightPush {
            request_id: 0,
            envelope: Box::new(second),
            direct: false,
            result: second_result,
            sent_at: 0,
            consumed_seq: 0,
        },
    ]);

    second_send.send(applied_push_result("second")).unwrap();
    let tick = driver.settle().unwrap();

    assert!(!tick.has_observable_progress());
    assert_eq!(driver.pushes.inflight.len(), 2);
    let queued = store.remote().envelope().list(2).unwrap();
    assert_eq!(queued.len(), 2);
    assert_eq!(
        PushEnvelope::decode(&queued[0]).unwrap().mutation_id,
        "first"
    );
    first_send.send(applied_push_result("first")).unwrap();

    let settled = driver.settle().unwrap();
    assert_eq!(
        settled
            .settlements
            .iter()
            .map(|settlement| settlement.mutation_id.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"],
        "the front-only durable drain preserves settlement order",
    );
}

#[test]
fn rejected_settlement_keeps_only_its_closed_code() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let store = test_store("remote-terminal-settlement-rejected.db");
    storage::testkit::envelope_write(
        &store,
        "rejected",
        1,
        &replay_envelope_json("rejected", 1),
        1,
    )
    .unwrap();
    let envelope = PushEnvelope::decode(&replay_envelope_json("rejected", 1)).unwrap();
    let mut driver = test_driver(store, TraceTransport { trace });

    let (tick, outcome) = driver
        .pushes
        .complete(
            &driver.session,
            envelope,
            &rejected_push_result("rejected", "EMBEDDED_DIVERGENCE"),
            RemoteTick::default(),
            0,
            None,
        )
        .unwrap();
    assert_eq!(outcome, PushOutcome::Rejected);
    assert_eq!(tick.settlements.len(), 1);
    let settlement = &tick.settlements[0];
    assert_eq!(settlement.mutation_id, "rejected");
    assert_eq!(settlement.function, "documents:write");
    assert_eq!(settlement.outcome.as_str(), "rejected");
    assert_eq!(settlement.outcome.code(), Some("EMBEDDED_DIVERGENCE"));
    assert!(settlement.retained_revisions.is_empty());
}

#[test]
fn an_inadmissible_settlement_reaches_the_host_once_with_its_typed_refusal() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let store = test_store("remote-terminal-settlement-inadmissible.db");
    storage::testkit::envelope_write(&store, "refused", 1, &replay_envelope_json("refused", 1), 1)
        .unwrap();
    let envelope = PushEnvelope::decode(&replay_envelope_json("refused", 1)).unwrap();
    let mut driver = test_driver(Arc::clone(&store), TraceTransport { trace });
    let refused = FunctionResult::Value(Value::Object(BTreeMap::from([
        ("mutationId".to_owned(), Value::String("refused".to_owned())),
        ("outcome".to_owned(), Value::String("rejected".to_owned())),
        (
            "error".to_owned(),
            Value::Object(BTreeMap::from([
                (
                    "code".to_owned(),
                    Value::String("EMBEDDED_INADMISSIBLE".to_owned()),
                ),
                (
                    "refusal".to_owned(),
                    Value::String("requirementNotHeld".to_owned()),
                ),
            ])),
        ),
        ("inserts".to_owned(), Value::Array(Vec::new())),
        ("schedules".to_owned(), Value::Array(Vec::new())),
        ("uploads".to_owned(), Value::Array(Vec::new())),
        ("revisions".to_owned(), Value::Array(Vec::new())),
        ("merge".to_owned(), Value::Array(Vec::new())),
        ("authoritative".to_owned(), Value::Array(Vec::new())),
    ])));

    let (tick, outcome) = driver
        .pushes
        .complete(
            &driver.session,
            envelope,
            &refused,
            RemoteTick::default(),
            0,
            None,
        )
        .unwrap();
    assert_eq!(outcome, PushOutcome::Rejected);
    assert_eq!(tick.settlements.len(), 1);
    let settlement = &tick.settlements[0];
    assert_eq!(settlement.outcome.as_str(), "rejected");
    assert_eq!(settlement.outcome.code(), Some("EMBEDDED_INADMISSIBLE"));
    assert_eq!(
        settlement.outcome.refusal(),
        Some(storage::Refusal::RequirementNotHeld)
    );
    let host = serde_json::to_value(&tick).unwrap();
    assert_eq!(host["settlements"][0]["refusal"], "requirementNotHeld");
    assert!(store.remote().envelope().list(1).unwrap().is_empty());
}

#[tokio::test]
async fn changed_durable_prefix_drains_then_replays_without_deleting_local_work() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-live-prefix-change.db");
    storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
        .unwrap();
    storage::testkit::envelope_write(&store, "second", 2, &replay_envelope_json("second", 2), 2)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    // `second` models the window sent before a same-sequence insertion changed the
    // durable prefix to `first, second`.
    let second = PushEnvelope::decode(&replay_envelope_json("second", 2)).unwrap();
    let (second_send, second_result) = oneshot::channel();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(second),
        direct: false,
        result: second_result,
        sent_at: 0,
        consumed_seq: 0,
    });

    let changed = driver.dispatch().await.unwrap();
    assert_eq!(changed.push_attempted, 0);
    assert!(driver.pushes.replay.is_discarding());
    assert_eq!(store.remote().envelope().list(10).unwrap().len(), 2);

    second_send.send(applied_push_result("second")).unwrap();
    let discarded = driver.settle().unwrap();
    assert!(!discarded.has_observable_progress());
    assert!(!driver.pushes.replay.is_discarding());
    assert!(driver.pushes.inflight.is_empty());
    assert_eq!(store.remote().envelope().list(10).unwrap().len(), 2);

    let replayed = driver.dispatch().await.unwrap();
    assert_eq!(replayed.push_attempted, 2);
    assert_eq!(driver.pushes.inflight.len(), 2);
    let replay_ids = driver
        .pushes
        .inflight
        .iter()
        .map(|inflight| inflight.envelope.replay_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(replay_ids, ["first", "second"]);
}

#[tokio::test]
async fn changed_durable_prefix_counts_a_closed_suffix_as_drained() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-live-prefix-closed.db");
    storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
        .unwrap();
    storage::testkit::envelope_write(&store, "second", 2, &replay_envelope_json("second", 2), 2)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let second = PushEnvelope::decode(&replay_envelope_json("second", 2)).unwrap();
    let (second_send, second_result) = oneshot::channel::<FunctionResult>();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(second),
        direct: false,
        result: second_result,
        sent_at: 0,
        consumed_seq: 0,
    });

    driver.dispatch().await.unwrap();
    assert!(driver.pushes.replay.is_discarding());

    drop(second_send);
    let drained = driver.settle().unwrap();
    assert_eq!(drained, RemoteTick::default());
    assert!(!driver.pushes.replay.is_discarding());
    assert!(driver.pushes.inflight.is_empty());
    assert_eq!(store.remote().envelope().list(10).unwrap().len(), 2);

    let replayed = driver.dispatch().await.unwrap();
    assert_eq!(replayed.push_attempted, 2);
    assert_eq!(driver.pushes.inflight.len(), 2);
}

#[tokio::test]
async fn pull_command_rescans_durable_pushes_after_an_idle_turn() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-pull-rescans-pushes.db");
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;
    driver.dispatch().await.unwrap();
    assert!(store.remote().envelope().list(1).unwrap().is_empty());

    storage::testkit::envelope_write(
        &store,
        "after-idle",
        1,
        &replay_envelope_json("after-idle", 1),
        1,
    )
    .unwrap();

    let (_commands, receiver) = mpsc::channel(1);
    let (response, completed) = oneshot::channel();
    driver
        .run_command(RemoteCommand::PullOnce { response }, &receiver)
        .await
        .unwrap();
    let tick = completed.await.unwrap().unwrap();

    assert_eq!(tick.push_attempted, 1);
    assert_eq!(driver.pushes.inflight.len(), 1);
    assert_eq!(
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
            .count(),
        1
    );
}

#[tokio::test]
async fn a_ready_pull_rescans_durable_pushes_without_a_foreground_push() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-ready-pull-rescans-pushes.db");
    storage::testkit::envelope_write(
        &store,
        "ready-rescan",
        1,
        &replay_envelope_json("ready-rescan", 1),
        1,
    )
    .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let tick = driver
        .pull_ready_interruptible(true, || false)
        .await
        .unwrap();

    assert_eq!(tick.push_attempted, 1);
    assert_eq!(driver.pushes.inflight.len(), 1);
    assert_eq!(
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
            .count(),
        1
    );
}

#[test]
fn queued_remote_write_coalesces_to_the_newest_subscription_result() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-write-coalesce.db"), transport);
    driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
        future: Box::pin(future::pending()),
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::String("active".to_owned()))),
        subscription: "watch".to_owned(),
    });
    for value in ["older", "newest"] {
        driver.subscriptions.writes.stage(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::String(value.to_owned()))),
            subscription: "watch".to_owned(),
            write: empty_remote_write("watch"),
        });
    }

    assert_eq!(
        driver.subscriptions.writes.order,
        VecDeque::from(["watch".to_owned()])
    );
    assert_eq!(
        driver
            .subscriptions
            .writes
            .pending
            .get("watch")
            .and_then(|pending| pending.result.as_ref()),
        Some(&FunctionResult::Value(Value::String("newest".to_owned())))
    );
}

#[test]
fn changed_page_batch_is_staged_before_remote_write_starts() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-write-batch.db"), transport);
    for subscription in ["first", "second"] {
        driver.subscriptions.writes.stage(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::String(
                subscription.to_owned(),
            ))),
            subscription: subscription.to_owned(),
            write: empty_remote_write(subscription),
        });
    }

    assert!(driver.subscriptions.writes.active.is_none());
    assert_eq!(
        driver.subscriptions.writes.order,
        VecDeque::from(["first".to_owned(), "second".to_owned()])
    );

    driver
        .subscriptions
        .start_next_write(&driver.session, &driver.pushes, WriteAdmission::Next);
    assert_eq!(
        driver
            .subscriptions
            .writes
            .active
            .as_ref()
            .map(|active| active.subscription.as_str()),
        Some("first")
    );
    assert!(driver.subscriptions.writes.pending.contains_key("second"));

    driver.subscriptions.writes.stage(PendingRemoteWrite {
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::String("later".to_owned()))),
        subscription: "first".to_owned(),
        write: empty_remote_write("first"),
    });
    driver
        .subscriptions
        .start_next_write(&driver.session, &driver.pushes, WriteAdmission::Next);
    assert_eq!(
        driver
            .subscriptions
            .writes
            .active
            .as_ref()
            .map(|active| active.subscription.as_str()),
        Some("first")
    );
    assert!(driver.subscriptions.writes.pending.contains_key("first"));
}

/// The driver only ever invalidates a `Ready` window, only ever discards under a wait through
/// the rebase settlement, and only ever releases a wait it armed. Those arms are unreachable
/// from the driver, so the closed match is the only thing that states what they mean.
#[test]
fn a_lane_that_already_forbids_more_absorbs_a_weaker_request() {
    for lane in [
        ReplayLane::Discarding,
        ReplayLane::RebaseWait,
        ReplayLane::RebaseWaitDiscarding,
    ] {
        assert_eq!(lane.invalidate_window(), lane);
    }
    assert_eq!(
        ReplayLane::Invalidated.discard_window(),
        ReplayLane::Discarding
    );
    assert_eq!(
        ReplayLane::Discarding.wait_for_remote_write(),
        ReplayLane::RebaseWaitDiscarding
    );
    for lane in [ReplayLane::Invalidated, ReplayLane::Discarding] {
        assert_eq!(
            lane.release_remote_write_wait(),
            lane,
            "releasing a wait that was never armed leaves the window disposition alone"
        );
    }
}

#[tokio::test]
async fn an_indeterminate_page_commit_requires_recovery_instead_of_refusal() {
    let (mut driver, key) = pull_lane_driver(
        "remote-indeterminate-page-commit.db",
        SystemClock::default(),
    );
    driver.pushes.replay = ReplayLane::RebaseWait;
    driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
        future: Box::pin(future::pending()),
        pull_changes: 0,
        result: Some(FunctionResult::Value(empty_pull_page())),
        subscription: key,
    });
    let outcome = driver
        .complete_write(Err(storage::StorageError::CommitIndeterminate(Box::new(
            storage::StorageError::Unsatisfiable("injected commit completion failure".to_owned()),
        ))))
        .await;

    assert!(driver.subscriptions.writes.active.is_none());
    assert!(
        driver.subscriptions.active[0].last_failed_result.is_none(),
        "an uncertain commit is recovery-required, never a permanently refused page"
    );
    assert!(
        driver.subscriptions.active[0].last_result.is_none(),
        "an uncertain commit is not an acknowledged applied page"
    );
    assert!(
        driver.pushes.replay.is_waiting_for_remote_write(),
        "replay stays fenced until recovered durable state resolves the page"
    );
    assert!(matches!(
        outcome,
        Err(RemoteError::Storage(
            storage::StorageError::CommitIndeterminate(_)
        ))
    ));
}

#[test]
fn a_reopened_driver_resolves_an_absent_page_and_fences_replay_until_repull() {
    let path = storage::testkit::Scratch::path("remote-unresolved-attempt-reopen.db");
    let store = storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&storage::testkit::schema()).unwrap();
    let page_id = "a".repeat(64);
    store
        .remote()
        .page()
        .attempt()
        .write("watch", &page_id)
        .unwrap();
    drop(store);

    let reopened = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    reopened.setup(&storage::testkit::schema()).unwrap();
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = test_driver(
        reopened,
        TraceTransport {
            trace: trace.clone(),
        },
    );
    driver.require_attempts_resolved().unwrap();
    assert!(driver.recovery_pending.contains("watch"));
    assert_eq!(
        driver
            .session
            .store
            .read(|store| Ok(store.remote().page().attempt().read("watch")?))
            .unwrap()
            .unwrap()
            .page_id,
        page_id
    );
    assert!(trace.lock().unwrap().sent.is_empty());
    drop(driver);

    let reopened_again =
        Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    reopened_again.setup(&storage::testkit::schema()).unwrap();
    let mut driver = test_driver(
        reopened_again,
        TraceTransport {
            trace: trace.clone(),
        },
    );
    driver.require_attempts_resolved().unwrap();
    assert!(driver.recovery_pending.contains("watch"));
    assert!(trace.lock().unwrap().sent.is_empty());
}

#[test]
fn a_driver_cannot_resolve_an_attempt_on_its_authoring_store_instance() {
    let store = test_store("remote-attempt-same-instance.db");
    store
        .remote()
        .page()
        .attempt()
        .write("watch", &"a".repeat(64))
        .unwrap();
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = test_driver(
        store,
        TraceTransport {
            trace: trace.clone(),
        },
    );
    assert!(matches!(
        driver.require_attempts_resolved(),
        Err(RemoteError::Storage(storage::StorageError::Unsatisfiable(
            _
        )))
    ));
    assert!(trace.lock().unwrap().sent.is_empty());
}

#[test]
fn a_reopened_driver_accepts_the_exact_committed_page_receipt() {
    let path = storage::testkit::Scratch::path("remote-applied-attempt-reopen.db");
    let store = storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&storage::testkit::schema()).unwrap();
    let RemoteWrite::Page(page, receipt) = empty_remote_write("watch") else {
        panic!("expected a page");
    };
    store
        .remote()
        .page()
        .attempt()
        .write("watch", &receipt.page_id)
        .unwrap();
    store
        .remote()
        .page()
        .receipt()
        .write(&page, &receipt)
        .unwrap();
    drop(store);

    let reopened = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    reopened.setup(&storage::testkit::schema()).unwrap();
    let mut driver = test_driver(
        reopened.clone(),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );
    driver.require_attempts_resolved().unwrap();
    assert!(driver.recovery_pending.is_empty());
    assert_eq!(
        reopened.remote().page().attempt().read("watch").unwrap(),
        None
    );
    assert_eq!(
        reopened.remote().page().receipt().read("watch").unwrap(),
        Some(receipt)
    );
}

#[test]
fn a_reopened_driver_schedules_retirement_for_an_unwatched_failed_page() {
    let path = storage::testkit::Scratch::path("remote-unwatched-attempt-reopen.db");
    let store = storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&storage::testkit::schema()).unwrap();
    store
        .remote()
        .page()
        .attempt()
        .write("watch", &"a".repeat(64))
        .unwrap();
    drop(store);

    let reopened = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    reopened.setup(&storage::testkit::schema()).unwrap();
    let mut driver = test_driver(
        reopened,
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );
    driver
        .scope_write(RemoteScope {
            subscriptions: Vec::new(),
        })
        .unwrap();
    driver.require_attempts_resolved().unwrap();
    assert!(driver
        .subscriptions
        .scope_pending_removals
        .contains("watch"));
    assert!(driver.recovery_pending.contains("watch"));
}

#[tokio::test]
async fn rebase_barrier_clears_only_after_a_page_write_completes() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-rebase-write-barrier.db"), transport);
    driver.pushes.replay = ReplayLane::RebaseWait;
    driver.subscriptions.writes.stage(PendingRemoteWrite {
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::Null)),
        subscription: "watch".to_owned(),
        write: empty_remote_write("watch"),
    });

    driver
        .subscriptions
        .start_next_write(&driver.session, &driver.pushes, WriteAdmission::Next);
    assert!(driver.subscriptions.writes.active.is_some());
    assert!(
        driver.pushes.replay.is_waiting_for_remote_write(),
        "starting storage work is not proof that the authoritative page committed"
    );

    driver
        .drive_remote_write(WriteAdmission::Next)
        .await
        .unwrap();
    assert!(driver.subscriptions.writes.active.is_none());
    assert!(
        !driver.pushes.replay.is_waiting_for_remote_write(),
        "a successfully committed page write releases the retained replay"
    );
}

#[tokio::test]
async fn a_rebase_wait_with_no_ingress_releases_instead_of_blocking_the_push_lane() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-rebase-wait-releases.db");
    storage::testkit::envelope_write(&store, "edit", 1, &replay_envelope_json("edit", 1), 1)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let staged = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    let (edit_send, edit_result) = oneshot::channel();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(staged),
        direct: false,
        result: edit_result,
        sent_at: 0,
        consumed_seq: 0,
    });
    edit_send.send(rebase_push_result("edit")).unwrap();
    assert_eq!(
        driver
            .pushes
            .settle(&mut driver.session)
            .unwrap()
            .push_rebases,
        1
    );
    assert!(driver.pushes.replay.is_waiting_for_remote_write());
    assert!(
        driver.subscriptions.writes.pending.is_empty()
            && driver.subscriptions.writes.active.is_none(),
        "hosted state stopped moving, so no page write is or can be queued"
    );

    let pushed = driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();

    assert!(
        !driver.pushes.replay.is_waiting_for_remote_write(),
        "an unsatisfiable rebase wait releases instead of pinning the push lane"
    );
    assert_eq!(pushed.push_attempted, 1);
    assert_eq!(sent_mutation_frames(&trace), 1);
    assert_eq!(driver.pushes.inflight.len(), 1);
}

#[tokio::test]
async fn the_browser_pull_path_releases_a_rebase_wait_instead_of_pinning_the_push_lane() {
    // A browser host drives replication through `pull_ready` and never sends `DocPush`, so the
    // release must be reachable from that path. Without it a rebase verdict whose witness cannot
    // move pins the retained envelope, and every later local mutation queues behind it unsettled.
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-browser-rebase-wait-releases.db");
    storage::testkit::envelope_write(&store, "edit", 1, &replay_envelope_json("edit", 1), 1)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let staged = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    let (edit_send, edit_result) = oneshot::channel();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(staged),
        direct: false,
        result: edit_result,
        sent_at: 0,
        consumed_seq: 0,
    });
    edit_send.send(rebase_push_result("edit")).unwrap();
    assert_eq!(
        driver
            .pushes
            .settle(&mut driver.session)
            .unwrap()
            .push_rebases,
        1
    );
    assert!(driver.pushes.replay.is_waiting_for_remote_write());
    assert!(
        driver.subscriptions.writes.pending.is_empty()
            && driver.subscriptions.writes.active.is_none(),
        "hosted state stopped moving, so no page write is or can be queued"
    );

    driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();

    assert!(
        !driver.pushes.replay.is_waiting_for_remote_write(),
        "the browser pull path releases an unsatisfiable rebase wait"
    );
    assert_eq!(
        sent_mutation_frames(&trace),
        1,
        "the retained envelope is re-dispatched in the same turn instead of staying pinned"
    );
    assert_eq!(driver.pushes.inflight.len(), 1);

    // The re-dispatched envelope earns the same verdict a second time, which retires it. Drive
    // that verdict by hand: the base client's receiver is not reachable from the test transport.
    driver.pushes.inflight.clear();
    let staged = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    let (send, result) = oneshot::channel();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(staged),
        direct: false,
        result,
        sent_at: 0,
        consumed_seq: 0,
    });
    send.send(rebase_push_result("edit")).unwrap();
    let tick = driver.settle().unwrap();
    assert_eq!(tick.push_rebases, 1);
    assert_eq!(tick.push_failed, 1);
    assert_eq!(tick.settlements.len(), 1);
    assert_eq!(tick.settlements[0].outcome.as_str(), "rejected");
    assert!(
        store.remote().envelope().list(10).unwrap().is_empty(),
        "the unrepairable envelope settles out of the durable queue"
    );
}

#[tokio::test]
async fn a_second_rebase_of_the_same_envelope_retires_it_instead_of_waiting_again() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let store = test_store("remote-rebase-second-verdict.db");
    storage::testkit::envelope_write(&store, "edit", 1, &replay_envelope_json("edit", 1), 1)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    for attempt in 0..2 {
        let staged = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
        let (send, result) = oneshot::channel();
        driver.pushes.inflight.push_back(InflightPush {
            request_id: 0,
            envelope: Box::new(staged),
            direct: false,
            result,
            sent_at: 0,
            consumed_seq: 0,
        });
        send.send(rebase_push_result("edit")).unwrap();
        let tick = driver.settle().unwrap();
        assert_eq!(tick.push_rebases, 1);
        if attempt == 0 {
            assert!(
                tick.settlements.is_empty(),
                "the first rebase is not terminal"
            );
            assert!(driver.pushes.replay.is_waiting_for_remote_write());
            driver.release_unsatisfiable_rebase_wait();
        } else {
            assert_eq!(tick.push_failed, 1);
            assert_eq!(tick.settlements.len(), 1);
            assert_eq!(tick.settlements[0].mutation_id, "edit");
            assert_eq!(tick.settlements[0].outcome.as_str(), "rejected");
            // This rejection shares `EMBEDDED_REJECTED` with a thrown hosted failure, so the
            // cause is the only thing that tells the two apart on the device.
            let cause = tick.settlements[0]
                .cause
                .as_ref()
                .expect("a rebase retirement states why it stopped retrying");
            assert_eq!(cause.code.as_deref(), None);
            assert!(cause.message.as_str().contains("rebased twice"));
            assert_eq!(tick.push_error.as_deref(), Some(cause.message.as_str()));
            assert!(
                !driver.pushes.replay.is_waiting_for_remote_write(),
                "a repeat rebase never arms the wait again"
            );
        }
    }

    assert!(
        store.remote().envelope().list(10).unwrap().is_empty(),
        "the unrepairable envelope leaves the durable queue instead of staying pinned"
    );
}

#[test]
fn retained_replay_pauses_the_remote_write_lane() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-write-replay.db"), transport);
    let (_result_sender, result) = oneshot::channel();
    let envelope = PushEnvelope::decode(&replay_envelope_json("inflight", 1)).unwrap();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(envelope),
        direct: false,
        result,
        sent_at: 0,
        consumed_seq: 0,
    });
    driver.subscriptions.writes.stage(PendingRemoteWrite {
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::Null)),
        subscription: "watch".to_owned(),
        write: empty_remote_write("watch"),
    });
    driver
        .subscriptions
        .start_next_write(&driver.session, &driver.pushes, WriteAdmission::Next);

    assert!(driver.subscriptions.writes.active.is_none());
    assert!(driver.subscriptions.writes.pending.contains_key("watch"));
}

#[tokio::test]
async fn foreground_replay_finishes_only_the_active_remote_write() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-write-priority.db"), transport);
    driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
        future: Box::pin(future::ready(Ok(empty_pull_result()))),
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::Null)),
        subscription: "active".to_owned(),
    });
    driver.subscriptions.writes.stage(PendingRemoteWrite {
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::Null)),
        subscription: "queued".to_owned(),
        write: empty_remote_write("queued"),
    });

    driver.finish_active_write_before_replay().await.unwrap();

    assert!(driver.subscriptions.writes.active.is_none());
    assert!(driver.subscriptions.writes.pending.contains_key("queued"));
}

#[tokio::test]
async fn native_actor_accepts_scope_and_close_while_a_remote_write_is_active() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-write-command.db"), transport);
    driver.session.connected = true;
    let remote_write_release = Arc::new(Notify::new());
    let release = Arc::clone(&remote_write_release);
    driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
        future: Box::pin(async move {
            release.notified().await;
            Ok(empty_pull_result())
        }),
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::Null)),
        subscription: "active".to_owned(),
    });

    let (commands, receiver) = mpsc::channel(2);
    driver.commands = receiver;
    let task = tokio::spawn(driver.run(|_| {}));
    let (response, completed) = oneshot::channel();
    commands
        .send(RemoteCommand::ScopeWrite {
            scope: RemoteScope::default(),
            response,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_millis(100), completed)
        .await
        .expect("scope update was hidden by active remote-write work")
        .unwrap()
        .unwrap();
    let (response, closed) = oneshot::channel();
    commands
        .send(RemoteCommand::Close { response })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_millis(100), closed)
        .await
        .expect("close was hidden by active remote-write work")
        .unwrap()
        .unwrap();
    task.await.unwrap().unwrap();
    remote_write_release.notify_one();
}

#[tokio::test]
async fn failed_reconnect_keeps_the_actor_alive_until_transport_recovers() {
    let trace = Arc::new(Mutex::new(TransportTrace {
        connect_failures: 1,
        events: VecDeque::from([TransportEvent::Closed("offline".to_owned())]),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let mut driver = test_driver(test_store("remote-reconnect-retry.db"), transport);
    driver.session.connected = true;

    let observed = Arc::new(Mutex::new(Vec::new()));
    let observed_ticks = Arc::clone(&observed);
    let (commands, receiver) = mpsc::channel(2);
    driver.commands = receiver;
    let task = tokio::spawn(driver.run(move |tick| {
        observed_ticks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(tick);
    }));

    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if observed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .any(|tick| tick.reconnected)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("actor did not recover after a transient reconnect failure");

    let (response, closed) = oneshot::channel();
    commands
        .send(RemoteCommand::Close { response })
        .await
        .unwrap();
    closed.await.unwrap().unwrap();
    task.await.unwrap().unwrap();
    let observed = observed
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(observed.iter().any(|tick| tick.connected == Some(false)));
    assert!(observed.iter().any(|tick| tick.connected == Some(true)));
    assert_eq!(
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .connects,
        2
    );
}

#[tokio::test]
async fn native_actor_waits_for_socket_without_a_pull_command() {
    let path = storage::testkit::Scratch::path("embedded-remote.db");
    let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    store.setup(&storage::testkit::schema()).unwrap();
    let waited = Arc::new(Notify::new());
    let transport = WaitingTransport {
        waited: Arc::clone(&waited),
    };
    let config = RemoteConfig::new("https://example.convex.cloud".parse().unwrap());
    let mut driver = RemoteDriver::open(
        config,
        NativeStore::new(store),
        transport,
        SystemClock::default(),
        crate::upload::HttpRemoteUploader::new(Duration::from_secs(30)),
    );
    driver.session.connected = true;

    let (commands, receiver) = mpsc::channel(1);
    driver.commands = receiver;
    let task = tokio::spawn(driver.run(|_| {}));
    tokio::time::timeout(Duration::from_secs(1), waited.notified())
        .await
        .expect("native actor did not wait for socket ingress");

    let (response, completed) = oneshot::channel();
    commands
        .send(RemoteCommand::Close { response })
        .await
        .expect("native actor dropped its command receiver");
    completed
        .await
        .expect("native actor dropped the close response")
        .expect("native actor failed to close");
    task.await
        .expect("native actor task panicked")
        .expect("native actor exited with an error");
    for suffix in ["", "-wal", "-shm"] {
        std::fs::remove_file(path.with_file_name(format!(
            "{}{}",
            path.file_name().unwrap().to_string_lossy(),
            suffix
        )))
        .ok();
    }
}

#[tokio::test]
async fn a_settlement_during_an_active_remote_write_releases_the_next_push() {
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        mutation_settlements: VecDeque::from([
            applied_push_result("first"),
            applied_push_result("second"),
        ]),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-write-does-not-pace-push.db");
    storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    // Only the first envelope is hosted; the second is committed while a page write is still
    // running when the first settles.
    let dispatched = driver.dispatch().await.unwrap();
    assert_eq!(dispatched.push_attempted, 1);
    storage::testkit::envelope_write(&store, "second", 2, &replay_envelope_json("second", 2), 2)
        .unwrap();

    let remote_write_release = Arc::new(Notify::new());
    let release = Arc::clone(&remote_write_release);
    driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
        future: Box::pin(async move {
            release.notified().await;
            Ok(empty_pull_result())
        }),
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::Null)),
        subscription: "active".to_owned(),
    });

    let drive_task = tokio::spawn(async move {
        let tick = driver
            .drive_remote_write(WriteAdmission::Next)
            .await
            .unwrap();
        (driver, tick)
    });
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if sent_mutation_frames(&trace) == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the second push was not dispatched while the page write was still active");

    remote_write_release.notify_one();
    let (driver, tick) = drive_task.await.unwrap();
    assert!(driver.subscriptions.writes.active.is_none());
    assert_eq!(tick.push_accepted, 2);
    assert_eq!(tick.pull_snapshots, 1);
}

#[tokio::test]
async fn the_actor_re_enters_owed_pull_work_without_socket_ingress() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let mut driver = test_driver(test_store("remote-self-drive.db"), transport);
    driver.session.connected = true;
    let actor_trace = Arc::clone(&driver.session.actor_trace);
    for subscription in ["first", "second"] {
        driver.subscriptions.writes.stage(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: subscription.to_owned(),
            write: empty_remote_write(subscription),
        });
    }

    let (commands, receiver) = mpsc::channel(1);
    driver.commands = receiver;
    let task = tokio::spawn(driver.run(|_| {}));

    // The transport has no queued event, so `receive_wait` pends forever: nothing but the
    // driver's own owed work can produce either of these steps.
    wait_for_actor_trace(
        &actor_trace,
        &["remote_write", "remote_write"],
        "the actor did not re-enter its owed pull work without socket ingress",
    )
    .await;

    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(
        actor_trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_slice(),
        &["remote_write", "remote_write"],
        "the actor kept self-driving after its owed pull work was drained"
    );

    let (response, closed) = oneshot::channel();
    commands
        .send(RemoteCommand::Close { response })
        .await
        .unwrap();
    closed.await.unwrap().unwrap();
    task.await.unwrap().unwrap();
}

/// A host wait is issued when `receive_wait` builds its future: the frame leaves the queue
/// there, so an actor that abandons that future in favour of a command has silently eaten it.
/// The storm keeps a command ready at every turn, so every turn is a race the frame must win.
#[tokio::test]
async fn every_issued_transport_wait_is_consumed_by_the_turn_that_issued_it() {
    const FRAMES: usize = 16;

    let trace = Arc::new(Mutex::new(TransportTrace {
        events: (0..FRAMES)
            .map(|_| TransportEvent::ServerMessage(ServerMessage::Ping))
            .collect(),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let mut driver = test_driver(test_store("remote-cancel-safety.db"), transport);
    driver.session.connected = true;
    let actor_trace = Arc::clone(&driver.session.actor_trace);

    let (commands, receiver) = mpsc::channel(FRAMES + 1);
    #[expect(
        clippy::collection_is_never_read,
        reason = "each receiver keeps its frame's acknowledgement channel open until the test ends"
    )]
    let mut acknowledgements = Vec::new();
    for _ in 0..FRAMES {
        let (response, acked) = oneshot::channel();
        acknowledgements.push(acked);
        commands
            .send(RemoteCommand::ScopeWrite {
                scope: RemoteScope::default(),
                response,
            })
            .await
            .unwrap();
    }
    let (response, closed) = oneshot::channel();
    commands
        .send(RemoteCommand::Close { response })
        .await
        .unwrap();

    driver.commands = receiver;
    let task = tokio::spawn(driver.run(|_| {}));
    closed.await.unwrap().unwrap();
    task.await.unwrap().unwrap();

    let delivered = actor_trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|step| **step == "ingress")
        .count();
    let issued = trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .waits_issued;
    assert_eq!(
        delivered,
        FRAMES,
        "{issued} host waits issued, {delivered} reached `receive_event`, \
         {} dropped with a frame in hand",
        FRAMES - delivered
    );
}

/// The same property over the ingress channel the browser transport owns.
///
/// Owed pull work is polled ahead of ingress, so a write that is already complete when the
/// turn begins takes the turn and abandons the wait that turn just issued. Every frame is on
/// the channel before any of that starts, and the command storm keeps a command ready behind
/// them, so a poll abandoned by either winner has to lose nothing.
#[tokio::test]
async fn every_host_frame_survives_the_turns_that_abandon_their_wait() {
    const FRAMES: usize = 16;

    let (host, signals) = HostIngress::new(FRAMES, 1 << 20);
    for _ in 0..FRAMES {
        assert!(
            host.frame(r#"{"type":"Ping"}"#.to_owned()),
            "the ingress channel refused a frame it had budget for"
        );
    }
    let mut driver = test_driver(
        test_store("remote-ingress-cancel-safety.db"),
        IngressTransport { signals },
    );
    driver.session.connected = true;
    let actor_trace = Arc::clone(&driver.session.actor_trace);

    for index in 0..FRAMES {
        let subscription = format!("owed-{index}");
        driver.subscriptions.writes.stage(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: subscription.clone(),
            write: empty_remote_write(&subscription),
        });
        driver.subscriptions.start_next_write(
            &driver.session,
            &driver.pushes,
            WriteAdmission::Next,
        );
        // The browser store answers a write inline on the worker thread, so by the time the
        // turn that races ingress begins, the write it is racing is already complete.
        driver
            .subscriptions
            .writes
            .active
            .as_mut()
            .expect("the staged write is active")
            .future = Box::pin(future::ready(Ok(empty_pull_result())));
        driver
            .drive_remote_write(WriteAdmission::Next)
            .await
            .unwrap();
    }

    let (commands, receiver) = mpsc::channel(FRAMES + 1);
    #[expect(
        clippy::collection_is_never_read,
        reason = "each receiver keeps its frame's acknowledgement channel open until the test ends"
    )]
    let mut acknowledgements = Vec::new();
    for _ in 0..FRAMES {
        let (response, acked) = oneshot::channel();
        acknowledgements.push(acked);
        commands
            .send(RemoteCommand::ScopeWrite {
                scope: RemoteScope::default(),
                response,
            })
            .await
            .unwrap();
    }
    let (response, closed) = oneshot::channel();
    commands
        .send(RemoteCommand::Close { response })
        .await
        .unwrap();

    driver.commands = receiver;
    let task = tokio::spawn(driver.run(|_| {}));
    closed.await.unwrap().unwrap();
    task.await.unwrap().unwrap();

    let delivered = actor_trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|step| **step == "ingress")
        .count();
    assert_eq!(
        delivered,
        FRAMES,
        "{delivered} of {FRAMES} host frames reached `receive_event`, \
         {} were dropped by a turn that abandoned its wait",
        FRAMES - delivered
    );
}

#[test]
fn merge_rebase_retains_the_durable_envelope_without_early_acceptance() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let store = test_store("remote-merge-rebase.db");
    storage::testkit::envelope_write(&store, "edit", 1, &replay_envelope_json("edit", 1), 1)
        .unwrap();
    storage::testkit::envelope_write(&store, "suffix", 2, &replay_envelope_json("suffix", 2), 2)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);

    let edit = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    let suffix = PushEnvelope::decode(&replay_envelope_json("suffix", 2)).unwrap();
    let (edit_send, edit_result) = oneshot::channel();
    let (suffix_send, suffix_result) = oneshot::channel();
    driver.pushes.inflight.extend([
        InflightPush {
            request_id: 0,
            envelope: Box::new(edit),
            direct: false,
            result: edit_result,
            sent_at: 0,
            consumed_seq: 0,
        },
        InflightPush {
            request_id: 0,
            envelope: Box::new(suffix),
            direct: false,
            result: suffix_result,
            sent_at: 0,
            consumed_seq: 0,
        },
    ]);

    edit_send.send(rebase_push_result("edit")).unwrap();
    let tick = driver.settle().unwrap();

    assert_eq!(tick.push_rebases, 1);
    assert_eq!(tick.push_accepted, 0);
    assert_eq!(tick.pushed, 0);
    assert!(tick.settlements.is_empty(), "rebase is not terminal");

    assert_eq!(driver.pushes.inflight.len(), 1);
    assert!(driver.pushes.replay.is_discarding());
    assert!(driver.pushes.replay.is_waiting_for_remote_write());

    suffix_send.send(rebase_push_result("suffix")).unwrap();
    let drained = driver.settle().unwrap();
    assert_eq!(drained, RemoteTick::default());
    assert!(driver.pushes.inflight.is_empty());
    assert!(!driver.pushes.replay.is_discarding());

    let durable = store.remote().envelope().list(10).unwrap();
    assert_eq!(durable.len(), 2);
    let front = PushEnvelope::decode(&durable[0]).unwrap();
    assert_eq!(front.mutation_id, "edit");
    assert_eq!(front.commit_seq, 1);
}

#[tokio::test]
async fn conflict_drains_the_invalidated_inflight_window_before_dispatching_again() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-conflict-invalidates-window.db");
    storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
        .unwrap();
    storage::testkit::envelope_write(&store, "suffix", 2, &replay_envelope_json("suffix", 2), 2)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let first = PushEnvelope::decode(&replay_envelope_json("first", 1)).unwrap();
    // This suffix models the already-sent merge request whose speculative base depended on
    // the front mutation. Its durable form remains authoritative and is intentionally not
    // rewritten while the original response is still in flight.
    let suffix = PushEnvelope::decode(&merge_envelope_json("suffix", 2, 1)).unwrap();
    let (first_send, first_result) = oneshot::channel();
    let (suffix_send, suffix_result) = oneshot::channel();
    driver.pushes.inflight.extend([
        InflightPush {
            request_id: 0,
            envelope: Box::new(first),
            direct: false,
            result: first_result,
            sent_at: 0,
            consumed_seq: 0,
        },
        InflightPush {
            request_id: 0,
            envelope: Box::new(suffix),
            direct: false,
            result: suffix_result,
            sent_at: 0,
            consumed_seq: 0,
        },
    ]);

    first_send.send(conflict_push_result("first")).unwrap();
    let conflict = driver.settle().unwrap();

    assert_eq!(conflict.push_conflicts, 1);
    assert_eq!(conflict.settlements.len(), 1);
    let settlement = &conflict.settlements[0];
    assert_eq!(settlement.mutation_id, "first");
    assert_eq!(settlement.function, "documents:write");
    assert_eq!(settlement.outcome.as_str(), "conflict");
    assert_eq!(settlement.outcome.code(), Some("EMBEDDED_CONFLICT"));
    assert!(settlement.retained_revisions.is_empty());
    assert!(driver.pushes.replay.is_invalidated());
    assert_eq!(driver.pushes.inflight.len(), 1);
    assert_eq!(store.remote().envelope().list(10).unwrap().len(), 1);

    let dispatched = driver.dispatch().await.unwrap();
    assert_eq!(dispatched.push_attempted, 0);
    assert_eq!(driver.pushes.inflight.len(), 1);
    assert_eq!(sent_mutation_frames(&trace), 0);

    suffix_send.send(rebase_push_result("suffix")).unwrap();
    let rebase = driver.settle().unwrap();
    assert_eq!(rebase.push_rebases, 1);
    assert!(rebase.settlements.is_empty(), "rebase is not terminal");
    assert!(driver.pushes.replay.is_waiting_for_remote_write());
    assert!(!driver.pushes.replay.is_invalidated());
    assert!(driver.pushes.inflight.is_empty());
    assert_eq!(store.remote().envelope().list(10).unwrap().len(), 1);
}

#[tokio::test]
async fn rejected_replay_reuse_rotates_only_the_attempt_and_redispatches_after_the_suffix() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-replay-attempt-rotation.db");
    let front_json = replay_envelope_json("edit", 1);
    storage::testkit::envelope_write(&store, "edit", 1, &front_json, 1).unwrap();
    storage::testkit::envelope_write(&store, "suffix", 2, &replay_envelope_json("suffix", 2), 2)
        .unwrap();
    let front = PushEnvelope::decode(&front_json).unwrap();
    let logical_fingerprint = front.logical_fingerprint.clone();
    let suffix = PushEnvelope::decode(&replay_envelope_json("suffix", 2)).unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    let (front_send, front_result) = oneshot::channel();
    let (suffix_send, suffix_result) = oneshot::channel();
    driver.pushes.inflight.extend([
        InflightPush {
            request_id: 0,
            envelope: Box::new(front),
            direct: false,
            result: front_result,
            sent_at: 0,
            consumed_seq: 0,
        },
        InflightPush {
            request_id: 0,
            envelope: Box::new(suffix),
            direct: false,
            result: suffix_result,
            sent_at: 0,
            consumed_seq: 0,
        },
    ]);

    front_send.send(mutation_reuse_result("rejected")).unwrap();
    let rotated = driver.settle().unwrap();
    assert_eq!(rotated, RemoteTick::default());
    assert!(!driver.pushes.replay.is_waiting_for_remote_write());
    assert!(driver.pushes.replay.is_discarding());
    assert_eq!(driver.pushes.inflight.len(), 1);

    let durable = store.remote().envelope().list(10).unwrap();
    assert_eq!(durable.len(), 2);
    let rotated_front = PushEnvelope::decode(&durable[0]).unwrap();
    assert_eq!(rotated_front.mutation_id, "edit");
    assert_ne!(rotated_front.replay_id, "edit");
    assert!(rotated_front.replay_id.starts_with("replay:"));
    assert_eq!(rotated_front.logical_fingerprint, logical_fingerprint);

    suffix_send.send(rebase_push_result("suffix")).unwrap();
    driver.settle().unwrap();
    assert!(driver.pushes.inflight.is_empty());
    assert!(!driver.pushes.replay.is_discarding());
    assert_eq!(store.remote().envelope().list(10).unwrap().len(), 2);

    driver.session.connected = true;
    let dispatched = driver.dispatch().await.unwrap();
    assert_eq!(dispatched.push_attempted, 2);
    assert_eq!(driver.pushes.inflight.len(), 2);
    assert_eq!(sent_mutation_frames(&trace), 2);

    let envelope = &driver.pushes.inflight[0].envelope;
    assert_eq!(envelope.mutation_id, "edit");
    assert_eq!(envelope.replay_id, rotated_front.replay_id);
}

fn replay_reclaimed_result(consumed_seq: i64) -> FunctionResult {
    FunctionResult::ConvexError(ConvexError {
        message: "Mutation was already settled and reclaimed; its replay cannot run again."
            .to_owned(),
        data: Value::Object(BTreeMap::from([
            (
                "code".to_owned(),
                Value::String("EMBEDDED_REPLAY_RECLAIMED".to_owned()),
            ),
            ("consumedSeq".to_owned(), Value::Int64(consumed_seq)),
        ])),
    })
}

/// A replica restored from an older copy of its store replays what the deployment already
/// settled and reclaimed. It settles those envelopes as reclaimed, takes a fresh replica id, and
/// pushes the rest under it; it never retries into the refusal.
#[tokio::test]
async fn a_reclaimed_replay_rotates_the_replica_and_settles_what_the_deployment_consumed() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-replay-reclaimed.db");
    for (mutation_id, commit_seq) in [("old-1", 1), ("old-2", 2), ("new", 5)] {
        storage::testkit::envelope_write(
            &store,
            mutation_id,
            commit_seq,
            &replay_envelope_json(mutation_id, commit_seq),
            1,
        )
        .unwrap();
    }
    let restored = store.replica().id().unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    let (send, result) = oneshot::channel();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(PushEnvelope::decode(&replay_envelope_json("old-1", 1)).unwrap()),
        direct: false,
        result,
        sent_at: 0,
        consumed_seq: 0,
    });

    send.send(replay_reclaimed_result(2)).unwrap();
    let tick = driver.settle().unwrap();

    assert_ne!(store.replica().id().unwrap(), restored);
    let durable = store.remote().envelope().list(10).unwrap();
    assert_eq!(durable.len(), 1);
    assert_eq!(
        PushEnvelope::decode(&durable[0]).unwrap().mutation_id,
        "new"
    );
    assert_eq!(
        tick.settlements
            .iter()
            .map(|settlement| (settlement.mutation_id.as_str(), settlement.outcome))
            .collect::<Vec<_>>(),
        vec![
            (
                "old-1",
                crate::RemoteMutationOutcome::Rejected(crate::push::RejectionCode::Reclaimed)
            ),
            (
                "old-2",
                crate::RemoteMutationOutcome::Rejected(crate::push::RejectionCode::Reclaimed)
            ),
        ],
    );

    driver.session.connected = true;
    driver.dispatch().await.unwrap();
    assert_eq!(driver.pushes.inflight.len(), 1);
    assert_eq!(driver.pushes.inflight[0].envelope.mutation_id, "new");
    assert_eq!(sent_mutation_frames(&trace), 1);
}

#[test]
fn applied_replay_reuse_fails_closed_without_rotating_the_attempt() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let store = test_store("remote-applied-replay-reuse.db");
    let envelope_json = replay_envelope_json("edit", 1);
    storage::testkit::envelope_write(&store, "edit", 1, &envelope_json, 1).unwrap();
    let envelope = PushEnvelope::decode(&envelope_json).unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    let (send, result) = oneshot::channel();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(envelope),
        direct: false,
        result,
        sent_at: 0,
        consumed_seq: 0,
    });

    send.send(mutation_reuse_result("applied")).unwrap();
    assert!(matches!(
        driver.settle(),
        Err(RemoteError::Protocol(message)) if message.contains("Mutation ID was reused")
    ));
    let durable = store.remote().envelope().list(1).unwrap();
    assert_eq!(PushEnvelope::decode(&durable[0]).unwrap().replay_id, "edit");
}

fn documents_merge_schema() -> storage::StoreSchema {
    storage::StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![storage::TableDef {
            name: "documents".to_owned(),
            placement: storage::TablePlacement::Replicated,
            local_fields: Vec::new(),
            columns: Vec::new(),
            merge_fields: vec![storage::MergeFieldDef {
                field: "body".to_owned(),
                kind: storage::MergeFieldKind::Text,
                optional: false,
                paged: false,
                projection: None,
                member: None,
            }],
            document: None,
            indexes: Vec::new(),
        }],
    }
}

fn documents_merge_store(name: &str) -> Arc<storage::EmbeddedStore> {
    let path = storage::testkit::Scratch::path(name);
    let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    store.setup(&documents_merge_schema()).unwrap();
    store
}

fn documents_page_write(server_id: &str) -> storage::RemotePageWrite {
    storage::RemotePageWrite {
        subscription: "documents:read:{}".to_owned(),
        members: vec![storage::RemoteMember {
            table: "documents".to_owned(),
            server_document_id: server_id.to_owned(),
        }],
        projections: vec![storage::AuthoritativeRow {
            current_node_id: None,
            current_root_id: None,
            local_document_id: None,
            plain_hash: format!("plain:{server_id}"),
            projection_hash: format!("wire:{server_id}"),
            logical_clock: Some(1.0),
            received_time: 5,
            row: Some(format!(r#"{{"_id":"{server_id}","_creationTime":1}}"#)),
            server_document_id: server_id.to_owned(),
            table: "documents".to_owned(),
        }],
        merge: Vec::new(),
        blobs: Vec::new(),
        cursor: Some("documents:1".to_owned()),
        received_time: 5,
        result: None,
    }
}

fn documents_merge_effect_pull(
    server_id: &str,
    effects: Vec<storage::RemoteMergeEffect>,
) -> storage::RemotePageWrite {
    storage::RemotePageWrite {
        subscription: "documents:read:{}".to_owned(),
        members: vec![storage::RemoteMember {
            table: "documents".to_owned(),
            server_document_id: server_id.to_owned(),
        }],
        projections: Vec::new(),
        merge: vec![storage::RemoteMergeChange {
            table: "documents".to_owned(),
            document_id: server_id.to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            epoch: 0,
            lineage: [0x1c; 32],
            checkpoint: None,
            accepted_cursor: effects.last().map(|effect| effect.cursor.clone()),
            effects,
            lazy: false,
        }],
        blobs: Vec::new(),
        cursor: Some("documents:2".to_owned()),
        received_time: 6,
        result: None,
    }
}

#[test]
fn receipt_digest_covers_prepared_merge_bytes_and_distinguishes_equal_cursors() {
    let page =
        documents_merge_effect_pull("srv1", vec![remote_effect("effect", "same", vec![1, 2, 3])]);
    let first = WriteQueue::receipt(&page).unwrap();
    let mut changed = page.clone();
    changed.merge[0].effects[0].payload[0] = 9;
    let second = WriteQueue::receipt(&changed).unwrap();

    assert_eq!(page.cursor, changed.cursor);
    assert_ne!(first.page_id, second.page_id);
}

fn remote_effect(effect_id: &str, cursor: &str, payload: Vec<u8>) -> storage::RemoteMergeEffect {
    storage::RemoteMergeEffect {
        effect_id: effect_id.to_owned(),
        hash: crate::codec::sha256_hex(&payload),
        cursor: cursor.to_owned(),
        payload,
    }
}

#[test]
fn causal_pages_reject_reordered_cursors_and_reused_effect_ids() {
    let first = crate::pull::PullEffect {
        effect_id: "effect-1".to_owned(),
        cursor: "cursor-1".to_owned(),
        bytes: vec![1],
        hash: crate::codec::sha256_hex(&[1]),
    };
    let mut effects = Vec::new();
    append_causal_effects(vec![first.clone()], &mut effects).unwrap();
    let reordered = crate::pull::PullEffect {
        cursor: "cursor-0".to_owned(),
        ..first.clone()
    };
    assert!(append_causal_effects(vec![reordered], &mut effects).is_err());
    let duplicate = crate::pull::PullEffect {
        cursor: "cursor-2".to_owned(),
        ..first
    };
    assert!(append_causal_effects(vec![duplicate], &mut effects).is_err());
    let same_commit = crate::pull::PullEffect {
        effect_id: "effect-2".to_owned(),
        cursor: "cursor-1".to_owned(),
        bytes: vec![2],
        hash: crate::codec::sha256_hex(&[2]),
    };
    append_causal_effects(vec![same_commit], &mut effects)
        .expect("the effects one commit applied share its cursor");
    assert_eq!(effects.len(), 2);
}

/// The deployment pages a tail 512 effects at a time and folds it only once the rewrite is paid
/// for, so the tail of a large document spans pages; the fetch accumulates them all.
#[test]
fn a_tail_spanning_several_hosted_pages_is_accumulated() {
    let mut effects = Vec::new();
    for page in 0..2 {
        let incoming = (0..512)
            .map(|index| crate::pull::PullEffect {
                effect_id: format!("effect-{page}-{index}"),
                cursor: format!("{:020}", page * 512 + index),
                bytes: vec![1],
                hash: crate::codec::sha256_hex(&[1]),
            })
            .collect();
        append_causal_effects(incoming, &mut effects).expect("a tail spanning pages");
    }
    assert_eq!(effects.len(), 1_024);
}

fn checkpoint_chunks(bytes: &[u8], ordinal: usize) -> Vec<crate::pull::CheckpointChunk> {
    bytes
        .iter()
        .enumerate()
        .map(|(offset, byte)| crate::pull::CheckpointChunk {
            ordinal: ordinal + offset,
            bytes: vec![*byte],
            hash: crate::codec::sha256_hex(&[*byte]),
        })
        .collect()
}

#[test]
fn checkpoint_chunks_span_17_33_and_hosted_maximum_boundaries() {
    let chunks = u8::try_from(super::MAX_CHECKPOINT_CHUNKS).unwrap();
    let expected = (0..chunks).collect::<Vec<_>>();
    let mut assembled = Vec::new();
    let mut ordinal = 0;
    let mut chunk_count = 0;

    append_checkpoint_chunks(
        checkpoint_chunks(&expected[..17], 0),
        &mut assembled,
        &mut ordinal,
        &mut chunk_count,
    )
    .unwrap();
    assert_eq!(ordinal, 17);

    append_checkpoint_chunks(
        checkpoint_chunks(&expected[17..33], 17),
        &mut assembled,
        &mut ordinal,
        &mut chunk_count,
    )
    .unwrap();
    assert_eq!(ordinal, 33);

    append_checkpoint_chunks(
        checkpoint_chunks(&expected[33..], 33),
        &mut assembled,
        &mut ordinal,
        &mut chunk_count,
    )
    .unwrap();
    assert_eq!(ordinal, super::MAX_CHECKPOINT_CHUNKS);
    assert_eq!(assembled, expected);

    let mut overflow_bytes = Vec::new();
    let mut overflow_ordinal = 0;
    let mut overflow_count = 0;
    assert!(append_checkpoint_chunks(
        checkpoint_chunks(
            &(0..=u8::try_from(super::MAX_CHECKPOINT_CHUNKS).unwrap()).collect::<Vec<_>>(),
            0,
        ),
        &mut overflow_bytes,
        &mut overflow_ordinal,
        &mut overflow_count,
    )
    .is_err());
}

#[test]
fn checkpoint_chunks_accept_the_full_hosted_compaction_limit() {
    let mut remaining = super::MAX_CHECKPOINT_BYTES;
    let chunks = (0..super::MAX_CHECKPOINT_CHUNKS)
        .map(|ordinal| {
            let size = remaining.min(super::MAX_CHECKPOINT_CHUNK_BYTES);
            remaining -= size;
            let bytes = vec![u8::try_from(ordinal).unwrap(); size];
            crate::pull::CheckpointChunk {
                ordinal,
                hash: crate::codec::sha256_hex(&bytes),
                bytes,
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(remaining, 0);

    let mut assembled = Vec::new();
    let mut ordinal = 0;
    let mut chunk_count = 0;
    append_checkpoint_chunks(chunks, &mut assembled, &mut ordinal, &mut chunk_count).unwrap();
    assert_eq!(ordinal, super::MAX_CHECKPOINT_CHUNKS);
    assert_eq!(assembled.len(), super::MAX_CHECKPOINT_BYTES);
}

fn merge_witness_envelope_json(row_id: &str, witnesses: &serde_json::Value) -> String {
    serde_json::json!({
        "mutationId": "witness",
        "commitSeq": 1,
        "clientRuntime": {
            "schemaHash": "local",
            "moduleGraphHash": "local",
            "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        },
        "functionName": "documents:write",
        "args": {},
        "resultHash": "result",
        "idPaths": [],
        "mutationTime": 1,
        "randomSeed": "seed",
        "localInserts": [],
        "localSchedules": [],
        "inserts": [],
        "reads": [{
            "kind": "point",
            "table": "documents",
            "rowId": row_id,
            "plainHash": "plain:srv1",
            "merge": witnesses,
        }],
        "schedules": [],
        "uploads": [],
        "afterImages": [],
        "merge": [],
        "revisionCheckpoints": [],
    })
    .to_string()
}

#[tokio::test]
async fn a_dispatched_push_carries_the_queued_merge_read_witness_to_the_hosted_wire() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = documents_merge_store("remote-merge-read-witness.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let local_id = storage::testkit::parse_docs(
        &store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap(),
    )[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();
    storage::testkit::envelope_write(
        &store,
        "witness",
        1,
        &merge_witness_envelope_json(
            &local_id,
            &serde_json::json!([
                { "field": "body", "epoch": 4, "cursor": "cursor-7" },
                { "field": "title", "epoch": 0 },
            ]),
        ),
        1,
    )
    .unwrap();

    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;
    driver.dispatch().await.unwrap();
    let prepared = &driver.pushes.inflight[0].envelope;
    let crate::push::BaseVersion::Point { id, merge, .. } = &prepared.read_set[0] else {
        panic!("the queued witness is a point read");
    };
    assert_eq!(id, "srv1", "the point witness is remapped to its hosted id");
    assert_eq!(
        merge,
        &[
            crate::push::MergeReadWitness {
                field: "body".to_owned(),
                epoch: 4,
                cursor: Some("cursor-7".to_owned()),
            },
            crate::push::MergeReadWitness {
                field: "title".to_owned(),
                epoch: 0,
                cursor: None,
            },
        ]
    );

    let args = prepared
        .args(&crate::push::ReplicaId::decode([1; 16]).unwrap(), 0)
        .unwrap();
    let Value::Object(request) = &args["request"] else {
        panic!("the request is an object");
    };
    let Value::Array(reads) = &request["reads"] else {
        panic!("reads is an array");
    };
    let Value::Object(point) = &reads[0] else {
        panic!("the point witness is an object");
    };
    assert_eq!(
        point["merge"],
        Value::Array(vec![
            Value::Object(BTreeMap::from([
                ("field".to_owned(), Value::String("body".to_owned())),
                ("epoch".to_owned(), Value::Float64(4.0)),
                ("cursor".to_owned(), Value::String("cursor-7".to_owned())),
            ])),
            Value::Object(BTreeMap::from([
                ("field".to_owned(), Value::String("title".to_owned())),
                ("epoch".to_owned(), Value::Float64(0.0)),
            ])),
        ])
    );
}

#[tokio::test]
async fn a_dispatched_push_re_witnesses_merge_fields_from_the_local_manifest() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = documents_merge_store("remote-merge-witness-refresh.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let local_id = storage::testkit::parse_docs(
        &store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap(),
    )[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();
    storage::testkit::envelope_write(
        &store,
        "witness",
        1,
        &merge_witness_envelope_json(
            &local_id,
            &serde_json::json!([
                { "field": "body", "epoch": 4, "cursor": "cursor-7" },
                { "field": "title", "epoch": 0 },
            ]),
        ),
        1,
    )
    .unwrap();
    // A pull integrated more of `body` after the group was authored; `title` has no manifest.
    storage::testkit::manifest_write(
        &store,
        &storage::MergeFieldManifest {
            table: "documents".to_owned(),
            row_id: local_id.clone(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            epoch: 4,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: Some("cursor-9".to_owned()),
            checkpoint: None,
            held: true,
        },
    )
    .unwrap();

    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;
    driver.dispatch().await.unwrap();
    let prepared = &driver.pushes.inflight[0].envelope;
    let crate::push::BaseVersion::Point { merge, .. } = &prepared.read_set[0] else {
        panic!("the queued witness is a point read");
    };
    assert_eq!(
        merge,
        &[
            crate::push::MergeReadWitness {
                field: "body".to_owned(),
                epoch: 4,
                cursor: Some("cursor-9".to_owned()),
            },
            crate::push::MergeReadWitness {
                field: "title".to_owned(),
                epoch: 0,
                cursor: None,
            },
        ],
        "the dispatched witness names what the local manifest has integrated, and an unmanifested field keeps its authored witness"
    );
    let queued = store.remote().envelope().list(1).unwrap();
    let queued: serde_json::Value = serde_json::from_str(&queued[0]).unwrap();
    assert_eq!(
        queued["reads"][0]["merge"][0]["cursor"], "cursor-7",
        "the durable envelope keeps the authored witness"
    );
}

fn merge_row_envelope_json(mutation_id: &str, commit_seq: i64, row_id: &str, hash: &str) -> String {
    serde_json::json!({
        "mutationId": mutation_id,
        "commitSeq": commit_seq,
        "clientRuntime": {
            "schemaHash": "local",
            "moduleGraphHash": "local",
            "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        },
        "functionName": "documents:write",
        "args": {},
        "resultHash": "result",
        "idPaths": [],
        "mutationTime": 1,
        "randomSeed": "seed",
        "localInserts": [],
        "localSchedules": [],
        "inserts": [],
        "reads": [],
        "schedules": [],
        "uploads": [],
        "afterImages": [],
        "merge": [{
            "effectId": format!("{mutation_id}:effect"),
            "table": "documents",
            "rowId": row_id,
            "field": "body",
            "kind": "text",
            "hash": hash,
            "actorId": "00000000000000000000000000000001",
            "intent": { "op": "splice", "index": 0, "delete": 0, "insert": "" },
        }],
        "revisionCheckpoints": [],
    })
    .to_string()
}

fn applied_push_result_with_merge(
    mutation_id: &str,
    row_id: &str,
    effect_id: &str,
    cursor: &str,
    hash: &str,
) -> FunctionResult {
    FunctionResult::Value(Value::Object(BTreeMap::from([
        (
            "mutationId".to_owned(),
            Value::String(mutation_id.to_owned()),
        ),
        ("outcome".to_owned(), Value::String("applied".to_owned())),
        ("result".to_owned(), Value::Null),
        ("inserts".to_owned(), Value::Array(Vec::new())),
        ("schedules".to_owned(), Value::Array(Vec::new())),
        ("uploads".to_owned(), Value::Array(Vec::new())),
        ("revisions".to_owned(), Value::Array(Vec::new())),
        (
            "merge".to_owned(),
            Value::Array(vec![Value::Object(BTreeMap::from([
                ("table".to_owned(), Value::String("documents".to_owned())),
                ("rowId".to_owned(), Value::String(row_id.to_owned())),
                ("field".to_owned(), Value::String("body".to_owned())),
                ("kind".to_owned(), Value::String("text".to_owned())),
                ("effectId".to_owned(), Value::String(effect_id.to_owned())),
                ("cursor".to_owned(), Value::String(cursor.to_owned())),
                ("hash".to_owned(), Value::String(hash.to_owned())),
            ]))]),
        ),
        ("authoritative".to_owned(), Value::Array(Vec::new())),
    ])))
}

fn sent_mutation_frames(trace: &Arc<Mutex<TransportTrace>>) -> usize {
    trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .iter()
        .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
        .count()
}

#[tokio::test]
async fn an_envelope_from_an_earlier_release_is_sent_under_the_current_runtime() {
    for (name, schema_hash, module_graph_hash) in [
        ("schema", "prior-schema", "local"),
        ("modules", "local", "prior-modules"),
    ] {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store(&format!("remote-prior-release-envelope-{name}.db"));
        let mut queued: serde_json::Value =
            serde_json::from_str(&replay_envelope_json("queued", 1)).unwrap();
        queued["clientRuntime"]["schemaHash"] = serde_json::Value::String(schema_hash.to_owned());
        queued["clientRuntime"]["moduleGraphHash"] =
            serde_json::Value::String(module_graph_hash.to_owned());
        storage::testkit::envelope_write(&store, "queued", 1, &queued.to_string(), 1).unwrap();
        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;

        driver.dispatch().await.unwrap();

        assert_eq!(sent_mutation_frames(&trace), 1);
        assert!(!driver.pushes.inflight.is_empty());
    }
}

#[tokio::test]
async fn an_envelope_with_an_unknown_contract_is_preserved_and_not_sent() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-newer-protocol-envelope.db");
    let mut queued: serde_json::Value =
        serde_json::from_str(&replay_envelope_json("queued", 1)).unwrap();
    queued["clientRuntime"]["contractId"] = serde_json::json!("sha256:unknown-contract");
    storage::testkit::envelope_write(&store, "queued", 1, &queued.to_string(), 1).unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let error = driver
        .pushes
        .dispatch(&mut driver.session)
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        RemoteError::DeploymentMismatch(message) if message.contains("update the app")
    ));
    assert_eq!(sent_mutation_frames(&trace), 0);
    assert_eq!(
        store.remote().envelope().list(1).unwrap(),
        vec![queued.to_string()]
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one linear scenario reads best unsplit"
)]
async fn merge_rebase_retry_redispatches_the_same_mutation_and_settles_without_a_duplicate_frame() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = documents_merge_store("remote-merge-rebase-retry.db");

    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let page = store
        .doc()
        .page()
        .read(&storage::ReadSpec {
            table: "documents".to_owned(),
            ..storage::ReadSpec::default()
        })
        .unwrap();
    let local_id = storage::testkit::parse_docs(&page)[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let mint = documents_merge_store("remote-merge-rebase-mint.db");
    let initial_payload = storage::testkit::intent_write(
        &mint,
        &storage::FieldAt::new("documents", "seed", "body"),
        storage::MergeFieldKind::Text,
        &storage::MergeOperation::TextSplice {
            index: 0,
            delete: 0,
            insert: "hi".to_owned(),
        },
        1,
    )
    .unwrap();
    let pending = storage::testkit::intent_apply(
        &store,
        &storage::MergeRepositoryIntent {
            effect_id: "edit:effect".to_owned(),
            actor_id: "00000000000000000000000000000001".to_owned(),
            table: "documents".to_owned(),
            row_id: local_id.clone(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            // A splice that inserts nothing and retracts nothing contributes no operation, so
            // there is no group to author and no effect to retry. The rebase this test drives
            // needs a real pending edit.
            intent: storage::MergeRepositoryIntentKind::Operation(
                storage::MergeOperation::TextSplice {
                    index: 0,
                    delete: 0,
                    insert: "z".to_owned(),
                },
            ),
            created_time: 2,
        },
    )
    .unwrap()
    .expect("the splice authors a pending effect");

    let mut envelope: serde_json::Value = serde_json::from_str(&merge_row_envelope_json(
        "edit",
        1,
        &local_id,
        &pending.hash,
    ))
    .unwrap();
    envelope["merge"][0]["intent"] = pending.intent.clone().unwrap();
    envelope["merge"][0]["actorId"] = pending.actor_id.clone().unwrap().into();
    storage::testkit::envelope_write(&store, "edit", 1, &envelope.to_string(), 1).unwrap();

    let mut driver = test_driver(Arc::clone(&store), transport);

    let staged = PushEnvelope::decode(&store.remote().envelope().list(1).unwrap()[0]).unwrap();
    let (edit_send, edit_result) = oneshot::channel();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(staged),
        direct: false,
        result: edit_result,
        sent_at: 0,
        consumed_seq: 0,
    });
    edit_send.send(rebase_push_result("edit")).unwrap();
    let rebase = driver.settle().unwrap();
    assert_eq!(rebase.push_rebases, 1);
    assert!(driver.pushes.inflight.is_empty());
    assert!(driver.pushes.replay.is_waiting_for_remote_write());
    assert_eq!(store.remote().envelope().list(10).unwrap().len(), 1);

    let page = documents_merge_effect_pull(
        "srv1",
        vec![remote_effect("remote:initial", "cursor-1", initial_payload)],
    );
    let receipt = WriteQueue::receipt(&page).unwrap();
    driver.subscriptions.writes.stage(PendingRemoteWrite {
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::Null)),
        subscription: "documents:read:{}".to_owned(),
        write: RemoteWrite::Page(page, receipt),
    });
    driver
        .subscriptions
        .start_next_write(&driver.session, &driver.pushes, WriteAdmission::Next);
    assert!(driver.pushes.replay.is_waiting_for_remote_write());
    driver
        .drive_remote_write(WriteAdmission::Next)
        .await
        .unwrap();
    assert_eq!(
        store
            .merge()
            .manifest()
            .read(&storage::FieldAt::new("documents", &local_id, "body"))
            .unwrap()
            .and_then(|manifest| manifest.accepted_cursor),
        Some("cursor-1".to_owned()),
        "the authoritative pull advances the accepted append cursor"
    );
    assert!(!driver.pushes.replay.is_waiting_for_remote_write());
    driver.session.connected = true;

    driver.dispatch().await.unwrap();

    assert_eq!(driver.pushes.inflight.len(), 1);
    let prepared = &driver.pushes.inflight[0].envelope;
    assert_eq!(prepared.mutation_id, "edit");
    assert_eq!(prepared.commit_seq, 1);
    assert_eq!(prepared.merge.len(), 1);
    let prepared_hash = prepared.merge[0].hash.clone();
    let prepared_row_id = prepared.merge[0].row_id.clone();
    let prepared_effect_id = prepared.merge[0].effect_id.clone();
    assert_eq!(
        sent_mutation_frames(&trace),
        1,
        "re-dispatch sends exactly one mutation frame for the retained envelope"
    );

    let request_id = trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .iter()
        .find_map(|message| match message {
            ClientMessage::Mutation { request_id, .. } => Some(*request_id),
            _ => None,
        })
        .expect("re-dispatch emits a mutation frame");
    trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .events
        .extend(covering_mutation_events(
            request_id,
            applied_push_result_with_merge(
                "edit",
                &prepared_row_id,
                &prepared_effect_id,
                "cursor-2",
                &prepared_hash,
            ),
        ));

    driver.receive_once(Duration::ZERO).await.unwrap();
    driver.receive_once(Duration::ZERO).await.unwrap();

    assert!(
        driver.pushes.inflight.is_empty(),
        "the applied settlement drains the retained envelope from the inflight window"
    );
    assert!(
        store.remote().envelope().list(10).unwrap().is_empty(),
        "the durable envelope is removed once the retry settles applied"
    );
    assert_eq!(
        store
            .merge()
            .manifest()
            .read(&storage::FieldAt::new("documents", &local_id, "body"))
            .unwrap()
            .and_then(|manifest| manifest.accepted_cursor),
        Some("cursor-1".to_owned()),
        "a settlement places the own effect but observes nothing; only a pull advances the cursor"
    );
    assert_eq!(
        sent_mutation_frames(&trace),
        1,
        "no duplicate mutation frame is sent beyond the single legitimate re-dispatch"
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one linear scenario reads best unsplit"
)]
async fn applied_merge_replay_drains_after_pull_already_observed_the_accepted_head() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = documents_merge_store("remote-merge-applied-replay-observed.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let local_id = storage::testkit::parse_docs(
        &store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap(),
    )[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let mint = documents_merge_store("remote-merge-applied-replay-mint.db");
    let initial_payload = storage::testkit::intent_write(
        &mint,
        &storage::FieldAt::new("documents", "seed", "body"),
        storage::MergeFieldKind::Text,
        &storage::MergeOperation::TextSplice {
            index: 0,
            delete: 0,
            insert: "hi".to_owned(),
        },
        1,
    )
    .unwrap();
    store
        .remote()
        .page()
        .write(&documents_merge_effect_pull(
            "srv1",
            vec![remote_effect("remote:initial", "cursor-1", initial_payload)],
        ))
        .unwrap();
    let pending = storage::testkit::intent_apply(
        &store,
        &storage::MergeRepositoryIntent {
            effect_id: "edit:effect".to_owned(),
            actor_id: "00000000000000000000000000000001".to_owned(),
            table: "documents".to_owned(),
            row_id: local_id.clone(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            intent: storage::MergeRepositoryIntentKind::Operation(
                storage::MergeOperation::TextSplice {
                    index: 2,
                    delete: 0,
                    insert: "!".to_owned(),
                },
            ),
            created_time: 2,
        },
    )
    .unwrap()
    .expect("the splice authors a pending effect");
    let mut envelope: serde_json::Value = serde_json::from_str(&merge_row_envelope_json(
        "edit",
        1,
        &local_id,
        &pending.hash,
    ))
    .unwrap();
    envelope["merge"][0]["intent"] = pending.intent.clone().unwrap();
    envelope["merge"][0]["actorId"] = pending.actor_id.clone().unwrap().into();
    storage::testkit::envelope_write(&store, "edit", 1, &envelope.to_string(), 1).unwrap();
    store
        .remote()
        .page()
        .write(&documents_merge_effect_pull(
            "srv1",
            vec![remote_effect("edit:effect", "cursor-2", pending.payload)],
        ))
        .unwrap();

    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;
    driver.dispatch().await.unwrap();
    let prepared = &driver.pushes.inflight[0].envelope;
    let row_id = prepared.merge[0].row_id.clone();
    let effect_id = prepared.merge[0].effect_id.clone();
    let request_id = trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .iter()
        .find_map(|message| match message {
            ClientMessage::Mutation { request_id, .. } => Some(*request_id),
            _ => None,
        })
        .expect("dispatch emits one mutation frame");
    trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .events
        .extend(covering_mutation_events(
            request_id,
            applied_push_result_with_merge(
                "edit",
                &row_id,
                &effect_id,
                "cursor-2",
                &prepared.merge[0].hash,
            ),
        ));

    driver.receive_once(Duration::ZERO).await.unwrap();
    driver.receive_once(Duration::ZERO).await.unwrap();

    assert!(store.remote().envelope().list(10).unwrap().is_empty());
    assert_eq!(
        store
            .merge()
            .manifest()
            .read(&storage::FieldAt::new("documents", &local_id, "body"))
            .unwrap()
            .and_then(|manifest| manifest.accepted_cursor),
        Some("cursor-2".to_owned()),
        "settling after a pull is an exact no-op"
    );
}

fn documents_checkpoint_result(
    server_id: &str,
    checkpoint_id: &str,
    epoch: i64,
    checkpoint: &[u8],
    through_cursor: Option<&str>,
) -> Value {
    Value::try_from(serde_json::json!({
            "members": [{ "table": "documents", "rowId": server_id }],
            "changes": [],
            "merge": [{
                "table": "documents",
                "rowId": server_id,
                "field": "body",
                "kind": "text",
                "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
                "epoch": epoch,
                "checkpoint": {
                    "id": checkpoint_id,
                    "epoch": epoch,
                    "throughCursor": through_cursor,
                    "bytes": checkpoint.len(),
                    "hash": crate::codec::sha256_hex(checkpoint),
                },
                "latestCursor": through_cursor,
            }],
    }))
    .unwrap()
}

#[expect(
    clippy::too_many_arguments,
    reason = "the fixture mirrors one complete causal checkpoint page"
)]
fn checkpoint_page(
    checkpoint_id: &str,
    epoch: i64,
    checkpoint: &[u8],
    through_cursor: Option<&str>,
    chunks: &serde_json::Value,
    effects: &serde_json::Value,
    continue_cursor: Option<&str>,
    is_done: bool,
) -> Value {
    Value::try_from(serde_json::json!({
            "checkpoint": {
                "id": checkpoint_id,
                "epoch": epoch,
                "throughCursor": through_cursor,
                "bytes": checkpoint.len(),
                "hash": crate::codec::sha256_hex(checkpoint),
            },
            "chunks": chunks,
            "effects": effects,
            "continueCursor": continue_cursor,
            "isDone": is_done,
    }))
    .unwrap()
}

/// Two resumed chunks of checkpoint A, the stale outcome its deleted tail produces, and the one
/// complete page of the live checkpoint C the client must restart from.
fn stale_checkpoint_pages(a: &[u8], c: &[u8]) -> VecDeque<Value> {
    VecDeque::from([
        checkpoint_page(
            "checkpoint-a",
            0,
            a,
            None,
            &serde_json::json!([{
                "ordinal": 0,
                "bytes": { "$bytes": "AQI=" },
                "hash": crate::codec::sha256_hex(&a[..2]),
            }]),
            &serde_json::json!([]),
            Some("chunk:0"),
            false,
        ),
        checkpoint_page(
            "checkpoint-a",
            0,
            a,
            None,
            &serde_json::json!([{
                "ordinal": 1,
                "bytes": { "$bytes": "AwQ=" },
                "hash": crate::codec::sha256_hex(&a[2..]),
            }]),
            &serde_json::json!([]),
            Some("chunk:1"),
            false,
        ),
        Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap(),
        checkpoint_page(
            "checkpoint-c",
            0,
            c,
            None,
            &serde_json::json!([{
                "ordinal": 0,
                "bytes": { "$bytes": "BQYH" },
                "hash": crate::codec::sha256_hex(c),
            }]),
            &serde_json::json!([]),
            None,
            true,
        ),
    ])
}

/// Once payload deletion has advanced A through B to C, resuming A may observe that its immutable tail
/// is gone. The stale outcome must discard only A's partial bytes, refresh the live query, and
/// stage C; it must not enter `last_failed_result` or repeatedly request A.
#[tokio::test]
async fn a_stale_checkpoint_restarts_from_the_live_checkpoint() {
    let a = [1u8, 2, 3, 4];
    let c = [5u8, 6, 7];
    let result_a = documents_checkpoint_result("srv1", "checkpoint-a", 0, &a, None);
    let result_c = documents_checkpoint_result("srv1", "checkpoint-c", 0, &c, None);
    let mut query_results = stale_checkpoint_pages(&a, &c);
    query_results.push_front(result_c.clone());
    let trace = Arc::new(Mutex::new(TransportTrace {
        query_results,
        state_version: Some(StateVersion::initial()),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport { trace };
    let store = documents_merge_store("remote-stale-checkpoint-restart.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let mut driver = test_driver(store, transport);
    driver.session.connected = true;
    let descriptor = RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({}),
        result_cache_key: String::new(),
        cursor: None,
    };
    let key = super::remote_subscription_key(&descriptor).unwrap();
    let subscriber_id = driver.session.base.subscribe(
        RemoteFunction::parse(&descriptor.pull_fn)
            .unwrap()
            .into_udf_path(),
        crate::pull::args(&driver.session.config.runtime, &descriptor.pull_args).unwrap(),
    );
    driver
        .subscriptions
        .scope
        .subscriptions
        .push(descriptor.clone());
    driver.subscriptions.active.push(PullSubscription {
        last_result: None,
        last_failed_result: None,
        key: key.clone(),
        subscriber_id,
        cursor: None,
    });

    let tick = driver
        .enqueue_result(FunctionResult::Value(result_a), &key)
        .await
        .unwrap();
    assert_eq!(tick.pull_diagnostics, 0);
    assert!(
        driver.subscriptions.active[0].last_failed_result.is_none(),
        "a stale retained prefix is a restart signal, not a quarantined manifest"
    );
    let staged = driver
        .subscriptions
        .writes
        .pending
        .get(&key)
        .expect("the refreshed C manifest should be staged");
    assert_eq!(
        staged.result.as_ref(),
        Some(&FunctionResult::Value(result_c))
    );
    let RemoteWrite::Page(write, _) = &staged.write else {
        panic!("expected a staged page write");
    };
    assert_eq!(write.merge[0].epoch, 0);
}

/// Every one-shot pull query the driver put on the wire.
fn pull_queries_issued(trace: &Arc<Mutex<TransportTrace>>) -> usize {
    trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
        .iter()
        .flat_map(|message| match message {
            ClientMessage::ModifyQuerySet { modifications, .. } => modifications.iter(),
            _ => [].iter(),
        })
        .filter(|modification| matches!(modification, QuerySetModification::Add(_)))
        .count()
}

/// A retained live manifest whose merge prefix the client can never reconcile — the production
/// shape after the component tables were wiped, where the live manifest still names a checkpoint
/// whose history no longer exists, so the checkpoint pull comes back stale and refreshing the
/// live query returns the very same manifest — must be reported once and then held, not
/// re-attempted on every pull tick. The pre-fix driver returned this permanent failure straight
/// out of `pull()`, so each tick re-issued a fresh one-shot checkpoint pull (~9 `embedded:pull`
/// per second in prod) that never converged. This pins the terminal-diagnostic gate.
#[tokio::test]
async fn an_unsatisfiable_live_manifest_is_reported_once_and_not_re_attempted() {
    let checkpoint = [1u8, 2, 3];
    let manifest = documents_checkpoint_result("srv1", "checkpoint-wiped", 0, &checkpoint, None);
    let trace = Arc::new(Mutex::new(TransportTrace {
        query_results: VecDeque::from([
            manifest.clone(),
            Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap(),
            manifest.clone(),
        ]),
        state_version: Some(StateVersion::initial()),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = documents_merge_store("remote-unsatisfiable-manifest.db");
    let page = documents_page_write("srv1");
    store.remote().page().write(&page).unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let subscription = RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({}),
        result_cache_key: String::new(),
        cursor: None,
    };
    let key = super::remote_subscription_key(&subscription).unwrap();
    let subscriber_id = driver.session.base.subscribe(
        crate::protocol::pull_function().unwrap().into_udf_path(),
        crate::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
    );
    driver.subscriptions.scope = RemoteScope {
        subscriptions: vec![subscription],
    };
    driver.subscriptions.active.push(PullSubscription {
        last_result: None,
        last_failed_result: None,
        key: key.clone(),
        subscriber_id,
        cursor: None,
    });

    let result = FunctionResult::Value(manifest);

    let first = driver
        .enqueue_result(result.clone(), &key)
        .await
        .expect("a permanent apply failure must not surface as a driver error");
    assert_eq!(
        first.pull_diagnostics, 1,
        "the first unsatisfiable manifest is reported exactly once",
    );
    assert!(
        driver.subscriptions.writes.pending.is_empty(),
        "a failed manifest stages no projection and retains prior accepted state",
    );
    assert_eq!(
        driver.subscriptions.active[0].last_failed_result.as_ref(),
        Some(&result),
        "the unsatisfiable manifest is quarantined against re-delivery",
    );
    assert!(
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .query_results
            .is_empty(),
        "the manifest was genuinely attempted: a stale checkpoint pull and one live refresh",
    );
    let attempted = pull_queries_issued(&trace);

    let second = driver
        .enqueue_result(result.clone(), &key)
        .await
        .expect("re-delivery of the same manifest must stay a no-op");
    assert_eq!(
        second.pull_diagnostics, 0,
        "an unchanged failed manifest is held, not re-attempted every tick",
    );
    assert_eq!(
        second,
        crate::RemoteTick::default(),
        "no work repeats on re-delivery"
    );
    assert_eq!(
        pull_queries_issued(&trace),
        attempted,
        "a held manifest puts no further pull query on the wire",
    );
    assert_eq!(
        driver.pending_read().unwrap(),
        RemotePending {
            refused: 1,
            ..RemotePending::default()
        },
        "a held manifest is reported as refused, not as scope the driver still owes",
    );
}

/// A capability query that throws — its row deleted on the deployment while a device still
/// subscribes to it — is re-run by Convex on every change to what it read, each time with a
/// message naming a fresh request. It is one refusal: reported once, held through re-runs that
/// still throw, and released the moment the query returns a value again.
#[tokio::test]
async fn a_throwing_subscription_is_held_until_it_returns_a_value() {
    let trace = Arc::new(Mutex::new(TransportTrace {
        state_version: Some(StateVersion::initial()),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = converged_documents_store("remote-throwing-subscription");
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let subscription = RemoteSubscription {
        pull_fn: "documents:body".to_owned(),
        pull_args: serde_json::json!({ "id": "srv1" }),
        result_cache_key: String::new(),
        cursor: None,
    };
    let key = super::remote_subscription_key(&subscription).unwrap();
    let subscriber_id = driver.session.base.subscribe(
        crate::protocol::pull_function().unwrap().into_udf_path(),
        crate::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
    );
    driver.subscriptions.scope = RemoteScope {
        subscriptions: vec![subscription],
    };
    driver.subscriptions.active.push(PullSubscription {
        last_result: None,
        last_failed_result: None,
        key: key.clone(),
        subscriber_id,
        cursor: None,
    });
    let thrown = |request: &str| {
        FunctionResult::ErrorMessage(format!(
            "[Request ID: {request}] Server Error\nUncaught Error: Document not found."
        ))
    };

    let first = driver
        .enqueue_result(thrown("a"), &key)
        .await
        .expect("a throwing query is a diagnostic, not a driver failure");
    assert_eq!(first.pull_diagnostics, 1);
    assert!(first
        .pull_error
        .as_deref()
        .is_some_and(|error| error.contains("Document not found")));
    assert_eq!(driver.pending_read().unwrap().refused, 1);
    let released = driver
        .subscriptions
        .writes
        .pending
        .get(&key)
        .expect("a throwing query stages the page that releases what it claimed");
    match &released.write {
        RemoteWrite::Page(page, _) => {
            assert!(
                page.members.is_empty(),
                "a query that throws claims no rows"
            );
            let result = page
                .result
                .as_ref()
                .expect("the result edges the last value held are released with the members");
            assert_eq!(String::from_utf8_lossy(&result.paths), "[]");
        }
        RemoteWrite::SubscriptionDelete { .. } => panic!("the subscription itself stays"),
    }
    driver.subscriptions.writes.pending.clear();
    driver.subscriptions.writes.order.clear();

    let rerun = driver.enqueue_result(thrown("b"), &key).await.unwrap();
    assert_eq!(
        rerun,
        crate::RemoteTick::default(),
        "a re-run that still throws is held, whatever request it names",
    );
    assert_eq!(driver.pending_read().unwrap().refused, 1);

    let released = driver
        .enqueue_result(
            FunctionResult::Value(documents_converged_result("srv1", "cursor-1")),
            &key,
        )
        .await
        .unwrap();
    assert_eq!(released.pull_diagnostics, 0);
    assert_eq!(
        driver.pending_read().unwrap().refused,
        0,
        "a value releases the hold"
    );
}

/// A live manifest naming the exact epoch and cursor the store has already accepted.
fn documents_converged_result(server_id: &str, cursor: &str) -> Value {
    Value::try_from(serde_json::json!({
            "members": [{ "table": "documents", "rowId": server_id }],
            "changes": [],
            "merge": [{
                "table": "documents",
                "rowId": server_id,
                "field": "body",
                "kind": "text",
                "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
                "epoch": 0,
                "latestCursor": cursor,
            }],
    }))
    .unwrap()
}

/// A store holding `srv1` with its `body` field accepted through `cursor-1` at epoch 0 — the
/// warm, fully converged shape a reload opens onto.
fn converged_documents_store(name: &str) -> Arc<storage::EmbeddedStore> {
    let store = documents_merge_store(name);
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let mint = documents_merge_store(&format!("{name}-mint"));
    let payload = storage::testkit::intent_write(
        &mint,
        &storage::FieldAt::new("documents", "seed", "body"),
        storage::MergeFieldKind::Text,
        &storage::MergeOperation::TextSplice {
            index: 0,
            delete: 0,
            insert: "hi".to_owned(),
        },
        1,
    )
    .unwrap();
    store
        .remote()
        .page()
        .write(&documents_merge_effect_pull(
            "srv1",
            vec![remote_effect("remote:initial", "cursor-1", payload)],
        ))
        .unwrap();
    store
}

/// the rule for the merge lane. A fresh driver has no `last_result` — the reload
/// shape — so acceptance derived from the last wire message is empty there and every already
/// converged field re-pulled its causal history to rediscover what the local manifest already
/// said. On a warm store that is the whole reconnect cost: one serial hosted round trip per
/// field, none of which can change anything. The local manifest read must settle it instead.
#[tokio::test]
async fn a_converged_field_costs_no_round_trip_on_a_fresh_driver() {
    let store = converged_documents_store("remote-converged-merge-fresh-driver.db");
    let local_id = store
        .id()
        .local()
        .read("documents", "srv1")
        .unwrap()
        .unwrap();
    let manifest = store
        .merge()
        .manifest()
        .read(&storage::FieldAt::new("documents", &local_id, "body"))
        .unwrap()
        .expect("the seeded field has a durable manifest");
    assert_eq!(manifest.epoch, 0);
    assert_eq!(manifest.accepted_cursor, Some("cursor-1".to_owned()));

    // A query with no queued result loops to `wait_for_query_result_with_tick`'s deadline, so a
    // regression here would show up as a 30s hang rather than as this test's count assertion.
    // Every follow-up the driver could ask for is queued to keep the failure an assertion.
    let empty_causal_page = Value::try_from(serde_json::json!({
        "effects": [],
        "continueCursor": null,
        "isDone": true,
    }))
    .unwrap();
    let trace = Arc::new(Mutex::new(TransportTrace {
        query_results: VecDeque::from([
            empty_causal_page.clone(),
            empty_causal_page.clone(),
            empty_causal_page.clone(),
            empty_causal_page,
        ]),
        state_version: Some(StateVersion::initial()),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;
    let descriptor = RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({}),
        result_cache_key: String::new(),
        cursor: None,
    };
    let key = super::remote_subscription_key(&descriptor).unwrap();
    let subscriber_id = driver.session.base.subscribe(
        crate::protocol::pull_function().unwrap().into_udf_path(),
        crate::pull::args(&driver.session.config.runtime, &descriptor.pull_args).unwrap(),
    );
    driver
        .subscriptions
        .scope
        .subscriptions
        .push(descriptor.clone());
    driver.subscriptions.active.push(PullSubscription {
        last_result: None,
        last_failed_result: None,
        key: key.clone(),
        subscriber_id,
        cursor: None,
    });

    let tick = driver
        .enqueue_result(
            FunctionResult::Value(documents_converged_result("srv1", "cursor-1")),
            &key,
        )
        .await
        .unwrap();

    assert_eq!(tick.pull_diagnostics, 0);
    assert_eq!(
        pull_queries_issued(&trace),
        0,
        "a field the durable manifest already accepted costs no hosted round trip",
    );
    let staged = driver
        .subscriptions
        .writes
        .pending
        .get(&key)
        .expect("the converged page still stages its membership");
    let RemoteWrite::Page(page, _) = &staged.write else {
        panic!("the converged result stages a page write");
    };
    assert!(
        page.merge.is_empty(),
        "a converged field stages no merge change",
    );
}

/// A live manifest naming `fields` distinct rows, each with one unconverged `body` field, so
/// every one of them needs its own hosted causal history request.
fn documents_many_merge_result(fields: usize) -> Value {
    Value::try_from(serde_json::json!({
        "members": (0..fields)
            .map(|index| serde_json::json!({
                "table": "documents",
                "rowId": format!("srv{index}"),
            }))
            .collect::<Vec<_>>(),
        "changes": [],
        "merge": (0..fields)
            .map(|index| serde_json::json!({
                "table": "documents",
                "rowId": format!("srv{index}"),
                "field": "body",
                "kind": "text",
                "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
                "epoch": 0,
                "latestCursor": format!("cursor-{index}"),
            }))
            .collect::<Vec<_>>(),
    }))
    .unwrap()
}

fn causal_page(continue_cursor: Option<&str>, is_done: bool) -> Value {
    Value::try_from(serde_json::json!({
        "effects": [],
        "continueCursor": continue_cursor,
        "isDone": is_done,
    }))
    .unwrap()
}

fn prefetch_driver(
    name: &str,
    query_results: VecDeque<Value>,
) -> (TraceDriver, Arc<Mutex<TransportTrace>>) {
    let trace = Arc::new(Mutex::new(TransportTrace {
        query_results,
        state_version: Some(StateVersion::initial()),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let mut driver = test_driver(documents_merge_store(name), transport);
    driver.session.connected = true;
    (driver, trace)
}

fn prefetch_descriptor() -> RemoteSubscription {
    RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({}),
        result_cache_key: String::new(),
        cursor: None,
    }
}

/// Every `QuerySetModification` the driver put on the wire, by kind.
fn query_set_modifications(trace: &Arc<Mutex<TransportTrace>>) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for message in &trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .sent
    {
        let ClientMessage::ModifyQuerySet { modifications, .. } = message else {
            continue;
        };
        for modification in modifications {
            match modification {
                QuerySetModification::Add(_) => added += 1,
                QuerySetModification::Remove { .. } => removed += 1,
            }
        }
    }
    (added, removed)
}

/// A page's merge history was fetched one field at a time, so a fresh replica's first pull cost
/// one hosted round trip per field in series — 40 fields at the observed ~0.78s each is longer
/// than every budget in play, and no tick ever arrived. The window keeps at most
/// `MAX_CONCURRENT_HISTORY_REQUESTS` requests outstanding and refills as each one lands, so the
/// same page costs that many waves instead. The cap is the load contract the hosted deployment
/// is owed, and it must hold across a field that pages more than once and across the abort a
/// failing field forces.
#[tokio::test]
async fn eight_concurrent_history_requests_stay_capped() {
    // `wait_for_query_result_with_tick` loops to its deadline when no result is queued, so a
    // starved request fails this test by a 30s hang rather than by assertion. The schedule is
    // exact: eight requests open, then one refill per landed page, continuations first.
    let mut query_results = (0..41).map(|_| causal_page(None, true)).collect::<Vec<_>>();
    query_results[3] = causal_page(Some("continue-3"), false);
    query_results[21] = Value::try_from(serde_json::json!({
        "effects": [],
        "continueCursor": null,
        "isDone": "not a boolean",
    }))
    .unwrap();
    let (mut driver, trace) = prefetch_driver(
        "remote-prefetch-window-cap.db",
        VecDeque::from(query_results),
    );

    let Err(error) = driver
        .subscriptions
        .prepare_result(
            &mut driver.session,
            &mut driver.pushes,
            FunctionResult::Value(documents_many_merge_result(40)),
            "documents:read:{}",
            &prefetch_descriptor(),
        )
        .await
    else {
        panic!("the malformed history page must abort the page");
    };
    assert!(
        matches!(error, RemoteError::Protocol(_)),
        "the failing field's decode error propagates: {error}",
    );

    assert!(
        !driver.subscriptions.history.window_trace.is_empty(),
        "the window ran at least one refill round",
    );
    for (window, queued) in &driver.subscriptions.history.window_trace {
        assert!(
            *window <= super::MAX_CONCURRENT_HISTORY_REQUESTS,
            "the window never exceeds its cap: {window} outstanding",
        );
        assert_eq!(
            *window,
            (window + queued).min(super::MAX_CONCURRENT_HISTORY_REQUESTS),
            "the window refills to the cap while any field is still queued",
        );
    }
    assert_eq!(
        driver
            .subscriptions
            .history
            .window_trace
            .iter()
            .map(|(window, _)| *window)
            .max(),
        Some(super::MAX_CONCURRENT_HISTORY_REQUESTS),
        "the window reached its cap rather than merely staying under it",
    );
    let (added, removed) = query_set_modifications(&trace);
    assert_eq!(
        added, 29,
        "eight requests opened the page and one refilled behind each of the 21 pages that \
         landed before the failing one was harvested",
    );
    assert_eq!(
        added, removed,
        "the 22 harvested requests and the 7 the abort retired balance the window to zero",
    );
    assert!(
        driver.subscriptions.history.inflight.is_empty(),
        "the abort retired the whole window",
    );
}

/// The window is driver-owned so that every exit path retires it. A field that fails mid-window
/// leaves seven hosted subscriptions open; leaking them would keep the deployment computing
/// results nothing will ever read, and would leave the driver's next page counting against a
/// window it cannot see.
#[tokio::test]
async fn a_prefetch_error_unsubscribes_every_outstanding_request() {
    let mut query_results = (0..8).map(|_| causal_page(None, true)).collect::<Vec<_>>();
    query_results[2] = Value::try_from(serde_json::json!({
        "effects": [],
        "continueCursor": null,
        "isDone": "not a boolean",
    }))
    .unwrap();
    let (mut driver, trace) = prefetch_driver(
        "remote-prefetch-error-drains.db",
        VecDeque::from(query_results),
    );

    let Err(error) = driver
        .subscriptions
        .prepare_result(
            &mut driver.session,
            &mut driver.pushes,
            FunctionResult::Value(documents_many_merge_result(8)),
            "documents:read:{}",
            &prefetch_descriptor(),
        )
        .await
    else {
        panic!("the third field's malformed page must abort the page");
    };
    assert!(
        matches!(error, RemoteError::Protocol(_)),
        "the failure propagates once, as itself: {error}",
    );

    let (added, removed) = query_set_modifications(&trace);
    assert_eq!(added, 8, "the whole page opened one request per field");
    assert_eq!(
        removed, 8,
        "five outstanding requests were retired alongside the three that landed",
    );
    assert!(
        driver.subscriptions.history.inflight.is_empty(),
        "no subscriber id outlives the aborted window",
    );
}

/// A page's history costs one round trip per field against a membership the app query recomputes
/// on each one, so a page of the newest N rows loses its Nth row to any concurrent insert —
/// including the puller's own. That row's causal read answers `stale`, and the page must restart
/// against the membership that now holds. The checkpoint branch already had this; a field with
/// no checkpoint reaches the same restart through the same signal, and without it one evicted
/// row fails the whole pull and strands every other row the page carried.
#[tokio::test]
async fn a_stale_causal_field_restarts_from_the_live_membership() {
    let mut query_results = (0..4)
        .map(|_| causal_page(None, true))
        .collect::<VecDeque<_>>();
    query_results[3] = Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap();
    let refreshed = documents_many_merge_result(3);
    query_results.push_back(refreshed.clone());
    query_results.extend((0..3).map(|_| causal_page(None, true)));
    let (mut driver, _trace) = prefetch_driver("remote-stale-causal-restart.db", query_results);

    let (page, prepared, result) = driver
        .subscriptions
        .prepare_result(
            &mut driver.session,
            &mut driver.pushes,
            FunctionResult::Value(documents_many_merge_result(4)),
            "documents:read:{}",
            &prefetch_descriptor(),
        )
        .await
        .expect("an evicted row is a restart signal, not a pull failure");

    assert_eq!(result, FunctionResult::Value(refreshed));
    assert_eq!(
        page.members.len(),
        3,
        "the restart adopts the live membership"
    );
    assert_eq!(
        prepared.len(),
        3,
        "every field of the refreshed page resolved after the restart",
    );
}

/// The turn that waits for a page's merge history is pumping the same socket every mutation
/// response arrives on, so a durable replay can settle inside that wait. The settlement is
/// committed before the wait returns and its tick is the only carrier for the verdict the
/// application is waiting on, the tables it changed, and the counters it produced — and the
/// prefetch loop has no tick of its own to return it on. Dropping it loses all of that
/// permanently, because nothing re-derives a settlement that already committed.
#[tokio::test]
async fn a_settlement_taken_while_the_prefetch_window_waits_is_carried_to_the_next_tick() {
    let store = documents_merge_store("remote-carried-settlement.db");
    storage::testkit::envelope_write(&store, "settled", 1, &replay_envelope_json("settled", 1), 1)
        .unwrap();
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        mutation_settlements: VecDeque::from([applied_push_result("settled")]),
        query_results: (0..2).map(|_| causal_page(None, true)).collect(),
        state_version: Some(StateVersion::initial()),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let mut driver = test_driver(store, transport);
    driver.session.connected = true;
    let pushed = driver
        .pull_ready_interruptible(false, || false)
        .await
        .unwrap();
    assert_eq!(pushed.push_attempted, 1, "the replay is inflight");
    assert_eq!(
        pushed.push_accepted, 0,
        "its response has not been read yet",
    );

    driver
        .subscriptions
        .prepare_result(
            &mut driver.session,
            &mut driver.pushes,
            FunctionResult::Value(documents_many_merge_result(2)),
            "documents:read:{}",
            &prefetch_descriptor(),
        )
        .await
        .expect("the page resolves every field");

    let mut tick = RemoteTick::default();
    driver.tick_release(&mut tick).unwrap();
    assert_eq!(
        tick.push_accepted, 1,
        "the settlement the window took off the socket is reported",
    );
    assert_eq!(
        tick.settlements.len(),
        1,
        "and the verdict the application waits on rides with it",
    );

    let mut again = RemoteTick::default();
    driver.tick_release(&mut again).unwrap();
    assert_eq!(again.push_accepted, 0, "carried work is reported once");
    assert!(again.settlements.is_empty(), "and its settlement once");
}

fn result_driver(name: &str) -> TraceDriver {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store(name), transport);
    driver.subscriptions.scope = RemoteScope {
        subscriptions: vec![RemoteSubscription {
            pull_fn: "stats:list".to_owned(),
            pull_args: serde_json::json!({ "owner": "a" }),
            result_cache_key: "ts-authoritative-stats-key".to_owned(),
            cursor: None,
        }],
    };
    driver
}

fn live_result_value(skeleton: &serde_json::Value, rows: &serde_json::Value) -> Value {
    Value::try_from(serde_json::json!({
        "members": [],
        "changes": [],
        "merge": [],
        "result": skeleton,
        "resultRows": rows,
    }))
    .unwrap()
}

fn assemble_result_pull(driver: &mut TraceDriver, value: Value) -> storage::RemotePageWrite {
    let key = super::remote_subscription_key(&driver.subscriptions.scope.subscriptions[0]).unwrap();
    let page = crate::pull::PullPage::decode(value.clone()).unwrap();
    let prepared = driver
        .subscriptions
        .prepare_write(
            &driver.session,
            page,
            Vec::new(),
            FunctionResult::Value(value),
            &key,
        )
        .unwrap();
    let RemoteWrite::Page(pull, _) = prepared.write else {
        panic!("a live pull prepares a page write");
    };
    pull
}

#[tokio::test]
async fn a_live_pull_result_writes_a_retained_entry_inside_the_page_transaction() {
    let mut driver = result_driver("remote-result-write.db");
    let pull = assemble_result_pull(
        &mut driver,
        live_result_value(
            &serde_json::json!({ "latest": null, "total": 42 }),
            &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j57" }]),
        ),
    );
    let entry = *pull
        .result
        .clone()
        .expect("the page carries a result entry");
    driver.db().remote().page().write(&pull).unwrap();

    let stored = driver.db().result().read(&entry.key).unwrap().unwrap();
    // The page transaction owns the entry's edges, so the stored blob carries the page
    // membership beside the addresses the driver assembled.
    assert_eq!(
        stored,
        storage::ResultEntry {
            paths:
                br#"{"rows":[{"path":"/latest","rowId":"j57","table":"documents"}],"members":[]}"#
                    .to_vec(),
            ..entry
        }
    );
    assert_eq!(
        stored.key, "ts-authoritative-stats-key",
        "the TS-authoritative cache key is stored verbatim, not re-derived Rust-side",
    );
    assert_eq!(stored.function, "stats:list");
    let skeleton: serde_json::Value = serde_json::from_slice(&stored.skeleton).unwrap();
    assert_eq!(
        skeleton,
        serde_json::json!({ "latest": null, "total": 42.0 })
    );
    let paths: serde_json::Value = serde_json::from_slice(&stored.paths).unwrap();
    assert_eq!(
        paths,
        serde_json::json!({
            "rows": [{ "path": "/latest", "rowId": "j57", "table": "documents" }],
            "members": [],
        })
    );
}

#[tokio::test]
async fn re_delivering_the_same_skeleton_hash_is_a_zero_write_skip() {
    let mut driver = result_driver("remote-result-skip.db");
    let value = live_result_value(
        &serde_json::json!({ "latest": null, "total": 42 }),
        &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j57" }]),
    );
    let pull = assemble_result_pull(&mut driver, value);
    let entry = *pull.result.clone().unwrap();
    driver.db().remote().page().write(&pull).unwrap();

    let mut replay = pull;
    let mut later = entry.clone();
    later.clock = 999.0;
    replay.result = Some(Box::new(later));
    driver.db().remote().page().write(&replay).unwrap();

    let stored = driver.db().result().read(&entry.key).unwrap().unwrap();
    assert_eq!(
        stored.skeleton_hash, entry.skeleton_hash,
        "a matching skeleton hash skips the write, leaving the original clock intact",
    );
    assert!((stored.clock - entry.clock).abs() < f64::EPSILON);
}

#[tokio::test]
async fn a_paths_only_change_still_writes_because_the_hash_covers_paths() {
    let mut driver = result_driver("remote-result-paths-only.db");
    let first = assemble_result_pull(
        &mut driver,
        live_result_value(
            &serde_json::json!({ "latest": null, "total": 42 }),
            &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j57" }]),
        ),
    );
    let first_entry = *first.result.clone().unwrap();
    driver.db().remote().page().write(&first).unwrap();

    let second = assemble_result_pull(
        &mut driver,
        live_result_value(
            &serde_json::json!({ "latest": null, "total": 42 }),
            &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j99" }]),
        ),
    );
    let second_entry = *second.result.clone().unwrap();
    assert_eq!(
        first_entry.key, second_entry.key,
        "the same subscription keys the same entry",
    );
    assert_eq!(
        first_entry.skeleton, second_entry.skeleton,
        "the skeleton bytes are identical across the two pulls",
    );
    assert_ne!(
        first_entry.skeleton_hash, second_entry.skeleton_hash,
        "a paths-only change moves the skeleton hash",
    );
    driver.db().remote().page().write(&second).unwrap();

    let stored = driver
        .db()
        .result()
        .read(&first_entry.key)
        .unwrap()
        .unwrap();
    let paths: serde_json::Value = serde_json::from_slice(&stored.paths).unwrap();
    assert_eq!(
        paths,
        serde_json::json!({
            "rows": [{ "path": "/latest", "rowId": "j99", "table": "documents" }],
            "members": [],
        }),
        "the paths-only change is durably applied, not skipped",
    );
}

#[tokio::test]
async fn a_plain_only_pull_writes_no_results_row() {
    let mut driver = result_driver("remote-result-plain-only.db");
    let value = Value::try_from(serde_json::json!({
        "members": [],
        "changes": [],
        "merge": [],
    }))
    .unwrap();
    let pull = assemble_result_pull(&mut driver, value);
    assert!(
        pull.result.is_none(),
        "a plain-only pull assembles no entry"
    );

    let key = driver.subscriptions.scope.subscriptions[0]
        .result_cache_key
        .clone();
    driver.db().remote().page().write(&pull).unwrap();
    assert_eq!(driver.db().result().read(&key).unwrap(), None);
}

fn point_get_page(server_id: &str, with_member: bool) -> Value {
    let members = if with_member {
        serde_json::json!([{ "table": "documents", "rowId": server_id }])
    } else {
        serde_json::json!([])
    };
    Value::try_from(serde_json::json!({
        "members": members,
        "changes": [{
            "op": "put",
            "table": "documents",
            "rowId": server_id,
            "plainHash": format!("plain:{server_id}"),
            "fields": { "body": "hello" },
        }],
        "merge": [],
    }))
    .unwrap()
}

#[tokio::test]
async fn a_result_channel_only_repull_retains_the_disclosed_point_row() {
    let store = documents_merge_store("remote-point-get-observe.db");
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;
    let subscription = RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({ "id": "srv1" }),
        result_cache_key: "documents:read:srv1".to_owned(),
        cursor: None,
    };
    let key = super::remote_subscription_key(&subscription).unwrap();
    let subscriber_id = driver.session.base.subscribe(
        crate::protocol::pull_function().unwrap().into_udf_path(),
        crate::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
    );
    driver.subscriptions.scope = RemoteScope {
        subscriptions: vec![subscription],
    };
    driver.subscriptions.active.push(PullSubscription {
        last_result: None,
        last_failed_result: None,
        key: key.clone(),
        subscriber_id,
        cursor: None,
    });

    let initial_result = Value::try_from(serde_json::json!({
        "members": [{ "table": "documents", "rowId": "srv1" }],
        "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
        "merge": [],
        "result": null,
        "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
    })).unwrap();
    let initial_pull = assemble_result_pull(&mut driver, initial_result.clone());
    driver.db().remote().page().write(&initial_pull).unwrap();
    let local_id = driver
        .db()
        .id()
        .local()
        .read("documents", "srv1")
        .unwrap()
        .expect("the first pull materializes the disclosed row");
    if let Some(active) = driver
        .subscriptions
        .active
        .iter_mut()
        .find(|active| active.key == key)
    {
        active.last_result = Some(FunctionResult::Value(initial_result));
    }

    let v2 = Value::try_from(serde_json::json!({
        "members": [],
        "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
        "merge": [],
        "result": null,
        "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
    })).unwrap();
    let pull2 = assemble_result_pull(&mut driver, v2);
    assert!(
        pull2.members.is_empty(),
        "the re-pull discloses the row only through the result channel",
    );
    driver.db().remote().page().write(&pull2).unwrap();

    let page = driver
        .db()
        .doc()
        .page()
        .read(&storage::ReadSpec {
            table: "documents".to_owned(),
            ..storage::ReadSpec::default()
        })
        .unwrap();
    let docs = storage::testkit::parse_docs(&page);
    assert!(
        docs.iter()
            .any(|doc| doc["_id"].as_str() == Some(&local_id)),
        "a result-channel-only re-pull must retain the disclosed row instead of deleting it",
    );
}

#[tokio::test]
async fn an_emptied_store_reaccepts_a_delivered_change_its_memory_still_calls_accepted() {
    let store = documents_merge_store("remote-emptied-store-reaccept.db");
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;
    let subscription = RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({ "id": "srv1" }),
        result_cache_key: "documents:read:srv1".to_owned(),
        cursor: None,
    };
    let key = super::remote_subscription_key(&subscription).unwrap();
    let subscriber_id = driver.session.base.subscribe(
        crate::protocol::pull_function().unwrap().into_udf_path(),
        crate::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
    );
    driver.subscriptions.scope = RemoteScope {
        subscriptions: vec![subscription],
    };

    let disclosed = Value::try_from(serde_json::json!({
        "members": [{ "table": "documents", "rowId": "srv1" }],
        "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
        "merge": [],
        "result": null,
        "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
    })).unwrap();
    // The device applied this page, then its store was emptied underneath the live driver — a
    // devtools reset, browser storage clearing, OPFS eviction. Convex delivers only transitions,
    // so the driver is never woken to notice its acceptance now describes data nothing holds.
    driver.subscriptions.active.push(PullSubscription {
        last_result: Some(FunctionResult::Value(disclosed)),
        last_failed_result: None,
        key,
        subscriber_id,
        cursor: None,
    });

    let repull = Value::try_from(serde_json::json!({
        "members": [],
        "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
        "merge": [],
        "result": null,
        "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
    })).unwrap();
    let pull = assemble_result_pull(&mut driver, repull.clone());
    assert_eq!(
        pull.projections.len(),
        1,
        "an emptied store must re-accept a delivered change its memory still calls accepted",
    );

    driver.db().remote().page().write(&pull).unwrap();
    let local_id = driver
        .db()
        .id()
        .local()
        .read("documents", "srv1")
        .unwrap()
        .expect("the re-accepted change restores the server id mapping");
    assert!(
        driver
            .db()
            .doc()
            .read("documents", &local_id)
            .unwrap()
            .is_some(),
        "the re-accepted change rematerializes the row the result channel discloses",
    );

    let steady = assemble_result_pull(&mut driver, repull);
    assert_eq!(
        steady.projections.len(),
        0,
        "acceptance derived from the store still skips a change the store already holds",
    );
}

fn undisclosed_member_driver(name: &str) -> (TraceDriver, String) {
    let store = documents_merge_store(name);
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(store, transport);
    driver.session.connected = true;
    let subscription = RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({ "id": "srv1" }),
        result_cache_key: "documents:read:srv1".to_owned(),
        cursor: None,
    };
    let key = super::remote_subscription_key(&subscription).unwrap();
    let subscriber_id = driver.session.base.subscribe(
        crate::protocol::pull_function().unwrap().into_udf_path(),
        crate::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
    );
    driver.subscriptions.scope = RemoteScope {
        subscriptions: vec![subscription],
    };
    driver.subscriptions.active.push(PullSubscription {
        last_result: None,
        last_failed_result: None,
        key: key.clone(),
        subscriber_id,
        cursor: None,
    });
    (driver, key)
}

/// A page whose deployment discloses a member the page carries nothing for.
fn undisclosed_member_page() -> Value {
    Value::try_from(serde_json::json!({
        "members": [{ "table": "documents", "rowId": "srv1" }],
        "changes": [],
        "merge": [],
        "result": null,
        "resultRows": [],
    }))
    .unwrap()
}

fn desync_error() -> storage::StorageError {
    storage::StorageError::Desync {
        table: "documents".to_owned(),
        row_id: "srv1".to_owned(),
    }
}

#[tokio::test]
async fn a_page_that_cannot_resolve_its_own_disclosure_fails_at_the_write_site() {
    let (mut driver, _key) = undisclosed_member_driver("remote-page-commit-invariant.db");
    let pull = assemble_result_pull(&mut driver, undisclosed_member_page());
    let error = driver.db().remote().page().write(&pull).unwrap_err();
    assert!(
        matches!(error, storage::StorageError::Desync { .. }),
        "an unresolvable disclosure is its own failure, not a generic storage fault: {error}",
    );
    assert_eq!(error.code(), "EMBEDDED_DESYNC");
    let message = error.to_string();
    assert!(
        message.contains("documents") && message.contains("srv1"),
        "the violation names the table and row id it was created for: {message}",
    );
    assert!(
        driver
            .db()
            .id()
            .local()
            .read("documents", "srv1")
            .unwrap()
            .is_none(),
        "the violating page rolled back instead of committing a replica it cannot read",
    );
}

#[tokio::test]
async fn a_repeat_page_commit_violation_becomes_the_embedded_desync_failure_state() {
    let (mut driver, key) = undisclosed_member_driver("remote-page-commit-desync.db");
    let value = undisclosed_member_page();
    let page = crate::pull::PullPage::decode(value.clone()).unwrap();
    let pending = driver
        .subscriptions
        .prepare_write(
            &driver.session,
            page.clone(),
            Vec::new(),
            FunctionResult::Value(value),
            &key,
        )
        .unwrap();
    driver.subscriptions.writes.active = Some(active_write(
        Box::pin(async { Ok(empty_pull_result()) }),
        pending,
    ));
    let first = driver
        .subscriptions
        .complete_write(&mut driver.session, &mut driver.pushes, Err(desync_error()))
        .await
        .unwrap();
    assert_eq!(
        first.pull_error, None,
        "a first violation recovers instead of reporting a failure state",
    );
    assert!(
        driver.subscriptions.writes.pending.contains_key(&key),
        "recovery reprocesses the delivered result against the store",
    );
    assert!(
        driver
            .subscriptions
            .active
            .iter()
            .all(|active| active.last_result.is_none()),
        "recovery drops the in-memory acceptance the reprocess must not consult",
    );

    let pending = driver.subscriptions.writes.pending.remove(&key).unwrap();
    driver.subscriptions.writes.active = Some(active_write(
        Box::pin(async { Ok(empty_pull_result()) }),
        pending,
    ));
    let repeat = driver
        .subscriptions
        .complete_write(&mut driver.session, &mut driver.pushes, Err(desync_error()))
        .await
        .unwrap();
    assert_eq!(repeat.pull_diagnostics, 1);
    assert_eq!(
        repeat.pull_error.as_deref(),
        Some(format!("EMBEDDED_DESYNC: {}", desync_error()).as_str()),
        "a repeat violation is carried on the tick as the pull lane's first failure",
    );
}

#[tokio::test]
async fn a_membership_exit_is_not_reported_as_a_push() {
    let (mut driver, key) = undisclosed_member_driver("remote-exit-is-not-a-push.db");
    let value = undisclosed_member_page();
    let page = crate::pull::PullPage::decode(value.clone()).unwrap();
    let pending = driver
        .subscriptions
        .prepare_write(
            &driver.session,
            page.clone(),
            Vec::new(),
            FunctionResult::Value(value),
            &key,
        )
        .unwrap();
    driver.subscriptions.writes.active = Some(active_write(
        Box::pin(async { Ok(empty_pull_result()) }),
        pending,
    ));

    let tick = driver
        .subscriptions
        .complete_write(
            &mut driver.session,
            &mut driver.pushes,
            Ok(storage::RemotePageWriteResult {
                projection_deleted: 3,
                ..empty_pull_result()
            }),
        )
        .await
        .unwrap();

    assert_eq!(tick.pull_snapshots, 1);
    assert_eq!(tick.push_accepted, 0);
    assert_eq!(
        tick.pushed, 0,
        "projections swept out of a narrowed membership set are pull work, not pushes",
    );
}

#[tokio::test]
async fn merge_rows_a_page_applied_are_not_reported_as_received_messages() {
    let (mut driver, key) = undisclosed_member_driver("remote-merge-is-not-ingress.db");
    let value = undisclosed_member_page();
    let page = crate::pull::PullPage::decode(value.clone()).unwrap();
    let merge = vec![Some(storage::RemoteMergeChange {
        table: "documents".to_owned(),
        document_id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 0,
        lineage: [0x1c; 32],
        checkpoint: None,
        effects: Vec::new(),
        accepted_cursor: Some("cursor-1".to_owned()),
        lazy: false,
    })];
    let pending = driver
        .subscriptions
        .prepare_write(
            &driver.session,
            page.clone(),
            merge,
            FunctionResult::Value(value),
            &key,
        )
        .unwrap();
    driver.subscriptions.writes.active = Some(active_write(
        Box::pin(async { Ok(empty_pull_result()) }),
        pending,
    ));

    let tick = driver
        .subscriptions
        .complete_write(
            &mut driver.session,
            &mut driver.pushes,
            Ok(empty_pull_result()),
        )
        .await
        .unwrap();

    assert_eq!(tick.pull_snapshots, 1);
    assert_eq!(
        tick.received, 0,
        "merge rows a page write applied are not transport frames the driver received",
    );
}

#[tokio::test]
async fn a_first_point_get_page_materializes_a_non_local_member_with_a_root_skeleton() {
    let store = documents_merge_store("remote-point-get-first-pull.db");
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let subscription = RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({ "id": "srv1" }),
        result_cache_key: "documents:read:srv1".to_owned(),
        cursor: None,
    };
    driver.subscriptions.scope = RemoteScope {
        subscriptions: vec![subscription],
    };

    let value = Value::try_from(serde_json::json!({
        "members": [{ "table": "documents", "rowId": "srv1" }],
        "changes": [{
            "op": "put",
            "table": "documents",
            "rowId": "srv1",
            "plainHash": "plain:srv1",
            "fields": { "title": "t", "body": "seed" },
        }],
        "merge": [],
        "result": null,
        "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
    }))
    .unwrap();

    let pull = assemble_result_pull(&mut driver, value);
    assert_eq!(pull.members.len(), 1);
    assert_eq!(
        pull.projections.len(),
        1,
        "first pull discloses the member row"
    );
    driver.db().remote().page().write(&pull).unwrap();
    assert!(
        driver
            .db()
            .id()
            .local()
            .read("documents", "srv1")
            .unwrap()
            .is_some(),
        "the point member materializes on the first pull",
    );
}

#[tokio::test]
async fn a_member_reapplies_its_missing_projection_even_when_the_change_repeats_the_accepted_hash()
{
    let store = documents_merge_store("remote-member-filtered-projection.db");
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let subscription = RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({ "id": "srv1" }),
        result_cache_key: String::new(),
        cursor: None,
    };
    let key = super::remote_subscription_key(&subscription).unwrap();
    let subscriber_id = driver.session.base.subscribe(
        crate::protocol::pull_function().unwrap().into_udf_path(),
        crate::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
    );
    driver.subscriptions.scope = RemoteScope {
        subscriptions: vec![subscription],
    };
    driver.subscriptions.active.push(PullSubscription {
        last_result: Some(FunctionResult::Value(point_get_page("srv1", false))),
        last_failed_result: None,
        key,
        subscriber_id,
        cursor: None,
    });

    let pull = assemble_result_pull(&mut driver, point_get_page("srv1", true));
    assert_eq!(pull.members.len(), 1, "the page discloses the point member");
    assert_eq!(
        pull.projections.len(),
        1,
        "a member edge keeps its projection even when the change repeats the accepted plain hash",
    );

    store.remote().page().write(&pull).unwrap();
    assert!(
        store
            .id()
            .local()
            .read("documents", "srv1")
            .unwrap()
            .is_some(),
        "the disclosed member materializes locally instead of wedging the page",
    );

    let steady = assemble_result_pull(&mut driver, point_get_page("srv1", true));
    assert_eq!(
        steady.projections.len(),
        0,
        "once the member is disclosed locally the unchanged projection stays filtered",
    );

    let local_id = store
        .id()
        .local()
        .read("documents", "srv1")
        .unwrap()
        .expect("the member keeps its local id mapping");
    store
        .doc()
        .commit(
            storage::WriteBatch {
                deletes: vec![storage::DeleteIn {
                    table: "documents".to_owned(),
                    id: local_id.clone(),
                }],
                ..storage::WriteBatch::default()
            },
            &storage::CommitOptions::default(),
        )
        .unwrap();
    assert_eq!(
        driver.db().doc().read("documents", &local_id).unwrap(),
        None
    );
    assert_eq!(
        driver.db().id().local().read("documents", "srv1").unwrap(),
        Some(local_id),
        "an optimistic local deletion keeps the server id mapping until settlement",
    );

    let after_local_delete = assemble_result_pull(&mut driver, point_get_page("srv1", true));
    assert_eq!(
        after_local_delete.projections.len(),
        1,
        "a still-authoritative member must restore its missing projection so a co-delivered merge state can apply",
    );
}

/// A clock that fails every read with one permanent storage fault, so a pull that has already
/// decoded its page still fails inside `prepare_remote_write`.
struct FailingClock(fn() -> storage::StorageError);

impl crate::RemoteClock for FailingClock {
    fn monotonic_ms(&self) -> u64 {
        0
    }

    fn now_ms(&self) -> RemoteResult<i64> {
        Err(RemoteError::Storage((self.0)()))
    }
}

fn pull_lane_driver(
    name: &str,
    clock: impl crate::RemoteClock + Send + 'static,
) -> (RemoteDriver, String) {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = RemoteDriver::open(
        RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
        NativeStore::new(documents_merge_store(name)),
        TraceTransport { trace },
        clock,
        crate::upload::HttpRemoteUploader::new(Duration::from_secs(30)),
    );
    driver.session.connected = true;
    let subscription = RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({ "id": "srv1" }),
        result_cache_key: "documents:read:srv1".to_owned(),
        cursor: None,
    };
    let key = super::remote_subscription_key(&subscription).unwrap();
    let subscriber_id = driver.session.base.subscribe(
        crate::protocol::pull_function().unwrap().into_udf_path(),
        crate::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
    );
    driver.subscriptions.scope = RemoteScope {
        subscriptions: vec![subscription],
    };
    driver.subscriptions.active.push(PullSubscription {
        last_result: None,
        last_failed_result: None,
        key: key.clone(),
        subscriber_id,
        cursor: None,
    });
    (driver, key)
}

fn empty_pull_page() -> Value {
    Value::try_from(serde_json::json!({
        "members": [],
        "changes": [],
        "merge": [],
        "result": null,
        "resultRows": [],
    }))
    .unwrap()
}

#[tokio::test]
async fn a_permanent_storage_pull_failure_reports_the_stores_own_code() {
    let (mut driver, key) = pull_lane_driver(
        "remote-pull-storage-code.db",
        FailingClock(|| storage::StorageError::Clock),
    );

    let tick = driver
        .enqueue_result(FunctionResult::Value(empty_pull_page()), &key)
        .await
        .unwrap();

    assert_eq!(
        tick.pull_error.as_deref(),
        Some(format!("EMBEDDED_STORAGE: {}", storage::StorageError::Clock).as_str()),
    );
}

#[tokio::test]
async fn a_permanent_pull_function_failure_settles_under_the_replication_residual() {
    let (mut driver, key) =
        pull_lane_driver("remote-pull-residual-code.db", SystemClock::default());

    let tick = driver
        .enqueue_result(FunctionResult::ErrorMessage("boom".to_owned()), &key)
        .await
        .unwrap();

    assert!(
        tick.pull_error
            .as_deref()
            .is_some_and(|error| error.starts_with("EMBEDDED_REPLICATION: ")),
        "{:?}",
        tick.pull_error,
    );
}

#[tokio::test]
async fn a_full_hosted_window_holds_before_the_durable_queue_is_consulted() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let store = test_store("remote-window-full.db");
    // A durable front that does not match the hosted window: without the capacity check this
    // prefix would read as diverged and retire the window.
    storage::testkit::envelope_write(&store, "front", 0, &replay_envelope_json("front", 0), 1)
        .unwrap();
    let mut driver = RemoteDriver::open(
        RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
        NativeStore::new(Arc::clone(&store)),
        TraceTransport { trace },
        SystemClock::default(),
        crate::upload::HttpRemoteUploader::new(Duration::from_secs(30)),
    );
    driver.session.connected = true;
    #[expect(
        clippy::collection_is_never_read,
        reason = "each sender keeps its replay's channel open until the test ends"
    )]
    let mut senders = Vec::new();
    for index in 0..super::REPLAY_INFLIGHT_LIMIT {
        let id = format!("hosted-{index}");
        let seq = i64::try_from(index).unwrap() + 1;
        let (send, result) = oneshot::channel();
        senders.push(send);
        driver.pushes.inflight.push_back(InflightPush {
            request_id: 0,
            envelope: Box::new(PushEnvelope::decode(&replay_envelope_json(&id, seq)).unwrap()),
            direct: false,
            result,
            sent_at: 0,
            consumed_seq: 0,
        });
    }

    let tick = driver.dispatch().await.unwrap();

    assert_eq!(tick.push_attempted, 0);
    assert!(
        !driver.pushes.replay.is_discarding(),
        "a full window holds its place instead of reading a prefix it has no room for",
    );
}

/// A page write queued while a push was in flight is released by that push's settlement. The
/// host may yield the turn right after the settlement lands; the write must already be planned
/// by then, because nothing else is left on the wire to start a later turn.
#[tokio::test]
async fn a_page_write_queued_behind_an_inflight_push_starts_even_when_the_turn_yields_after_settling(
) {
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        mutation_settlements: VecDeque::from([applied_push_result("first")]),
        ..TransportTrace::default()
    }));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("queued-page-write-behind-push.db");
    storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;
    assert_eq!(
        driver
            .pushes
            .dispatch(&mut driver.session)
            .await
            .unwrap()
            .push_attempted,
        1
    );
    driver.subscriptions.writes.stage(PendingRemoteWrite {
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::Null)),
        subscription: "queued".to_owned(),
        write: empty_remote_write("queued"),
    });
    assert!(driver.subscriptions.writes.active.is_none());

    // The budget runs out on the first check after the settlement has been consumed and the next
    // push dispatched, which is where a turn used to stop before planning page writes.
    let mut checks = 0;
    let tick = driver
        .pull_ready_interruptible(false, || {
            checks += 1;
            checks > 2
        })
        .await
        .unwrap();

    assert_eq!(tick.push_accepted, 1);
    assert_eq!(
        tick.pull_snapshots, 1,
        "the queued page write did not run in the same turn"
    );
    assert!(driver.subscriptions.writes.active.is_none());
    assert!(driver.subscriptions.writes.pending.is_empty());
}

/// A hosted fold is history, not a better spelling of history already held: a replica holding
/// the field at this epoch is brought up to date by its tail, whatever the fold covers, while a
/// field it has never held starts from the fold.
#[test]
fn a_hosted_checkpoint_is_installed_only_for_a_field_this_replica_has_never_held() {
    let store = documents_merge_store("remote-merge-checkpoint-covered.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let local_id = storage::testkit::parse_docs(
        &store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap(),
    )[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let manifest = |version: i64, accepted: Option<&str>| storage::MergeFieldManifest {
        table: "documents".to_owned(),
        row_id: local_id.clone(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 4,
        version,
        frontier: Vec::new(),
        accepted_frontier: Vec::new(),
        accepted_cursor: accepted.map(str::to_owned),
        checkpoint: None,
        held: true,
    };
    let hosted = pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 4,
        lineage: [0x1c; 32],
        lazy: false,
        checkpoint: Some(pull::PullCheckpoint {
            id: "blob".to_owned(),
            epoch: 4,
            through_cursor: Some("cursor-7".to_owned()),
            bytes: 512,
            hash: "b".repeat(64),
        }),
        latest_cursor: Some("cursor-9".to_owned()),
        recent: None,
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    storage::testkit::manifest_write(&store, &manifest(1, Some("cursor-5"))).unwrap();
    let MergePlan::Fetch(held) = plan(&driver, &hosted).unwrap() else {
        panic!("a field behind the latest cursor fetches its tail");
    };
    assert!(
        held.checkpoint.is_none(),
        "a held field is brought up to date by its tail, not by re-installing a fold"
    );
    assert_eq!(held.cursor.as_deref(), Some("cursor-5"));

    storage::testkit::manifest_write(&store, &manifest(2, None)).unwrap();
    let MergePlan::Fetch(fresh) = plan(&driver, &hosted).unwrap() else {
        panic!("a field never held fetches");
    };
    assert_eq!(
        fresh
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.hash.as_str()),
        Some("b".repeat(64).as_str()),
        "a field never held starts from the fold"
    );
    assert!(fresh.cursor.is_none());
}

/// A lazy manifest lets a replica hold a field it has never seen and never fetches history: a
/// field already held, at whatever epoch, is left to the subscription that discloses it.
#[test]
fn a_lazy_manifest_installs_an_unheld_field_and_leaves_a_held_one_alone() {
    let store = documents_merge_store("remote-merge-lazy-manifest.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let local_id = storage::testkit::parse_docs(
        &store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap(),
    )[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let hosted = pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 4,
        lineage: [0x1c; 32],
        lazy: true,
        checkpoint: None,
        latest_cursor: None,
        recent: None,
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    let MergePlan::Inline(unheld) = plan(&driver, &hosted).unwrap() else {
        panic!("a field never held takes the lazy manifest inline");
    };
    let change = unheld;
    assert_eq!(change.epoch, 4);
    assert!(change.checkpoint.is_none());
    assert!(change.effects.is_empty());
    assert!(change.accepted_cursor.is_none());

    storage::testkit::manifest_write(
        &store,
        &storage::MergeFieldManifest {
            table: "documents".to_owned(),
            row_id: local_id,
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            epoch: 3,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: Some("cursor-5".to_owned()),
            checkpoint: None,
            held: true,
        },
    )
    .unwrap();
    assert!(
        matches!(plan(&driver, &hosted).unwrap(), MergePlan::Converged),
        "a held field, even behind the hosted epoch, is left to the disclosing subscription"
    );
}

/// A field with no hosted history is disclosed only for its canonical lineage: epoch zero and no
/// checkpoint, cursor, or window. There is nothing to fetch, and a causal read of it answers
/// `stale`, so the replica takes the manifest inline, or leaves a field it already holds.
#[test]
fn a_history_less_manifest_is_taken_inline_and_never_fetched() {
    let store = documents_merge_store("remote-merge-history-less-manifest.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let hosted = pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 0,
        lineage: [0x2d; 32],
        lazy: false,
        checkpoint: None,
        latest_cursor: None,
        recent: None,
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    let MergePlan::Inline(change) = plan(&driver, &hosted).unwrap() else {
        panic!("a history-less field is taken inline, never fetched");
    };
    assert_eq!(change.epoch, 0);
    assert_eq!(change.lineage, [0x2d; 32]);
    assert!(!change.lazy);
    assert!(change.checkpoint.is_none());
    assert!(change.effects.is_empty());
    assert!(change.accepted_cursor.is_none());
}

/// A field held only through a lazy manifest has observed nothing; the subscription that
/// discloses it brings the whole history: the window when it starts at the first effect, else a
/// fetch from the start.
#[test]
fn a_field_held_lazily_takes_the_disclosing_subscriptions_history() {
    let store = documents_merge_store("remote-merge-lazy-then-disclosed.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let local_id = storage::testkit::parse_docs(
        &store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap(),
    )[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();
    storage::testkit::manifest_write(
        &store,
        &storage::MergeFieldManifest {
            table: "documents".to_owned(),
            row_id: local_id,
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            epoch: 4,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
            held: true,
        },
    )
    .unwrap();
    let effect = |cursor: &str, byte: u8| pull::PullEffect {
        effect_id: format!("effect-{cursor}"),
        cursor: cursor.to_owned(),
        bytes: vec![byte],
        hash: crate::codec::sha256_hex(&[byte]),
    };
    let hosted = |after: Option<&str>| pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 4,
        lineage: [0x1c; 32],
        lazy: false,
        checkpoint: None,
        latest_cursor: Some("cursor-9".to_owned()),
        recent: Some(pull::PullRecent {
            after: after.map(str::to_owned),
            effects: vec![effect("cursor-8", 8), effect("cursor-9", 9)],
        }),
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    let MergePlan::Inline(inline) = plan(&driver, &hosted(None)).unwrap() else {
        panic!("a window starting at the first effect is the whole history");
    };
    let change = inline;
    assert_eq!(change.effects.len(), 2);
    assert_eq!(change.accepted_cursor.as_deref(), Some("cursor-9"));

    let MergePlan::Fetch(fetch) = plan(&driver, &hosted(Some("cursor-7"))).unwrap() else {
        panic!("a trimmed window leaves history to fetch");
    };
    assert!(fetch.cursor.is_none() && fetch.checkpoint.is_none());
}

/// A causal tail that overruns one page is a replica far behind; when a fold is offered, the
/// fetch switches to it instead of paging the rest of the tail.
#[test]
fn a_causal_fetch_that_overruns_a_page_switches_to_the_offered_fold() {
    let offered = Some(pull::PullCheckpoint {
        id: "blob".to_owned(),
        epoch: 4,
        through_cursor: Some("cursor-900".to_owned()),
        bytes: 4096,
        hash: "b".repeat(64),
    });
    let mut fetch = MergeFetch {
        accepted_matches_latest: false,
        checkpoint: None,
        cursor: Some("cursor-5".to_owned()),
        bytes: Vec::new(),
        chunk_count: 0,
        ordinal: 0,
        effects: Vec::new(),
    };
    let page = Value::try_from(serde_json::json!({
        "effects": [{ "effectId": "e6", "cursor": "cursor-6", "bytes": { "$bytes": "AQ==" },
                      "hash": crate::codec::sha256_hex(&[1]) }],
        "continueCursor": "cursor-6",
        "isDone": false,
    }))
    .unwrap();
    assert!(
        !apply_merge_history_page(&mut fetch, offered.as_ref(), FunctionResult::Value(page))
            .unwrap()
    );
    assert_eq!(
        fetch
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.hash.as_str()),
        Some("b".repeat(64).as_str())
    );
    assert!(fetch.cursor.is_none() && fetch.effects.is_empty());
}

/// A device opening a field it has never held is sent the field's whole tail when nothing was
/// folded yet: a window that starts at the first effect is the history, and the page is prepared
/// from the result without a causal fetch. A window that follows a cursor, or a checkpoint the
/// device would have to install, still fetches.
#[test]
fn a_never_held_field_whose_window_starts_at_the_beginning_is_admitted_inline() {
    let store = documents_merge_store("remote-merge-never-held-window.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let effect = |cursor: &str, byte: u8| pull::PullEffect {
        effect_id: format!("effect-{cursor}"),
        cursor: cursor.to_owned(),
        bytes: vec![byte],
        hash: crate::codec::sha256_hex(&[byte]),
    };
    let hosted = |after: Option<&str>| pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 0,
        lineage: [0x1c; 32],
        lazy: false,
        checkpoint: None,
        latest_cursor: Some("cursor-2".to_owned()),
        recent: Some(pull::PullRecent {
            after: after.map(str::to_owned),
            effects: vec![effect("cursor-1", 1), effect("cursor-2", 2)],
        }),
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    let MergePlan::Inline(change) = plan(&driver, &hosted(None)).unwrap() else {
        panic!("the whole history on the result needs no fetch");
    };
    assert_eq!(change.effects.len(), 2);
    assert_eq!(change.accepted_cursor.as_deref(), Some("cursor-2"));
    assert!(!change.lazy);

    assert!(
        matches!(
            plan(&driver, &hosted(Some("cursor-0"))).unwrap(),
            MergePlan::Fetch(_)
        ),
        "a window that follows a cursor this device never reached is fetched from the start"
    );
}

/// The newest effects ride on the pull result. A replica whose observation reaches the cursor the
/// window follows prepares its page from the result alone; one further behind still fetches.
#[test]
fn a_replica_within_the_recent_window_prepares_its_page_without_a_fetch() {
    let store = documents_merge_store("remote-merge-recent-window.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let local_id = storage::testkit::parse_docs(
        &store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap(),
    )[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let manifest = |version: i64, accepted: &str| storage::MergeFieldManifest {
        table: "documents".to_owned(),
        row_id: local_id.clone(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 4,
        version,
        frontier: Vec::new(),
        accepted_frontier: Vec::new(),
        accepted_cursor: Some(accepted.to_owned()),
        checkpoint: None,
        held: true,
    };
    let effect = |cursor: &str, byte: u8| pull::PullEffect {
        effect_id: format!("effect-{cursor}"),
        cursor: cursor.to_owned(),
        bytes: vec![byte],
        hash: crate::codec::sha256_hex(&[byte]),
    };
    let hosted = pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 4,
        lineage: [0x1c; 32],
        lazy: false,
        checkpoint: None,
        latest_cursor: Some("cursor-9".to_owned()),
        recent: Some(pull::PullRecent {
            after: Some("cursor-7".to_owned()),
            effects: vec![effect("cursor-8", 8), effect("cursor-9", 9)],
        }),
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    storage::testkit::manifest_write(&store, &manifest(1, "cursor-8")).unwrap();
    let MergePlan::Inline(inline) = plan(&driver, &hosted).unwrap() else {
        panic!("a replica one effect behind reads that effect off the result");
    };
    let change = inline;
    assert_eq!(
        change
            .effects
            .iter()
            .map(|effect| effect.cursor.as_str())
            .collect::<Vec<_>>(),
        ["cursor-9"]
    );
    assert_eq!(change.accepted_cursor.as_deref(), Some("cursor-9"));

    storage::testkit::manifest_write(&store, &manifest(2, "cursor-5")).unwrap();
    assert!(
        matches!(plan(&driver, &hosted).unwrap(), MergePlan::Fetch(_)),
        "a replica behind the window still fetches its history"
    );
}

/// Rows adopted from a settlement and rows adopted from a page are ordered by the server
/// timestamp that produced them, so a page prepared from results older than a settlement cannot
/// regress the row — and displace the local edits standing on it — however late it is written.
#[tokio::test]
async fn projections_carry_the_server_timestamp_that_produced_them() {
    let store = test_store("remote-projection-clocks.db");
    let mut driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );
    let queued = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    let response = crate::push::PushResponse {
        mutation_id: "edit".to_owned(),
        verdict: crate::push::PushVerdict::Applied,
        reason: None,
        inserts: vec![],
        schedules: vec![],
        uploads: vec![],
        revisions: vec![],
        merge: vec![],
        authoritative: vec![crate::push::AuthoritativeChange::Put {
            table: "issues".to_owned(),
            row_id: "j575pnjjhzf95ze91djp5v26b188xreb".to_owned(),
            fields: serde_json::json!({ "title": "settled" }),
            plain_hash: "plain:settled".to_owned(),
        }],
    };
    let settled = super::verdict::authoritative_projections(
        &driver.db(),
        &queued,
        &queued,
        &response,
        1,
        Some(2.5),
    )
    .unwrap();
    assert_eq!(settled[0].logical_clock, Some(2.5));

    driver.session.results_ts = Some(1.5);
    let page = pull::PullPage::decode(
        Value::try_from(serde_json::json!({
            "members": [{ "table": "issues", "rowId": "j575pnjjhzf95ze91djp5v26b188xreb" }],
            "changes": [{ "plainHash": "plain:earlier", "op": "put", "table": "issues",
                          "rowId": "j575pnjjhzf95ze91djp5v26b188xreb", "fields": { "title": "earlier" } }],
            "merge": [],
        }))
        .unwrap(),
    )
    .unwrap();
    let pending = driver
        .subscriptions
        .prepare_write(
            &driver.session,
            page,
            Vec::new(),
            FunctionResult::Value(Value::Null),
            "issues:read:{}",
        )
        .unwrap();
    let RemoteWrite::Page(write, _) = &pending.write else {
        panic!("a page is prepared");
    };
    assert_eq!(write.projections[0].logical_clock, Some(1.5));

    let mut later = write.clone();
    later.projections = settled;
    later.cursor = Some("issues:2".to_owned());
    store.remote().page().write(&later).unwrap();
    let mut earlier = write.clone();
    earlier.cursor = Some("issues:3".to_owned());
    earlier.received_time = later.received_time + 1;
    store.remote().page().write(&earlier).unwrap();
    let rows = storage::testkit::parse_docs(
        &store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "issues".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap(),
    );
    assert_eq!(
        rows[0]["title"], "settled",
        "an older page does not regress a row a later settlement placed"
    );
}

/// A transport that panics on its first wait. `trap` catches the panic where it is raised, so
/// the hook has run and nothing unwinds, then halts the thread with every channel open, exactly
/// as a wasm actor thread does once its abort traps.
struct PanickingTransport {
    trap: bool,
    /// Transport calls the actor made after its trap: a trapped thread runs nothing more.
    after: Arc<std::sync::atomic::AtomicUsize>,
    trapped: bool,
}

impl PanickingTransport {
    fn new(trap: bool) -> Self {
        Self {
            trap,
            after: Arc::default(),
            trapped: false,
        }
    }

    fn used(&self) {
        if self.trapped {
            self.after.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

impl RemoteTransport for PanickingTransport {
    fn connect(&mut self, _request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        self.used();
        future::ready(Ok(())).boxed()
    }

    fn send(&mut self, _message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        self.used();
        future::ready(Ok(())).boxed()
    }

    fn receive(&mut self, _timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        self.used();
        future::ready(Ok(TransportEvent::Timeout)).boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        if self.trap {
            assert!(std::panic::catch_unwind(|| panic!("injected actor trap")).is_err());
            self.trapped = true;
            // A trap halts the thread where it stands. Returning a pending wait instead would let
            // the actor poll its commands in the same turn and answer a caller the trap stranded.
            loop {
                std::thread::park();
            }
        }
        panic!("injected actor panic");
    }

    fn arm_wake(&mut self, _delay: Duration) {}

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Ok(())).boxed()
    }
}

/// A transport whose every call raises a panic and catches it, as a dependency that recovers
/// from its own panics does: the actor never sees it.
struct RecoveringTransport;

impl RecoveringTransport {
    fn recover() {
        assert!(std::panic::catch_unwind(|| panic!("recovered inside the actor")).is_err());
    }
}

impl RemoteTransport for RecoveringTransport {
    fn connect(&mut self, _request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        Self::recover();
        future::ready(Ok(())).boxed()
    }

    fn send(&mut self, _message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        Self::recover();
        future::ready(Ok(())).boxed()
    }

    fn receive(&mut self, _timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        Self::recover();
        future::ready(Ok(TransportEvent::Timeout)).boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        Self::recover();
        future::pending().boxed()
    }

    fn arm_wake(&mut self, _delay: Duration) {}

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Ok(())).boxed()
    }
}

/// An actor ends when its run loop ends. A panic raised and caught inside it ends nothing: it
/// publishes no exit, and the actor keeps answering its callers.
#[tokio::test]
async fn a_panic_caught_inside_the_actor_publishes_no_exit() {
    let mut driver = test_driver(
        test_store("remote-actor-recovered-panic.db"),
        RecoveringTransport,
    );
    driver.session.connected = true;
    let handle = driver.handle();
    let end = driver.end();
    let _running = run_on_own_thread(driver);
    for _ in 0..2 {
        tokio::time::timeout(Duration::from_secs(5), handle.pull_ready(false))
            .await
            .expect("the actor answers")
            .expect("a recovered panic is not the actor's exit");
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(100), end.finished())
            .await
            .is_err(),
        "a recovered panic published an exit"
    );
}

/// Runs `driver` the way both hosts do: alone on a thread of its own.
fn run_on_own_thread(driver: RemoteDriver) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            runtime.block_on(driver.run(|_| {}))
        }))
        .ok();
    })
}

/// The exit a panic publishes. A trapping actor's hook sees where the panic was raised; a panic
/// unwinding out of the run loop carries only its payload.
fn assert_panic_exit(error: &RemoteError, reason: &str) {
    let RemoteError::Exited(exit) = error else {
        panic!("expected the actor's typed exit, got {error:?}");
    };
    assert_eq!(exit.code, "EMBEDDED_REPLICATION");
    let panicked = format!("remote actor panicked: {reason}");
    assert!(
        exit.message == panicked || exit.message.starts_with(&format!("{panicked} at ")),
        "{}",
        exit.message
    );
}

#[tokio::test]
async fn a_malformed_settlement_reaches_every_waiting_caller_as_the_actors_typed_error() {
    let store = test_store("remote-malformed-settlement-exit.db");
    storage::testkit::envelope_write(&store, "queued", 1, &replay_envelope_json("queued", 1), 1)
        .unwrap();
    let trace = Arc::new(Mutex::new(TransportTrace {
        auto_respond_to_mutations: true,
        mutation_settlements: VecDeque::from([applied_push_result("someone-else")]),
        ..TransportTrace::default()
    }));
    let mut driver = test_driver(store, TraceTransport { trace });
    driver.session.connected = true;
    let handle = driver.handle();
    let end = driver.end();
    let actor = tokio::spawn(driver.run(|_| {}));

    let mut failure = None;
    for _ in 0..4 {
        if let Err(error) = handle.pull_ready(false).await {
            failure = Some(error);
            break;
        }
    }
    let failure = failure.expect("the malformed settlement ends the actor");
    let RemoteError::Exited(exit) = &failure else {
        panic!("expected the actor's typed exit, got {failure:?}");
    };
    assert_eq!(failure.code(), "EMBEDDED_REPLICATION");
    assert_eq!(
        exit.message,
        "Convex protocol error: remote push settlement mutation ID does not match its queued \
         envelope"
    );
    let returned = actor.await.unwrap().unwrap_err();
    assert!(matches!(returned, RemoteError::Protocol(_)));
    assert_eq!(RemoteExit::from(&returned), *exit);
    assert!(
        matches!(end.finished().await, Err(RemoteError::Exited(ref finished)) if finished == exit)
    );
    assert!(
        matches!(handle.pull_ready(false).await, Err(RemoteError::Exited(ref later)) if later == exit)
    );
    assert!(
        matches!(handle.queue_scope_write(RemoteScope::default()), Err(RemoteError::Exited(ref queued)) if queued == exit)
    );
}

#[tokio::test]
async fn an_actor_panic_reaches_waiting_callers_as_a_typed_exit() {
    let mut driver = test_driver(
        test_store("remote-actor-panic-exit.db"),
        PanickingTransport::new(false),
    );
    driver.session.connected = true;
    let handle = driver.handle();
    let end = driver.end();
    let actor = run_on_own_thread(driver);

    assert_panic_exit(
        &handle.pull_ready(false).await.unwrap_err(),
        "injected actor panic",
    );
    assert_panic_exit(&end.finished().await.unwrap_err(), "injected actor panic");
    actor.join().unwrap();
}

#[tokio::test]
async fn a_trapped_actor_still_answers_its_callers_and_its_run_with_the_panic() {
    let mut driver = test_driver(
        test_store("remote-actor-trap-exit.db"),
        PanickingTransport::new(true),
    );
    driver.trapping();
    driver.session.connected = true;
    let handle = driver.handle();
    let end = driver.end();
    let _trapped = run_on_own_thread(driver);

    let pulled = tokio::time::timeout(Duration::from_secs(5), handle.pull_ready(false))
        .await
        .expect("a trapped actor must not leave its caller waiting");
    assert_panic_exit(&pulled.unwrap_err(), "injected actor trap");
    let finished = tokio::time::timeout(Duration::from_secs(5), end.finished())
        .await
        .expect("a trapped actor must not leave its run waiting");
    assert_panic_exit(&finished.unwrap_err(), "injected actor trap");
}

/// A caller whose command is queued before the actor reaches its trap is still answered with the
/// panic: a trapped actor serves nothing more, so the exit it published is the only answer. The
/// interleaving is pinned by queueing the pull before the actor starts and letting the actor run
/// to its trap before the caller is polled again.
#[tokio::test]
async fn a_caller_queued_before_the_trap_is_answered_with_the_panic() {
    let transport = PanickingTransport::new(true);
    let after = Arc::clone(&transport.after);
    let mut driver = test_driver(test_store("remote-actor-trap-queued.db"), transport);
    driver.trapping();
    driver.session.connected = true;
    let handle = driver.handle();
    let end = driver.end();
    let mut pulled = Box::pin(handle.pull_ready(false));
    assert!(futures_util::poll!(pulled.as_mut()).is_pending());
    let _trapped = run_on_own_thread(driver);
    tokio::time::timeout(Duration::from_secs(5), end.finished())
        .await
        .expect("the trap publishes the actor's exit")
        .unwrap_err();
    let deadline = std::time::Instant::now() + Duration::from_millis(250);
    while after.load(std::sync::atomic::Ordering::SeqCst) == 0
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        after.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "the actor served a command after its trap"
    );
    let pulled = tokio::time::timeout(Duration::from_secs(5), pulled)
        .await
        .expect("a trapped actor must not leave its caller waiting");
    assert_panic_exit(&pulled.unwrap_err(), "injected actor trap");
}

/// The applied settlement a hosted push answers with, as the one fixture the browser actor's
/// loopback also speaks: a `MutationResponse` frame offered through host ingress settles its
/// envelope and maps the insert it declares.
#[tokio::test]
async fn the_applied_settlement_fixture_settles_its_envelope_through_host_ingress() {
    let corpus: serde_json::Value =
        serde_json::from_str(include_str!("../../../../protocol/remote/envelopes.json")).unwrap();
    // The fixture pins the frame's shape; like the browser loopback, the test fills the values a
    // settlement echoes from its request: here the insert's table, one the test schema declares.
    let mut frame = corpus["frames"]["mutationResponse"]["applied"].clone();
    frame["result"]["inserts"][0]["table"] = serde_json::json!("issues");
    let settlement = &frame["result"];
    let mutation_id = settlement["mutationId"].as_str().unwrap();
    let insert = &settlement["inserts"][0];
    let table = insert["table"].as_str().unwrap();
    let mut envelope: serde_json::Value =
        serde_json::from_str(&replay_envelope_json(mutation_id, 1)).unwrap();
    envelope["localInserts"] = serde_json::json!([format!("{table}|local-1")]);
    envelope["inserts"] = serde_json::json!([
        { "mutationId": mutation_id, "ordinal": 0, "table": table }
    ]);
    let store = test_store("remote-applied-settlement-fixture.db");
    storage::testkit::envelope_write(&store, mutation_id, 1, &envelope.to_string(), 1).unwrap();
    let (ingress, signals) = HostIngress::new(16, 1 << 20);
    let mut driver = test_driver(Arc::clone(&store), IngressTransport { signals });
    driver.session.connected = true;
    let handle = driver.handle();
    let observed = Arc::new(Mutex::new(Vec::new()));
    let actor = tokio::spawn(driver.run({
        let observed = Arc::clone(&observed);
        move |tick: RemoteTick| {
            observed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .extend(tick.settlements);
        }
    }));

    assert_eq!(handle.pull_ready(false).await.unwrap().push_attempted, 1);
    assert!(ingress.frame(frame.to_string()));
    assert!(ingress.frame(
        serde_json::json!({
            "type": "Transition",
            "startVersion": { "querySet": 0, "identity": 0, "ts": "AAAAAAAAAAA=" },
            "endVersion": { "querySet": 0, "identity": 0, "ts": frame["ts"] },
            "modifications": [],
            "clientClockSkew": null,
            "serverTs": null,
        })
        .to_string()
    ));
    let mut settlements = Vec::new();
    for _ in 0..4 {
        settlements.extend(handle.pull_ready(false).await.unwrap().settlements);
        settlements.append(
            &mut observed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        if !settlements.is_empty() {
            break;
        }
    }

    assert_eq!(settlements.len(), 1);
    assert_eq!(settlements[0].mutation_id, mutation_id);
    assert_eq!(settlements[0].outcome.as_str(), "applied");
    assert!(store
        .id()
        .local()
        .read(table, insert["id"].as_str().unwrap())
        .unwrap()
        .is_some());
    handle.close().await.unwrap();
    actor.await.unwrap().unwrap();
}
