//! The push lane costs its window, not the queue behind it: dispatching the next window and
//! settling an answered one spend the same with 1x and 10x durable envelopes queued, so draining
//! a queue is linear in it.

use super::*;

use crate::HEAP;
use hegel::{generators as gs, Hegel, TestCase};
use remote::driver::testkit::REPLAY_INFLIGHT_LIMIT;

/// An envelope whose args carry the drawn fields.
fn envelope(mutation_id: &str, commit_seq: i64, args: &[String]) -> String {
    let mut json: serde_json::Value =
        serde_json::from_str(&replay_envelope_json(mutation_id, commit_seq)).unwrap();
    json["args"] = args
        .iter()
        .enumerate()
        .map(|(index, value)| {
            (
                format!("f{index}"),
                serde_json::Value::String(value.clone()),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    json.to_string()
}

#[derive(Debug, Clone, Copy)]
struct Spent {
    work: u64,
    bytes: u64,
    blocks: u64,
}

impl Spent {
    fn flat(self, small: Self) -> bool {
        self.work <= small.work + small.work / 4 + 8
            && self.bytes <= small.bytes + small.bytes / 4 + 4_096
            && self.blocks <= small.blocks + small.blocks / 4 + 16
    }
}

fn spent<R>(store: &storage::EmbeddedStore, run: impl FnOnce() -> R) -> (Spent, R) {
    let before = store.work();
    let (usage, out) = HEAP.measure(run);
    (
        Spent {
            work: store.work() - before,
            bytes: usage.allocated,
            blocks: usage.blocks,
        },
        out,
    )
}

/// What dispatching the first window, then settling it answered, spends with `queued` envelopes.
fn window(case: usize, queued: usize, args: &[String]) -> (Spent, Spent) {
    let store = test_store(&format!("remote-drain-{case}-{queued}.db"));
    let mut envelopes = Vec::new();
    for at in 0..queued {
        let id = format!("m{at:06}");
        let seq = i64::try_from(at).unwrap() + 1;
        let json = envelope(&id, seq, args);
        storage::testkit::envelope_write(&store, &id, seq, &json, seq).unwrap();
        envelopes.push((id, json));
    }
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = test_driver(Arc::clone(&store), TraceTransport { trace });
    driver.session.connected = true;
    let (dispatch, tick) = spent(&store, || {
        crate::task::block_on(async { driver.dispatch().await.unwrap() })
    });
    assert_eq!(tick.push_attempted, REPLAY_INFLIGHT_LIMIT);
    driver.pushes.inflight.clear();
    for (id, json) in envelopes.iter().take(REPLAY_INFLIGHT_LIMIT) {
        let (send, result) = oneshot::channel();
        send.send(applied_push_result(id)).unwrap();
        driver.pushes.inflight.push_back(InflightPush {
            request_id: 0,
            envelope: Arc::new(PushEnvelope::decode(json).unwrap()),
            direct: false,
            result,
            answered: None,
            sent_at: 0,
            consumed_seq: 0,
        });
    }
    let (settle, settled) = spent(&store, || driver.settle().unwrap());
    assert_eq!(settled.settlements.len(), REPLAY_INFLIGHT_LIMIT);
    assert_eq!(
        store.remote().envelope().list(queued).unwrap().len(),
        queued - REPLAY_INFLIGHT_LIMIT
    );
    (dispatch, settle)
}

#[test]
fn dispatch_and_settlement_cost_the_window_not_the_queue_at_1x_and_10x() {
    let mut case = 0;
    Hegel::new(|tc: TestCase| {
        let args = tc.draw(gs::vecs(gs::text().max_size(64)).max_size(8));
        case += 1;
        let (dispatch_one, settle_one) = window(case, 100, &args);
        let (dispatch_ten, settle_ten) = window(case, 1_000, &args);
        eprintln!(
            "DRAIN dispatch 100={dispatch_one:?} 1000={dispatch_ten:?}; settle 100={settle_one:?} \
             1000={settle_ten:?}"
        );
        assert!(
            dispatch_ten.flat(dispatch_one),
            "dispatch grew with the queue: {dispatch_one:?}, then {dispatch_ten:?}"
        );
        assert!(
            settle_ten.flat(settle_one),
            "settlement grew with the queue: {settle_one:?}, then {settle_ten:?}"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(4)
            .derandomize(true)
            .database(None),
    )
    .run();
}
