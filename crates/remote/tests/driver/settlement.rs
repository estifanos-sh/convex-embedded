//! Drawn push histories against a model deployment: local commits that each author one text
//! group through its field's writer, actor turns, reopened drivers, and a socket that loses
//! requests or responses and reconnects. The deployment settles a mutation id once and answers every retry with that
//! settlement, refuses a group whose actor it saw rejected (`actorChain`), and answers a replica
//! restored from an older copy with `EMBEDDED_REPLAY_RECLAIMED` below its reclaimed sequence. It
//! speaks the page protocol only as far as a replica with no scope does: it collects the pages of
//! a replica the device left.
//!
//! The lane pass is derandomized; `HEGEL_SOAK` draws from `HEGEL_SEED` with `HEGEL_CASES` cases
//! and keeps failures in `HEGEL_DB`.

use std::env;
use std::fmt::Write as _;

use hegel::generators as gs;
use remote::push::RejectionCode;
use remote::RemoteMutationOutcome;

use super::*;

const ROWS: [&str; 2] = ["srv1", "srv2"];

#[derive(Clone, Copy, Debug, hegel::PrettyPrintable)]
enum Verdict {
    Applied,
    Rejected,
    /// The deployment's run applies the mutation and writes no field the group edits: the run
    /// wins, so it admits no group and acknowledges none.
    Skipped,
}

#[derive(Clone, Copy, Debug, hegel::PrettyPrintable)]
enum Fault {
    Deliver,
    LoseRequest,
    LoseResponse,
}

#[derive(Clone, Copy, Debug, hegel::PrettyPrintable)]
enum Step {
    Author,
    Splice,
    Turn,
    Reopen,
}

/// What the deployment holds: each mutation id's settlement, the actors it refused, and the
/// replica and sequence it reclaimed through.
struct Hosted {
    verdicts: BTreeMap<String, Verdict>,
    /// The earlier mutations each mutation's group causally follows, as its device authored it.
    depends: BTreeMap<String, Vec<String>>,
    /// Mutations the deployment settled without applying, and so holds none of their groups.
    unapplied: BTreeSet<String>,
    settled: BTreeMap<String, FunctionResult>,
    refused: BTreeSet<String>,
    reclaimed: Option<(String, i64)>,
    faults: VecDeque<Fault>,
    /// Every replica whose pages an `embedded:page` removal asked the deployment to collect.
    removed: Vec<String>,
    /// Every replay the deployment received, by mutation id and replica id, in order.
    received: Vec<(String, String)>,
    events: VecDeque<TransportEvent>,
    version: StateVersion,
    ts: remote::sync::Timestamp,
    cursor: usize,
}

impl Hosted {
    fn new(faults: VecDeque<Fault>) -> Self {
        Self {
            verdicts: BTreeMap::new(),
            depends: BTreeMap::new(),
            unapplied: BTreeSet::new(),
            settled: BTreeMap::new(),
            refused: BTreeSet::new(),
            reclaimed: None,
            faults,
            removed: Vec::new(),
            received: Vec::new(),
            events: VecDeque::new(),
            version: StateVersion::initial(),
            ts: StateVersion::initial().ts,
            cursor: 0,
        }
    }

    fn advance(&mut self, query_set: Option<remote::sync::QuerySetVersion>) {
        self.ts = self.ts.succ().unwrap();
        let end = StateVersion {
            query_set: query_set.unwrap_or(self.version.query_set),
            ts: self.ts,
            ..self.version
        };
        self.events
            .push_back(TransportEvent::ServerMessage(ServerMessage::Transition {
                start_version: self.version,
                end_version: end,
                modifications: Vec::new(),
                client_clock_skew: None,
                server_ts: None,
            }));
        self.version = end;
    }

    fn int(value: &serde_json::Value) -> i64 {
        match Value::try_from(value.clone()).unwrap() {
            Value::Int64(value) => value,
            other => panic!("expected an int64, got {other:?}"),
        }
    }

    /// The deployment's answer to an `embedded:page` request. No history subscribes, so the
    /// replica holds no page and the only request is the removal of a replica it left.
    fn page(&mut self, request: &serde_json::Value) -> FunctionResult {
        assert_eq!(
            request["kind"], "remove",
            "a replica with no scope sent {request}"
        );
        self.removed
            .push(request["replicaId"].as_str().unwrap().to_owned());
        FunctionResult::Value(Value::try_from(serde_json::json!({ "pages": [] })).unwrap())
    }

    /// The deployment's answer to one replay: the settlement it already recorded for the id, or
    /// its verdict now. A direct call to the replicated mutation commits only an applied replay:
    /// any other verdict, and a replay of a settled id, fails the call and records nothing, as the
    /// mutation's own transaction rolls back; only the push endpoint settles those.
    fn answer(&mut self, request: &serde_json::Value, direct: bool) -> FunctionResult {
        let mutation_id = request["mutationId"].as_str().unwrap().to_owned();
        let replica = request["replicaId"].as_str().unwrap().to_owned();
        self.received.push((mutation_id.clone(), replica.clone()));
        if let Some((reclaimed, through)) = &self.reclaimed {
            if *reclaimed == replica && Self::int(&request["commitSeq"]) <= *through {
                return replay_reclaimed_result(*through);
            }
        }
        if let Some(settled) = self.settled.get(&mutation_id) {
            if direct {
                return direct_failure("EMBEDDED_DUPLICATE");
            }
            return settled.clone();
        }
        let merge = request["merge"].as_array().unwrap();
        let authored = merge
            .iter()
            .filter(|effect| effect["intent"]["op"] == "merge")
            .map(|effect| effect["actorId"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        let chained = authored.iter().any(|actor| self.refused.contains(actor));
        let verdict = self.verdicts[&mutation_id];
        // A group standing on a predecessor the deployment has yet to receive is deferred: the
        // replay rebases, and nothing is recorded for it. One standing on a predecessor the
        // deployment refused names a group it will never place, so admission refuses it.
        let depends = &self.depends[&mutation_id];
        if depends
            .iter()
            .any(|earlier| !self.settled.contains_key(earlier) && !self.unapplied.contains(earlier))
        {
            return if direct {
                direct_failure("EMBEDDED_REBASE")
            } else {
                rebase_push_result(&mutation_id)
            };
        }
        let stranded = depends
            .iter()
            .any(|earlier| self.unapplied.contains(earlier));
        let result = if stranded {
            inadmissible(&mutation_id, "contextMismatch")
        } else if chained {
            inadmissible(&mutation_id, "actorChain")
        } else {
            match verdict {
                Verdict::Applied => {
                    let effects = merge
                        .iter()
                        .map(|effect| {
                            self.cursor += 1;
                            serde_json::json!({
                                "table": effect["table"],
                                "rowId": effect["rowId"],
                                "field": effect["field"],
                                "kind": effect["kind"],
                                "effectId": effect["effectId"],
                                "cursor": format!("cursor-{:06}", self.cursor),
                                "hash": effect["hash"],
                            })
                        })
                        .collect::<Vec<_>>();
                    applied(&mutation_id, &effects)
                }
                Verdict::Rejected => rejected_push_result(&mutation_id, "EMBEDDED_REJECTED"),
                Verdict::Skipped => applied(&mutation_id, &[]),
            }
        };
        let refused = chained || stranded;
        if direct && (matches!(verdict, Verdict::Rejected) || refused) {
            return direct_failure("EMBEDDED_REJECTED");
        }
        if !matches!(verdict, Verdict::Applied) || refused {
            self.refused.extend(authored);
            self.unapplied.insert(mutation_id.clone());
        }
        self.settled.insert(mutation_id, result.clone());
        result
    }
}

impl Hosted {
    fn applied(&self, mutation_id: &str) -> bool {
        self.settled.contains_key(mutation_id) && !self.unapplied.contains(mutation_id)
    }
}

fn direct_failure(code: &str) -> FunctionResult {
    FunctionResult::ConvexError(ConvexError {
        message: format!("{code} failed the replicated mutation"),
        data: settlement_error(code),
    })
}

fn applied(mutation_id: &str, merge: &[serde_json::Value]) -> FunctionResult {
    FunctionResult::Value(
        Value::try_from(serde_json::json!({
            "mutationId": mutation_id,
            "outcome": "applied",
            "result": null,
            "inserts": [],
            "schedules": [],
            "uploads": [],

            "merge": merge,
            "authoritative": [],
        }))
        .unwrap(),
    )
}

fn inadmissible(mutation_id: &str, refusal: &str) -> FunctionResult {
    FunctionResult::Value(
        Value::try_from(serde_json::json!({
            "mutationId": mutation_id,
            "outcome": "rejected",
            "error": { "code": "EMBEDDED_INADMISSIBLE", "refusal": refusal },
            "inserts": [],
            "schedules": [],
            "uploads": [],

            "merge": [],
            "authoritative": [],
        }))
        .unwrap(),
    )
}

/// A clock that moves a millisecond on every read, so a wait the actor bounds by a deadline
/// reaches it however the deployment answers.
#[derive(Clone, Default)]
struct Ticking(Arc<std::sync::atomic::AtomicU64>);

impl Ticking {
    fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, std::sync::atomic::Ordering::SeqCst);
    }
}

impl remote::RemoteClock for Ticking {
    fn monotonic_ms(&self) -> u64 {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    }

    fn now_ms(&self) -> RemoteResult<i64> {
        Ok(i64::try_from(self.monotonic_ms()).unwrap_or(i64::MAX))
    }
}

struct Deployment {
    hosted: Arc<Mutex<Hosted>>,
}

impl Deployment {
    fn hosted(&self) -> std::sync::MutexGuard<'_, Hosted> {
        self.hosted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl RemoteTransport for Deployment {
    fn connect(&mut self, _request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        let mut hosted = self.hosted();
        hosted.events.clear();
        hosted.version = StateVersion::initial();
        future::ready(Ok(())).boxed()
    }

    fn send(&mut self, message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        let mut hosted = self.hosted();
        if hosted
            .events
            .iter()
            .any(|event| matches!(event, TransportEvent::Closed(_)))
        {
            return future::ready(Ok(())).boxed();
        }
        match message {
            ClientMessage::ModifyQuerySet { new_version, .. } => {
                hosted.advance(Some(new_version));
            }
            ClientMessage::Mutation {
                request_id,
                args,
                udf_path,
            } => {
                let args = serde_json::from_str::<serde_json::Value>(args.get()).unwrap();
                let direct = args[0].get("embeddedReplay").is_some();
                let request = args[0]
                    .get("request")
                    .or_else(|| args[0].get("embeddedReplay"))
                    .filter(|request| request.get("mutationId").is_some());
                let fault = hosted.faults.pop_front().unwrap_or(Fault::Deliver);
                if matches!(fault, Fault::LoseRequest) {
                    hosted
                        .events
                        .push_back(TransportEvent::Closed("lost request".to_owned()));
                    return future::ready(Ok(())).boxed();
                }
                let result = if udf_path.get() == storage::WIRE_ENDPOINT_PAGE {
                    hosted.page(&args[0]["request"])
                } else {
                    request.map_or(FunctionResult::Value(Value::Null), |request| {
                        hosted.answer(request, direct)
                    })
                };
                if matches!(fault, Fault::LoseResponse) {
                    hosted
                        .events
                        .push_back(TransportEvent::Closed("lost response".to_owned()));
                    return future::ready(Ok(())).boxed();
                }
                let ts = hosted.ts.succ().unwrap();
                hosted.events.push_back(TransportEvent::ServerMessage(
                    ServerMessage::MutationResponse {
                        request_id,
                        result,
                        ts: Some(ts),
                        log_lines: LogLinesMessage(Vec::new()),
                    },
                ));
                hosted.advance(None);
            }
            _ => {}
        }
        future::ready(Ok(())).boxed()
    }

    fn receive(&mut self, _timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let event = self
            .hosted()
            .events
            .pop_front()
            .unwrap_or(TransportEvent::Timeout);
        future::ready(Ok(event)).boxed()
    }

    /// The event leaves the socket when the wait resolves, not when it is asked for: the actor
    /// races this wait against a page write and drops it when the write lands first.
    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let deployment = &*self;
        std::future::poll_fn(move |_| match deployment.hosted().events.pop_front() {
            Some(event) => std::task::Poll::Ready(Ok(event)),
            None => std::task::Poll::Pending,
        })
        .boxed()
    }

    fn arm_wake(&mut self, _delay: Duration) {}

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Ok(())).boxed()
    }
}

/// One authored mutation: its row, its group's actor, whether its field's writer authored it (a
/// splice carries its intent and the replica as actor, and the deployment derives its group),
/// and the step it was authored at.
struct Authored {
    mutation_id: String,
    commit_seq: i64,
    row: usize,
    actor: String,
    effect_id: String,
    writer: bool,
    at: usize,
}

struct History {
    path: std::path::PathBuf,
    hosted: Arc<Mutex<Hosted>>,
    clock: Ticking,
    driver: Option<RemoteDriver>,
    locals: Vec<String>,
    authored: Vec<Authored>,
    settlements: Vec<Settled>,
    steps: usize,
}

/// One settlement the device reported: the step that observed it, how many replays the
/// deployment had received by the end of that turn, and the replica the device then held.
struct Settled {
    at: usize,
    received: usize,
    mutation_id: String,
    outcome: RemoteMutationOutcome,
}

impl History {
    fn new(faults: VecDeque<Fault>) -> Self {
        let path = storage::testkit::Scratch::path("settlement.db");
        let store = reopen_documents_store(&path);
        let (mut page, _) = documents_page_at(ROWS[0], "p1");
        for row in &ROWS[1..] {
            let other = documents_page_write(row);
            page.members.extend(other.members);
            page.projections.extend(other.projections);
        }
        let receipt = WriteQueue::receipt(&page).unwrap();
        let remote = store.remote();
        remote
            .page()
            .attempt()
            .write(&page.subscription, &receipt.page_id)
            .unwrap();
        remote
            .held()
            .write(&page, &receipt, &held_record(&page.subscription))
            .unwrap();
        store.close().unwrap();
        drop(store);
        let store = reopen_documents_store(&path);
        let locals = ROWS
            .iter()
            .map(|row| store.id().local().read("documents", row).unwrap().unwrap())
            .collect();
        let hosted = Arc::new(Mutex::new(Hosted::new(faults)));
        let clock = Ticking::default();
        let driver = Self::open(store, &hosted, &clock);
        Self {
            path,
            hosted,
            clock,
            driver: Some(driver),
            locals,
            authored: Vec::new(),
            settlements: Vec::new(),
            steps: 0,
        }
    }

    fn open(
        store: Arc<storage::EmbeddedStore>,
        hosted: &Arc<Mutex<Hosted>>,
        clock: &Ticking,
    ) -> RemoteDriver {
        RemoteDriver::open(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            NativeStore::new(store),
            Deployment {
                hosted: Arc::clone(hosted),
            },
            clock.clone(),
            remote::testkit::Unreachable,
        )
    }

    fn driver(&mut self) -> &mut RemoteDriver {
        self.driver.as_mut().unwrap()
    }

    fn store(&mut self) -> Arc<storage::EmbeddedStore> {
        self.driver().db()
    }

    fn hosted(&self) -> std::sync::MutexGuard<'_, Hosted> {
        self.hosted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn author(&mut self, row: usize, verdict: Verdict, writer: bool) {
        let mutation_id = format!("m{}", self.authored.len());
        let store = self.store();
        let call = storage::MutationCall {
            args: "{}".to_owned(),
            mutation_id: mutation_id.clone(),
            name: "documents:write".to_owned(),
        };
        store.mutation().cache().read(&call).unwrap();
        let operation = if writer {
            let executed = store
                .merge()
                .author()
                .execute(
                    storage::MergeFieldAuthorRequest {
                        table: "documents".to_owned(),
                        row_id: self.locals[row].clone(),
                        field: "body".to_owned(),
                        kind: storage::MergeFieldKind::Text,
                    },
                    storage::MergeAuthorPlan::from_json(
                        r#"{"commands":[{"type":"textInsert","slot":0,"target":{"type":"root"},"anchor":{"type":"start"},"text":"x"}],"result":{"type":"null"}}"#,
                    )
                    .unwrap(),
                )
                .unwrap();
            storage::MergeOperation::FieldMerge {
                update: executed.update,
            }
        } else {
            storage::MergeOperation::Plan {
                plan: r#"{"commands":[{"type":"textInsert","slot":0,"target":{"type":"root"},"anchor":{"type":"start"},"text":"x"}],"result":{"type":"null"}}"#.to_owned(),
                group: None,
            }
        };
        let committed = store
            .doc()
            .commit(
                storage::WriteBatch {
                    merge_ops: vec![storage::MergeOp {
                        row: storage::RowKey {
                            table: "documents".to_owned(),
                            document_id: self.locals[row].clone(),
                        },
                        field: "body".to_owned(),
                        seed: None,
                        operation,
                    }],
                    ..storage::WriteBatch::default()
                },
                &storage::CommitOptions::decode(
                    None,
                    Some(call.mutation_id),
                    Some(call.name),
                    Some(call.args),
                    Some("null".to_owned()),
                    Some(replay_envelope_json(&mutation_id, 0)),
                    Some(1),
                    true,
                    false,
                )
                .unwrap(),
            )
            .unwrap();
        let queued = store
            .remote()
            .envelope()
            .list(64)
            .unwrap()
            .iter()
            .map(|json| PushEnvelope::decode(json).unwrap())
            .find(|envelope| envelope.mutation_id == mutation_id)
            .unwrap();
        assert_eq!(queued.merge.len(), 1, "one splice authors one group");
        let depends = self.depends(&store, row);
        let mut hosted = self.hosted();
        hosted.verdicts.insert(mutation_id.clone(), verdict);
        hosted.depends.insert(mutation_id.clone(), depends);
        drop(hosted);
        self.authored.push(Authored {
            mutation_id,
            commit_seq: committed.commit_seq,
            row,
            actor: queued.merge[0].actor_id.clone(),
            effect_id: queued.merge[0].effect_id.clone(),
            writer,
            at: self.steps,
        });
    }

    /// The earlier mutations a new group of `row` stands on: every earlier group of its row the
    /// replica still holds, none it holds rejected, whether a settlement refused it, the
    /// deployment's run applied without it, or a reclaim took it out with its predecessor before
    /// its own replay settled.
    fn depends(&self, store: &storage::EmbeddedStore, row: usize) -> Vec<String> {
        self.authored
            .iter()
            .filter(|earlier| {
                earlier.row == row
                    && store
                        .merge()
                        .effect()
                        .read(
                            &storage::FieldAt::new("documents", &self.locals[row], "body"),
                            &earlier.effect_id,
                        )
                        .unwrap()
                        .is_none_or(|held| held.status != storage::MergeEffectStatus::Rejected)
            })
            .map(|earlier| earlier.mutation_id.clone())
            .collect()
    }

    fn turn(&mut self) {
        self.clock.advance(300);
        let tick = crate::task::block_on(self.driver().ready(false, || false)).unwrap();
        let at = self.steps;
        let received = self.hosted().received.len();
        self.settlements
            .extend(tick.settlements.into_iter().map(|settlement| Settled {
                at,
                received,
                mutation_id: settlement.mutation_id,
                outcome: settlement.outcome,
            }));
    }

    fn refused(&self, row: usize) -> bool {
        self.authored.iter().any(|authored| {
            authored.row == row
                && self.settlements.iter().any(|settled| {
                    settled.mutation_id == authored.mutation_id
                        && settled.outcome != RemoteMutationOutcome::Applied
                })
        })
    }

    fn reopen(&mut self) {
        drop(self.driver.take());
        let store = reopen_documents_store(&self.path);
        self.driver = Some(Self::open(store, &self.hosted, &self.clock));
    }

    fn quiesce(&mut self) {
        self.hosted().faults.clear();
        for _ in 0..64 {
            self.turn();
            let store = self.store();
            if store.remote().envelope().list(1).unwrap().is_empty()
                && store.remote().retired().list(1).unwrap().is_empty()
                && self.driver().pushes.inflight.is_empty()
            {
                return;
            }
        }
        panic!("the push queue never drained against a deployment that answers every replay");
    }

    /// The settlement error's `field` (`code` or `refusal`) a deployment answer carries.
    fn code(result: &FunctionResult, field: &str) -> Option<String> {
        let data = match result {
            FunctionResult::ConvexError(error) => &error.data,
            FunctionResult::Value(value) => match value {
                Value::Object(fields) => fields.get("error")?,
                _ => return None,
            },
            FunctionResult::ErrorMessage(_) => return None,
        };
        match data {
            Value::Object(fields) => match fields.get(field) {
                Some(Value::String(code)) => Some(code.clone()),
                _ => None,
            },
            _ => None,
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        write!(out, "{byte:02x}").unwrap();
        out
    })
}

fn settings(cases: u64) -> hegel::Settings {
    let setting = |name: &str, default: u64| {
        env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    };
    let settings = hegel::Settings::new().suppress_health_check([
        hegel::HealthCheck::FilterTooMuch,
        hegel::HealthCheck::TooSlow,
        hegel::HealthCheck::TestCasesTooLarge,
        hegel::HealthCheck::LargeInitialTestCase,
    ]);
    if env::var_os("HEGEL_SOAK").is_some() {
        settings
            .test_cases(setting("HEGEL_CASES", 10_000))
            .seed(
                env::var("HEGEL_SEED")
                    .ok()
                    .and_then(|seed| seed.parse().ok()),
            )
            .derandomize(false)
            .database(env::var("HEGEL_DB").ok())
    } else {
        settings
            .test_cases(setting("HEGEL_CASES", cases))
            .derandomize(true)
            .database(None)
    }
}

fn draw_history(tc: &hegel::TestCase) -> History {
    let faults = tc.draw(
        gs::vecs(gs::sampled_from(vec![
            Fault::Deliver,
            Fault::Deliver,
            Fault::LoseRequest,
            Fault::LoseResponse,
        ]))
        .max_size(12),
    );
    let mut history = History::new(faults.into());
    let verdicts = vec![
        Verdict::Applied,
        Verdict::Applied,
        Verdict::Rejected,
        Verdict::Skipped,
    ];
    let restored = tc.draw(gs::integers::<usize>().max_value(4));
    for _ in 0..restored {
        let row = tc.draw(gs::integers::<usize>().max_value(ROWS.len() - 1));
        let verdict = tc.draw(gs::sampled_from(verdicts.clone()));
        let writer = tc.draw(gs::booleans());
        history.author(row, verdict, writer);
    }
    if restored > 0 && tc.draw(gs::booleans()) {
        let through = tc.draw(gs::integers::<usize>().max_value(restored - 1));
        let replica = hex(&history.store().replica().id().unwrap());
        let seq = history.authored[through].commit_seq;
        // The deployment settled the reclaimed prefix without applying it. A group that follows
        // one and that the deployment admits instead fails its settlement with "accepted merge
        // effect was already rejected locally", since the reclaim rejected it on the device with
        // its predecessor.
        let refused = history.authored[..=through]
            .iter()
            .filter(|authored| authored.writer)
            .map(|authored| authored.actor.clone())
            .collect::<Vec<_>>();
        let unapplied = history.authored[..=through]
            .iter()
            .map(|authored| authored.mutation_id.clone())
            .collect::<Vec<_>>();
        let mut hosted = history.hosted();
        hosted.reclaimed = Some((replica, seq));
        hosted.refused.extend(refused);
        hosted.unapplied.extend(unapplied);
    }
    let steps = tc.draw(gs::integers::<usize>().min_value(1).max_value(24));
    for _ in 0..steps {
        history.steps += 1;
        match tc.draw(gs::sampled_from(vec![
            Step::Author,
            Step::Splice,
            Step::Turn,
            Step::Turn,
            Step::Reopen,
        ])) {
            step @ (Step::Author | Step::Splice) => {
                let row = tc.draw(gs::integers::<usize>().max_value(ROWS.len() - 1));
                // A splice authors as the replica, at the counter its field's rendered history
                // implies; once a group of the field is refused, the next splice mints that
                // refused group's identity again and settles as `duplicateIdentity` (see the lane
                // report), so no splice follows a refusal here.
                if matches!(step, Step::Splice) && history.refused(row) {
                    continue;
                }
                let verdict = tc.draw(gs::sampled_from(verdicts.clone()));
                history.author(row, verdict, matches!(step, Step::Author));
            }
            Step::Turn => history.turn(),
            Step::Reopen => history.reopen(),
        }
    }
    history.steps += 1;
    history.quiesce();
    history
}

/// Whatever the deployment lost, repeated or answered after a reopen, every write settles once,
/// with the verdict the deployment recorded for its id; its durable disposition is that verdict,
/// a same-id retry answers it without running again, and no replay of a settled id is sent again.
#[test]
fn every_write_settles_once_with_the_deployments_verdict() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut history = draw_history(&tc);
        let store = history.store();
        let hosted = history.hosted();
        for authored in &history.authored {
            let settled = history
                .settlements
                .iter()
                .filter(|settled| settled.mutation_id == authored.mutation_id)
                .collect::<Vec<_>>();
            assert_eq!(
                settled.len(),
                1,
                "{} settled {} times",
                authored.mutation_id,
                settled.len()
            );
            let settled = settled[0];
            // A replay standing on a refused group is retired on the device, unsent, with the
            // verdict the deployment gives such a group; every other one lands with the
            // deployment's verdict, however often it was answered rebase before it did.
            let (expected, refusal) =
                if settled.outcome == RemoteMutationOutcome::Rejected(RejectionCode::Reclaimed) {
                    (Some("EMBEDDED_REPLAY_RECLAIMED".to_owned()), None)
                } else if let Some(result) = hosted.settled.get(&authored.mutation_id) {
                    (History::code(result, "code"), History::code(result, "refusal"))
                } else {
                    assert!(
                        hosted.depends[&authored.mutation_id]
                            .iter()
                            .any(|earlier| !hosted.applied(earlier)),
                        "{} was retired without the deployment's verdict though nothing it stands on was refused",
                        authored.mutation_id
                    );
                    (
                        Some("EMBEDDED_INADMISSIBLE".to_owned()),
                        Some("contextMismatch".to_owned()),
                    )
                };
            assert_eq!(
                (
                    settled.outcome.code().map(str::to_owned),
                    settled.outcome.refusal().map(|refusal| refusal.code().to_owned())
                ),
                (expected.clone(), refusal.clone()),
                "{} settled apart from the deployment's verdict",
                authored.mutation_id
            );
            // The mutation keeps its code, and an inadmissible one its refusal after a colon.
            let expected = expected.map(|code| {
                refusal
                    .as_ref()
                    .map_or_else(|| code.clone(), |refusal| format!("{code}:{refusal}"))
            });
            assert!(
                hosted.received[settled.received..]
                    .iter()
                    .all(|(mutation_id, _)| *mutation_id != authored.mutation_id),
                "{} was replayed after it settled",
                authored.mutation_id
            );
            let disposition = store.mutation().disposition(&authored.mutation_id).unwrap();
            match &expected {
                None => assert!(
                    matches!(
                        disposition,
                        storage::Disposition::Committed { commit_seq, .. }
                            if commit_seq == authored.commit_seq
                    ),
                    "{}: {disposition:?}",
                    authored.mutation_id
                ),
                Some(code) => assert!(
                    matches!(
                        &disposition,
                        storage::Disposition::Rejected { commit_seq, error }
                            if *commit_seq == authored.commit_seq && error == code
                    ),
                    "{}: {disposition:?}, expected {code}",
                    authored.mutation_id
                ),
            }
            let retried = store
                .mutation()
                .cache()
                .read(&storage::MutationCall {
                    args: "{}".to_owned(),
                    mutation_id: authored.mutation_id.clone(),
                    name: "documents:write".to_owned(),
                })
                .unwrap();
            assert_eq!(retried.commit_seq, Some(authored.commit_seq));
            assert_eq!(
                store.mutation().disposition(&authored.mutation_id).unwrap(),
                disposition,
                "a same-id retry changed {}'s disposition",
                authored.mutation_id
            );
        }
    })
    .settings(settings(200))
    .run();
}

/// A group settled without applying, or one the deployment's run did not take, moves its field's
/// writer to a fresh actor: no group the
/// writer authors after that settlement names a refused writer's actor, and an actor writes one
/// field.
#[test]
fn a_refused_group_moves_its_field_to_a_fresh_actor() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let history = draw_history(&tc);
        let mut fields = BTreeMap::new();
        for authored in history.authored.iter().filter(|authored| authored.writer) {
            assert_eq!(
                *fields.entry(authored.actor.clone()).or_insert(authored.row),
                authored.row,
                "actor {} writes two fields",
                authored.actor
            );
        }
        let hosted = history.hosted();
        for settled in &history.settlements {
            let skipped = matches!(
                hosted.verdicts.get(&settled.mutation_id),
                Some(Verdict::Skipped)
            );
            if settled.outcome == RemoteMutationOutcome::Applied && !skipped {
                continue;
            }
            let refused = history
                .authored
                .iter()
                .find(|authored| authored.mutation_id == settled.mutation_id)
                .unwrap();
            for later in history
                .authored
                .iter()
                .filter(|later| refused.writer && later.writer && later.at > settled.at)
            {
                assert_ne!(
                    later.actor, refused.actor,
                    "{} was authored by {}'s refused actor after it settled {:?}",
                    later.mutation_id, refused.mutation_id, settled.outcome
                );
            }
        }
    })
    .settings(settings(200))
    .run();
}

/// A replica restored below what the deployment reclaimed settles exactly the envelopes at or
/// below the reclaimed sequence as `EMBEDDED_REPLAY_RECLAIMED`, takes a fresh replica id once,
/// and pushes the rest under it; a replica the deployment never reclaimed keeps its id.
#[test]
fn a_reclaimed_replay_rotates_the_replica_and_pushes_the_rest() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut history = draw_history(&tc);
        let replica = hex(&history.store().replica().id().unwrap());
        let hosted = history.hosted();
        let reclaimed = history
            .settlements
            .iter()
            .filter(|settled| {
                settled.outcome == RemoteMutationOutcome::Rejected(RejectionCode::Reclaimed)
            })
            .collect::<Vec<_>>();
        let Some((restored, through)) = hosted.reclaimed.clone() else {
            assert!(reclaimed.is_empty());
            assert!(
                hosted.removed.is_empty(),
                "a replica never reclaimed was retired"
            );
            assert!(hosted
                .received
                .iter()
                .all(|(_, sent)| *sent == hosted.received[0].1));
            return;
        };
        assert_ne!(replica, restored, "the replica kept its reclaimed id");
        assert!(
            hosted.removed.contains(&restored),
            "the rotated replica never asked the deployment to collect its reclaimed pages"
        );
        assert!(
            hosted.removed.iter().all(|removed| *removed == restored),
            "a removal named a replica other than the reclaimed one: {:?}",
            hosted.removed
        );
        assert_eq!(
            reclaimed
                .iter()
                .map(|settled| settled.mutation_id.clone())
                .collect::<BTreeSet<_>>(),
            history
                .authored
                .iter()
                .filter(|authored| authored.commit_seq <= through)
                .map(|authored| authored.mutation_id.clone())
                .collect::<BTreeSet<_>>(),
            "exactly the envelopes the deployment reclaimed settle as reclaimed"
        );
        let first = reclaimed
            .iter()
            .map(|settled| settled.received)
            .min()
            .unwrap();
        assert!(
            hosted.received[first..]
                .iter()
                .all(|(_, sent)| *sent == replica),
            "a replay went out under a replica id other than the one the reclaim rotated to"
        );
    })
    .settings(settings(200))
    .run();
}
