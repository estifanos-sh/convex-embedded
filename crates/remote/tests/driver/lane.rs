use super::*;

#[test]
fn a_permanent_storage_pull_failure_reports_the_stores_own_code() {
    crate::task::block_on(async move {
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
    });
}

#[test]
fn a_permanent_pull_function_failure_settles_under_the_replication_residual() {
    crate::task::block_on(async move {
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
    });
}

#[test]
fn a_full_hosted_window_holds_before_the_durable_queue_is_consulted() {
    crate::task::block_on(async move {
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
            remote::testkit::Unreachable,
        );
        driver.session.connected = true;
        #[expect(
            clippy::collection_is_never_read,
            reason = "each sender keeps its replay's channel open until the test ends"
        )]
        let mut senders = Vec::new();
        for index in 0..remote::driver::testkit::REPLAY_INFLIGHT_LIMIT {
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
    });
}

/// A page write queued while a push was in flight is released by that push's settlement. The
/// host may yield the turn right after the settlement lands; the write must already be planned
/// by then, because nothing else is left on the wire to start a later turn.
#[test]
fn a_page_write_queued_behind_an_inflight_push_starts_even_when_the_turn_yields_after_settling() {
    crate::task::block_on(async move {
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
            .ready(false, || {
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
    });
}
