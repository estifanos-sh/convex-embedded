//! The push lane costs its window, not the queue behind it: dispatching the next window and
//! settling an answered one spend the same however many durable envelopes are queued, so draining
//! a queue is linear in it.

use super::*;

use crate::HEAP;
use hegel::{generators as gs, Hegel, TestCase};
use remote::driver::testkit::REPLAY_INFLIGHT_LIMIT;
use testkit::{Dimension, Scaling, Shape, Work};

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

/// Engine work, heap bytes and heap blocks `run` spends.
fn spent<R>(store: &storage::EmbeddedStore, run: impl FnOnce() -> R) -> ([u64; 3], R) {
    let before = store.work();
    let (usage, out) = HEAP.measure(run);
    ([store.work() - before, usage.allocated, usage.blocks], out)
}

/// What dispatching the first window, then settling it answered, spends with `queued` envelopes.
fn window(shape: &Shape, args: &[String]) -> Work {
    let queued = shape.count("queued");
    let store = test_store("remote-drain.db");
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
    Work::new()
        .with("dispatch work", dispatch[0])
        .with("dispatch bytes", dispatch[1])
        .with("dispatch blocks", dispatch[2])
        .with("settle work", settle[0])
        .with("settle bytes", settle[1])
        .with("settle blocks", settle[2])
}

#[test]
fn dispatch_and_settlement_cost_the_window_not_the_queue_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::flat("queued", 100, 200)])
        .slack("dispatch work", 8)
        .slack("dispatch bytes", 4_096)
        .slack("dispatch blocks", 16)
        .slack("settle work", 8)
        .slack("settle bytes", 4_096)
        .slack("settle blocks", 16);
    Hegel::new(|tc: TestCase| {
        let args = tc.draw(gs::vecs(gs::text().max_size(64)).max_size(8));
        scaling.check(&tc, &mut |shape| window(shape, &args));
    })
    .settings(testkit::settings(4))
    .run();
}
