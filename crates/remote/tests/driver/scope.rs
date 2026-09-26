use super::*;

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one linear scenario reads best unsplit"
)]
fn authored_watch_change_adds_before_remove_and_rebase_retains_subscription() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = test_driver(test_store("remote-subscription-order.db"), transport);
        driver.session.connected = true;

        let old = RemoteSubscription {
            pull_fn: "issues:old".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: String::new(),
            cursor: None,
        };
        let old_key = remote::driver::testkit::remote_subscription_key(&old).unwrap();
        let old_args = remote::pull::args(&driver.session.config.runtime, &old.pull_args)
            .expect("old pull args should encode");
        let old_id = driver.base().subscribe(
            remote::protocol::pull_function().unwrap().into_udf_path(),
            old_args,
        );
        activate(
            &mut driver.subscriptions.active,
            PullSubscription {
                last_result: None,
                last_failed_result: None,
                key: old_key,
                subscriber_id: old_id,
                cursor: None,
            },
        );
        driver.subscriptions.scope = keyed(vec![old]);
        driver.session.flush_outbound().await.unwrap();
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .clear();

        let new = RemoteSubscription {
            pull_fn: "issues:new".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: String::new(),
            cursor: None,
        };
        let new_key = remote::driver::testkit::remote_subscription_key(&new).unwrap();
        driver
            .scope(RemoteScope {
                subscriptions: vec![new.clone()],
            })
            .unwrap();
        let (added, _) = driver
            .subscriptions
            .subscribe_missing(&mut driver.session, &mut driver.pushes)
            .await
            .unwrap();
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].0, new_key);
        driver
            .subscriptions
            .remove_retired(&mut driver.session)
            .unwrap();
        driver.subscriptions.start_next_write(
            &driver.session,
            &driver.pushes,
            WriteAdmission::Next,
        );
        driver.session.flush_outbound().await.unwrap();

        let retiring = driver
            .subscriptions
            .writes
            .active
            .as_ref()
            .expect("the retired subscription's delete is the active write");
        assert!(retiring.result.is_none());

        let operations = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .flat_map(|message| match message {
                ClientMessage::ModifyQuerySet { modifications, .. } => modifications
                    .iter()
                    .map(|modification| match modification {
                        QuerySetModification::Add(_) => "add",
                        QuerySetModification::Remove { .. } => "remove",
                    })
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect::<Vec<_>>();
        assert_eq!(operations, vec!["add", "remove"]);

        driver.drive_write(WriteAdmission::Next).await.unwrap();

        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .clear();
        let retained = driver
            .subscriptions
            .active
            .values()
            .next()
            .unwrap()
            .subscriber_id;
        driver.pushes.replay = driver.pushes.replay.wait_for_remote_write();
        driver.session.flush_outbound().await.unwrap();
        assert_eq!(
            driver
                .subscriptions
                .active
                .values()
                .next()
                .unwrap()
                .subscriber_id,
            retained
        );
        assert!(trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .is_empty());
    });
}

#[test]
fn reconnect_resends_each_query_and_mutation_once() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = test_driver(test_store("remote-reconnect.db"), transport);
        driver.session.connected = true;
        let path = "issues:read".parse().unwrap();
        let subscriber_id = driver.base().subscribe(path, BTreeMap::new());
        activate(
            &mut driver.subscriptions.active,
            PullSubscription {
                last_result: None,
                last_failed_result: None,
                key: "issues".to_owned(),
                subscriber_id,
                cursor: None,
            },
        );
        let path = "issues:write".parse().unwrap();
        let _mutation = driver.base().mutation(path, BTreeMap::new());
        driver.session.flush_outbound().await.unwrap();
        {
            let mut trace = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            trace.sent.clear();
            trace.connects = 0;
        }

        assert!(driver
            .session
            .reconnect("test reconnect".to_owned())
            .await
            .unwrap());
        driver.session.flush_outbound().await.unwrap();
        let trace = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(
            driver
                .subscriptions
                .active
                .values()
                .next()
                .unwrap()
                .subscriber_id,
            subscriber_id
        );
        assert_eq!(trace.connects, 1);
        assert_eq!(
            trace
                .sent
                .iter()
                .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
                .count(),
            1
        );
        assert_eq!(
            trace
                .sent
                .iter()
                .flat_map(|message| match message {
                    ClientMessage::ModifyQuerySet { modifications, .. } => modifications.iter(),
                    _ => [].iter(),
                })
                .filter(|modification| matches!(modification, QuerySetModification::Add(_)))
                .count(),
            1
        );
    });
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one linear scenario reads best unsplit"
)]
fn reconnect_auth_gate_blocks_resend_until_token_refresh_succeeds() {
    crate::task::block_on(async move {
        use std::sync::atomic::{AtomicBool, Ordering};

        use remote::{AuthTokenFetcher, AuthenticationToken};

        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let fetch_ok = Arc::new(AtomicBool::new(true));
        let fetch_ok_closure = Arc::clone(&fetch_ok);
        let fetcher: AuthTokenFetcher = Box::new(move |_force_refresh| {
            let ok = fetch_ok_closure.load(Ordering::SeqCst);
            async move {
                if ok {
                    Ok(AuthenticationToken::User("jwt".to_owned()))
                } else {
                    Err(anyhow::anyhow!("token fetch failed"))
                }
            }
            .boxed()
        });
        let mut driver = test_driver(
            test_store("remote-reconnect-auth.db"),
            TraceTransport {
                trace: Arc::clone(&trace),
            },
        );
        driver.session.config.auth = remote::config::RemoteAuth::Fetcher(Arc::new(fetcher));
        driver.session.connected = true;
        let path = "issues:read".parse().unwrap();
        let subscriber_id = driver.base().subscribe(path, BTreeMap::new());
        activate(
            &mut driver.subscriptions.active,
            PullSubscription {
                last_result: None,
                last_failed_result: None,
                key: "issues".to_owned(),
                subscriber_id,
                cursor: None,
            },
        );
        let path = "issues:write".parse().unwrap();
        let _mutation = driver.base().mutation(path, BTreeMap::new());
        driver.session.flush_outbound().await.unwrap();

        let mutation_count = |trace: &TransportTrace| {
            trace
                .sent
                .iter()
                .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
                .count()
        };
        let query_add_count = |trace: &TransportTrace| {
            trace
                .sent
                .iter()
                .flat_map(|message| match message {
                    ClientMessage::ModifyQuerySet { modifications, .. } => modifications.iter(),
                    _ => [].iter(),
                })
                .filter(|modification| matches!(modification, QuerySetModification::Add(_)))
                .count()
        };

        {
            let mut trace = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            trace.sent.clear();
            trace.connects = 0;
        }
        fetch_ok.store(false, Ordering::SeqCst);
        assert!(!driver
            .session
            .reconnect("auth gate".to_owned())
            .await
            .unwrap());
        driver.session.flush_outbound().await.unwrap();
        assert!(!driver.session.connected);
        {
            let trace = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(trace.connects, 1);
            assert_eq!(mutation_count(&trace), 0);
            assert_eq!(query_add_count(&trace), 0);
        }

        {
            let mut trace = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            trace.sent.clear();
            trace.connects = 0;
        }
        fetch_ok.store(true, Ordering::SeqCst);
        assert!(driver
            .session
            .reconnect("auth gate".to_owned())
            .await
            .unwrap());
        driver.session.flush_outbound().await.unwrap();
        assert!(driver.session.connected);
        {
            let trace = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(trace.connects, 1);
            assert_eq!(mutation_count(&trace), 1);
            assert_eq!(query_add_count(&trace), 1);
        }
    });
}

#[test]
fn a_ready_pull_reports_no_scope_after_the_initial_page_write() {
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
        let mut driver = test_driver(test_store("remote-browser-initial-pending.db"), transport);
        driver.session.connected = true;
        driver
            .scope(RemoteScope {
                subscriptions: vec![RemoteSubscription {
                    pull_fn: "documents:read".to_owned(),
                    pull_args: serde_json::json!({}),
                    result_cache_key: String::new(),
                    cursor: None,
                }],
            })
            .unwrap();

        let tick = driver.ready(false, || false).await.unwrap();

        assert_eq!(tick.pull_snapshots, 1);
        assert_eq!(tick.pending, Some(RemotePending::default()));
    });
}

/// An evicted hosted cursor boundary settles only its own subscription. Other subscriptions,
/// settlement writes, and the push lane continue in the same turn; the evicted cursor is not
/// scanned again.
#[test]
fn a_vanished_cursor_boundary_settles_only_its_own_subscription() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace {
            auto_respond_to_mutations: true,
            query_results: VecDeque::from([
                Value::try_from(serde_json::json!({
                    "members": [],
                    "changes": [],
                    "merge": [],
                }))
                .unwrap(),
                Value::try_from(serde_json::json!({
                    "found": false,
                    "cursor": null,
                    "isDone": true,
                }))
                .unwrap(),
            ]),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = test_driver(test_store("remote-vanished-cursor-boundary.db"), transport);
        driver.session.connected = true;
        let neighbour = RemoteSubscription {
            pull_fn: "documents:list".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: String::new(),
            cursor: None,
        };
        let evicted = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "after": null }),
            result_cache_key: String::new(),
            cursor: Some(remote::driver::RemoteCursor {
                path: "/after".to_owned(),
                boundary: serde_json::json!("documents|deadbeef"),
            }),
        };
        let neighbour_key = remote::driver::testkit::remote_subscription_key(&neighbour).unwrap();
        let evicted_key = remote::driver::testkit::remote_subscription_key(&evicted).unwrap();
        driver
            .scope(RemoteScope {
                subscriptions: vec![neighbour, evicted],
            })
            .unwrap();

        let tick = driver
            .ready(false, || false)
            .await
            .expect("a dead boundary must not fail the turn every other lane shares");

        assert_eq!(
            tick.pull_snapshots, 1,
            "the neighbouring subscription still commits its page in the same turn",
        );
        assert_eq!(
            driver
                .subscriptions
                .active
                .keys()
                .cloned()
                .collect::<Vec<_>>(),
            vec![neighbour_key],
            "only the subscription whose boundary vanished is left unsubscribed",
        );
        assert_eq!(tick.pull_diagnostics, 1);
        let reported = tick.pull_error.expect("the dead boundary reports itself");
        assert!(
        reported.starts_with("EMBEDDED_REPLICATION: "),
        "a replication fault no narrower registered code names settles under the residual: {reported}",
    );
        assert!(
            reported.contains("hosted cursor boundary was not found"),
            "the reason travels in the message: {reported}",
        );
        assert_eq!(
            tick.pending.as_ref().map(|pending| pending.scope),
            Some(1),
            "the unresolved subscription stays owed, and only it",
        );
        assert!(driver
            .subscriptions
            .cursor_boundary_missing
            .contains(&evicted_key));
        let scanned = pull_queries_issued(&trace);

        let second = driver.ready(false, || false).await.unwrap();

        assert_eq!(
            second.pull_diagnostics, 0,
            "a boundary that is gone is reported once, not on every tick",
        );
        assert_eq!(second.pull_error, None);
        assert_eq!(
            pull_queries_issued(&trace),
            scanned,
            "a held boundary puts no further scan page on the wire",
        );
    });
}

/// `local_progress` is the only thing standing between a resident actor's ingress-driven turn and
/// the upload lane's round trip. `false` must skip [`RemoteDriver::drain_uploads`] outright — not
/// merely find nothing to do — so the branch is pinned against an upload the lane cannot possibly
/// complete: entering it is observable, skipping it is silent.
#[test]
fn a_ready_pull_enters_the_upload_lane_only_on_local_progress() {
    crate::task::block_on(async move {
        let store = test_store("remote-ready-pull-upload-lane.db");
        store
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
        let trace = Arc::new(Mutex::new(TransportTrace {
            auto_respond_to_mutations: true,
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let mut driver = test_driver(Arc::clone(&store), TraceTransport { trace });
        driver.session.connected = true;

        let skipped = driver
            .ready(false, || false)
            .await
            .expect("no local progress means the upload lane is never entered");
        assert_eq!(
            skipped.pending.as_ref().map(|pending| pending.uploads),
            Some(1),
            "the queued upload is still owed, untouched",
        );

        let error = driver.ready(true, || false).await.expect_err(
            "local progress enters the lane, which reaches this upload's missing bytes",
        );
        assert!(
            error.to_string().contains("missing local blob bytes"),
            "the lane got as far as reading the blob: {error}",
        );
    });
}
