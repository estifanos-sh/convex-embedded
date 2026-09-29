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
    received: Vec<(String, bool)>,
    events: VecDeque<TransportEvent>,
    version: Option<StateVersion>,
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
        self.received.push((id.clone(), direct));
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
                return failure("EMBEDDED_DIVERGENCE");
            }
            let refused = rejected_push_result(&id, "EMBEDDED_DIVERGENCE");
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
                "revisions": [],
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

/// The code each replay settles with: a divergence for one refused on every run, a rejection for
/// one naming a row whose insert settled without applying (it can never run on the deployment),
/// and none for any other, which applies.
fn expected(queue: &[Drawn]) -> Vec<Option<&'static str>> {
    let mut codes: Vec<Option<&'static str>> = Vec::with_capacity(queue.len());
    for drawn in queue {
        let code = if drawn.names.is_some_and(|named| codes[named].is_some()) {
            Some("EMBEDDED_REJECTED")
        } else if matches!(drawn.kind, Kind::Refused) {
            Some("EMBEDDED_DIVERGENCE")
        } else {
            None
        };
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
        let hosted = Arc::new(Mutex::new(Hosted {
            queue: queue.clone(),
            ..Hosted::default()
        }));
        let mut driver = RemoteDriver::open(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            NativeStore::new(Arc::clone(&store)),
            Deployment {
                hosted: Arc::clone(&hosted),
            },
            StepClock::default(),
            remote::testkit::Unreachable,
        );
        driver.session.connected = true;
        let mut settled = BTreeMap::new();
        for _ in 0..4 * queue.len() + 4 {
            let tick = crate::task::block_on(driver.ready(false, || false)).unwrap();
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
        for (index, code) in expected(&queue).into_iter().enumerate() {
            let id = Drawn::id(index);
            assert_eq!(settled.get(&id).copied(), Some(code), "{id} of {queue:?}");
            let calls = hosted
                .received
                .iter()
                .filter(|(received, _)| *received == id)
                .map(|(_, direct)| *direct)
                .collect::<Vec<_>>();
            let sent = match code {
                None => vec![true],
                Some("EMBEDDED_DIVERGENCE") => vec![true, false],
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
