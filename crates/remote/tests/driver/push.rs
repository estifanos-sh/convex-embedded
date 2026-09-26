use super::*;

#[test]
fn a_resident_actor_serves_commands_through_its_handle_until_it_is_closed() {
    crate::task::block_on(async move {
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
        let actor = crate::task::spawn(driver.run(|_| {}));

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
    });
}

#[test]
fn a_ready_pull_settles_the_final_replay_and_reports_replica_progress_once_idle() {
    crate::task::block_on(async move {
        let store = test_store("remote-browser-settlement-pending.db");
        storage::testkit::envelope_write(
            &store,
            "settled",
            1,
            &replay_envelope_json("settled", 1),
            1,
        )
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
            remote::testkit::Unreachable,
        );
        driver.session.connected = true;
        let pushed = driver.ready(false, || false).await.unwrap();
        assert_eq!(
            pushed.pending,
            Some(RemotePending {
                inflight: 1,
                mutations: 1,
                ..RemotePending::default()
            })
        );
        assert_eq!(pushed.push_attempted, 1);

        let tick = driver.ready(false, || false).await.unwrap();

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

        clock.advance(remote::driver::testkit::PROGRESS_IDLE_MS - 1);
        driver.ready(false, || false).await.unwrap();
        assert_eq!(request_ids(&trace), vec![0]);

        clock.advance(1);
        driver.ready(false, || false).await.unwrap();
        assert_eq!(request_ids(&trace), vec![0, 1]);
        driver.ready(false, || false).await.unwrap();
        assert_eq!(request_ids(&trace), vec![0, 1]);
        assert_eq!(driver.pushes.last_reported_consumed_seq, Some(1));
    });
}

#[test]
fn a_progress_report_on_the_wire_never_holds_up_a_push_settlement() {
    crate::task::block_on(async move {
        let store = test_store("remote-progress-inflight-settles-push.db");
        storage::testkit::envelope_write(
            &store,
            "settled",
            1,
            &replay_envelope_json("settled", 1),
            1,
        )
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
            remote::testkit::Unreachable,
        );
        driver.session.connected = true;
        let pushed = driver.ready(false, || false).await.unwrap();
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

        let tick = driver.ready(false, || false).await.unwrap();
        assert_eq!(tick.push_accepted, 1);
        assert_eq!(tick.settlements.len(), 1);
        assert!(driver.pushes.progress.is_some());
        assert_eq!(driver.pushes.last_reported_consumed_seq, Some(0));
    });
}

/// A replay goes straight to its replicated mutation, which settles it in one hosted call. When
/// that call fails it settled nothing, so the same envelope is re-sent through the push endpoint,
/// whose call survives the failure and settles it; the hosted round trip spans both.
#[test]
fn a_direct_replay_that_fails_is_settled_through_the_push_endpoint() {
    crate::task::block_on(async move {
        let store = test_store("remote-direct-replay-fallback.db");
        storage::testkit::envelope_write(
            &store,
            "settled",
            1,
            &replay_envelope_json("settled", 1),
            1,
        )
        .unwrap();
        let trace = Arc::new(Mutex::new(TransportTrace {
            auto_respond_to_mutations: true,
            mutation_settlements: VecDeque::from([
                FunctionResult::ConvexError(remote::sync::ConvexError {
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
            remote::testkit::Unreachable,
        );
        driver.session.connected = true;
        let pushed = driver.ready(false, || false).await.unwrap();
        assert_eq!(pushed.push_attempted, 1);
        clock.advance(40);

        let tick = driver.ready(false, || false).await.unwrap();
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
    });
}

#[test]
fn a_failed_consumed_progress_report_is_retried() {
    crate::task::block_on(async move {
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
            remote::testkit::Unreachable,
        );
        driver.session.connected = true;

        driver.ready(false, || false).await.unwrap();
        assert!(driver.ready(false, || false).await.is_err());
        assert_eq!(driver.pushes.last_reported_consumed_seq, None);
        driver.ready(false, || false).await.unwrap();
        driver.ready(false, || false).await.unwrap();
        assert_eq!(driver.pushes.last_reported_consumed_seq, Some(0));

        let request_count = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
            .count();
        assert_eq!(request_count, 2);
    });
}

#[test]
fn an_advanced_consumed_sequence_is_reported_again() {
    crate::task::block_on(async move {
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
            remote::testkit::Unreachable,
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
    });
}

#[test]
fn replay_lane_dispatches_ready_prefix_before_any_response() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-replay-lane.db");
        storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        storage::testkit::envelope_write(
            &store,
            "second",
            2,
            &replay_envelope_json("second", 2),
            2,
        )
        .unwrap();
        let mut driver = test_driver(store, transport);
        driver.session.connected = true;

        let pushed = driver.ready(false, || false).await.unwrap();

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
    });
}

#[test]
fn a_queued_command_stops_the_push_phase_before_it_dispatches() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let store = test_store("remote-push-yield.db");
        storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        let mut driver = test_driver(store, transport);
        driver.session.connected = true;

        let yielded = driver.push_after_write(&mut || true).await.unwrap();

        assert_eq!(yielded.push_attempted, 0);
        assert!(driver.pushes.inflight.is_empty());

        let resumed = driver.push_after_write(&mut || false).await.unwrap();

        assert_eq!(resumed.push_attempted, 1);
    });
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

    assert!(!remote::driver::testkit::observable(&tick));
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

#[test]
fn changed_durable_prefix_drains_then_replays_without_deleting_local_work() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-live-prefix-change.db");
        storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        storage::testkit::envelope_write(
            &store,
            "second",
            2,
            &replay_envelope_json("second", 2),
            2,
        )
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
        assert!(!remote::driver::testkit::observable(&discarded));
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
    });
}

#[test]
fn changed_durable_prefix_counts_a_closed_suffix_as_drained() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-live-prefix-closed.db");
        storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        storage::testkit::envelope_write(
            &store,
            "second",
            2,
            &replay_envelope_json("second", 2),
            2,
        )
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
    });
}

#[test]
fn pull_command_rescans_durable_pushes_after_an_idle_turn() {
    crate::task::block_on(async move {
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
            .command(RemoteCommand::PullOnce { response }, &receiver)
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
    });
}

#[test]
fn a_ready_pull_rescans_durable_pushes_without_a_foreground_push() {
    crate::task::block_on(async move {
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

        let tick = driver.ready(true, || false).await.unwrap();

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
    });
}
