use super::*;

/// Once payload deletion has advanced A through B to C, resuming A may observe that its immutable tail
/// is gone. The stale outcome must discard only A's partial bytes, refresh the live query, and
/// stage C; it must not enter `last_failed_result` or repeatedly request A.
#[test]
fn a_stale_checkpoint_restarts_from_the_live_checkpoint() {
    crate::task::block_on(async move {
        let a = [1u8, 2, 3, 4];
        let c = [5u8, 6, 7];
        let result_a = documents_checkpoint_result("srv1", "checkpoint-a", 0, &a, None);
        let result_c = documents_checkpoint_result("srv1", "checkpoint-c", 0, &c, None);
        let mut query_results = stale_checkpoint_pages(&a, &c);
        query_results.push_front(result_c.clone());
        let trace = Arc::new(Mutex::new(TransportTrace {
            query_results,
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport { trace };
        let store = documents_merge_store("remote-stale-checkpoint-restart.db");
        store
            .remote()
            .page()
            .write(&documents_page_write("srv1"))
            .unwrap();
        let mut driver = test_driver(store, transport);
        driver.session.connected = true;
        let descriptor = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: String::new(),
            cursor: None,
        };
        let key = remote::driver::testkit::remote_subscription_key(&descriptor).unwrap();
        let subscriber_id = driver.session.base.subscribe(
            RemoteFunction::parse(&descriptor.pull_fn)
                .unwrap()
                .into_udf_path(),
            remote::pull::args(&driver.session.config.runtime, &descriptor.pull_args).unwrap(),
        );
        driver
            .subscriptions
            .scope
            .subscriptions
            .push(descriptor.clone());
        driver.subscriptions.active.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        });

        let tick = driver
            .enqueue_result(FunctionResult::Value(result_a), &key)
            .await
            .unwrap();
        assert_eq!(tick.pull_diagnostics, 0);
        assert!(
            driver.subscriptions.active[0].last_failed_result.is_none(),
            "a stale retained prefix is a restart signal, not a quarantined manifest"
        );
        let staged = driver
            .subscriptions
            .writes
            .pending
            .get(&key)
            .expect("the refreshed C manifest should be staged");
        assert_eq!(
            staged.result.as_ref(),
            Some(&FunctionResult::Value(result_c))
        );
        let RemoteWrite::Page(write, _) = &staged.write else {
            panic!("expected a staged page write");
        };
        assert_eq!(write.merge[0].epoch, 0);
    });
}

/// A retained live manifest whose merge prefix the client can never reconcile — the production
/// shape after the component tables were wiped, where the live manifest still names a checkpoint
/// whose history no longer exists, so the checkpoint pull comes back stale and refreshing the
/// live query returns the very same manifest — must be reported once and then held, not
/// re-attempted on every pull tick. The pre-fix driver returned this permanent failure straight
/// out of `pull()`, so each tick re-issued a fresh one-shot checkpoint pull (~9 `embedded:pull`
/// per second in prod) that never converged. This pins the terminal-diagnostic gate.
#[test]
fn an_unsatisfiable_live_manifest_is_reported_once_and_not_re_attempted() {
    crate::task::block_on(async move {
        let checkpoint = [1u8, 2, 3];
        let manifest =
            documents_checkpoint_result("srv1", "checkpoint-wiped", 0, &checkpoint, None);
        let trace = Arc::new(Mutex::new(TransportTrace {
            query_results: VecDeque::from([
                manifest.clone(),
                Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap(),
                manifest.clone(),
            ]),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = documents_merge_store("remote-unsatisfiable-manifest.db");
        let page = documents_page_write("srv1");
        store.remote().page().write(&page).unwrap();
        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;

        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: String::new(),
            cursor: None,
        };
        let key = remote::driver::testkit::remote_subscription_key(&subscription).unwrap();
        let subscriber_id = driver.session.base.subscribe(
            remote::protocol::pull_function().unwrap().into_udf_path(),
            remote::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
        );
        driver.subscriptions.scope = RemoteScope {
            subscriptions: vec![subscription],
        };
        driver.subscriptions.active.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        });

        let result = FunctionResult::Value(manifest);

        let first = driver
            .enqueue_result(result.clone(), &key)
            .await
            .expect("a permanent apply failure must not surface as a driver error");
        assert_eq!(
            first.pull_diagnostics, 1,
            "the first unsatisfiable manifest is reported exactly once",
        );
        assert!(
            driver.subscriptions.writes.pending.is_empty(),
            "a failed manifest stages no projection and retains prior accepted state",
        );
        assert_eq!(
            driver.subscriptions.active[0].last_failed_result.as_ref(),
            Some(&result),
            "the unsatisfiable manifest is quarantined against re-delivery",
        );
        assert!(
            trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .query_results
                .is_empty(),
            "the manifest was genuinely attempted: a stale checkpoint pull and one live refresh",
        );
        let attempted = pull_queries_issued(&trace);

        let second = driver
            .enqueue_result(result.clone(), &key)
            .await
            .expect("re-delivery of the same manifest must stay a no-op");
        assert_eq!(
            second.pull_diagnostics, 0,
            "an unchanged failed manifest is held, not re-attempted every tick",
        );
        assert_eq!(
            second,
            remote::RemoteTick::default(),
            "no work repeats on re-delivery"
        );
        assert_eq!(
            pull_queries_issued(&trace),
            attempted,
            "a held manifest puts no further pull query on the wire",
        );
        assert_eq!(
            driver.read_pending().unwrap(),
            RemotePending {
                refused: 1,
                ..RemotePending::default()
            },
            "a held manifest is reported as refused, not as scope the driver still owes",
        );
    });
}

/// A capability query that throws — its row deleted on the deployment while a device still
/// subscribes to it — is re-run by Convex on every change to what it read, each time with a
/// message naming a fresh request. It is one refusal: reported once, held through re-runs that
/// still throw, and released the moment the query returns a value again.
#[test]
fn a_throwing_subscription_is_held_until_it_returns_a_value() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace {
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = converged_documents_store("remote-throwing-subscription");
        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;

        let subscription = RemoteSubscription {
            pull_fn: "documents:body".to_owned(),
            pull_args: serde_json::json!({ "id": "srv1" }),
            result_cache_key: String::new(),
            cursor: None,
        };
        let key = remote::driver::testkit::remote_subscription_key(&subscription).unwrap();
        let subscriber_id = driver.session.base.subscribe(
            remote::protocol::pull_function().unwrap().into_udf_path(),
            remote::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
        );
        driver.subscriptions.scope = RemoteScope {
            subscriptions: vec![subscription],
        };
        driver.subscriptions.active.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        });
        let thrown = |request: &str| {
            FunctionResult::ErrorMessage(format!(
                "[Request ID: {request}] Server Error\nUncaught Error: Document not found."
            ))
        };

        let first = driver
            .enqueue_result(thrown("a"), &key)
            .await
            .expect("a throwing query is a diagnostic, not a driver failure");
        assert_eq!(first.pull_diagnostics, 1);
        assert!(first
            .pull_error
            .as_deref()
            .is_some_and(|error| error.contains("Document not found")));
        assert_eq!(driver.read_pending().unwrap().refused, 1);
        let released = driver
            .subscriptions
            .writes
            .pending
            .get(&key)
            .expect("a throwing query stages the page that releases what it claimed");
        match &released.write {
            RemoteWrite::Page(page, _) => {
                assert!(
                    page.members.is_empty(),
                    "a query that throws claims no rows"
                );
                let result = page
                    .result
                    .as_ref()
                    .expect("the result edges the last value held are released with the members");
                assert_eq!(String::from_utf8_lossy(&result.paths), "[]");
            }
            RemoteWrite::SubscriptionDelete { .. } => panic!("the subscription itself stays"),
        }
        driver.subscriptions.writes.pending.clear();
        driver.subscriptions.writes.order.clear();

        let rerun = driver.enqueue_result(thrown("b"), &key).await.unwrap();
        assert_eq!(
            rerun,
            remote::RemoteTick::default(),
            "a re-run that still throws is held, whatever request it names",
        );
        assert_eq!(driver.read_pending().unwrap().refused, 1);

        let released = driver
            .enqueue_result(
                FunctionResult::Value(documents_converged_result("srv1", "cursor-1")),
                &key,
            )
            .await
            .unwrap();
        assert_eq!(released.pull_diagnostics, 0);
        assert_eq!(
            driver.read_pending().unwrap().refused,
            0,
            "a value releases the hold"
        );
    });
}

/// the rule for the merge lane. A fresh driver has no `last_result` — the reload
/// shape — so acceptance derived from the last wire message is empty there and every already
/// converged field re-pulled its causal history to rediscover what the local manifest already
/// said. On a warm store that is the whole reconnect cost: one serial hosted round trip per
/// field, none of which can change anything. The local manifest read must settle it instead.
#[test]
fn a_converged_field_costs_no_round_trip_on_a_fresh_driver() {
    crate::task::block_on(async move {
        let store = converged_documents_store("remote-converged-merge-fresh-driver.db");
        let local_id = store
            .id()
            .local()
            .read("documents", "srv1")
            .unwrap()
            .unwrap();
        let manifest = store
            .merge()
            .manifest()
            .read(&storage::FieldAt::new("documents", &local_id, "body"))
            .unwrap()
            .expect("the seeded field has a durable manifest");
        assert_eq!(manifest.epoch, 0);
        assert_eq!(manifest.accepted_cursor, Some("cursor-1".to_owned()));

        // A query with no queued result loops to `wait_for_query_result_with_tick`'s deadline, so a
        // regression here would show up as a 30s hang rather than as this test's count assertion.
        // Every follow-up the driver could ask for is queued to keep the failure an assertion.
        let empty_causal_page = Value::try_from(serde_json::json!({
            "effects": [],
            "continueCursor": null,
            "isDone": true,
        }))
        .unwrap();
        let trace = Arc::new(Mutex::new(TransportTrace {
            query_results: VecDeque::from([
                empty_causal_page.clone(),
                empty_causal_page.clone(),
                empty_causal_page.clone(),
                empty_causal_page,
            ]),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;
        let descriptor = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: String::new(),
            cursor: None,
        };
        let key = remote::driver::testkit::remote_subscription_key(&descriptor).unwrap();
        let subscriber_id = driver.session.base.subscribe(
            remote::protocol::pull_function().unwrap().into_udf_path(),
            remote::pull::args(&driver.session.config.runtime, &descriptor.pull_args).unwrap(),
        );
        driver
            .subscriptions
            .scope
            .subscriptions
            .push(descriptor.clone());
        driver.subscriptions.active.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        });

        let tick = driver
            .enqueue_result(
                FunctionResult::Value(documents_converged_result("srv1", "cursor-1")),
                &key,
            )
            .await
            .unwrap();

        assert_eq!(tick.pull_diagnostics, 0);
        assert_eq!(
            pull_queries_issued(&trace),
            0,
            "a field the durable manifest already accepted costs no hosted round trip",
        );
        let staged = driver
            .subscriptions
            .writes
            .pending
            .get(&key)
            .expect("the converged page still stages its membership");
        let RemoteWrite::Page(page, _) = &staged.write else {
            panic!("the converged result stages a page write");
        };
        assert!(
            page.merge.is_empty(),
            "a converged field stages no merge change",
        );
    });
}

/// A page's merge history was fetched one field at a time, so a fresh replica's first pull cost
/// one hosted round trip per field in series — 40 fields at the observed ~0.78s each is longer
/// than every budget in play, and no tick ever arrived. The window keeps at most
/// `MAX_CONCURRENT_HISTORY_REQUESTS` requests outstanding and refills as each one lands, so the
/// same page costs that many waves instead. The cap is the load contract the hosted deployment
/// is owed, and it must hold across a field that pages more than once and across the abort a
/// failing field forces.
#[test]
fn eight_concurrent_history_requests_stay_capped() {
    crate::task::block_on(async move {
        // `wait_for_query_result_with_tick` loops to its deadline when no result is queued, so a
        // starved request fails this test by a 30s hang rather than by assertion. The schedule is
        // exact: eight requests open, then one refill per landed page, continuations first.
        let mut query_results = (0..41).map(|_| causal_page(None, true)).collect::<Vec<_>>();
        query_results[3] = causal_page(Some("continue-3"), false);
        query_results[21] = Value::try_from(serde_json::json!({
            "effects": [],
            "continueCursor": null,
            "isDone": "not a boolean",
        }))
        .unwrap();
        let (mut driver, trace) = prefetch_driver(
            "remote-prefetch-window-cap.db",
            VecDeque::from(query_results),
        );

        let Err(error) = driver
            .subscriptions
            .prepare_result(
                &mut driver.session,
                &mut driver.pushes,
                FunctionResult::Value(documents_many_merge_result(40)),
                "documents:read:{}",
                &prefetch_descriptor(),
            )
            .await
        else {
            panic!("the malformed history page must abort the page");
        };
        assert!(
            matches!(error, RemoteError::Protocol(_)),
            "the failing field's decode error propagates: {error}",
        );

        assert!(
            !driver.subscriptions.history.window_trace.is_empty(),
            "the window ran at least one refill round",
        );
        for (window, queued) in &driver.subscriptions.history.window_trace {
            assert!(
                *window <= remote::driver::testkit::MAX_CONCURRENT_HISTORY_REQUESTS,
                "the window never exceeds its cap: {window} outstanding",
            );
            assert_eq!(
                *window,
                (window + queued).min(remote::driver::testkit::MAX_CONCURRENT_HISTORY_REQUESTS),
                "the window refills to the cap while any field is still queued",
            );
        }
        assert_eq!(
            driver
                .subscriptions
                .history
                .window_trace
                .iter()
                .map(|(window, _)| *window)
                .max(),
            Some(remote::driver::testkit::MAX_CONCURRENT_HISTORY_REQUESTS),
            "the window reached its cap rather than merely staying under it",
        );
        let (added, removed) = query_set_modifications(&trace);
        assert_eq!(
            added, 29,
            "eight requests opened the page and one refilled behind each of the 21 pages that \
         landed before the failing one was harvested",
        );
        assert_eq!(
            added, removed,
            "the 22 harvested requests and the 7 the abort retired balance the window to zero",
        );
        assert!(
            driver.subscriptions.history.inflight.is_empty(),
            "the abort retired the whole window",
        );
    });
}

/// The window is driver-owned so that every exit path retires it. A field that fails mid-window
/// leaves seven hosted subscriptions open; leaking them would keep the deployment computing
/// results nothing will ever read, and would leave the driver's next page counting against a
/// window it cannot see.
#[test]
fn a_prefetch_error_unsubscribes_every_outstanding_request() {
    crate::task::block_on(async move {
        let mut query_results = (0..8).map(|_| causal_page(None, true)).collect::<Vec<_>>();
        query_results[2] = Value::try_from(serde_json::json!({
            "effects": [],
            "continueCursor": null,
            "isDone": "not a boolean",
        }))
        .unwrap();
        let (mut driver, trace) = prefetch_driver(
            "remote-prefetch-error-drains.db",
            VecDeque::from(query_results),
        );

        let Err(error) = driver
            .subscriptions
            .prepare_result(
                &mut driver.session,
                &mut driver.pushes,
                FunctionResult::Value(documents_many_merge_result(8)),
                "documents:read:{}",
                &prefetch_descriptor(),
            )
            .await
        else {
            panic!("the third field's malformed page must abort the page");
        };
        assert!(
            matches!(error, RemoteError::Protocol(_)),
            "the failure propagates once, as itself: {error}",
        );

        let (added, removed) = query_set_modifications(&trace);
        assert_eq!(added, 8, "the whole page opened one request per field");
        assert_eq!(
            removed, 8,
            "five outstanding requests were retired alongside the three that landed",
        );
        assert!(
            driver.subscriptions.history.inflight.is_empty(),
            "no subscriber id outlives the aborted window",
        );
    });
}

/// A page's history costs one round trip per field against a membership the app query recomputes
/// on each one, so a page of the newest N rows loses its Nth row to any concurrent insert —
/// including the puller's own. That row's causal read answers `stale`, and the page must restart
/// against the membership that now holds. The checkpoint branch already had this; a field with
/// no checkpoint reaches the same restart through the same signal, and without it one evicted
/// row fails the whole pull and strands every other row the page carried.
#[test]
fn a_stale_causal_field_restarts_from_the_live_membership() {
    crate::task::block_on(async move {
        let mut query_results = (0..4)
            .map(|_| causal_page(None, true))
            .collect::<VecDeque<_>>();
        query_results[3] = Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap();
        let refreshed = documents_many_merge_result(3);
        query_results.push_back(refreshed.clone());
        query_results.extend((0..3).map(|_| causal_page(None, true)));
        let (mut driver, _trace) = prefetch_driver("remote-stale-causal-restart.db", query_results);

        let (page, prepared, result) = driver
            .subscriptions
            .prepare_result(
                &mut driver.session,
                &mut driver.pushes,
                FunctionResult::Value(documents_many_merge_result(4)),
                "documents:read:{}",
                &prefetch_descriptor(),
            )
            .await
            .expect("an evicted row is a restart signal, not a pull failure");

        assert_eq!(result, FunctionResult::Value(refreshed));
        assert_eq!(
            page.members.len(),
            3,
            "the restart adopts the live membership"
        );
        assert_eq!(
            prepared.len(),
            3,
            "every field of the refreshed page resolved after the restart",
        );
    });
}

/// The turn that waits for a page's merge history is pumping the same socket every mutation
/// response arrives on, so a durable replay can settle inside that wait. The settlement is
/// committed before the wait returns and its tick is the only carrier for the verdict the
/// application is waiting on, the tables it changed, and the counters it produced — and the
/// prefetch loop has no tick of its own to return it on. Dropping it loses all of that
/// permanently, because nothing re-derives a settlement that already committed.
#[test]
fn a_settlement_taken_while_the_prefetch_window_waits_is_carried_to_the_next_tick() {
    crate::task::block_on(async move {
        let store = documents_merge_store("remote-carried-settlement.db");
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
            query_results: (0..2).map(|_| causal_page(None, true)).collect(),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = test_driver(store, transport);
        driver.session.connected = true;
        let pushed = driver.ready(false, || false).await.unwrap();
        assert_eq!(pushed.push_attempted, 1, "the replay is inflight");
        assert_eq!(
            pushed.push_accepted, 0,
            "its response has not been read yet",
        );

        driver
            .subscriptions
            .prepare_result(
                &mut driver.session,
                &mut driver.pushes,
                FunctionResult::Value(documents_many_merge_result(2)),
                "documents:read:{}",
                &prefetch_descriptor(),
            )
            .await
            .expect("the page resolves every field");

        let mut tick = RemoteTick::default();
        driver.release_tick(&mut tick).unwrap();
        assert_eq!(
            tick.push_accepted, 1,
            "the settlement the window took off the socket is reported",
        );
        assert_eq!(
            tick.settlements.len(),
            1,
            "and the verdict the application waits on rides with it",
        );

        let mut again = RemoteTick::default();
        driver.release_tick(&mut again).unwrap();
        assert_eq!(again.push_accepted, 0, "carried work is reported once");
        assert!(again.settlements.is_empty(), "and its settlement once");
    });
}
