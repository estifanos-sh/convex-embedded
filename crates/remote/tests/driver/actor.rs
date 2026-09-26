use super::*;

#[test]
fn foreground_replay_finishes_only_the_active_remote_write() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = test_driver(test_store("remote-write-priority.db"), transport);
        driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
            future: Box::pin(future::ready(Ok(empty_pull_result()))),
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: "active".to_owned(),
        });
        driver.subscriptions.writes.stage(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: "queued".to_owned(),
            write: empty_remote_write("queued"),
        });

        driver.finish_write().await.unwrap();

        assert!(driver.subscriptions.writes.active.is_none());
        assert!(driver.subscriptions.writes.pending.contains_key("queued"));
    });
}

#[test]
fn native_actor_accepts_scope_and_close_while_a_remote_write_is_active() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = test_driver(test_store("remote-write-command.db"), transport);
        driver.session.connected = true;
        let remote_write_release = Arc::new(Notify::new());
        let release = Arc::clone(&remote_write_release);
        driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
            future: Box::pin(async move {
                release.notified().await;
                Ok(empty_pull_result())
            }),
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: "active".to_owned(),
        });

        let (commands, receiver) = mpsc::channel(2);
        driver.commands = receiver;
        let task = crate::task::spawn(driver.run(|_| {}));
        let (response, completed) = oneshot::channel();
        commands
            .send(RemoteCommand::ScopeWrite {
                scope: RemoteScope::default(),
                response,
            })
            .await
            .unwrap();
        crate::task::timeout(Duration::from_secs(1), completed)
            .await
            .expect("scope update was hidden by active remote-write work")
            .unwrap()
            .unwrap();
        let (response, closed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .unwrap();
        crate::task::timeout(Duration::from_secs(1), closed)
            .await
            .expect("close was hidden by active remote-write work")
            .unwrap()
            .unwrap();
        task.await.unwrap().unwrap();
        remote_write_release.notify_one();
    });
}

/// The storage thread's half of a page write the actor started: on the first gate it writes the
/// attempt, and on the second it commits the page (`true`) or never does (`false`). The receiver
/// is the active write's completion, which outlives the actor that awaited it.
fn gated_page_write(
    store: &Arc<storage::EmbeddedStore>,
    page: storage::RemotePageWrite,
    receipt: storage::RemotePageReceipt,
) -> (
    std::sync::mpsc::Sender<bool>,
    std::thread::JoinHandle<()>,
    ActiveRemoteWrite,
) {
    let (gate, gated) = std::sync::mpsc::channel::<bool>();
    let (written, landed) = oneshot::channel();
    let subscription = page.subscription.clone();
    let thread = {
        let store = Arc::clone(store);
        std::thread::spawn(move || {
            gated.recv().unwrap();
            store
                .remote()
                .page()
                .attempt()
                .write(&page.subscription, &receipt.page_id)
                .unwrap();
            if gated.recv().unwrap() {
                let applied = store.remote().page().receipt().write(&page, &receipt);
                written.send(applied).ok();
            }
        })
    };
    let active = ActiveRemoteWrite {
        future: Box::pin(async move {
            landed
                .await
                .unwrap_or_else(|_| Err(storage::StorageError::Unsatisfiable("dropped".to_owned())))
        }),
        pull_changes: 0,
        result: Some(FunctionResult::Value(Value::Null)),
        subscription,
    };
    (gate, thread, active)
}

async fn attempt_written(store: &Arc<storage::EmbeddedStore>, subscription: &str) {
    let store = Arc::clone(store);
    let subscription = subscription.to_owned();
    crate::task::blocking(move || {
        while store
            .remote()
            .page()
            .attempt()
            .read(&subscription)
            .unwrap()
            .is_none()
        {
            std::thread::yield_now();
        }
    })
    .await
    .unwrap();
}

/// A fresh store over `path` resolves `subscription`'s page from its receipt alone: committed
/// pages need no repull and show their rows, uncommitted ones are pending and show none.
fn assert_fresh_store_resolves(path: &std::path::Path, subscription: &str, committed: bool) {
    let reopened = reopen_documents_store(path);
    let mut driver = test_driver(
        Arc::clone(&reopened),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );
    driver.resolve_attempts().unwrap();
    assert_eq!(driver.recovery_pending.contains(subscription), !committed);
    let receipt = reopened
        .remote()
        .page()
        .receipt()
        .read(subscription)
        .unwrap();
    assert_eq!(receipt.is_some(), committed);
    let row = reopened
        .remote()
        .projection()
        .read("documents", "srv1")
        .unwrap();
    assert_eq!(row.is_some(), committed);
}

/// The native actor exits on close while its page write is still on the storage thread and a
/// pull is queued behind it. The queued pull must settle rather than hang, and whether the write
/// lands before or never after the exit, a fresh store resolves the page from its receipt alone.
#[test]
fn a_native_actor_exit_racing_a_page_write_leaves_a_resolvable_page() {
    crate::task::block_on(async move {
        for lands in [true, false] {
            let path =
                storage::testkit::Scratch::path(&format!("remote-actor-exit-race-{lands}.db"));
            let store = reopen_documents_store(&path);
            let (page, receipt) = documents_page_at("srv1", "documents:1");
            let subscription = page.subscription.clone();
            let (gate, storage_thread, active) = gated_page_write(&store, page, receipt);

            let trace = Arc::new(Mutex::new(TransportTrace {
                auto_respond_to_mutations: true,
                ..TransportTrace::default()
            }));
            let mut driver = test_driver(
                Arc::clone(&store),
                TraceTransport {
                    trace: Arc::clone(&trace),
                },
            );
            driver.session.connected = true;
            driver.subscriptions.writes.active = Some(active);
            let handle = driver.handle();
            let actor = crate::task::spawn(driver.run(|_| {}));
            // The actor resolves earlier attempts before its first wait, so the attempt this write
            // leaves is written only once the actor waits on it.
            crate::task::timeout(Duration::from_secs(1), async {
                while trace
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .waits_issued
                    == 0
                {
                    crate::task::yield_now().await;
                }
            })
            .await
            .expect("the actor never waited");
            gate.send(true).unwrap();
            attempt_written(&store, &subscription).await;
            let queued = crate::task::spawn({
                let handle = handle.clone();
                async move { handle.pull_once().await }
            });
            crate::task::yield_now().await;
            crate::task::timeout(Duration::from_secs(1), handle.close())
                .await
                .expect("close waits on the page write")
                .unwrap();
            actor.await.unwrap().unwrap();
            let pulled = crate::task::timeout(Duration::from_secs(1), queued)
                .await
                .expect("a pull queued behind the exiting actor never settled")
                .unwrap();
            assert!(matches!(pulled, Err(RemoteError::Closed)), "{pulled:?}");
            assert!(matches!(handle.pull_once().await, Err(RemoteError::Closed)));

            gate.send(lands).unwrap();
            storage_thread.join().unwrap();
            drop(store);
            assert_fresh_store_resolves(&path, &subscription, lands);
        }
    });
}

#[test]
fn failed_reconnect_keeps_the_actor_alive_until_transport_recovers() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace {
            connect_failures: 1,
            events: VecDeque::from([TransportEvent::Closed("offline".to_owned())]),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = test_driver(test_store("remote-reconnect-retry.db"), transport);
        driver.session.connected = true;

        let observed = Arc::new(Mutex::new(Vec::new()));
        let observed_ticks = Arc::clone(&observed);
        let (commands, receiver) = mpsc::channel(2);
        driver.commands = receiver;
        let task = crate::task::spawn(driver.run(move |tick| {
            observed_ticks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(tick);
        }));

        crate::task::timeout(Duration::from_secs(1), async {
            loop {
                if observed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .iter()
                    .any(|tick| tick.reconnected)
                {
                    break;
                }
                crate::task::yield_now().await;
            }
        })
        .await
        .expect("actor did not recover after a transient reconnect failure");

        let (response, closed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .unwrap();
        closed.await.unwrap().unwrap();
        task.await.unwrap().unwrap();
        let observed = observed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(observed.iter().any(|tick| tick.connected == Some(false)));
        assert!(observed.iter().any(|tick| tick.connected == Some(true)));
        assert_eq!(
            trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .connects,
            2
        );
    });
}

#[test]
fn native_actor_waits_for_socket_without_a_pull_command() {
    crate::task::block_on(async move {
        let path = storage::testkit::Scratch::path("embedded-remote.db");
        let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
        store.setup(&storage::testkit::schema()).unwrap();
        let waited = Arc::new(Notify::new());
        let transport = WaitingTransport {
            waited: Arc::clone(&waited),
        };
        let mut driver = RemoteDriver::open(
            super::test_config(),
            NativeStore::new(store),
            transport,
            SystemClock::default(),
            remote::testkit::Unreachable,
        );
        driver.session.connected = true;

        let (commands, receiver) = mpsc::channel(1);
        driver.commands = receiver;
        let task = crate::task::spawn(driver.run(|_| {}));
        crate::task::timeout(Duration::from_secs(1), waited.notified())
            .await
            .expect("native actor did not wait for socket ingress");

        let (response, completed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .expect("native actor dropped its command receiver");
        completed
            .await
            .expect("native actor dropped the close response")
            .expect("native actor failed to close");
        task.await
            .expect("native actor task panicked")
            .expect("native actor exited with an error");
        for suffix in ["", "-wal", "-shm"] {
            std::fs::remove_file(path.with_file_name(format!(
                "{}{}",
                path.file_name().unwrap().to_string_lossy(),
                suffix
            )))
            .ok();
        }
    });
}

#[test]
fn a_settlement_during_an_active_remote_write_releases_the_next_push() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace {
            auto_respond_to_mutations: true,
            mutation_settlements: VecDeque::from([
                applied_push_result("first"),
                applied_push_result("second"),
            ]),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-write-does-not-pace-push.db");
        storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;

        // Only the first envelope is hosted; the second is committed while a page write is still
        // running when the first settles.
        let dispatched = driver.dispatch().await.unwrap();
        assert_eq!(dispatched.push_attempted, 1);
        storage::testkit::envelope_write(
            &store,
            "second",
            2,
            &replay_envelope_json("second", 2),
            2,
        )
        .unwrap();

        let remote_write_release = Arc::new(Notify::new());
        let release = Arc::clone(&remote_write_release);
        driver.subscriptions.writes.active = Some(ActiveRemoteWrite {
            future: Box::pin(async move {
                release.notified().await;
                Ok(empty_pull_result())
            }),
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: "active".to_owned(),
        });

        let drive_task = crate::task::spawn(async move {
            let tick = driver.drive_write(WriteAdmission::Next).await.unwrap();
            (driver, tick)
        });
        crate::task::timeout(Duration::from_secs(1), async {
            loop {
                if sent_mutation_frames(&trace) == 2 {
                    break;
                }
                crate::task::yield_now().await;
            }
        })
        .await
        .expect("the second push was not dispatched while the page write was still active");
        // The actor runs on a thread of its own: the write is released only once it has taken
        // the second push's settlement and is waiting again.
        crate::task::timeout(Duration::from_secs(1), async {
            while !trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .parked
            {
                crate::task::yield_now().await;
            }
        })
        .await
        .expect("the second push's settlement was never taken");

        remote_write_release.notify_one();
        let (driver, tick) = drive_task.await.unwrap();
        assert!(driver.subscriptions.writes.active.is_none());
        assert_eq!(tick.push_accepted, 2);
        assert_eq!(tick.pull_snapshots, 1);
    });
}

#[test]
fn the_actor_re_enters_owed_pull_work_without_socket_ingress() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = test_driver(test_store("remote-self-drive.db"), transport);
        driver.session.connected = true;
        let actor_trace = Arc::clone(&driver.session.actor_trace);
        for subscription in ["first", "second"] {
            driver.subscriptions.writes.stage(PendingRemoteWrite {
                pull_changes: 0,
                result: Some(FunctionResult::Value(Value::Null)),
                subscription: subscription.to_owned(),
                write: empty_remote_write(subscription),
            });
        }

        let (commands, receiver) = mpsc::channel(1);
        driver.commands = receiver;
        let task = crate::task::spawn(driver.run(|_| {}));

        // The transport has no queued event, so `receive_wait` pends forever: nothing but the
        // driver's own owed work can produce either of these steps.
        wait_for_actor_trace(
            &actor_trace,
            &["remote_write", "remote_write"],
            "the actor did not re-enter its owed pull work without socket ingress",
        )
        .await;

        crate::task::sleep(Duration::from_millis(20)).await;
        assert_eq!(
            actor_trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_slice(),
            &["remote_write", "remote_write"],
            "the actor kept self-driving after its owed pull work was drained"
        );

        let (response, closed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .unwrap();
        closed.await.unwrap().unwrap();
        task.await.unwrap().unwrap();
    });
}

/// A host wait is issued when `receive_wait` builds its future: the frame leaves the queue
/// there, so an actor that abandons that future in favour of a command has silently eaten it.
/// The storm keeps a command ready at every turn, so every turn is a race the frame must win.
#[test]
fn every_issued_transport_wait_is_consumed_by_the_turn_that_issued_it() {
    crate::task::block_on(async move {
        const FRAMES: usize = 16;

        let trace = Arc::new(Mutex::new(TransportTrace {
            events: (0..FRAMES)
                .map(|_| TransportEvent::ServerMessage(ServerMessage::Ping))
                .collect(),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = test_driver(test_store("remote-cancel-safety.db"), transport);
        driver.session.connected = true;
        let actor_trace = Arc::clone(&driver.session.actor_trace);

        let (commands, receiver) = mpsc::channel(FRAMES + 1);
        #[expect(
            clippy::collection_is_never_read,
            reason = "each receiver keeps its frame's acknowledgement channel open until the test ends"
        )]
        let mut acknowledgements = Vec::new();
        for _ in 0..FRAMES {
            let (response, acked) = oneshot::channel();
            acknowledgements.push(acked);
            commands
                .send(RemoteCommand::ScopeWrite {
                    scope: RemoteScope::default(),
                    response,
                })
                .await
                .unwrap();
        }
        let (response, closed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .unwrap();

        driver.commands = receiver;
        let task = crate::task::spawn(driver.run(|_| {}));
        closed.await.unwrap().unwrap();
        task.await.unwrap().unwrap();

        let delivered = actor_trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|step| **step == "ingress")
            .count();
        let issued = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .waits_issued;
        assert_eq!(
            delivered,
            FRAMES,
            "{issued} host waits issued, {delivered} reached `receive_event`, \
         {} dropped with a frame in hand",
            FRAMES - delivered
        );
    });
}

/// The same property over the ingress channel the browser transport owns.
///
/// Owed pull work is polled ahead of ingress, so a write that is already complete when the
/// turn begins takes the turn and abandons the wait that turn just issued. Every frame is on
/// the channel before any of that starts, and the command storm keeps a command ready behind
/// them, so a poll abandoned by either winner has to lose nothing.
#[test]
fn every_host_frame_survives_the_turns_that_abandon_their_wait() {
    crate::task::block_on(async move {
        const FRAMES: usize = 16;

        let (host, signals) = HostIngress::new(FRAMES, 1 << 20);
        for _ in 0..FRAMES {
            assert!(
                host.frame(r#"{"type":"Ping"}"#.to_owned()),
                "the ingress channel refused a frame it had budget for"
            );
        }
        let mut driver = test_driver(
            test_store("remote-ingress-cancel-safety.db"),
            IngressTransport { signals },
        );
        driver.session.connected = true;
        let actor_trace = Arc::clone(&driver.session.actor_trace);

        for index in 0..FRAMES {
            let subscription = format!("owed-{index}");
            driver.subscriptions.writes.stage(PendingRemoteWrite {
                pull_changes: 0,
                result: Some(FunctionResult::Value(Value::Null)),
                subscription: subscription.clone(),
                write: empty_remote_write(&subscription),
            });
            driver.subscriptions.start_next_write(
                &driver.session,
                &driver.pushes,
                WriteAdmission::Next,
            );
            // The browser store answers a write inline on the worker thread, so by the time the
            // turn that races ingress begins, the write it is racing is already complete.
            driver
                .subscriptions
                .writes
                .active
                .as_mut()
                .expect("the staged write is active")
                .future = Box::pin(future::ready(Ok(empty_pull_result())));
            driver.drive_write(WriteAdmission::Next).await.unwrap();
        }

        let (commands, receiver) = mpsc::channel(FRAMES + 1);
        #[expect(
            clippy::collection_is_never_read,
            reason = "each receiver keeps its frame's acknowledgement channel open until the test ends"
        )]
        let mut acknowledgements = Vec::new();
        for _ in 0..FRAMES {
            let (response, acked) = oneshot::channel();
            acknowledgements.push(acked);
            commands
                .send(RemoteCommand::ScopeWrite {
                    scope: RemoteScope::default(),
                    response,
                })
                .await
                .unwrap();
        }
        let (response, closed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .unwrap();

        driver.commands = receiver;
        let task = crate::task::spawn(driver.run(|_| {}));
        closed.await.unwrap().unwrap();
        task.await.unwrap().unwrap();

        let delivered = actor_trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|step| **step == "ingress")
            .count();
        assert_eq!(
            delivered,
            FRAMES,
            "{delivered} of {FRAMES} host frames reached `receive_event`, \
         {} were dropped by a turn that abandoned its wait",
            FRAMES - delivered
        );
    });
}

/// Files whose log write, once `countdown` reaches it, lands and then reports failure, as an OPFS
/// write that overreports its count: the engine cuts the frame and withdraws the commit.
struct Withdrawing {
    memory: Arc<lsm::MemoryIo>,
    countdown: Arc<std::sync::atomic::AtomicUsize>,
}

struct WithdrawingFile {
    file: Arc<dyn lsm::File>,
    log: bool,
    countdown: Arc<std::sync::atomic::AtomicUsize>,
}

impl lsm::Io for Withdrawing {
    fn open(&self, name: &str) -> Result<Arc<dyn lsm::File>, lsm::Error> {
        Ok(Arc::new(WithdrawingFile {
            file: lsm::Io::open(self.memory.as_ref(), name)?,
            log: name.contains(".log."),
            countdown: Arc::clone(&self.countdown),
        }))
    }

    fn delete(&self, name: &str) -> Result<(), lsm::Error> {
        lsm::Io::delete(self.memory.as_ref(), name)
    }

    fn has(&self, name: &str) -> Result<bool, lsm::Error> {
        lsm::Io::has(self.memory.as_ref(), name)
    }

    fn names(&self) -> Result<Vec<String>, lsm::Error> {
        lsm::Io::names(self.memory.as_ref())
    }
}

impl lsm::File for WithdrawingFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        self.file.write(at, bytes)?;
        let fails = self.log
            && self
                .countdown
                .fetch_update(
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                    |left| left.checked_sub(1),
                )
                .is_ok_and(|left| left == 1);
        if fails {
            return Err(lsm::Error::Io {
                file: "log".to_owned(),
                detail: "the write landed and reported one byte more".to_owned(),
            });
        }
        Ok(())
    }

    fn sync(&self) -> Result<(), lsm::Error> {
        self.file.sync()
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        self.file.truncate(size)
    }
}

/// The in-process store, arming the log fault inside the first queued page write so that its
/// second log write, the page commit after its attempt, is withdrawn. Counts queued writes.
struct FirstPageWithdrawn {
    inner: NativeStore,
    countdown: Arc<std::sync::atomic::AtomicUsize>,
    queued: Arc<std::sync::atomic::AtomicUsize>,
}

impl remote::RemoteStore for FirstPageWithdrawn {
    fn jobs(&self) -> remote::StoreJobs {
        self.inner.jobs()
    }

    fn run(&self, job: remote::StoreJob) -> Result<(), storage::StorageError> {
        self.inner.run(job)
    }

    fn queue(&self, job: remote::StoreJob) -> remote::RemoteStoreFuture<()> {
        let first = self
            .queued
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            == 0;
        let countdown = Arc::clone(&self.countdown);
        let run = job.run;
        self.inner.queue(remote::StoreJob {
            write: job.write,
            run: Box::new(move |store| {
                if first {
                    countdown.store(2, std::sync::atomic::Ordering::SeqCst);
                }
                run(store)
            }),
        })
    }

    fn embedded(&self) -> Option<Arc<storage::EmbeddedStore>> {
        self.inner.embedded()
    }
}

/// Law (Settlement): a page commit whose outcome the store instance could not report ends the
/// resident actor. Its caller answers `EMBEDDED_COMMIT_INDETERMINATE`, and nothing the actor
/// derived on that instance is written or sent afterwards: a retried page would land on the
/// uncertain instance and resolve as applied on reopen, so the reopened store would push before
/// the repull that settles the doubtful commit.
#[test]
fn an_indeterminate_page_commit_ends_the_actor_before_it_retries_the_page() {
    crate::task::block_on(async move {
        let path = storage::testkit::Scratch::path("remote-actor-indeterminate-page.db");
        let path = path.to_str().unwrap();
        let memory = Arc::new(lsm::MemoryIo::new());
        let countdown = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let io = Arc::new(Withdrawing {
            memory: Arc::clone(&memory),
            countdown: Arc::clone(&countdown),
        });
        let store = Arc::new(storage::testkit::open_on(Arc::clone(&io) as _, path).unwrap());
        store.setup(&storage::testkit::schema()).unwrap();
        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: String::new(),
            cursor: None,
        };
        let key = remote::driver::testkit::remote_subscription_key(&subscription).unwrap();
        let trace = Arc::new(Mutex::new(TransportTrace {
            query_results: VecDeque::from([empty_pull_page()]),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let queued = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut driver = RemoteDriver::open(
            super::test_config(),
            FirstPageWithdrawn {
                inner: NativeStore::new(Arc::clone(&store)),
                countdown: Arc::clone(&countdown),
                queued: Arc::clone(&queued),
            },
            TraceTransport {
                trace: Arc::clone(&trace),
            },
            SystemClock::default(),
            remote::testkit::Unreachable,
        );
        driver.session.connected = true;
        driver
            .scope(RemoteScope {
                subscriptions: vec![subscription],
            })
            .unwrap();
        let handle = driver.handle();
        let actor = crate::task::spawn(driver.run(|_| {}));

        let pulled = handle.pull_ready(true).await;
        assert!(
            matches!(
                pulled,
                Err(RemoteError::Storage(
                    storage::StorageError::CommitIndeterminate(_)
                ))
            ),
            "{pulled:?}"
        );
        let closed = handle.close().await;
        let ended = actor.await.unwrap();
        assert_eq!(
            queued.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the actor retried the page on the store instance that could not report its commit"
        );
        assert!(matches!(closed, Err(RemoteError::Exited(_))), "{closed:?}");
        let Err(RemoteError::Exited(exit)) = ended else {
            panic!("the actor did not end with the indeterminate commit: {ended:?}");
        };
        assert_eq!(exit.code, "EMBEDDED_COMMIT_INDETERMINATE");
        assert!(
            store
                .remote()
                .page()
                .receipt()
                .read(&key)
                .unwrap()
                .is_none(),
            "the withdrawn page committed"
        );
        drop(store);

        let reopened = Arc::new(storage::testkit::open_on(io, path).unwrap());
        reopened.setup(&storage::testkit::schema()).unwrap();
        let mut driver = test_driver(
            reopened,
            TraceTransport {
                trace: Arc::new(Mutex::new(TransportTrace::default())),
            },
        );
        driver.resolve_attempts().unwrap();
        assert!(
            driver.recovery_pending.contains(&key),
            "the reopened store does not fence replay behind the repull"
        );
    });
}
