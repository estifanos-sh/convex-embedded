use super::*;

#[test]
fn a_live_pull_result_writes_a_retained_entry_inside_the_page_transaction() {
    crate::task::block_on(async move {
        let mut driver = result_driver("remote-result-write.db");
        let pull = assemble_result_pull(
            &mut driver,
            live_result_value(
                &serde_json::json!({ "latest": null, "total": 42 }),
                &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j57" }]),
            ),
        );
        let entry = *pull
            .result
            .clone()
            .expect("the page carries a result entry");
        driver.db().remote().page().write(&pull).unwrap();

        let stored = driver.db().result().read(&entry.key).unwrap().unwrap();
        // The page transaction owns the entry's edges, so the stored blob carries the page
        // membership beside the addresses the driver assembled.
        assert_eq!(
        stored,
        storage::ResultEntry {
            paths:
                br#"{"rows":[{"path":"/latest","rowId":"j57","table":"documents"}],"members":[]}"#
                    .to_vec(),
            ..entry
        }
    );
        assert_eq!(
            stored.key, "ts-authoritative-stats-key",
            "the TS-authoritative cache key is stored verbatim, not re-derived Rust-side",
        );
        assert_eq!(stored.function, "stats:list");
        let skeleton: serde_json::Value = serde_json::from_slice(&stored.skeleton).unwrap();
        assert_eq!(
            skeleton,
            serde_json::json!({ "latest": null, "total": 42.0 })
        );
        let paths: serde_json::Value = serde_json::from_slice(&stored.paths).unwrap();
        assert_eq!(
            paths,
            serde_json::json!({
                "rows": [{ "path": "/latest", "rowId": "j57", "table": "documents" }],
                "members": [],
            })
        );
    });
}

#[test]
fn re_delivering_the_same_skeleton_hash_is_a_zero_write_skip() {
    crate::task::block_on(async move {
        let mut driver = result_driver("remote-result-skip.db");
        let value = live_result_value(
            &serde_json::json!({ "latest": null, "total": 42 }),
            &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j57" }]),
        );
        let pull = assemble_result_pull(&mut driver, value);
        let entry = *pull.result.clone().unwrap();
        driver.db().remote().page().write(&pull).unwrap();

        let mut replay = pull;
        let mut later = entry.clone();
        later.clock = 999.0;
        replay.result = Some(Box::new(later));
        driver.db().remote().page().write(&replay).unwrap();

        let stored = driver.db().result().read(&entry.key).unwrap().unwrap();
        assert_eq!(
            stored.skeleton_hash, entry.skeleton_hash,
            "a matching skeleton hash skips the write, leaving the original clock intact",
        );
        assert!((stored.clock - entry.clock).abs() < f64::EPSILON);
    });
}

#[test]
fn a_paths_only_change_still_writes_because_the_hash_covers_paths() {
    crate::task::block_on(async move {
        let mut driver = result_driver("remote-result-paths-only.db");
        let first = assemble_result_pull(
            &mut driver,
            live_result_value(
                &serde_json::json!({ "latest": null, "total": 42 }),
                &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j57" }]),
            ),
        );
        let first_entry = *first.result.clone().unwrap();
        driver.db().remote().page().write(&first).unwrap();

        let second = assemble_result_pull(
            &mut driver,
            live_result_value(
                &serde_json::json!({ "latest": null, "total": 42 }),
                &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j99" }]),
            ),
        );
        let second_entry = *second.result.clone().unwrap();
        assert_eq!(
            first_entry.key, second_entry.key,
            "the same subscription keys the same entry",
        );
        assert_eq!(
            first_entry.skeleton, second_entry.skeleton,
            "the skeleton bytes are identical across the two pulls",
        );
        assert_ne!(
            first_entry.skeleton_hash, second_entry.skeleton_hash,
            "a paths-only change moves the skeleton hash",
        );
        driver.db().remote().page().write(&second).unwrap();

        let stored = driver
            .db()
            .result()
            .read(&first_entry.key)
            .unwrap()
            .unwrap();
        let paths: serde_json::Value = serde_json::from_slice(&stored.paths).unwrap();
        assert_eq!(
            paths,
            serde_json::json!({
                "rows": [{ "path": "/latest", "rowId": "j99", "table": "documents" }],
                "members": [],
            }),
            "the paths-only change is durably applied, not skipped",
        );
    });
}

#[test]
fn a_plain_only_pull_writes_no_results_row() {
    crate::task::block_on(async move {
        let mut driver = result_driver("remote-result-plain-only.db");
        let value = Value::try_from(serde_json::json!({
            "members": [],
            "changes": [],
            "merge": [],
        }))
        .unwrap();
        let pull = assemble_result_pull(&mut driver, value);
        assert!(
            pull.result.is_none(),
            "a plain-only pull assembles no entry"
        );

        let key = driver
            .subscriptions
            .scope
            .values()
            .next()
            .unwrap()
            .result_cache_key
            .clone();
        driver.db().remote().page().write(&pull).unwrap();
        assert_eq!(driver.db().result().read(&key).unwrap(), None);
    });
}

#[test]
fn a_result_channel_only_repull_retains_the_disclosed_point_row() {
    crate::task::block_on(async move {
        let store = documents_merge_store("remote-point-get-observe.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;
        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "id": "srv1" }),
            result_cache_key: "documents:read:srv1".to_owned(),
            cursor: None,
        };
        let key = remote::driver::testkit::remote_subscription_key(&subscription).unwrap();
        let subscriber_id = driver.session.base.subscribe(
            remote::protocol::pull_function().unwrap().into_udf_path(),
            remote::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
        );
        driver.subscriptions.scope = keyed(vec![subscription]);
        activate(
            &mut driver.subscriptions.active,
            PullSubscription {
                last_result: None,
                last_failed_result: None,
                key: key.clone(),
                subscriber_id,
                cursor: None,
            },
        );

        let initial_result = Value::try_from(serde_json::json!({
        "members": [{ "table": "documents", "rowId": "srv1" }],
        "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
        "merge": [],
        "result": null,
        "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
    })).unwrap();
        let initial_pull = assemble_result_pull(&mut driver, initial_result.clone());
        driver.db().remote().page().write(&initial_pull).unwrap();
        let local_id = driver
            .db()
            .id()
            .local()
            .read("documents", "srv1")
            .unwrap()
            .expect("the first pull materializes the disclosed row");
        if let Some(active) = driver.subscriptions.active.get_mut(&key) {
            active.last_result = Some(FunctionResult::Value(initial_result));
        }

        let v2 = Value::try_from(serde_json::json!({
        "members": [],
        "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
        "merge": [],
        "result": null,
        "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
    })).unwrap();
        let pull2 = assemble_result_pull(&mut driver, v2);
        assert!(
            pull2.members.is_empty(),
            "the re-pull discloses the row only through the result channel",
        );
        driver.db().remote().page().write(&pull2).unwrap();

        let page = driver
            .db()
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap();
        let docs = storage::testkit::parse_docs(&page);
        assert!(
            docs.iter()
                .any(|doc| doc["_id"].as_str() == Some(&local_id)),
            "a result-channel-only re-pull must retain the disclosed row instead of deleting it",
        );
    });
}

#[test]
fn an_emptied_store_reaccepts_a_delivered_change_its_memory_still_calls_accepted() {
    crate::task::block_on(async move {
        let store = documents_merge_store("remote-emptied-store-reaccept.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;
        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "id": "srv1" }),
            result_cache_key: "documents:read:srv1".to_owned(),
            cursor: None,
        };
        let key = remote::driver::testkit::remote_subscription_key(&subscription).unwrap();
        let subscriber_id = driver.session.base.subscribe(
            remote::protocol::pull_function().unwrap().into_udf_path(),
            remote::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
        );
        driver.subscriptions.scope = keyed(vec![subscription]);

        let disclosed = Value::try_from(serde_json::json!({
        "members": [{ "table": "documents", "rowId": "srv1" }],
        "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
        "merge": [],
        "result": null,
        "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
    })).unwrap();
        // The device applied this page, then its store was emptied underneath the live driver — a
        // devtools reset, browser storage clearing, OPFS eviction. Convex delivers only transitions,
        // so the driver is never woken to notice its acceptance now describes data nothing holds.
        activate(
            &mut driver.subscriptions.active,
            PullSubscription {
                last_result: Some(FunctionResult::Value(disclosed)),
                last_failed_result: None,
                key,
                subscriber_id,
                cursor: None,
            },
        );

        let repull = Value::try_from(serde_json::json!({
        "members": [],
        "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
        "merge": [],
        "result": null,
        "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
    })).unwrap();
        let pull = assemble_result_pull(&mut driver, repull.clone());
        assert_eq!(
            pull.projections.len(),
            1,
            "an emptied store must re-accept a delivered change its memory still calls accepted",
        );

        driver.db().remote().page().write(&pull).unwrap();
        let local_id = driver
            .db()
            .id()
            .local()
            .read("documents", "srv1")
            .unwrap()
            .expect("the re-accepted change restores the server id mapping");
        assert!(
            driver
                .db()
                .doc()
                .read("documents", &local_id)
                .unwrap()
                .is_some(),
            "the re-accepted change rematerializes the row the result channel discloses",
        );

        let steady = assemble_result_pull(&mut driver, repull);
        assert_eq!(
            steady.projections.len(),
            0,
            "acceptance derived from the store still skips a change the store already holds",
        );
    });
}

#[test]
fn a_page_that_cannot_resolve_its_own_disclosure_fails_at_the_write_site() {
    crate::task::block_on(async move {
        let (mut driver, _key) = undisclosed_member_driver("remote-page-commit-invariant.db");
        let pull = assemble_result_pull(&mut driver, undisclosed_member_page());
        let error = driver.db().remote().page().write(&pull).unwrap_err();
        assert!(
            matches!(error, storage::StorageError::Desync { .. }),
            "an unresolvable disclosure is its own failure, not a generic storage fault: {error}",
        );
        assert_eq!(error.code(), "EMBEDDED_DESYNC");
        let message = error.to_string();
        assert!(
            message.contains("documents") && message.contains("srv1"),
            "the violation names the table and row id it was created for: {message}",
        );
        assert!(
            driver
                .db()
                .id()
                .local()
                .read("documents", "srv1")
                .unwrap()
                .is_none(),
            "the violating page rolled back instead of committing a replica it cannot read",
        );
    });
}

#[test]
fn a_repeat_page_commit_violation_becomes_the_embedded_desync_failure_state() {
    crate::task::block_on(async move {
        let (mut driver, key) = undisclosed_member_driver("remote-page-commit-desync.db");
        let value = undisclosed_member_page();
        let page = remote::pull::PullPage::decode(value.clone()).unwrap();
        let pending = driver
            .subscriptions
            .prepare_write(
                &driver.session,
                page.clone(),
                Vec::new(),
                FunctionResult::Value(value),
                &key,
            )
            .unwrap();
        driver.subscriptions.writes.active = Some(active_write(
            Box::pin(async { Ok(empty_pull_result()) }),
            pending,
        ));
        let first = driver
            .subscriptions
            .complete_write(&mut driver.session, &mut driver.pushes, Err(desync_error()))
            .await
            .unwrap();
        assert_eq!(
            first.pull_error, None,
            "a first violation recovers instead of reporting a failure state",
        );
        assert!(
            driver.subscriptions.writes.pending.contains_key(&key),
            "recovery reprocesses the delivered result against the store",
        );
        assert!(
            driver
                .subscriptions
                .active
                .values()
                .all(|active| active.last_result.is_none()),
            "recovery drops the in-memory acceptance the reprocess must not consult",
        );

        let pending = driver.subscriptions.writes.pending.remove(&key).unwrap();
        driver.subscriptions.writes.active = Some(active_write(
            Box::pin(async { Ok(empty_pull_result()) }),
            pending,
        ));
        let repeat = driver
            .subscriptions
            .complete_write(&mut driver.session, &mut driver.pushes, Err(desync_error()))
            .await
            .unwrap();
        assert_eq!(repeat.pull_diagnostics, 1);
        assert_eq!(
            repeat.pull_error.as_deref(),
            Some(format!("EMBEDDED_DESYNC: {}", desync_error()).as_str()),
            "a repeat violation is carried on the tick as the pull lane's first failure",
        );
    });
}

#[test]
fn a_membership_exit_is_not_reported_as_a_push() {
    crate::task::block_on(async move {
        let (mut driver, key) = undisclosed_member_driver("remote-exit-is-not-a-push.db");
        let value = undisclosed_member_page();
        let page = remote::pull::PullPage::decode(value.clone()).unwrap();
        let pending = driver
            .subscriptions
            .prepare_write(
                &driver.session,
                page.clone(),
                Vec::new(),
                FunctionResult::Value(value),
                &key,
            )
            .unwrap();
        driver.subscriptions.writes.active = Some(active_write(
            Box::pin(async { Ok(empty_pull_result()) }),
            pending,
        ));

        let tick = driver
            .subscriptions
            .complete_write(
                &mut driver.session,
                &mut driver.pushes,
                Ok(storage::RemotePageWriteResult {
                    projection_deleted: 3,
                    ..empty_pull_result()
                }),
            )
            .await
            .unwrap();

        assert_eq!(tick.pull_snapshots, 1);
        assert_eq!(tick.push_accepted, 0);
        assert_eq!(
            tick.pushed, 0,
            "projections swept out of a narrowed membership set are pull work, not pushes",
        );
    });
}

#[test]
fn merge_rows_a_page_applied_are_not_reported_as_received_messages() {
    crate::task::block_on(async move {
        let (mut driver, key) = undisclosed_member_driver("remote-merge-is-not-ingress.db");
        let value = undisclosed_member_page();
        let page = remote::pull::PullPage::decode(value.clone()).unwrap();
        let merge = vec![Some(storage::RemoteMergeChange {
            table: "documents".to_owned(),
            document_id: "srv1".to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            epoch: 0,
            lineage: canonical("srv1"),
            checkpoint: None,
            effects: Vec::new(),
            accepted_cursor: Some("cursor-1".to_owned()),
            lazy: false,
        })];
        let pending = driver
            .subscriptions
            .prepare_write(
                &driver.session,
                page.clone(),
                merge,
                FunctionResult::Value(value),
                &key,
            )
            .unwrap();
        driver.subscriptions.writes.active = Some(active_write(
            Box::pin(async { Ok(empty_pull_result()) }),
            pending,
        ));

        let tick = driver
            .subscriptions
            .complete_write(
                &mut driver.session,
                &mut driver.pushes,
                Ok(empty_pull_result()),
            )
            .await
            .unwrap();

        assert_eq!(tick.pull_snapshots, 1);
        assert_eq!(
            tick.received, 0,
            "merge rows a page write applied are not transport frames the driver received",
        );
    });
}

#[test]
fn a_first_point_get_page_materializes_a_non_local_member_with_a_root_skeleton() {
    crate::task::block_on(async move {
        let store = documents_merge_store("remote-point-get-first-pull.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;

        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "id": "srv1" }),
            result_cache_key: "documents:read:srv1".to_owned(),
            cursor: None,
        };
        driver.subscriptions.scope = keyed(vec![subscription]);

        let value = Value::try_from(serde_json::json!({
            "members": [{ "table": "documents", "rowId": "srv1" }],
            "changes": [{
                "op": "put",
                "table": "documents",
                "rowId": "srv1",
                "plainHash": "plain:srv1",
                "fields": { "title": "t", "body": "seed" },
            }],
            "merge": [],
            "result": null,
            "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
        }))
        .unwrap();

        let pull = assemble_result_pull(&mut driver, value);
        assert_eq!(pull.members.len(), 1);
        assert_eq!(
            pull.projections.len(),
            1,
            "first pull discloses the member row"
        );
        driver.db().remote().page().write(&pull).unwrap();
        assert!(
            driver
                .db()
                .id()
                .local()
                .read("documents", "srv1")
                .unwrap()
                .is_some(),
            "the point member materializes on the first pull",
        );
    });
}

#[test]
fn a_member_reapplies_its_missing_projection_even_when_the_change_repeats_the_accepted_hash() {
    crate::task::block_on(async move {
        let store = documents_merge_store("remote-member-filtered-projection.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;

        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "id": "srv1" }),
            result_cache_key: String::new(),
            cursor: None,
        };
        let key = remote::driver::testkit::remote_subscription_key(&subscription).unwrap();
        let subscriber_id = driver.session.base.subscribe(
            remote::protocol::pull_function().unwrap().into_udf_path(),
            remote::pull::args(&driver.session.config.runtime, &subscription.pull_args).unwrap(),
        );
        driver.subscriptions.scope = keyed(vec![subscription]);
        activate(
            &mut driver.subscriptions.active,
            PullSubscription {
                last_result: Some(FunctionResult::Value(point_get_page("srv1", false))),
                last_failed_result: None,
                key,
                subscriber_id,
                cursor: None,
            },
        );

        let pull = assemble_result_pull(&mut driver, point_get_page("srv1", true));
        assert_eq!(pull.members.len(), 1, "the page discloses the point member");
        assert_eq!(
        pull.projections.len(),
        1,
        "a member edge keeps its projection even when the change repeats the accepted plain hash",
    );

        store.remote().page().write(&pull).unwrap();
        assert!(
            store
                .id()
                .local()
                .read("documents", "srv1")
                .unwrap()
                .is_some(),
            "the disclosed member materializes locally instead of wedging the page",
        );

        let steady = assemble_result_pull(&mut driver, point_get_page("srv1", true));
        assert_eq!(
            steady.projections.len(),
            0,
            "once the member is disclosed locally the unchanged projection stays filtered",
        );

        let local_id = store
            .id()
            .local()
            .read("documents", "srv1")
            .unwrap()
            .expect("the member keeps its local id mapping");
        store
            .doc()
            .commit(
                storage::WriteBatch {
                    deletes: vec![storage::DeleteIn {
                        table: "documents".to_owned(),
                        id: local_id.clone(),
                    }],
                    ..storage::WriteBatch::default()
                },
                &storage::CommitOptions::default(),
            )
            .unwrap();
        assert_eq!(
            driver.db().doc().read("documents", &local_id).unwrap(),
            None
        );
        assert_eq!(
            driver.db().id().local().read("documents", "srv1").unwrap(),
            Some(local_id),
            "an optimistic local deletion keeps the server id mapping until settlement",
        );

        let after_local_delete = assemble_result_pull(&mut driver, point_get_page("srv1", true));
        assert_eq!(
        after_local_delete.projections.len(),
        1,
        "a still-authoritative member must restore its missing projection so a co-delivered merge state can apply",
    );
    });
}

/// Rows adopted from a settlement and rows adopted from a page are ordered by the server
/// timestamp that produced them, so a page prepared from results older than a settlement cannot
/// regress the row — and displace the local edits standing on it — however late it is written.
#[test]
fn projections_carry_the_server_timestamp_that_produced_them() {
    crate::task::block_on(async move {
        let store = test_store("remote-projection-clocks.db");
        let mut driver = test_driver(
            Arc::clone(&store),
            TraceTransport {
                trace: Arc::new(Mutex::new(TransportTrace::default())),
            },
        );
        let queued = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
        let response = remote::push::PushResponse {
            mutation_id: "edit".to_owned(),
            verdict: remote::push::PushVerdict::Applied,
            reason: None,
            inserts: vec![],
            schedules: vec![],
            uploads: vec![],
            revisions: vec![],
            merge: vec![],
            authoritative: vec![remote::push::AuthoritativeChange::Put {
                table: "issues".to_owned(),
                row_id: "j575pnjjhzf95ze91djp5v26b188xreb".to_owned(),
                fields: serde_json::json!({ "title": "settled" }),
                plain_hash: "plain:settled".to_owned(),
            }],
        };
        let settled = remote::driver::verdict::authoritative_projections(
            &driver.db(),
            &queued,
            &queued,
            &response,
            1,
            Some(2.5),
        )
        .unwrap();
        assert_eq!(settled[0].logical_clock, Some(2.5));

        driver.session.results_ts = Some(1.5);
        let page = pull::PullPage::decode(
        Value::try_from(serde_json::json!({
            "members": [{ "table": "issues", "rowId": "j575pnjjhzf95ze91djp5v26b188xreb" }],
            "changes": [{ "plainHash": "plain:earlier", "op": "put", "table": "issues",
                          "rowId": "j575pnjjhzf95ze91djp5v26b188xreb", "fields": { "title": "earlier" } }],
            "merge": [],
        }))
        .unwrap(),
    )
    .unwrap();
        let pending = driver
            .subscriptions
            .prepare_write(
                &driver.session,
                page,
                Vec::new(),
                FunctionResult::Value(Value::Null),
                "issues:read:{}",
            )
            .unwrap();
        let RemoteWrite::Page(write, _) = &pending.write else {
            panic!("a page is prepared");
        };
        assert_eq!(write.projections[0].logical_clock, Some(1.5));

        let mut later = write.clone();
        later.projections = settled;
        later.cursor = Some("issues:2".to_owned());
        store.remote().page().write(&later).unwrap();
        let mut earlier = write.clone();
        earlier.cursor = Some("issues:3".to_owned());
        earlier.received_time = later.received_time + 1;
        store.remote().page().write(&earlier).unwrap();
        let rows = storage::testkit::parse_docs(
            &store
                .doc()
                .page()
                .read(&storage::ReadSpec {
                    table: "issues".to_owned(),
                    ..storage::ReadSpec::default()
                })
                .unwrap(),
        );
        assert_eq!(
            rows[0]["title"], "settled",
            "an older page does not regress a row a later settlement placed"
        );
    });
}
