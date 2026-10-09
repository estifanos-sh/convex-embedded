use super::*;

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
        driver.base().subscribe(path, BTreeMap::new());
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
                    Err(remote::RemoteError::Auth("token fetch failed".to_owned()))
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
        driver.base().subscribe(path, BTreeMap::new());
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
        let model = Arc::new(Mutex::new(deployment::Model::default()));
        let mut driver = test_driver(
            test_store("remote-browser-initial-pending.db"),
            deployment::Deployment { model },
        );
        driver.session.connected = true;
        driver.scope(crate::held(vec![deployment::subscription(0, 1)]));

        let tick = driver.ready(false, || false).await.unwrap();

        assert_eq!(tick.pull_snapshots, 1);
        assert_eq!(tick.pending, Some(RemotePending::default()));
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

/// Pages serve an unpaginated query and a page of any whole number of rows, a later one too,
/// whether a hosted cursor names it or a local cursor's boundary; a page size no query can ask for
/// is not paged.
#[test]
fn pages_serve_every_page_of_a_whole_number_of_rows() {
    let entry = |args: serde_json::Value, cursor: Option<RemoteCursor>| RemoteSubscription {
        pull_fn: "t:list".to_owned(),
        pull_args: remote::sync::decode(args).unwrap(),
        result_cache_key: "result".to_owned(),
        cursor,
        end: None,
    };
    let first = |items: serde_json::Value| {
        entry(
            serde_json::json!({ "paginationOpts": { "numItems": items, "cursor": null } }),
            None,
        )
    };
    assert!(entry(serde_json::json!({ "team": "a" }), None).paged());
    for items in [1, 64, 65, 129, 3_000] {
        assert!(first(serde_json::json!(items)).paged(), "{items} rows");
    }
    for items in [
        serde_json::json!(0),
        serde_json::json!(2.5),
        serde_json::json!(0.5),
    ] {
        assert!(!first(items.clone()).paged(), "{items} rows");
    }
    let later = serde_json::json!({ "paginationOpts": { "numItems": 8, "cursor": "c" } });
    assert!(entry(later, None).paged());
    let resolved = RemoteCursor {
        path: "/paginationOpts/cursor".to_owned(),
        boundary: remote::sync::decode(serde_json::json!({ "rowId": "r1", "values": [] })).unwrap(),
    };
    let local = serde_json::json!({ "paginationOpts": { "numItems": 8, "cursor": null } });
    assert!(entry(local, Some(resolved)).paged());
}

/// A scope entry whose page size no query can ask for is refused, never opened: it is counted as
/// refused, reported once on its own query under the replication code, and the valid entries beside it hold their
/// pages as ever.
#[test]
fn a_page_size_no_query_can_ask_for_is_refused_and_never_opened() {
    let mut device = deployment::Device::new(
        "remote-scope-invalid-page-size.db",
        deployment::seeded(2, 1),
    );
    let tick = device.hold(0, 1);
    assert_eq!(tick.pull_diagnostics, 0);
    let opens = device.model().counters.opens;
    for items in [serde_json::json!(0), serde_json::json!(2.5)] {
        let mut entry = deployment::subscription(1, 1);
        *entry
            .pull_args
            .pointer_mut("/paginationOpts/numItems")
            .unwrap() = remote::sync::decode(items.clone()).unwrap();
        let tick = device.watch(entry);
        assert_eq!(tick.pull_diagnostics, 0, "{items} rows is no pull failure");
        let messages = deployment::refused(&tick);
        assert!(
            messages.len() == 1 && messages[0].starts_with("EMBEDDED_REPLICATION: "),
            "{items} rows is refused on its query: {messages:?}"
        );
    }
    assert_eq!(device.model().counters.opens, opens, "no page opens for it");
    let tick = device.settle();
    assert!(tick.refusals.is_empty(), "reported once");
    let pending = tick.pending.unwrap();
    assert_eq!((pending.refused, pending.scope), (2, 0));
    assert_eq!(device.pages().len(), 1);
}
