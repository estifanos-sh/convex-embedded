use super::*;

#[test]
fn queued_remote_write_coalesces_to_the_newest_subscription_result() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-write-coalesce.db"), transport);
    driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
        future: Box::pin(future::pending()),
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::String("active".to_owned()))),
        subscription: "watch".to_owned(),
    });
    for value in ["older", "newest"] {
        driver.subscriptions.writes.stage(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::String(value.to_owned()))),
            subscription: "watch".to_owned(),
            write: empty_remote_write("watch"),
        });
    }

    assert_eq!(
        driver.subscriptions.writes.order,
        VecDeque::from(["watch".to_owned()])
    );
    assert_eq!(
        driver
            .subscriptions
            .writes
            .pending
            .get("watch")
            .and_then(|pending| pending.result.as_ref()),
        Some(&FunctionResult::Value(Value::String("newest".to_owned())))
    );
}

#[test]
fn changed_page_batch_is_staged_before_remote_write_starts() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-write-batch.db"), transport);
    for subscription in ["first", "second"] {
        driver.subscriptions.writes.stage(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::String(
                subscription.to_owned(),
            ))),
            subscription: subscription.to_owned(),
            write: empty_remote_write(subscription),
        });
    }

    assert!(driver.subscriptions.writes.active.is_none());
    assert_eq!(
        driver.subscriptions.writes.order,
        VecDeque::from(["first".to_owned(), "second".to_owned()])
    );

    driver
        .subscriptions
        .start_next_write(&driver.session, &driver.pushes, WriteAdmission::Next);
    assert_eq!(
        driver
            .subscriptions
            .writes
            .active
            .as_ref()
            .map(|active| active.subscription.as_str()),
        Some("first")
    );
    assert!(driver.subscriptions.writes.pending.contains_key("second"));

    driver.subscriptions.writes.stage(PendingRemoteWrite {
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::String("later".to_owned()))),
        subscription: "first".to_owned(),
        write: empty_remote_write("first"),
    });
    driver
        .subscriptions
        .start_next_write(&driver.session, &driver.pushes, WriteAdmission::Next);
    assert_eq!(
        driver
            .subscriptions
            .writes
            .active
            .as_ref()
            .map(|active| active.subscription.as_str()),
        Some("first")
    );
    assert!(driver.subscriptions.writes.pending.contains_key("first"));
}

/// The driver only ever invalidates a `Ready` window, only ever discards under a wait through
/// the rebase settlement, and only ever releases a wait it armed. Those arms are unreachable
/// from the driver, so the closed match is the only thing that states what they mean.
#[test]
fn a_lane_that_already_forbids_more_absorbs_a_weaker_request() {
    for lane in [
        ReplayLane::Discarding,
        ReplayLane::RebaseWait,
        ReplayLane::RebaseWaitDiscarding,
    ] {
        assert_eq!(lane.invalidate_window(), lane);
    }
    assert_eq!(
        ReplayLane::Invalidated.discard_window(),
        ReplayLane::Discarding
    );
    assert_eq!(
        ReplayLane::Discarding.wait_for_remote_write(),
        ReplayLane::RebaseWaitDiscarding
    );
    for lane in [ReplayLane::Invalidated, ReplayLane::Discarding] {
        assert_eq!(
            lane.release_remote_write_wait(),
            lane,
            "releasing a wait that was never armed leaves the window disposition alone"
        );
    }
}

#[tokio::test]
async fn an_indeterminate_page_commit_requires_recovery_instead_of_refusal() {
    let (mut driver, key) = pull_lane_driver(
        "remote-indeterminate-page-commit.db",
        SystemClock::default(),
    );
    driver.pushes.replay = ReplayLane::RebaseWait;
    driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
        future: Box::pin(future::pending()),
        pull_changes: 0,
        result: Some(FunctionResult::Value(empty_pull_page())),
        subscription: key,
    });
    let outcome = driver
        .complete(Err(storage::StorageError::CommitIndeterminate(Box::new(
            storage::StorageError::Unsatisfiable("injected commit completion failure".to_owned()),
        ))))
        .await;

    assert!(driver.subscriptions.writes.active.is_none());
    assert!(
        driver.subscriptions.active[0].last_failed_result.is_none(),
        "an uncertain commit is recovery-required, never a permanently refused page"
    );
    assert!(
        driver.subscriptions.active[0].last_result.is_none(),
        "an uncertain commit is not an acknowledged applied page"
    );
    assert!(
        driver.pushes.replay.is_waiting_for_remote_write(),
        "replay stays fenced until recovered durable state resolves the page"
    );
    assert!(matches!(
        outcome,
        Err(RemoteError::Storage(
            storage::StorageError::CommitIndeterminate(_)
        ))
    ));
}

#[test]
fn a_reopened_driver_resolves_an_absent_page_and_fences_replay_until_repull() {
    let path = storage::testkit::Scratch::path("remote-unresolved-attempt-reopen.db");
    let store = storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&storage::testkit::schema()).unwrap();
    let page_id = "a".repeat(64);
    store
        .remote()
        .page()
        .attempt()
        .write("watch", &page_id)
        .unwrap();
    drop(store);

    let reopened = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    reopened.setup(&storage::testkit::schema()).unwrap();
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = test_driver(
        reopened,
        TraceTransport {
            trace: trace.clone(),
        },
    );
    driver.resolve_attempts().unwrap();
    assert!(driver.recovery_pending.contains("watch"));
    assert_eq!(
        driver
            .session
            .store
            .read(|store| Ok(store.remote().page().attempt().read("watch")?))
            .unwrap()
            .unwrap()
            .page_id,
        page_id
    );
    assert!(trace.lock().unwrap().sent.is_empty());
    drop(driver);

    let reopened_again =
        Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    reopened_again.setup(&storage::testkit::schema()).unwrap();
    let mut driver = test_driver(
        reopened_again,
        TraceTransport {
            trace: trace.clone(),
        },
    );
    driver.resolve_attempts().unwrap();
    assert!(driver.recovery_pending.contains("watch"));
    assert!(trace.lock().unwrap().sent.is_empty());
}

#[test]
fn a_driver_cannot_resolve_an_attempt_on_its_authoring_store_instance() {
    let store = test_store("remote-attempt-same-instance.db");
    store
        .remote()
        .page()
        .attempt()
        .write("watch", &"a".repeat(64))
        .unwrap();
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = test_driver(
        store,
        TraceTransport {
            trace: trace.clone(),
        },
    );
    assert!(matches!(
        driver.resolve_attempts(),
        Err(RemoteError::Storage(storage::StorageError::Unsatisfiable(
            _
        )))
    ));
    assert!(trace.lock().unwrap().sent.is_empty());
}

#[test]
fn a_reopened_driver_accepts_the_exact_committed_page_receipt() {
    let path = storage::testkit::Scratch::path("remote-applied-attempt-reopen.db");
    let store = storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&storage::testkit::schema()).unwrap();
    let RemoteWrite::Page(page, receipt) = empty_remote_write("watch") else {
        panic!("expected a page");
    };
    store
        .remote()
        .page()
        .attempt()
        .write("watch", &receipt.page_id)
        .unwrap();
    store
        .remote()
        .page()
        .receipt()
        .write(&page, &receipt)
        .unwrap();
    drop(store);

    let reopened = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    reopened.setup(&storage::testkit::schema()).unwrap();
    let mut driver = test_driver(
        reopened.clone(),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );
    driver.resolve_attempts().unwrap();
    assert!(driver.recovery_pending.is_empty());
    assert_eq!(
        reopened.remote().page().attempt().read("watch").unwrap(),
        None
    );
    assert_eq!(
        reopened.remote().page().receipt().read("watch").unwrap(),
        Some(receipt)
    );
}

#[test]
fn a_reopened_driver_schedules_retirement_for_an_unwatched_failed_page() {
    let path = storage::testkit::Scratch::path("remote-unwatched-attempt-reopen.db");
    let store = storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&storage::testkit::schema()).unwrap();
    store
        .remote()
        .page()
        .attempt()
        .write("watch", &"a".repeat(64))
        .unwrap();
    drop(store);

    let reopened = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    reopened.setup(&storage::testkit::schema()).unwrap();
    let mut driver = test_driver(
        reopened,
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );
    driver
        .scope(RemoteScope {
            subscriptions: Vec::new(),
        })
        .unwrap();
    driver.resolve_attempts().unwrap();
    assert!(driver
        .subscriptions
        .scope_pending_removals
        .contains("watch"));
    assert!(driver.recovery_pending.contains("watch"));
}

#[tokio::test]
async fn rebase_barrier_clears_only_after_a_page_write_completes() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-rebase-write-barrier.db"), transport);
    driver.pushes.replay = ReplayLane::RebaseWait;
    driver.subscriptions.writes.stage(PendingRemoteWrite {
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::Null)),
        subscription: "watch".to_owned(),
        write: empty_remote_write("watch"),
    });

    driver
        .subscriptions
        .start_next_write(&driver.session, &driver.pushes, WriteAdmission::Next);
    assert!(driver.subscriptions.writes.active.is_some());
    assert!(
        driver.pushes.replay.is_waiting_for_remote_write(),
        "starting storage work is not proof that the authoritative page committed"
    );

    driver.drive_write(WriteAdmission::Next).await.unwrap();
    assert!(driver.subscriptions.writes.active.is_none());
    assert!(
        !driver.pushes.replay.is_waiting_for_remote_write(),
        "a successfully committed page write releases the retained replay"
    );
}

#[tokio::test]
async fn a_rebase_wait_with_no_ingress_releases_instead_of_blocking_the_push_lane() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-rebase-wait-releases.db");
    storage::testkit::envelope_write(&store, "edit", 1, &replay_envelope_json("edit", 1), 1)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let staged = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    let (edit_send, edit_result) = oneshot::channel();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(staged),
        direct: false,
        result: edit_result,
        sent_at: 0,
        consumed_seq: 0,
    });
    edit_send.send(rebase_push_result("edit")).unwrap();
    assert_eq!(
        driver
            .pushes
            .settle(&mut driver.session)
            .unwrap()
            .push_rebases,
        1
    );
    assert!(driver.pushes.replay.is_waiting_for_remote_write());
    assert!(
        driver.subscriptions.writes.pending.is_empty()
            && driver.subscriptions.writes.active.is_none(),
        "hosted state stopped moving, so no page write is or can be queued"
    );

    let pushed = driver.ready(false, || false).await.unwrap();

    assert!(
        !driver.pushes.replay.is_waiting_for_remote_write(),
        "an unsatisfiable rebase wait releases instead of pinning the push lane"
    );
    assert_eq!(pushed.push_attempted, 1);
    assert_eq!(sent_mutation_frames(&trace), 1);
    assert_eq!(driver.pushes.inflight.len(), 1);
}

#[tokio::test]
async fn the_browser_pull_path_releases_a_rebase_wait_instead_of_pinning_the_push_lane() {
    // A browser host drives replication through `pull_ready` and never sends `DocPush`, so the
    // release must be reachable from that path. Without it a rebase verdict whose witness cannot
    // move pins the retained envelope, and every later local mutation queues behind it unsettled.
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport {
        trace: Arc::clone(&trace),
    };
    let store = test_store("remote-browser-rebase-wait-releases.db");
    storage::testkit::envelope_write(&store, "edit", 1, &replay_envelope_json("edit", 1), 1)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    let staged = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    let (edit_send, edit_result) = oneshot::channel();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(staged),
        direct: false,
        result: edit_result,
        sent_at: 0,
        consumed_seq: 0,
    });
    edit_send.send(rebase_push_result("edit")).unwrap();
    assert_eq!(
        driver
            .pushes
            .settle(&mut driver.session)
            .unwrap()
            .push_rebases,
        1
    );
    assert!(driver.pushes.replay.is_waiting_for_remote_write());
    assert!(
        driver.subscriptions.writes.pending.is_empty()
            && driver.subscriptions.writes.active.is_none(),
        "hosted state stopped moving, so no page write is or can be queued"
    );

    driver.ready(false, || false).await.unwrap();

    assert!(
        !driver.pushes.replay.is_waiting_for_remote_write(),
        "the browser pull path releases an unsatisfiable rebase wait"
    );
    assert_eq!(
        sent_mutation_frames(&trace),
        1,
        "the retained envelope is re-dispatched in the same turn instead of staying pinned"
    );
    assert_eq!(driver.pushes.inflight.len(), 1);

    // The re-dispatched envelope earns the same verdict a second time, which retires it. Drive
    // that verdict by hand: the base client's receiver is not reachable from the test transport.
    driver.pushes.inflight.clear();
    let staged = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    let (send, result) = oneshot::channel();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(staged),
        direct: false,
        result,
        sent_at: 0,
        consumed_seq: 0,
    });
    send.send(rebase_push_result("edit")).unwrap();
    let tick = driver.settle().unwrap();
    assert_eq!(tick.push_rebases, 1);
    assert_eq!(tick.push_failed, 1);
    assert_eq!(tick.settlements.len(), 1);
    assert_eq!(tick.settlements[0].outcome.as_str(), "rejected");
    assert!(
        store.remote().envelope().list(10).unwrap().is_empty(),
        "the unrepairable envelope settles out of the durable queue"
    );
}

#[tokio::test]
async fn a_second_rebase_of_the_same_envelope_retires_it_instead_of_waiting_again() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let store = test_store("remote-rebase-second-verdict.db");
    storage::testkit::envelope_write(&store, "edit", 1, &replay_envelope_json("edit", 1), 1)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    driver.session.connected = true;

    for attempt in 0..2 {
        let staged = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
        let (send, result) = oneshot::channel();
        driver.pushes.inflight.push_back(InflightPush {
            request_id: 0,
            envelope: Box::new(staged),
            direct: false,
            result,
            sent_at: 0,
            consumed_seq: 0,
        });
        send.send(rebase_push_result("edit")).unwrap();
        let tick = driver.settle().unwrap();
        assert_eq!(tick.push_rebases, 1);
        if attempt == 0 {
            assert!(
                tick.settlements.is_empty(),
                "the first rebase is not terminal"
            );
            assert!(driver.pushes.replay.is_waiting_for_remote_write());
            driver.release_rebase_wait();
        } else {
            assert_eq!(tick.push_failed, 1);
            assert_eq!(tick.settlements.len(), 1);
            assert_eq!(tick.settlements[0].mutation_id, "edit");
            assert_eq!(tick.settlements[0].outcome.as_str(), "rejected");
            // This rejection shares `EMBEDDED_REJECTED` with a thrown hosted failure, so the
            // cause is the only thing that tells the two apart on the device.
            let cause = tick.settlements[0]
                .cause
                .as_ref()
                .expect("a rebase retirement states why it stopped retrying");
            assert_eq!(cause.code.as_deref(), None);
            assert!(cause.message.as_str().contains("rebased twice"));
            assert_eq!(tick.push_error.as_deref(), Some(cause.message.as_str()));
            assert!(
                !driver.pushes.replay.is_waiting_for_remote_write(),
                "a repeat rebase never arms the wait again"
            );
        }
    }

    assert!(
        store.remote().envelope().list(10).unwrap().is_empty(),
        "the unrepairable envelope leaves the durable queue instead of staying pinned"
    );
}

#[test]
fn retained_replay_pauses_the_remote_write_lane() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-write-replay.db"), transport);
    let (_result_sender, result) = oneshot::channel();
    let envelope = PushEnvelope::decode(&replay_envelope_json("inflight", 1)).unwrap();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(envelope),
        direct: false,
        result,
        sent_at: 0,
        consumed_seq: 0,
    });
    driver.subscriptions.writes.stage(PendingRemoteWrite {
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::Null)),
        subscription: "watch".to_owned(),
        write: empty_remote_write("watch"),
    });
    driver
        .subscriptions
        .start_next_write(&driver.session, &driver.pushes, WriteAdmission::Next);

    assert!(driver.subscriptions.writes.active.is_none());
    assert!(driver.subscriptions.writes.pending.contains_key("watch"));
}
