//! Drawn replay queues against a deployment that refuses some replays on every run: their hosted
//! inserts diverge from the ones the device carried. Later replays insert rows of their own and
//! name rows earlier ones inserted.

use hegel::generators as gs;

use super::*;

const TABLE: &str = "issues";

#[derive(Clone, Copy, Debug, hegel::PrettyPrintable)]
enum Kind {
    Plain,
    Inserts,
    Refused,
}

/// One queued replay: whether it inserts a row, whether every run of it diverges, and the earlier
/// replay whose inserted row its arguments name.
#[derive(Clone, Debug)]
struct Drawn {
    kind: Kind,
    names: Option<usize>,
}

impl Drawn {
    fn id(index: usize) -> String {
        format!("m{index}")
    }

    fn local(index: usize) -> String {
        format!("{TABLE}|{index:032x}")
    }

    fn inserts(&self) -> bool {
        matches!(self.kind, Kind::Inserts | Kind::Refused)
    }

    fn envelope(&self, index: usize) -> String {
        let id = Self::id(index);
        let mut envelope: serde_json::Value =
            serde_json::from_str(&replay_envelope_json(&id, commit_seq(index))).unwrap();
        if self.inserts() {
            envelope["localInserts"] = serde_json::json!([Self::local(index)]);
            envelope["inserts"] =
                serde_json::json!([{ "mutationId": id, "ordinal": 0, "table": TABLE }]);
        }
        if let Some(named) = self.names {
            envelope["args"] = serde_json::json!({ "id": Self::local(named) });
            envelope["idPaths"] = serde_json::json!(["/id"]);
        }
        envelope.to_string()
    }
}

fn commit_seq(index: usize) -> i64 {
    i64::try_from(index).unwrap() + 1
}

/// What the deployment holds: the replays it settled, and every replay it received, by id and
/// whether the call was direct.
#[derive(Default)]
struct Hosted {
    queue: Vec<Drawn>,
    settled: BTreeMap<String, FunctionResult>,
    /// Every replay received: its id, whether the call was direct, and the actor that sent it.
    received: Vec<(String, bool, usize)>,
    /// The actor sending now: each restart of the device starts the next.
    actor: usize,
    /// Store writes to fail, armed as a refused replay's settlement is answered.
    faults: Arc<Mutex<VecDeque<StorageFault>>>,
    /// The failures each refused replay's settlement arms, by id.
    arms: BTreeMap<String, Vec<StorageFault>>,
    events: VecDeque<TransportEvent>,
    version: Option<StateVersion>,
    /// The device's clock, which each message the deployment receives moves by one.
    clock: StepClock,
    /// When the deployment first received each replay, by id and whether the call was direct.
    first: BTreeMap<(String, bool), u64>,
}

impl Hosted {
    /// `authored` is the mutation's own arguments: the push endpoint's request carries them, and a
    /// direct call is them, with the replay beside them.
    fn answer(
        &mut self,
        request: &serde_json::Value,
        authored: &serde_json::Value,
        direct: bool,
    ) -> FunctionResult {
        let id = request["mutationId"].as_str().unwrap().to_owned();
        self.received.push((id.clone(), direct, self.actor));
        self.first
            .entry((id.clone(), direct))
            .or_insert_with(|| remote::RemoteClock::monotonic_ms(&self.clock));
        if let Some(settled) = self.settled.get(&id) {
            return if direct {
                failure("EMBEDDED_DUPLICATE")
            } else {
                settled.clone()
            };
        }
        let index = id[1..].parse::<usize>().unwrap();
        let drawn = &self.queue[index];
        if let Some(named) = drawn.names {
            assert_eq!(
                authored["id"],
                serde_json::json!(format!("hosted-{named}")),
                "{id} reached the deployment without the hosted id of the row it names"
            );
        }
        if matches!(drawn.kind, Kind::Refused) {
            if direct {
                return failure("EMBEDDED_REJECTED");
            }
            let refused = rejected_push_result(&id, "EMBEDDED_REJECTED");
            if let Some(arm) = self.arms.remove(&id) {
                self.faults
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .extend(arm);
            }
            self.settled.insert(id, refused.clone());
            return refused;
        }
        let inserts = if drawn.inserts() {
            serde_json::json!([{ "ordinal": 0, "table": TABLE, "id": format!("hosted-{index}") }])
        } else {
            serde_json::json!([])
        };
        let applied = FunctionResult::Value(
            Value::try_from(serde_json::json!({
                "mutationId": id,
                "outcome": "applied",
                "result": null,
                "inserts": inserts,
                "schedules": [],
                "uploads": [],

                "merge": [],
                "authoritative": [],
            }))
            .unwrap(),
        );
        self.settled.insert(id, applied.clone());
        applied
    }
}

fn failure(code: &str) -> FunctionResult {
    FunctionResult::ConvexError(ConvexError {
        message: format!("{code} failed the replicated mutation"),
        data: settlement_error(code),
    })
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
        future::ready(Ok(())).boxed()
    }

    fn send(&mut self, message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        let mut hosted = self.hosted();
        hosted.clock.advance(1);
        if let ClientMessage::Mutation {
            request_id, args, ..
        } = message
        {
            let args = serde_json::from_str::<serde_json::Value>(args.get()).unwrap();
            let direct = args[0].get("embeddedReplay").is_some();
            let request = args[0]
                .get("request")
                .or_else(|| args[0].get("embeddedReplay"))
                .filter(|request| request.get("mutationId").is_some());
            let authored = if direct {
                &args[0]
            } else {
                &args[0]["request"]["args"]
            };
            let result = request.map_or(FunctionResult::Value(Value::Null), |request| {
                hosted.answer(request, authored, direct)
            });
            let start = hosted.version.unwrap_or_else(StateVersion::initial);
            let end = StateVersion {
                ts: start.ts.succ().unwrap(),
                ..start
            };
            hosted.events.push_back(TransportEvent::ServerMessage(
                ServerMessage::MutationResponse {
                    request_id,
                    result,
                    ts: Some(end.ts),
                    log_lines: LogLinesMessage(Vec::new()),
                },
            ));
            hosted
                .events
                .push_back(TransportEvent::ServerMessage(ServerMessage::Transition {
                    start_version: start,
                    end_version: end,
                    modifications: Vec::new(),
                    client_clock_skew: None,
                    server_ts: None,
                }));
            hosted.version = Some(end);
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

fn draw_queue(tc: &hegel::TestCase) -> Vec<Drawn> {
    let length = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
    let mut queue: Vec<Drawn> = Vec::with_capacity(length);
    for _ in 0..length {
        let kind = tc.draw(gs::sampled_from(vec![
            Kind::Plain,
            Kind::Inserts,
            Kind::Refused,
        ]));
        let inserters = queue
            .iter()
            .enumerate()
            .filter(|(_, drawn)| drawn.inserts())
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let names = if !inserters.is_empty() && tc.draw(gs::booleans()) {
            Some(tc.draw(gs::sampled_from(inserters)))
        } else {
            None
        };
        queue.push(Drawn { kind, names });
    }
    queue
}

/// The code each replay settles with: a rejection for one refused on every run, and for one
/// naming a row whose insert settled without applying (it can never run on the deployment), and
/// none for any other, which applies.
fn expected(queue: &[Drawn]) -> Vec<Option<&'static str>> {
    let mut codes: Vec<Option<&'static str>> = Vec::with_capacity(queue.len());
    for drawn in queue {
        let cascaded = drawn.names.is_some_and(|named| codes[named].is_some());
        let code = (cascaded || matches!(drawn.kind, Kind::Refused)).then_some("EMBEDDED_REJECTED");
        codes.push(code);
    }
    codes
}

/// Whatever the deployment refuses on every run, the queue drains: a refused replay settles as
/// the divergence its settlement names, once, having gone out once directly and once through the
/// push endpoint; a replay naming a row whose insert never applied settles rejected without being
/// sent; every other replay applies with one direct call.
#[test]
fn a_queue_drains_whatever_replays_the_deployment_refuses_on_every_run() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let queue = draw_queue(&tc);
        let store = test_store("remote-refusal-queue.db");
        for (index, drawn) in queue.iter().enumerate() {
            storage::testkit::envelope_write(
                &store,
                &Drawn::id(index),
                commit_seq(index),
                &drawn.envelope(index),
                commit_seq(index),
            )
            .unwrap();
        }
        let clock = StepClock::default();
        let hosted = Arc::new(Mutex::new(Hosted {
            queue: queue.clone(),
            clock: clock.clone(),
            ..Hosted::default()
        }));
        let mut driver = RemoteDriver::open(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            NativeStore::new(Arc::clone(&store)),
            Deployment {
                hosted: Arc::clone(&hosted),
            },
            clock,
            remote::testkit::Unreachable,
        );
        driver.session.connected = true;
        let mut settled = BTreeMap::new();
        for _ in 0..4 * queue.len() + 4 {
            let tick = crate::task::block_on(driver.ready(false, || false)).unwrap();
            for settlement in tick.settlements {
                let code = settlement.outcome.code();
                let deployment = hosted
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let first = |direct| {
                    deployment
                        .first
                        .get(&(settlement.mutation_id.clone(), direct))
                };
                if let (Some(direct), Some(push)) = (first(true), first(false)) {
                    // A replay sent again through the push endpoint was in flight from its first
                    // call: its hosted time spans both.
                    assert!(
                        settlement.hosted_ms > push - direct,
                        "{} took {} ms hosted, sent at {direct} and again at {push}",
                        settlement.mutation_id,
                        settlement.hosted_ms
                    );
                }
                drop(deployment);
                assert!(
                    settled
                        .insert(settlement.mutation_id.clone(), code)
                        .is_none(),
                    "{} settled twice",
                    settlement.mutation_id
                );
            }
            if store.remote().envelope().list(1).unwrap().is_empty() {
                break;
            }
        }
        assert!(
            store.remote().envelope().list(1).unwrap().is_empty(),
            "the queue never drained: {settled:?}"
        );
        let hosted = hosted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let codes = expected(&queue);
        for (index, code) in codes.iter().copied().enumerate() {
            let id = Drawn::id(index);
            assert_eq!(settled.get(&id).copied(), Some(code), "{id} of {queue:?}");
            let calls = hosted
                .received
                .iter()
                .filter(|(received, _, _)| *received == id)
                .map(|(_, direct, _)| *direct)
                .collect::<Vec<_>>();
            // A replay refused on its own runs is sent and retried; one naming a row whose insert
            // never applied is settled without being sent.
            let cascaded = queue[index]
                .names
                .is_some_and(|named| codes[named].is_some());
            let sent = match code {
                None => vec![true],
                Some(_) if !cascaded => vec![true, false],
                Some(_) => Vec::new(),
            };
            assert_eq!(calls, sent, "{id} of {queue:?} went out as {calls:?}");
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// How the store refuses one write: a failure the next attempt may pass, or one that ends the
/// actor, whose host starts a fresh one over the same store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hegel::PrettyPrintable)]
enum StorageFault {
    Transient,
    Ended,
}

impl StorageFault {
    fn error(self) -> storage::StorageError {
        match self {
            Self::Transient => {
                storage::StorageError::Owner(std::io::Error::from(std::io::ErrorKind::WouldBlock))
            }
            Self::Ended => {
                storage::StorageError::Unsatisfiable("injected store failure".to_owned())
            }
        }
    }
}

/// The in-process store, failing the store writes the deployment armed, in turn: those it makes
/// while taking up a refused replay's settlement. A failed write runs nothing.
struct Faulty {
    embedded: Arc<storage::EmbeddedStore>,
    faults: Arc<Mutex<VecDeque<StorageFault>>>,
}

impl remote::RemoteStore for Faulty {
    fn jobs(&self) -> remote::StoreJobs {
        remote::StoreJobs::default()
    }

    fn run(&self, job: remote::StoreJob) -> Result<(), storage::StorageError> {
        if job.write {
            let fault = self
                .faults
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pop_front();
            if let Some(fault) = fault {
                return Err(fault.error());
            }
        }
        (job.run)(&self.embedded);
        Ok(())
    }

    fn queue(&self, job: remote::StoreJob) -> remote::RemoteStoreFuture<()> {
        (job.run)(&self.embedded);
        Box::pin(future::ready(Ok(())))
    }

    fn embedded(&self) -> Option<Arc<storage::EmbeddedStore>> {
        Some(Arc::clone(&self.embedded))
    }
}

/// The store faults each refused replay's settlement write meets, by replay: none to three,
/// each transient or ending its actor.
fn draw_arms(tc: &hegel::TestCase, queue: &[Drawn]) -> BTreeMap<String, Vec<StorageFault>> {
    let mut arms = BTreeMap::new();
    for (index, drawn) in queue.iter().enumerate() {
        if matches!(drawn.kind, Kind::Refused) {
            let count = tc.draw(gs::integers::<usize>().max_value(3));
            let arm = (0..count)
                .map(|_| {
                    tc.draw(gs::sampled_from(vec![
                        StorageFault::Transient,
                        StorageFault::Ended,
                    ]))
                })
                .collect::<Vec<_>>();
            arms.insert(Drawn::id(index), arm);
        }
    }
    arms
}

/// Each actor sent each replay at most once, direct and then through the push endpoint only when
/// the direct call failed, and a replay the deployment applies went out direct first.
fn sent_once_per_actor(queue: &[Drawn], hosted: &Mutex<Hosted>, actors: usize) {
    let hosted = hosted
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (index, code) in expected(queue).into_iter().enumerate() {
        let id = Drawn::id(index);
        let calls = hosted
            .received
            .iter()
            .filter(|(received, _, _)| *received == id)
            .collect::<Vec<_>>();
        for actor in 0..actors {
            let sent = calls
                .iter()
                .filter(|(_, _, by)| *by == actor)
                .map(|(_, direct, _)| *direct)
                .collect::<Vec<_>>();
            assert!(
                sent.is_empty() || sent == [true] || sent == [true, false],
                "actor {actor} sent {id} of {queue:?} as {sent:?}"
            );
        }
        if code != Some("EMBEDDED_REJECTED") {
            assert_eq!(
                calls.first().map(|(_, direct, _)| *direct),
                Some(true),
                "{id} of {queue:?}"
            );
        }
    }
}

fn faulty_driver(
    store: &Arc<storage::EmbeddedStore>,
    hosted: &Arc<Mutex<Hosted>>,
    faults: &Arc<Mutex<VecDeque<StorageFault>>>,
) -> RemoteDriver {
    let mut driver = RemoteDriver::open(
        RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
        Faulty {
            embedded: Arc::clone(store),
            faults: Arc::clone(faults),
        },
        Deployment {
            hosted: Arc::clone(hosted),
        },
        StepClock::default(),
        remote::testkit::Unreachable,
    );
    driver.session.connected = true;
    driver
}

/// A refused replay whose settlement the store fails to write, transiently or so that the actor
/// ends, still settles once and drains the queue, and is never sent again by the actor that heard
/// its settlement: an actor retries the local write of a settlement it holds rather than asking
/// the deployment again. Only an actor that starts after one ended sends a replay again, once,
/// and the deployment answers it from its ledger without running it.
#[test]
fn a_refused_replay_whose_settlement_the_store_fails_to_write_is_not_sent_again() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let queue = draw_queue(&tc);
        let arms = draw_arms(&tc, &queue);
        let store = test_store("remote-refusal-faults.db");
        for (index, drawn) in queue.iter().enumerate() {
            storage::testkit::envelope_write(
                &store,
                &Drawn::id(index),
                commit_seq(index),
                &drawn.envelope(index),
                commit_seq(index),
            )
            .unwrap();
        }
        let faults = Arc::new(Mutex::new(VecDeque::new()));
        let hosted = Arc::new(Mutex::new(Hosted {
            queue: queue.clone(),
            faults: Arc::clone(&faults),
            arms,
            ..Hosted::default()
        }));
        let mut driver = faulty_driver(&store, &hosted, &faults);
        let mut settled = BTreeMap::new();
        let mut actors = 1;
        for _ in 0..8 * queue.len() + 8 {
            let turn = crate::task::block_on(driver.ready(false, || false));
            match turn {
                Ok(tick) => {
                    for settlement in tick.settlements {
                        let code = settlement.outcome.code();
                        assert!(
                            settled
                                .insert(settlement.mutation_id.clone(), code)
                                .is_none(),
                            "{} settled twice",
                            settlement.mutation_id
                        );
                    }
                }
                Err(error) if error.is_transient() => {}
                Err(_) => {
                    // An actor that ends hands its host what the failed turn settled first.
                    for settlement in std::mem::take(&mut driver.session.carried_tick.settlements) {
                        let code = settlement.outcome.code();
                        assert!(
                            settled
                                .insert(settlement.mutation_id.clone(), code)
                                .is_none(),
                            "{} settled twice",
                            settlement.mutation_id
                        );
                    }
                    drop(driver);
                    let mut deployment = hosted
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    // The fresh actor opens a fresh connection, whose state starts over.
                    deployment.actor = actors;
                    deployment.version = None;
                    deployment.events.clear();
                    drop(deployment);
                    actors += 1;
                    driver = faulty_driver(&store, &hosted, &faults);
                }
            }
            if store.remote().envelope().list(1).unwrap().is_empty() {
                break;
            }
        }
        assert!(
            store.remote().envelope().list(1).unwrap().is_empty(),
            "the queue never drained: {settled:?}"
        );
        sent_once_per_actor(&queue, &hosted, actors);
        for (id, code) in &settled {
            let index = id[1..].parse::<usize>().unwrap();
            assert_eq!(*code, expected(&queue)[index], "{id} of {queue:?}");
        }
        assert_eq!(
            settled.len(),
            queue.len(),
            "every replay settles, and its host observes it: {settled:?}"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// Records one settlement a host observed, refusing a second of the same replay.
fn observed_once(
    settled: &mut BTreeMap<String, Option<&'static str>>,
    settlement: &remote::RemoteMutationSettlement,
) {
    let code = settlement.outcome.code();
    assert!(
        settled
            .insert(settlement.mutation_id.clone(), code)
            .is_none(),
        "{} settled twice",
        settlement.mutation_id
    );
}

/// A resident actor hands its host every settlement it makes, once: in the answer to the turn
/// that made it, in the next turn's answer when that turn's settlement write failed after it, or
/// when the actor closes with it still unreported. Whatever turns the host asks for and wherever
/// it closes the actor, drawn, and whatever store faults the refused replays meet, every replay
/// settles once and the host observes it once.
#[test]
fn a_resident_actor_hands_its_host_every_settlement_it_made() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let queue = draw_queue(&tc);
        let arms = draw_arms(&tc, &queue);
        let store = test_store("remote-refusal-actor.db");
        for (index, drawn) in queue.iter().enumerate() {
            storage::testkit::envelope_write(
                &store,
                &Drawn::id(index),
                commit_seq(index),
                &drawn.envelope(index),
                commit_seq(index),
            )
            .unwrap();
        }
        let faults = Arc::new(Mutex::new(VecDeque::new()));
        let hosted = Arc::new(Mutex::new(Hosted {
            queue: queue.clone(),
            faults: Arc::clone(&faults),
            arms,
            ..Hosted::default()
        }));
        let mut settled = BTreeMap::new();
        for actor in 0..32 {
            if store.remote().envelope().list(1).unwrap().is_empty() {
                break;
            }
            {
                let mut deployment = hosted
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                deployment.actor = actor;
                deployment.version = None;
                deployment.events.clear();
            }
            let driver = faulty_driver(&store, &hosted, &faults);
            let handle = driver.handle();
            let observed = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&observed);
            let task = crate::task::spawn(driver.run(move |tick| {
                seen.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .extend(tick.settlements);
            }));
            let turns = tc.draw(gs::integers::<usize>().min_value(1).max_value(12));
            let answered = crate::task::block_on(async {
                let mut answered = Vec::new();
                for _ in 0..turns {
                    if let Ok(tick) = handle.pull_ready(false).await {
                        answered.extend(tick.settlements);
                    }
                }
                // An actor a store fault ended has nothing left to close.
                let _closed = handle.close().await;
                answered
            });
            let _ended = crate::task::block_on(task).unwrap();
            let observed = std::mem::take(
                &mut *observed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            for settlement in answered.iter().chain(&observed) {
                observed_once(&mut settled, settlement);
            }
        }
        assert!(
            store.remote().envelope().list(1).unwrap().is_empty(),
            "the queue never drained: {settled:?}"
        );
        assert_eq!(
            settled.len(),
            queue.len(),
            "every replay settles: {settled:?}"
        );
        for (id, code) in &settled {
            let index = id[1..].parse::<usize>().unwrap();
            assert_eq!(*code, expected(&queue)[index], "{id} of {queue:?}");
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}
