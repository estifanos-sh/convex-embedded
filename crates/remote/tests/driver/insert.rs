//! The deployment's run wins on inserts: an applied settlement names each of the device's inserts
//! the run made a row for, by the device's ordinal, and leaves out the rest. The device binds each
//! named row to its hosted id and drops every row the run did not make, in the settling
//! transaction, so it holds exactly the deployment's rows and no orphan of its own.

use hegel::generators as gs;

use super::*;

static STORES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn local(ordinal: usize) -> String {
    format!("t|{ordinal:032x}")
}

fn hosted(ordinal: usize) -> String {
    format!("h{ordinal:031x}")
}

/// Commits the device's run of the mutation: every row it inserted, and the envelope that names
/// them.
fn commit(store: &storage::EmbeddedStore, locals: &[String], envelope: &serde_json::Value) {
    store
        .doc()
        .commit(
            storage::WriteBatch {
                doc_writes: locals
                    .iter()
                    .map(|id| storage::DocWrite {
                        table: "t".to_owned(),
                        id: id.clone(),
                        data: storage::testkit::data("{}"),
                        cols: Vec::new(),
                        creation_time: 1.0,
                    })
                    .collect(),
                ..storage::WriteBatch::default()
            },
            &storage::CommitOptions::decode(
                None,
                Some("insert".to_owned()),
                Some("documents:write".to_owned()),
                Some(storage::json::parse("{}").unwrap()),
                Some(storage::json::parse("null").unwrap()),
                Some(storage::testkit::record(&envelope.to_string()).unwrap()),
                Some(1),
                true,
                false,
            )
            .unwrap(),
        )
        .unwrap();
}

#[test]
fn an_applied_settlement_binds_the_inserts_the_run_made_and_drops_the_rest() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let count = tc.draw(gs::integers::<usize>().min_value(1).max_value(4));
        let made: Vec<bool> = (0..count).map(|_| tc.draw(gs::booleans())).collect();
        let store = test_store(&format!(
            "remote-insert-{}.db",
            STORES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let locals = (0..count).map(local).collect::<Vec<_>>();
        let mut envelope: serde_json::Value =
            serde_json::from_str(&replay_envelope_json("insert", 0)).unwrap();
        envelope["localInserts"] = serde_json::json!(locals);
        envelope["inserts"] = (0..count)
            .map(|ordinal| {
                serde_json::json!({ "mutationId": "insert", "ordinal": ordinal, "table": "t" })
            })
            .collect();
        commit(&store, &locals, &envelope);
        let queued = store
            .remote()
            .envelope()
            .list(8)
            .unwrap()
            .into_iter()
            .map(|queued| PushEnvelope::decode(queued).unwrap())
            .find(|queued| queued.mutation_id == "insert")
            .unwrap();
        let mut driver = test_driver(
            Arc::clone(&store),
            TraceTransport {
                trace: Arc::new(Mutex::new(TransportTrace::default())),
            },
        );
        let inserts = (0..count)
            .filter(|ordinal| made[*ordinal])
            .map(|ordinal| serde_json::json!({ "ordinal": ordinal, "table": "t", "id": hosted(ordinal) }))
            .collect::<Vec<_>>();
        let result = FunctionResult::Value(
            remote::sync::decode(serde_json::json!({
                "mutationId": "insert",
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
        driver
            .pushes
            .complete(
                &driver.session,
                Arc::new(queued),
                &result,
                RemoteTick::default(),
                0,
                None,
            )
            .unwrap();
        assert_eq!(store.remote().envelope().list(8).unwrap(), Vec::<storage::QueuedPush>::new());
        for (ordinal, id) in locals.iter().enumerate() {
            let held = store.doc().read("t", id).unwrap();
            let mapping = store.id().read("t", id).unwrap();
            if made[ordinal] {
                assert!(held.is_some(), "row {ordinal} the run made is kept");
                assert_eq!(
                    mapping.and_then(|mapping| mapping.convex_id().map(str::to_owned)),
                    Some(hosted(ordinal)),
                    "row {ordinal} is bound to the run's row",
                );
            } else {
                assert_eq!(held, None, "row {ordinal} the run did not make is dropped");
                assert!(
                    mapping.and_then(|mapping| mapping.convex_id().map(str::to_owned)).is_none(),
                    "row {ordinal} the run did not make names no hosted row",
                );
            }
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(40)
            .derandomize(true)
            .database(None),
    )
    .run();
}
