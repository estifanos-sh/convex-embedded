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

#[test]
fn an_indeterminate_page_commit_requires_recovery_instead_of_refusal() {
    crate::task::block_on(async move {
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
                storage::StorageError::Unsatisfiable(
                    "injected commit completion failure".to_owned(),
                ),
            ))))
            .await;

        assert!(driver.subscriptions.writes.active.is_none());
        assert!(
            driver
                .subscriptions
                .active
                .values()
                .next()
                .unwrap()
                .last_failed_result
                .is_none(),
            "an uncertain commit is recovery-required, never a permanently refused page"
        );
        assert!(
            driver
                .subscriptions
                .active
                .values()
                .next()
                .unwrap()
                .last_result
                .is_none(),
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
    });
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

/// A page the server re-delivers at the uncertain page's cursor is not the uncertain page: the
/// fresh store writes it whether or not the first commit landed, and neither the uncertain rows
/// nor its receipt survive in its place.
#[test]
fn a_reopened_driver_writes_a_different_page_at_the_uncertain_cursor_exactly_once() {
    crate::task::block_on(async move {
        for committed in [false, true] {
            let path =
                storage::testkit::Scratch::path(&format!("remote-same-cursor-{committed}.db"));
            let (uncertain, uncertain_receipt) = documents_page_at("srv1", "documents:1");
            let subscription = uncertain.subscription.clone();
            {
                let store = reopen_documents_store(&path);
                store
                    .remote()
                    .page()
                    .attempt()
                    .write(&subscription, &uncertain_receipt.page_id)
                    .unwrap();
                if committed {
                    store
                        .remote()
                        .page()
                        .receipt()
                        .write(&uncertain, &uncertain_receipt)
                        .unwrap();
                }
            }

            let reopened = reopen_documents_store(&path);
            let trace = Arc::new(Mutex::new(TransportTrace::default()));
            let mut driver = test_driver(
                Arc::clone(&reopened),
                TraceTransport {
                    trace: Arc::clone(&trace),
                },
            );
            driver.resolve_attempts().unwrap();
            assert_eq!(driver.recovery_pending.contains(&subscription), !committed);

            let (replacement, replacement_receipt) = documents_page_at("srv2", "documents:1");
            assert_eq!(replacement.cursor, uncertain.cursor);
            assert_ne!(replacement_receipt.page_id, uncertain_receipt.page_id);
            driver.subscriptions.writes.stage(PendingRemoteWrite {
                pull_changes: 0,
                result: Some(FunctionResult::Value(Value::Null)),
                subscription: subscription.clone(),
                write: RemoteWrite::Page(replacement, replacement_receipt.clone()),
            });
            driver.subscriptions.start_next_write(
                &driver.session,
                &driver.pushes,
                WriteAdmission::Next,
            );
            driver.drive_write(WriteAdmission::Next).await.unwrap();

            assert!(driver.subscriptions.writes.active.is_none());
            assert!(driver.recovery_pending.is_empty());
            assert_eq!(
                reopened
                    .remote()
                    .page()
                    .receipt()
                    .read(&subscription)
                    .unwrap(),
                Some(replacement_receipt)
            );
            assert!(reopened
                .remote()
                .projection()
                .read("documents", "srv2")
                .unwrap()
                .is_some());
            if !committed {
                assert!(
                    reopened
                        .remote()
                        .projection()
                        .read("documents", "srv1")
                        .unwrap()
                        .is_none(),
                    "an attempt that never committed leaves no rows behind"
                );
            }
            assert_eq!(sent_mutation_frames(&trace), 0);
            drop(driver);
            drop(reopened);

            let third = reopen_documents_store(&path);
            let mut driver = test_driver(
                Arc::clone(&third),
                TraceTransport {
                    trace: Arc::new(Mutex::new(TransportTrace::default())),
                },
            );
            driver.resolve_attempts().unwrap();
            assert!(
                driver.recovery_pending.is_empty(),
                "the replacement's receipt resolves a later reopen without another repull"
            );
        }
    });
}

/// A store instance that could not report a commit's outcome cannot report what it consumed
/// either: its view of the queue may hold a settlement that never reached disk, and a progress
/// report built from it would let the deployment prune the replay record of a write the reopened
/// store still has to send. Closing such a driver sends nothing.
#[test]
fn an_indeterminate_commit_sends_no_progress_report_on_close() {
    crate::task::block_on(async move {
        let store = test_store("remote-indeterminate-close-progress.db");
        storage::testkit::envelope_write(
            &store,
            "queued",
            7,
            &replay_envelope_json("queued", 7),
            7,
        )
        .unwrap();
        let trace = Arc::new(Mutex::new(TransportTrace {
            auto_respond_to_mutations: true,
            ..TransportTrace::default()
        }));
        let mut driver = test_driver(
            store,
            TraceTransport {
                trace: Arc::clone(&trace),
            },
        );
        driver.session.connected = true;
        driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
            future: Box::pin(future::pending()),
            pull_changes: 0,
            result: Some(FunctionResult::Value(empty_pull_page())),
            subscription: "watch".to_owned(),
        });
        let outcome = driver
            .complete(Err(storage::StorageError::CommitIndeterminate(Box::new(
                storage::StorageError::Unsatisfiable(
                    "injected commit completion failure".to_owned(),
                ),
            ))))
            .await;
        assert!(matches!(
            outcome,
            Err(RemoteError::Storage(
                storage::StorageError::CommitIndeterminate(_)
            ))
        ));

        driver.close().await.unwrap();

        assert_eq!(
            sent_mutation_frames(&trace),
            0,
            "the uncertain store instance reported progress"
        );
    });
}

/// A transport that refuses, at the moment it is asked, any mutation frame (push or progress
/// report) sent while the page the reopened store was uncertain about has no durable receipt.
struct ReceiptWitnessTransport {
    inner: TraceTransport,
    store: Arc<storage::EmbeddedStore>,
    subscription: String,
}

impl RemoteTransport for ReceiptWitnessTransport {
    fn connect(&mut self, request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        self.inner.connect(request)
    }

    fn send(&mut self, message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        if matches!(message, ClientMessage::Mutation { .. }) {
            assert!(
                self.store
                    .remote()
                    .page()
                    .receipt()
                    .read(&self.subscription)
                    .unwrap()
                    .is_some(),
                "a mutation frame left before the uncertain page was rewritten"
            );
        }
        self.inner.send(message)
    }

    fn receive(&mut self, timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        self.inner.receive(timeout)
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        self.inner.receive_wait()
    }

    fn arm_wake(&mut self, delay: Duration) {
        self.inner.arm_wake(delay);
    }

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        self.inner.close()
    }
}

const OFFLINE_WRITES: i64 = 24;

/// A long-offline replica queues many writes, then a page commit it could not confirm forces a
/// reopen. The reopened driver must send no push and no progress report until the page it was
/// uncertain about is durably rewritten, then replay every queued write exactly once.
#[test]
fn a_reopened_driver_replays_offline_writes_only_after_the_uncertain_page_is_rewritten() {
    crate::task::block_on(async move {
        for resident in [false, true] {
            let path =
                storage::testkit::Scratch::path(&format!("remote-reopen-offline-{resident}.db"));
            let subscription = RemoteSubscription {
                pull_fn: "documents:read".to_owned(),
                pull_args: serde_json::json!({}),
                result_cache_key: String::new(),
                cursor: None,
            };
            let key = remote::driver::testkit::remote_subscription_key(&subscription).unwrap();
            {
                let store =
                    Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
                store.setup(&storage::testkit::schema()).unwrap();
                for seq in 1..=OFFLINE_WRITES {
                    let id = format!("offline-{seq}");
                    storage::testkit::envelope_write(
                        &store,
                        &id,
                        seq,
                        &replay_envelope_json(&id, seq),
                        seq,
                    )
                    .unwrap();
                }
                store
                    .remote()
                    .page()
                    .attempt()
                    .write(&key, &"a".repeat(64))
                    .unwrap();
            }

            let reopened =
                Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
            reopened.setup(&storage::testkit::schema()).unwrap();
            let trace = Arc::new(Mutex::new(TransportTrace {
                auto_respond_to_mutations: true,
                mutation_settlements: (1..=OFFLINE_WRITES)
                    .map(|seq| applied_push_result(&format!("offline-{seq}")))
                    .collect(),
                query_results: VecDeque::from([empty_pull_page()]),
                state_version: Some(StateVersion::initial()),
                ..TransportTrace::default()
            }));
            let mut driver = test_driver(
                Arc::clone(&reopened),
                ReceiptWitnessTransport {
                    inner: TraceTransport {
                        trace: Arc::clone(&trace),
                    },
                    store: Arc::clone(&reopened),
                    subscription: key.clone(),
                },
            );
            driver.session.connected = true;
            driver
                .scope(RemoteScope {
                    subscriptions: vec![subscription],
                })
                .unwrap();

            for _ in 0..(OFFLINE_WRITES * 2) {
                if resident {
                    driver.ready(true, || false).await.unwrap();
                } else {
                    driver.pull(|| false).await.unwrap();
                }
                if reopened.remote().envelope().list(1).unwrap().is_empty() {
                    break;
                }
            }

            assert!(reopened.remote().envelope().list(1).unwrap().is_empty());
            let mutation_ids = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .sent
                .iter()
                .filter_map(|message| match message {
                    ClientMessage::Mutation { args, .. } => Some(format!("{args:?}")),
                    _ => None,
                })
                .collect::<Vec<_>>();
            for seq in 1..=OFFLINE_WRITES {
                let id = format!("\"offline-{seq}\"");
                assert_eq!(
                    mutation_ids
                        .iter()
                        .filter(|args| args.contains(&id))
                        .count(),
                    1,
                    "offline write {seq} must be sent exactly once"
                );
            }
        }
    });
}

#[test]
fn rebase_barrier_clears_only_after_a_page_write_completes() {
    crate::task::block_on(async move {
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

        driver.subscriptions.start_next_write(
            &driver.session,
            &driver.pushes,
            WriteAdmission::Next,
        );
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
    });
}

#[test]
fn a_rebase_wait_with_no_ingress_releases_instead_of_blocking_the_push_lane() {
    crate::task::block_on(async move {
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
    });
}

#[test]
fn the_browser_pull_path_releases_a_rebase_wait_instead_of_pinning_the_push_lane() {
    crate::task::block_on(async move {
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
    });
}

#[test]
fn a_second_rebase_of_the_same_envelope_retires_it_instead_of_waiting_again() {
    crate::task::block_on(async move {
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
    });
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

/// The server re-delivers a subscription at the cursor it already committed, with different
/// content, and that second write is the uncertain one. Only the page identity tells the two
/// apart: the reopened store must repull, never treat the first page's receipt as the second's.
#[test]
fn a_reopened_driver_repulls_an_uncertain_page_that_shares_the_committed_cursor() {
    crate::task::block_on(async move {
        let path = storage::testkit::Scratch::path("remote-same-cursor-second-uncertain.db");
        let (committed, committed_receipt) = documents_page_at("srv1", "documents:1");
        let (uncertain, uncertain_receipt) = documents_page_at("srv2", "documents:1");
        let subscription = committed.subscription.clone();
        {
            let store = reopen_documents_store(&path);
            let attempts = store.remote().page().attempt();
            attempts
                .write(&subscription, &committed_receipt.page_id)
                .unwrap();
            store
                .remote()
                .page()
                .receipt()
                .write(&committed, &committed_receipt)
                .unwrap();
            attempts
                .write(&subscription, &uncertain_receipt.page_id)
                .unwrap();
        }

        let reopened = reopen_documents_store(&path);
        let mut driver = test_driver(
            Arc::clone(&reopened),
            TraceTransport {
                trace: Arc::new(Mutex::new(TransportTrace::default())),
            },
        );
        driver.resolve_attempts().unwrap();
        assert!(
            driver.recovery_pending.contains(&subscription),
            "the committed page's receipt was taken for the uncertain page at the same cursor"
        );
        let projection = |id: &str| {
            reopened
                .remote()
                .projection()
                .read("documents", id)
                .unwrap()
                .is_some()
        };
        assert!(projection("srv1"));
        assert!(!projection("srv2"));

        driver.subscriptions.writes.stage(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: subscription.clone(),
            write: RemoteWrite::Page(uncertain, uncertain_receipt.clone()),
        });
        driver.subscriptions.start_next_write(
            &driver.session,
            &driver.pushes,
            WriteAdmission::Next,
        );
        driver.drive_write(WriteAdmission::Next).await.unwrap();
        assert!(driver.recovery_pending.is_empty());
        assert!(projection("srv2"));
        assert_eq!(
            reopened
                .remote()
                .page()
                .receipt()
                .read(&subscription)
                .unwrap(),
            Some(uncertain_receipt)
        );
    });
}
