use remote::driver::rows::RowsLane;

use super::deployment::*;
use super::*;

#[test]
fn queued_remote_write_coalesces_to_the_newest_subscription_result() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-write-coalesce.db"), transport);
    driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
        future: Box::pin(future::pending()),
        pull_changes: 0,
        read_at: None,
        held: true,
        subscription: "watch".to_owned(),
    });
    for pull_changes in [1, 2] {
        driver.subscriptions.writes.stage_last(PendingRemoteWrite {
            pull_changes,
            read_at: None,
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
            .map(|pending| pending.pull_changes),
        Some(2)
    );
}

#[test]
fn changed_page_batch_is_staged_before_remote_write_starts() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let mut driver = test_driver(test_store("remote-write-batch.db"), transport);
    for subscription in ["first", "second"] {
        driver.subscriptions.writes.stage_last(PendingRemoteWrite {
            pull_changes: 0,
            read_at: None,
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

    driver.subscriptions.writes.stage_last(PendingRemoteWrite {
        pull_changes: 0,
        read_at: None,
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
    let mut device = Device::new("remote-indeterminate-page-commit.db", seeded(1, 1));
    device.hold(0, 1);
    let page = device.page_of(0);
    let driver = device.driver();
    driver.pushes.replay = ReplayLane::RebaseWait;
    driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
        future: Box::pin(future::pending()),
        pull_changes: 0,
        read_at: None,
        held: true,
        subscription: RowsLane::key(&page),
    });
    let outcome = driver.complete(Err(storage::StorageError::CommitIndeterminate(Box::new(
        storage::StorageError::Unsatisfiable("injected commit completion failure".to_owned()),
    ))));

    assert!(driver.subscriptions.writes.active.is_none());
    assert!(
        driver.rows.pages.contains_key(&page),
        "an uncertain commit is recovery-required, never a page the store refused"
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
    let key = RowsLane::key("p1");
    store
        .remote()
        .page()
        .attempt()
        .write(&key, &page_id)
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
    assert!(driver.fenced);
    assert_eq!(
        driver
            .session
            .store
            .read(move |store| Ok(store.remote().page().attempt().read(&key)?))
            .unwrap()
            .unwrap()
            .page_id,
        page_id
    );
    assert_eq!(trace.lock().unwrap().sent, []);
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
    assert!(driver.fenced);
    assert_eq!(trace.lock().unwrap().sent, []);
}

/// A driver that starts over the store instance an earlier driver left an attempt in, as a host
/// does once its actor exits, resolves the attempt from that instance's receipt and fences replay
/// until the page is pulled again, instead of exiting and stranding every later write.
#[test]
fn a_driver_resolves_an_attempt_left_on_its_own_store_instance() {
    let store = test_store("remote-attempt-same-instance.db");
    store
        .remote()
        .page()
        .attempt()
        .write(&RowsLane::key("p1"), &"a".repeat(64))
        .unwrap();
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = test_driver(
        store,
        TraceTransport {
            trace: trace.clone(),
        },
    );
    driver.resolve_attempts().unwrap();
    assert!(driver.fenced);
    assert_eq!(trace.lock().unwrap().sent, []);
}

#[test]
fn a_reopened_driver_accepts_the_exact_committed_page_receipt() {
    let path = storage::testkit::Scratch::path("remote-applied-attempt-reopen.db");
    let store = storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&storage::testkit::schema()).unwrap();
    let key = RowsLane::key("p1");
    let RemoteWrite::Held(held) = empty_remote_write(&key) else {
        panic!("expected a page");
    };
    let HeldWrite { page, receipt, .. } = *held;
    store
        .remote()
        .page()
        .attempt()
        .write(&key, &receipt.page_id)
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
    assert!(!driver.fenced);
    assert_eq!(reopened.remote().page().attempt().read(&key).unwrap(), None);
    assert_eq!(
        reopened.remote().page().receipt().read(&key).unwrap(),
        Some(receipt)
    );
}

#[test]
fn a_reopened_driver_releases_the_rows_of_a_failed_page() {
    let path = storage::testkit::Scratch::path("remote-unwatched-attempt-reopen.db");
    let store = storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&storage::testkit::schema()).unwrap();
    let key = RowsLane::key("p1");
    store
        .remote()
        .page()
        .attempt()
        .write(&key, &"a".repeat(64))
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
    assert!(
        driver.subscriptions.writes.pending.contains_key(&key),
        "the failed page's rows are released"
    );
    assert!(driver.fenced);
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
            read_at: None,
            held: true,
            subscription: "watch".to_owned(),
        });
        let outcome = driver.complete(Err(storage::StorageError::CommitIndeterminate(Box::new(
            storage::StorageError::Unsatisfiable("injected commit completion failure".to_owned()),
        ))));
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

/// A transport that refuses, at the moment it is asked, any push or progress report sent while
/// no page the reopened store holds has a durable receipt: the uncertain page's query has not
/// landed a page again.
struct ReceiptWitnessTransport<T> {
    inner: T,
    store: Arc<storage::EmbeddedStore>,
    lost: String,
}

impl<T: RemoteTransport> RemoteTransport for ReceiptWitnessTransport<T> {
    fn connect(&mut self, request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        self.inner.connect(request)
    }

    fn send(&mut self, message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        if let ClientMessage::Mutation { udf_path, .. } = &message {
            let remote = self.store.remote();
            let rewritten = udf_path.get() == storage::WIRE_ENDPOINT_PAGE
                || remote.held().list().unwrap().iter().any(|page| {
                    page.subscription != self.lost
                        && remote
                            .page()
                            .receipt()
                            .read(&page.subscription)
                            .unwrap()
                            .is_some()
                });
            assert!(
                rewritten,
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
/// reopen. The reopened driver must send no push and no progress report until the query the
/// uncertain page held has a page durably written again, then replay every queued write exactly
/// once.
#[test]
fn a_reopened_driver_replays_offline_writes_only_after_the_uncertain_page_is_rewritten() {
    crate::task::block_on(async move {
        for resident in [false, true] {
            let name = format!("remote-reopen-offline-{resident}.db");
            let mut device = Device::new(&name, seeded(1, 1));
            device.hold(0, 1);
            let store = device.driver().db();
            let lost = RowsLane::key(&device.page_of(0));
            let receipt = store
                .remote()
                .page()
                .receipt()
                .read(&lost)
                .unwrap()
                .unwrap();
            drop(device.driver.take());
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
                .write(&lost, &receipt.page_id.replace(['0', '1'], "2"))
                .unwrap();
            store.close().unwrap();
            drop(store);

            let reopened = Device::store(&device.path);
            let transport = device.transport();
            {
                let mut model = device.model();
                model.inbox = None;
                model.delivered = None;
                model.version = None;
                model.events.clear();
                model.settlements = (1..=OFFLINE_WRITES)
                    .map(|seq| applied_push_result(&format!("offline-{seq}")))
                    .collect();
            }
            let mut driver = test_driver(
                Arc::clone(&reopened),
                ReceiptWitnessTransport {
                    inner: transport,
                    store: Arc::clone(&reopened),
                    lost: lost.clone(),
                },
            );
            driver
                .scope(RemoteScope {
                    subscriptions: device.scope.clone(),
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

            assert_eq!(
                reopened.remote().envelope().list(1).unwrap(),
                Vec::<String>::new()
            );
            let mutation_ids = device
                .model()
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
        driver.subscriptions.writes.stage_last(PendingRemoteWrite {
            pull_changes: 0,
            read_at: None,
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
            envelope: Arc::new(staged),
            direct: false,
            result: edit_result,
            answered: None,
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
            envelope: Arc::new(staged),
            direct: false,
            result: edit_result,
            answered: None,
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
            envelope: Arc::new(staged),
            direct: false,
            result,
            answered: None,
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
                envelope: Arc::new(staged),
                direct: false,
                result,
                answered: None,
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
        envelope: Arc::new(envelope),
        direct: false,
        result,
        answered: None,
        sent_at: 0,
        consumed_seq: 0,
    });
    driver.subscriptions.writes.stage_last(PendingRemoteWrite {
        pull_changes: 0,
        read_at: None,
        subscription: "watch".to_owned(),
        write: empty_remote_write("watch"),
    });
    driver
        .subscriptions
        .start_next_write(&driver.session, &driver.pushes, WriteAdmission::Next);

    assert!(driver.subscriptions.writes.active.is_none());
    assert!(driver.subscriptions.writes.pending.contains_key("watch"));
}

/// A store whose last page write never landed, reopened with `envelope` queued and `upload` owed,
/// over a deployment that answers pages: its driver is fenced until the scope's pages land again.
fn fenced_driver(name: &str, envelope: bool, upload: bool) -> (RemoteDriver, Arc<Mutex<Model>>) {
    let path = storage::testkit::Scratch::path(name);
    let store = storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&storage::testkit::schema()).unwrap();
    store
        .remote()
        .page()
        .attempt()
        .write(&RowsLane::key("p1"), &"a".repeat(64))
        .unwrap();
    drop(store);
    let reopened = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    reopened.setup(&storage::testkit::schema()).unwrap();
    if envelope {
        storage::testkit::envelope_write(
            &reopened,
            "queued",
            1,
            &replay_envelope_json("queued", 1),
            1,
        )
        .unwrap();
    }
    if upload {
        reopened
            .upload()
            .write(&storage::PendingUpload {
                local_storage_id: "_storage|11111111111111111111111111111111".to_owned(),
                sha256: "0".repeat(64),
                size: 4,
                content_type: None,
                lease: storage::UploadLease::Pending,
                created_time: 0,
                updated_time: 0,
            })
            .unwrap();
    }
    let model = Arc::new(Mutex::new(Model::default()));
    let mut driver = test_driver(
        reopened,
        Deployment {
            model: Arc::clone(&model),
        },
    );
    driver.session.connected = true;
    driver.resolve_attempts().unwrap();
    assert!(driver.fenced);
    (driver, model)
}

/// A fenced replica pushes nothing and uploads nothing, even with a replay waiting on the pull
/// lane: the wait outlasts the turn instead of being released under the fence.
#[test]
fn a_fenced_replica_neither_pushes_nor_uploads() {
    crate::task::block_on(async move {
        let (mut driver, model) = fenced_driver("remote-fenced-ready.db", true, false);
        driver.pushes.replay = ReplayLane::RebaseWait;
        driver.ready(false, || false).await.unwrap();
        assert_eq!(
            model.lock().unwrap().counters.pushes,
            0,
            "no push under the fence"
        );
        assert!(driver.pushes.replay.is_waiting_for_remote_write());

        let (mut driver, model) = fenced_driver("remote-fenced-pull.db", true, true);
        let tick = driver.pull(|| false).await.unwrap();
        assert_eq!(
            model.lock().unwrap().counters.pushes,
            0,
            "no push and no upload under the fence"
        );
        assert_eq!(tick.pending.map(|pending| pending.uploads), Some(1));
    });
}

/// An unfenced pull releases a replay wait no ingress can clear and pushes in the same turn.
#[test]
fn an_unfenced_pull_releases_an_unsatisfiable_wait_and_pushes() {
    crate::task::block_on(async move {
        let store = test_store("remote-unfenced-wait.db");
        storage::testkit::envelope_write(
            &store,
            "queued",
            1,
            &replay_envelope_json("queued", 1),
            1,
        )
        .unwrap();
        let model = Arc::new(Mutex::new(Model::default()));
        model
            .lock()
            .unwrap()
            .settlements
            .push_back(applied_push_result("queued"));
        let mut driver = test_driver(
            store,
            Deployment {
                model: Arc::clone(&model),
            },
        );
        driver.pushes.replay = ReplayLane::RebaseWait;
        driver.pull(|| false).await.unwrap();
        assert!(!driver.pushes.replay.is_waiting_for_remote_write());
        assert_eq!(model.lock().unwrap().counters.pushes, 1);
    });
}

/// An unfenced pull enters the upload lane, which reaches this upload's missing bytes.
#[test]
fn an_unfenced_pull_enters_the_upload_lane() {
    crate::task::block_on(async move {
        let (mut driver, _) = fenced_driver("remote-unfenced-pull.db", false, true);
        driver.fenced = false;
        let error = driver.pull(|| false).await.unwrap_err();
        assert!(
            error.to_string().contains("missing local blob bytes"),
            "{error}"
        );
    });
}

/// A tick's `sent` counts the connect and every frame the turn put on the wire.
#[test]
fn a_pull_counts_every_frame_it_sends() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace {
            auto_respond_to_mutations: true,
            mutation_settlements: VecDeque::from([applied_push_result("queued")]),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let store = test_store("remote-pull-counts-frames.db");
        storage::testkit::envelope_write(
            &store,
            "queued",
            1,
            &replay_envelope_json("queued", 1),
            1,
        )
        .unwrap();
        let mut driver = test_driver(
            store,
            TraceTransport {
                trace: Arc::clone(&trace),
            },
        );
        let tick = driver.pull(|| false).await.unwrap();
        let sent = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .len();
        assert!(sent > 0);
        assert_eq!(tick.sent, 1 + sent);
    });
}

/// `pending.scope` is every scope entry waiting on its first page, every queued page write and the
/// one being applied.
#[test]
fn pending_scope_counts_waiting_entries_and_every_owed_write() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = test_driver(
        test_store("remote-pending-scope.db"),
        TraceTransport { trace },
    );
    driver
        .scope(RemoteScope {
            subscriptions: vec![subscription(0, 1), subscription(1, 1)],
        })
        .unwrap();
    driver.subscriptions.writes.stage_last(PendingRemoteWrite {
        pull_changes: 0,
        read_at: None,
        subscription: "queued".to_owned(),
        write: empty_remote_write("queued"),
    });
    driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
        future: Box::pin(future::pending()),
        pull_changes: 0,
        read_at: None,
        held: true,
        subscription: "active".to_owned(),
    });
    assert_eq!(driver.read_pending().unwrap().scope, 4);
}

/// A replay waiting on the pull lane keeps waiting while a page write is still queued: that write
/// is the ingress that can clear it.
#[test]
fn a_queued_page_write_keeps_the_replay_waiting() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = test_driver(
        test_store("remote-queued-write-wait.db"),
        TraceTransport { trace },
    );
    driver.pushes.replay = ReplayLane::RebaseWait;
    driver.subscriptions.writes.stage_last(PendingRemoteWrite {
        pull_changes: 0,
        read_at: None,
        subscription: "queued".to_owned(),
        write: empty_remote_write("queued"),
    });
    driver.release_rebase_wait();
    assert!(driver.pushes.replay.is_waiting_for_remote_write());
    driver.subscriptions.writes.pending.clear();
    driver.subscriptions.writes.order.clear();
    driver.release_rebase_wait();
    assert!(!driver.pushes.replay.is_waiting_for_remote_write());
}
