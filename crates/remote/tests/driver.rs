use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    future,
    sync::{Arc, Mutex},
    time::Duration,
};

use remote::sync::{
    ClientMessage, LogLinesMessage, QuerySetModification, ServerMessage, StateModification,
    StateVersion,
};

use futures_util::{future::BoxFuture, FutureExt};

use futures_channel::oneshot;
use remote::channel as mpsc;

use remote::driver::{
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

use remote::push::{PushEnvelope, PushOutcome};

use remote::{
    config::{RemoteConfig, RemoteFunction},
    pull,
    transport::{
        ConnectRequest, HostIngress, HostIngressReceiver, RemoteTransport, TransportEvent,
    },
    NativeStore, RemoteError, RemotePending, RemoteResult, RemoteTick, SystemClock,
};

use remote::sync::{ConvexError, FunctionResult, Value};

#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "support/task.rs"]
mod task;

use task::Notify;

#[path = "driver/actor.rs"]
mod actor;
#[path = "driver/exit.rs"]
mod exit;
#[path = "driver/history.rs"]
mod history;
#[path = "driver/lane.rs"]
mod lane;
#[path = "driver/manifest.rs"]
mod manifest;
#[path = "driver/merge.rs"]
mod merge;
#[path = "driver/push.rs"]
mod push;
#[path = "driver/reconnect.rs"]
mod reconnect;
#[path = "driver/replay.rs"]
mod replay;
#[path = "driver/result.rs"]
mod result;
#[path = "driver/rows.rs"]
mod rows;
#[path = "driver/scale.rs"]
mod scale;
#[path = "driver/scope.rs"]
mod scope;
#[path = "driver/store.rs"]
mod store;
#[path = "driver/verdict.rs"]
mod verdict;
#[path = "driver/write.rs"]
mod write;

fn active_write(
    future: remote::RemoteStoreFuture<storage::RemotePageWriteResult>,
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
    remote::driver::history::plan(merge, local.as_ref())
}

/// A deployment config whose operation deadline is short: a fake transport never answers a
/// progress probe, so close would otherwise wait out the product's 30 s deadline.
fn test_config() -> RemoteConfig {
    let mut config = RemoteConfig::new("https://example.convex.cloud".parse().unwrap());
    config.timing.operation_timeout = Duration::from_millis(200);
    config.pages = false;
    config
}

fn test_driver(
    store: Arc<storage::EmbeddedStore>,
    transport: impl RemoteTransport + Send + 'static,
) -> RemoteDriver {
    RemoteDriver::open(
        test_config(),
        NativeStore::new(store),
        transport,
        SystemClock::default(),
        remote::testkit::Unreachable,
    )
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
    /// Whether the last wait found nothing to take and nothing was sent since, so the actor has
    /// handled everything this transport delivered.
    parked: bool,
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
        trace.parked = false;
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
            let event = trace.events.pop_front();
            trace.parked = event.is_none();
            event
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
    request_id: remote::sync::SessionRequestSeqNumber,
    result: FunctionResult,
) -> [TransportEvent; 2] {
    covering_mutation_events_after(StateVersion::initial(), request_id, result).0
}

fn covering_mutation_events_after(
    start: StateVersion,
    request_id: remote::sync::SessionRequestSeqNumber,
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
                result,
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
            "paged": false,
            "payload": serde_json::Value::from(Value::Bytes(payload.clone())),
            "hash": remote::codec::sha256_hex(&payload),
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
    crate::task::timeout(Duration::from_secs(1), async {
        loop {
            if trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_slice()
                == expected
            {
                break;
            }
            crate::task::yield_now().await;
        }
    })
    .await
    .expect(message);
}

impl RemoteTransport for WaitingTransport {
    fn connect(&mut self, _request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        async { Ok(()) }.boxed()
    }

    fn send(&mut self, _message: remote::sync::ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        async { Ok(()) }.boxed()
    }

    fn receive(&mut self, timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        async move {
            crate::task::sleep(timeout).await;
            Ok(TransportEvent::Timeout)
        }
        .boxed()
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

/// A clock the test advances by hand, so idle windows are exact rather than slept through.
#[derive(Clone, Default)]
struct StepClock(Arc<std::sync::atomic::AtomicU64>);

impl StepClock {
    fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, std::sync::atomic::Ordering::SeqCst);
    }
}

impl remote::RemoteClock for StepClock {
    fn monotonic_ms(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn now_ms(&self) -> RemoteResult<i64> {
        Ok(i64::try_from(self.monotonic_ms()).unwrap_or(i64::MAX))
    }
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

/// The first group of `srv1`'s body, authored on a replica that learned the row from a pull, so
/// it names the field's canonical lineage.
fn minted_initial(name: &str) -> Vec<u8> {
    let mint = documents_merge_store(name);
    mint.remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let local_id = mint
        .id()
        .local()
        .read("documents", "srv1")
        .unwrap()
        .unwrap();
    storage::testkit::intent_write(
        &mint,
        &storage::FieldAt::new("documents", &local_id, "body"),
        storage::MergeFieldKind::Text,
        &storage::MergeOperation::TextSplice {
            index: 0,
            delete: 0,
            insert: "hi".to_owned(),
        },
        1,
    )
    .unwrap()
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
            lineage: canonical(server_id),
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

/// The canonical lineage of `server_id`'s body, a row the deployment created.
fn canonical(server_id: &str) -> [u8; 32] {
    storage::testkit::final_lineage("documents", server_id, "body")
}

fn canonical_hex(server_id: &str) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    canonical(server_id)
        .iter()
        .flat_map(|byte| {
            [
                DIGITS[usize::from(byte >> 4)],
                DIGITS[usize::from(byte & 15)],
            ]
        })
        .map(char::from)
        .collect()
}

/// An effect the deployment serves for `srv1`'s body, authored for that field.
fn remote_effect(effect_id: &str, cursor: &str, payload: &[u8]) -> storage::RemoteMergeEffect {
    let payload = storage::testkit::relineage(payload, canonical("srv1"));
    storage::RemoteMergeEffect {
        effect_id: effect_id.to_owned(),
        hash: remote::codec::sha256_hex(&payload),
        cursor: cursor.to_owned(),
        payload,
    }
}

fn checkpoint_chunks(bytes: &[u8], ordinal: usize) -> Vec<remote::pull::CheckpointChunk> {
    bytes
        .iter()
        .enumerate()
        .map(|(offset, byte)| remote::pull::CheckpointChunk {
            ordinal: ordinal + offset,
            bytes: vec![*byte],
            hash: remote::codec::sha256_hex(&[*byte]),
        })
        .collect()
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
            "paged": false,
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
                "lineage": canonical_hex(server_id),
                "epoch": epoch,
                "checkpoint": {
                    "id": checkpoint_id,
                    "epoch": epoch,
                    "throughCursor": through_cursor,
                    "bytes": checkpoint.len(),
                    "hash": remote::codec::sha256_hex(checkpoint),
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
                "hash": remote::codec::sha256_hex(checkpoint),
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
                "hash": remote::codec::sha256_hex(&a[..2]),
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
                "hash": remote::codec::sha256_hex(&a[2..]),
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
                "hash": remote::codec::sha256_hex(c),
            }]),
            &serde_json::json!([]),
            None,
            true,
        ),
    ])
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
                "lineage": canonical_hex(server_id),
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
    let payload = minted_initial(&format!("{name}-mint"));
    store
        .remote()
        .page()
        .write(&documents_merge_effect_pull(
            "srv1",
            vec![remote_effect("remote:initial", "cursor-1", &payload)],
        ))
        .unwrap();
    store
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
                "lineage": canonical_hex(&format!("srv{index}")),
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

fn result_driver(name: &str) -> TraceDriver {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store(name), transport);
    driver.subscriptions.scope = keyed(vec![RemoteSubscription {
        pull_fn: "stats:list".to_owned(),
        pull_args: serde_json::json!({ "owner": "a" }),
        result_cache_key: "ts-authoritative-stats-key".to_owned(),
        cursor: None,
    }]);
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
    let key = remote::driver::testkit::remote_subscription_key(
        driver.subscriptions.scope.values().next().unwrap(),
    )
    .unwrap();
    let page = remote::pull::PullPage::decode(value.clone()).unwrap();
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
    let key = remote::driver::testkit::remote_subscription_key(&subscription).unwrap();
    let subscriber_id = driver.session.base.subscribe(
        remote::protocol::pull_function().unwrap().into_udf_path(),
        remote::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
    );
    driver.subscriptions.scope = keyed(vec![subscription]);
    activate(
        &mut driver.subscriptions.active,
        PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        },
    );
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

/// A clock that fails every read with one permanent storage fault, so a pull that has already
/// decoded its page still fails inside `prepare_remote_write`.
struct FailingClock(fn() -> storage::StorageError);

impl remote::RemoteClock for FailingClock {
    fn monotonic_ms(&self) -> u64 {
        0
    }

    fn now_ms(&self) -> RemoteResult<i64> {
        Err(RemoteError::Storage((self.0)()))
    }
}

fn pull_lane_driver(
    name: &str,
    clock: impl remote::RemoteClock + Send + 'static,
) -> (RemoteDriver, String) {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = RemoteDriver::open(
        RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
        NativeStore::new(documents_merge_store(name)),
        TraceTransport { trace },
        clock,
        remote::testkit::Unreachable,
    );
    driver.session.connected = true;
    let subscription = RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: serde_json::json!({ "id": "srv1" }),
        result_cache_key: "documents:read:srv1".to_owned(),
        cursor: None,
    };
    let key = remote::driver::testkit::remote_subscription_key(&subscription).unwrap();
    let subscriber_id = driver.session.base.subscribe(
        remote::protocol::pull_function().unwrap().into_udf_path(),
        remote::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
    );
    driver.subscriptions.scope = keyed(vec![subscription]);
    activate(
        &mut driver.subscriptions.active,
        PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        },
    );
    (driver, key)
}

/// The pull lane's scope, keyed as a scope write keys it.
fn keyed(subscriptions: Vec<RemoteSubscription>) -> BTreeMap<String, RemoteSubscription> {
    subscriptions
        .into_iter()
        .map(|subscription| {
            let key = remote::driver::testkit::remote_subscription_key(&subscription).unwrap();
            (key, subscription)
        })
        .collect()
}

fn live(key: String, subscriber_id: remote::sync::SubscriberId) -> PullSubscription {
    PullSubscription {
        last_result: None,
        last_failed_result: None,
        key,
        subscriber_id,
        cursor: None,
    }
}

fn activate(active: &mut BTreeMap<String, PullSubscription>, subscription: PullSubscription) {
    active.insert(subscription.key.clone(), subscription);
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

/// Runs `driver` the way both hosts do: alone on a thread of its own.
fn run_on_own_thread(driver: RemoteDriver) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            task::block_on(driver.run(|_| {}))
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

fn reopen_documents_store(path: &std::path::Path) -> Arc<storage::EmbeddedStore> {
    let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    store.setup(&documents_merge_schema()).unwrap();
    store
}

fn documents_page_at(
    server_id: &str,
    cursor: &str,
) -> (storage::RemotePageWrite, storage::RemotePageReceipt) {
    let mut page = documents_page_write(server_id);
    page.cursor = Some(cursor.to_owned());
    let receipt = WriteQueue::receipt(&page).unwrap();
    (page, receipt)
}
