use super::*;

/// An actor ends when its run loop ends. A panic raised and caught inside it ends nothing: it
/// publishes no exit, and the actor keeps answering its callers.
#[test]
fn a_panic_caught_inside_the_actor_publishes_no_exit() {
    crate::task::block_on(async move {
        let mut driver = test_driver(
            test_store("remote-actor-recovered-panic.db"),
            RecoveringTransport,
        );
        driver.session.connected = true;
        let handle = driver.handle();
        let end = driver.end();
        let _running = run_on_own_thread(driver);
        for _ in 0..2 {
            crate::task::timeout(Duration::from_secs(5), handle.pull_ready(false))
                .await
                .expect("the actor answers")
                .expect("a recovered panic is not the actor's exit");
        }
        assert!(
            crate::task::timeout(Duration::from_millis(100), end.finished())
                .await
                .is_err(),
            "a recovered panic published an exit"
        );
    });
}

#[test]
fn a_malformed_settlement_reaches_every_waiting_caller_as_the_actors_typed_error() {
    crate::task::block_on(async move {
        let store = test_store("remote-malformed-settlement-exit.db");
        storage::testkit::envelope_write(
            &store,
            "queued",
            1,
            &replay_envelope_json("queued", 1),
            1,
        )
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
        let actor = crate::task::spawn(driver.run(|_| {}));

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
    });
}

#[test]
fn an_actor_panic_reaches_waiting_callers_as_a_typed_exit() {
    crate::task::block_on(async move {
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
    });
}

#[test]
fn a_trapped_actor_still_answers_its_callers_and_its_run_with_the_panic() {
    crate::task::block_on(async move {
        let mut driver = test_driver(
            test_store("remote-actor-trap-exit.db"),
            PanickingTransport::new(true),
        );
        driver.trapping();
        driver.session.connected = true;
        let handle = driver.handle();
        let end = driver.end();
        let _trapped = run_on_own_thread(driver);

        let pulled = crate::task::timeout(Duration::from_secs(5), handle.pull_ready(false))
            .await
            .expect("a trapped actor must not leave its caller waiting");
        assert_panic_exit(&pulled.unwrap_err(), "injected actor trap");
        let finished = crate::task::timeout(Duration::from_secs(5), end.finished())
            .await
            .expect("a trapped actor must not leave its run waiting");
        assert_panic_exit(&finished.unwrap_err(), "injected actor trap");
    });
}

/// A caller whose command is queued before the actor reaches its trap is still answered with the
/// panic: a trapped actor serves nothing more, so the exit it published is the only answer. The
/// interleaving is pinned by queueing the pull before the actor starts and letting the actor run
/// to its trap before the caller is polled again.
#[test]
fn a_caller_queued_before_the_trap_is_answered_with_the_panic() {
    crate::task::block_on(async move {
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
        crate::task::timeout(Duration::from_secs(5), end.finished())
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
        let pulled = crate::task::timeout(Duration::from_secs(5), pulled)
            .await
            .expect("a trapped actor must not leave its caller waiting");
        assert_panic_exit(&pulled.unwrap_err(), "injected actor trap");
    });
}

/// The applied settlement a hosted push answers with, the frame the browser actor's loopback also
/// speaks: a `MutationResponse` offered through host ingress settles its envelope and maps the
/// insert it declares.
#[test]
fn an_applied_settlement_settles_its_envelope_through_host_ingress() {
    crate::task::block_on(async move {
        let frame = serde_json::json!({
            "type": "MutationResponse",
            "requestId": 0,
            "success": true,
            "result": {
                "mutationId": "mutation:1",
                "outcome": "applied",
                "result": null,
                "inserts": [{ "ordinal": 0, "table": "issues", "id": "documents:1" }],
                "schedules": [],
                "uploads": [],

                "merge": [],
                "authoritative": [],
            },
            "ts": "AQAAAAAAAAA=",
            "logLines": [],
        });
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
        let (ingress, signals) = HostIngress::new();
        let mut driver = test_driver(Arc::clone(&store), IngressTransport { signals });
        driver.session.connected = true;
        let handle = driver.handle();
        let observed = Arc::new(Mutex::new(Vec::new()));
        let actor = crate::task::spawn(driver.run({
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
    });
}

/// A command sent after the remote shut down names that with its own code, so the host reports
/// the failure that shut it down rather than this one.
#[test]
fn a_command_after_shutdown_is_closed_by_code() {
    assert_eq!(RemoteError::Closed.code(), "EMBEDDED_CLOSED");
    assert_eq!(
        RemoteError::DeploymentMismatch("x".to_owned()).code(),
        "EMBEDDED_PROTOCOL_MISMATCH"
    );
    assert_eq!(
        RemoteError::Command("x".to_owned()).code(),
        "EMBEDDED_REPLICATION"
    );
}
