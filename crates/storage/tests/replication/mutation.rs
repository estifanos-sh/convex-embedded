//! mutation — migrated from the former inline `src/tests.rs`, reaching private internals only
//! through `storage::testkit`. Run with `--features testkit`.

use crate::support;
use base64::Engine as _;
use storage::*;
use support::*;

#[test]
fn commit_metadata_rejects_partial_and_cross_source_variants() {
    assert!(CommitOptions::decode(
        Some("local"),
        Some("mutation-1".into()),
        Some("issues:send".into()),
        Some(storage::json::parse("{}").unwrap()),
        Some(storage::json::parse("null").unwrap()),
        Some("{}".into()),
        None,
        false,
        false,
    )
    .is_none());
    assert!(CommitOptions::decode(
        Some("local"),
        Some("mutation-1".into()),
        Some("issues:send".into()),
        None,
        Some(storage::json::parse("null").unwrap()),
        None,
        None,
        false,
        false,
    )
    .is_none());
    assert!(CommitOptions::decode(
        Some("remote"),
        Some("mutation-1".into()),
        None,
        None,
        None,
        None,
        None,
        false,
        true,
    )
    .is_none());
    assert!(CommitOptions::decode(
        Some("seed"),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        true,
    )
    .is_none());
}

#[test]
fn mutation_id_commit_requires_accepted_record() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_unbegun_mutation.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let err = store.doc().commit(
        doc_writes(vec![issue(&store, "missing", "missing", "open")]),
        &existing_options("mutation-missing", None),
    );

    assert!(matches!(err, Err(StorageError::Unsatisfiable(_))));
    assert!(store.doc().read("issues", "missing").unwrap().is_none());
}

#[test]
fn first_seen_mutation_id_commits_terminal_record() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_terminal_mutation_commit.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let result = store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "first-seen", "first", "open")]),
            &terminal_options(
                MutationCall {
                    args: storage::json::parse(r#"{"body":"first"}"#).unwrap(),
                    mutation_id: "mutation-first-seen".into(),
                    name: "issues:send".into(),
                },
                r#""first-seen""#,
                false,
                None,
            ),
        )
        .unwrap();

    let record = store
        .mutation()
        .cache()
        .read(&MutationCall {
            args: storage::json::parse(r#"{"body":"first"}"#).unwrap(),
            mutation_id: "mutation-first-seen".into(),
            name: "issues:send".into(),
        })
        .unwrap();
    assert_eq!(record.status, MutationStatus::Committed);
    assert_eq!(record.commit_seq, Some(result.commit_seq));
    assert_eq!(
        record.result,
        Some(storage::Value::String("first-seen".to_owned()))
    );
    assert!(store.doc().read("issues", "first-seen").unwrap().is_some());
}

#[test]
fn lookup_absent_mutation_id_commits_terminal_record() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_lookup_terminal_mutation_commit.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let call = MutationCall {
        args: storage::json::parse(r#"{"body":"first"}"#).unwrap(),
        mutation_id: "mutation-lookup-first-seen".into(),
        name: "issues:send".into(),
    };
    assert_eq!(
        store.mutation().cache().read(&call).unwrap().status,
        MutationStatus::Accepted
    );

    let result = store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "lookup-first-seen", "first", "open")]),
            &terminal_options(call.clone(), r#""lookup-first-seen""#, false, None),
        )
        .unwrap();

    let record = store.mutation().cache().read(&call).unwrap();
    assert_eq!(record.status, MutationStatus::Committed);
    assert_eq!(record.commit_seq, Some(result.commit_seq));
    assert_eq!(
        record.result,
        Some(storage::Value::String("lookup-first-seen".to_owned()))
    );
    assert!(store
        .doc()
        .read("issues", "lookup-first-seen")
        .unwrap()
        .is_some());
}

#[test]
fn lookup_absent_mutation_id_fails_terminal_record() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_lookup_terminal_mutation_fail.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let call = MutationCall {
        args: storage::json::parse(r#"{"body":"fail"}"#).unwrap(),
        mutation_id: "mutation-lookup-failed".into(),
        name: "issues:send".into(),
    };
    assert_eq!(
        store.mutation().cache().read(&call).unwrap().status,
        MutationStatus::Accepted
    );

    store
        .mutation()
        .fail(&call.mutation_id, "handler failed")
        .unwrap();

    let record = store.mutation().cache().read(&call).unwrap();
    assert_eq!(record.status, MutationStatus::Failed);
    assert_eq!(record.error.as_deref(), Some("handler failed"));
    assert_eq!(record.result, None);
    assert_eq!(record.commit_seq, None);

    let err = store.doc().commit(
        doc_writes(vec![issue(&store, "failed-lookup", "failed", "open")]),
        &terminal_options(call, "null", false, None),
    );

    assert!(matches!(err, Err(StorageError::Unsatisfiable(_))));
    assert!(store
        .doc()
        .read("issues", "failed-lookup")
        .unwrap()
        .is_none());
}

#[test]
fn commit_timestamp_resolves_flagged_results_and_push_after_images_only() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_commit_timestamp_push.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let mutation_id = "timestamp-push";
    let mut options = terminal_options(
        MutationCall {
            args: storage::json::parse("{}").unwrap(),
            mutation_id: mutation_id.into(),
            name: "issues:timestamp".into(),
        },
        r#"{"first":{"$commitTs":null},"second":{"$commitTs":null}}"#,
        true,
        Some((r#"{"mutationId":"timestamp-push","afterImages":[{"content":"value","table":"issues","rowId":"i1","value":{"stamp":{"$commitTs":null}}}],"merge":[],"logical":{"$commitTs":null}}"#.into(), 1)),
    );
    options.push.as_mut().expect("push").after_images_commit_ts = true;
    options.commit_ts = true;
    options.mutation_result_commit_ts = true;

    let committed = store.doc().commit(WriteBatch::default(), &options).unwrap();
    let timestamp = committed.commit_ts.expect("timestamp allocated");
    let record = store
        .mutation()
        .cache()
        .read(&MutationCall {
            args: storage::json::parse("{}").unwrap(),
            mutation_id: mutation_id.into(),
            name: "issues:timestamp".into(),
        })
        .unwrap();
    let result = storage::json::encode(record.result.as_ref().unwrap());
    let encoded = base64::engine::general_purpose::STANDARD.encode(timestamp.to_le_bytes());
    assert_eq!(result["first"]["$integer"], encoded);
    assert_eq!(result["second"]["$integer"], encoded);

    let queued = store.remote().envelope().list(1).unwrap().remove(0);
    let Some(storage::push::Image::Value {
        value: storage::Value::Object(fields),
        ..
    }) = queued.push.after_images.first()
    else {
        panic!("the push queues the stamped row's after-image");
    };
    assert_eq!(fields.get("stamp"), Some(&storage::Value::Int64(timestamp)));
}

/// A settlement for a row a later local commit already edited records the deployment's row as the
/// row's server base and leaves the local edit standing.
#[test]
fn a_settlement_under_a_later_local_edit_records_the_server_base() {
    const SERVER: &str = "j575pnjjhzf95ze91djp5v26b188xreb";
    const LOCAL: &str = "issues|11111111111111111111111111111111";
    let path = storage::testkit::Scratch::path("settlement-later-local-edit.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let mut committed = Vec::new();
    for (mutation, title) in [("first", "sent"), ("second", "edited")] {
        let call = MutationCall {
            args: storage::json::parse("{}").unwrap(),
            mutation_id: mutation.into(),
            name: "issues:write".into(),
        };
        store.mutation().cache().read(&call).unwrap();
        let commit = store
            .doc()
            .commit(
                doc_writes(vec![issue(&store, LOCAL, title, "open")]),
                &terminal_options(
                    call,
                    "null",
                    false,
                    Some((
                        format!(r#"{{"mutationId":"{mutation}","commitSeq":0,"merge":[]}}"#),
                        5,
                    )),
                ),
            )
            .unwrap();
        committed.push(commit.commit_seq);
    }
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "first".into(),
            expected_commit_seq: committed[0],
            now_ms: 7,
            outcome: RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                refused: Vec::new(),
                dropped: Vec::new(),
                schedules: Vec::new(),
                committed_at: None,
                projections: vec![AuthoritativeRow {
                    table: "issues".into(),
                    local_document_id: Some(LOCAL.into()),
                    server_document_id: SERVER.into(),
                    plain_hash: "plain:sent".into(),
                    projection_hash: "projection:sent".into(),
                    current_root_id: None,
                    current_node_id: None,
                    row: Some(storage::json::parse(&format!(
                        r#"{{"_id":"{SERVER}","_creationTime":1,"status":"open","title":"sent"}}"#
                    )).unwrap()),
                    logical_clock: Some(1.0),
                    received_time: 7,
                }],
                merge: Vec::new(),
            },
        })
        .unwrap();
    let head = store
        .remote()
        .projection()
        .read("issues", SERVER)
        .unwrap()
        .expect("the settled row has a server base");
    assert_eq!(head.server_base.as_deref(), Some("plain:sent"));
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    let rows = testkit::parse_docs(&page);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["title"], "edited");
}

/// Commits `title` over `row` as the queued push `mutation_id`, its after-image in the envelope.
fn queued_title(store: &EmbeddedStore, mutation_id: &str, row: &str, title: &str) -> i64 {
    queued_title_at(store, mutation_id, row, title, None)
}

/// `queued_title` whose envelope says when the device ran the write, when `mutation_time` does.
fn queued_title_at(
    store: &EmbeddedStore,
    mutation_id: &str,
    row: &str,
    title: &str,
    mutation_time: Option<u32>,
) -> i64 {
    let call = MutationCall {
        args: storage::json::parse("{}").unwrap(),
        mutation_id: mutation_id.into(),
        name: "issues:write".into(),
    };
    store.mutation().cache().read(&call).unwrap();
    let mut envelope = serde_json::json!({
        "mutationId": mutation_id,
        "commitSeq": 0,
        "merge": [],
        "afterImages": [
            {
                "content": "value", "table": "users", "rowId": row,
                "value": { "email": "not this row" }, "creationTime": 1,
            },
            {
                "content": "value", "table": "issues", "rowId": "another",
                "value": { "title": "not this row" }, "creationTime": 1,
            },
            {
                "content": "value", "table": "issues", "rowId": row,
                "value": { "title": title }, "creationTime": 1,
            },
        ],
    });
    if let Some(time) = mutation_time {
        envelope["mutationTime"] = time.into();
    }
    store
        .doc()
        .commit(
            doc_writes(vec![issue(store, row, title, "open")]),
            &terminal_options(call, "null", false, Some((envelope.to_string(), 5))),
        )
        .unwrap()
        .commit_seq
}

fn reject(
    store: &EmbeddedStore,
    mutation_id: &str,
    commit_seq: i64,
    retain: bool,
) -> Vec<RetainedRevision> {
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: mutation_id.into(),
            expected_commit_seq: commit_seq,
            now_ms: 7,
            outcome: RemoteSettlementOutcome::Rejected {
                rejection: Rejection::Rejected,
                schedules: Vec::new(),
                targets: vec![RemoteRowTarget {
                    table: "issues".into(),
                    local_document_id: "row".into(),
                    retain,
                }],
                projections: Vec::new(),
            },
        })
        .unwrap()
        .projection
        .reroots
}

#[test]
fn a_rejected_write_under_a_later_pending_write_keeps_its_own_version() {
    for retain in [true, false] {
        let store = EmbeddedStore::open(
            storage::testkit::Scratch::path("rs_rejected_under_later.db")
                .to_str()
                .unwrap(),
            "",
            "",
        )
        .unwrap();
        store.setup(&schema()).unwrap();
        let first = queued_title(&store, "first", "row", "refused");
        queued_title(&store, "second", "row", "pending");

        let reroots = reject(&store, "first", first, retain);

        assert_eq!(
            read_doc(&store, "issues", "row").unwrap()["title"],
            "pending",
            "the later write still stands on the row"
        );
        if !retain {
            assert_eq!(reroots, []);
            continue;
        }
        let [revision] = reroots.as_slice() else {
            panic!("one revision for the one refused row: {reroots:?}");
        };
        assert_eq!(
            (revision.table.as_str(), revision.local_document_id.as_str()),
            ("issues", "row")
        );
        let kept = store
            .rev_snapshot("issues", "row", &revision.archived_rev_id)
            .unwrap()
            .unwrap();
        assert_eq!(kept["fields"], serde_json::json!({ "title": "refused" }));
        assert_eq!(kept["deleted"], false);
        assert_eq!(
            store
                .rev_archived("issues", "row", &revision.archived_rev_id)
                .unwrap(),
            Some("main".to_owned())
        );
    }
}

/// `schema()` with the component's revisions table, as a runtime sets up a device store.
fn listed_schema() -> StoreSchema {
    let mut listed = schema();
    listed.tables.push(TableDef {
        search_indexes: Vec::new(),
        name: "__e_revisions".into(),
        placement: TablePlacement::Replicated,
        columns: vec![ColumnDef {
            name: "revId".into(),
            field: None,
        }],
        merge_fields: vec![],
        document: None,
        indexes: vec![IndexDef {
            name: "by_revid".into(),
            fields: vec!["revId".into()],
            columns: None,
        }],
    });
    listed
}

/// A page answering one hosted row as `table`, its document `row` under `server_id`.
fn answered(table: &str, server_id: &str, row: &serde_json::Value, at: i64) -> RemotePageWrite {
    RemotePageWrite {
        subscription: format!("{table}:list:{server_id}"),
        members: vec![RemoteMember {
            table: table.into(),
            server_document_id: server_id.into(),
        }],
        projections: vec![AuthoritativeRow {
            table: table.into(),
            local_document_id: None,
            server_document_id: server_id.into(),
            plain_hash: format!("plain:{at}"),
            projection_hash: format!("projection:{at}"),
            current_root_id: None,
            current_node_id: None,
            row: Some(storage::json::parse(&row.to_string()).unwrap()),
            logical_clock: Some(f64::from(u32::try_from(at).unwrap_or(0))),
            received_time: at,
        }],
        merge: Vec::new(),
        files: Vec::new(),
        received_time: at,
        result: None,
    }
}

/// Settles `row`'s write of `title` as refused; the id the device keeps its revision under.
fn refused(store: &EmbeddedStore, title: &str) -> String {
    let seq = queued_title(store, "first", "row", title);
    let settled = store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "first".into(),
            expected_commit_seq: seq,
            now_ms: 1,
            outcome: RemoteSettlementOutcome::Rejected {
                rejection: Rejection::Rejected,
                schedules: Vec::new(),
                targets: vec![RemoteRowTarget {
                    table: "issues".into(),
                    local_document_id: "row".into(),
                    retain: true,
                }],
                projections: Vec::new(),
            },
        })
        .unwrap();
    let [reroot] = settled.projection.reroots.as_slice() else {
        panic!("one archive for one refused row");
    };
    reroot.archived_rev_id.clone()
}

/// The id this replica holds the issue titled `title` under.
fn held_id(store: &EmbeddedStore, title: &str) -> String {
    let issues = parse_docs(
        &store
            .doc()
            .page()
            .read(&ReadSpec {
                table: "issues".into(),
                ..ReadSpec::default()
            })
            .unwrap(),
    );
    issues
        .iter()
        .find(|doc| doc["title"] == title)
        .and_then(|doc| doc["_id"].as_str())
        .expect("the hosted row is held")
        .to_owned()
}

/// Discloses `count` other revisions of `hosted_row`, each a row of its own.
fn disclose_others(store: &EmbeddedStore, hosted_row: &str, count: usize) {
    for other in 0..count {
        let server_id = format!("k57otherrevision{other:016}");
        let revision = serde_json::json!({
            "_id": server_id, "_creationTime": 1, "revId": format!("rev:other:{other}"),
            "groupId": "other", "table": "issues", "rowId": hosted_row, "origin": "rejected",
            "status": "retained", "deleted": false, "value": { "title": "other" },
            "fingerprint": "f", "createdAt": 6,
        });
        let at = 30 + i64::try_from(other).unwrap_or(0);
        store
            .remote()
            .page()
            .write(answered("__e_revisions", &server_id, &revision, at))
            .unwrap();
    }
}

/// A revision a page discloses lands on the replica's own copy of it, whichever arrived first,
/// and every later disclosure of it lands there too: one row per revision id, naming its row by
/// the id this replica gives that row, holding what the deployment last disclosed.
#[test]
fn a_disclosed_revision_is_one_row_with_the_replicas_own_copy() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let own = tc.draw(hegel::generators::booleans());
        let row_first = tc.draw(hegel::generators::booleans());
        let title = tc.draw(hegel::generators::text().alphabet("abcxyz 01").max_size(8));
        let others = tc.draw(hegel::generators::integers::<usize>().max_value(2));
        let statuses = tc.draw(
            hegel::generators::vecs(hegel::generators::sampled_from(vec!["retained", "active"]))
                .min_size(1)
                .max_size(3),
        );
        let store = EmbeddedStore::open(
            storage::testkit::Scratch::path("rs_disclosed_revision.db")
                .to_str()
                .unwrap(),
            "",
            "",
        )
        .unwrap();
        store.setup(&listed_schema()).unwrap();
        let hosted_row = "k17hostedrow0000000000000000000";
        let kept = own.then(|| refused(&store, &title));
        let rev_id = kept.as_deref().unwrap_or("rev:disclosed");
        let own_id = own.then(|| {
            let [listed] = listed(&store)
                .try_into()
                .expect("the device lists its refused write");
            listed["_id"].clone()
        });
        let issue = serde_json::json!({ "_id": hosted_row, "_creationTime": 1, "title": "hosted" });
        if row_first {
            store
                .remote()
                .page()
                .write(answered("issues", hosted_row, &issue, 2))
                .unwrap();
        }
        for (at, status) in (10..).zip(&statuses) {
            let revision = serde_json::json!({
                "_id": "k57hostedrevision000000000000000",
                "_creationTime": 1,
                "revId": rev_id,
                "groupId": "first",
                "table": "issues",
                "rowId": hosted_row,
                "origin": "rejected",
                "status": status,
                "deleted": false,
                "value": { "title": title },
                "fingerprint": "f",
                "createdAt": 5,
            });
            store
                .remote()
                .page()
                .write(answered(
                    "__e_revisions",
                    "k57hostedrevision000000000000000",
                    &revision,
                    at,
                ))
                .unwrap();
        }
        disclose_others(&store, hosted_row, others);
        if !row_first {
            store
                .remote()
                .page()
                .write(answered("issues", hosted_row, &issue, 20))
                .unwrap();
        }
        let local_row = held_id(&store, "hosted");
        let rows = listed(&store);
        assert_eq!(rows.len(), 1 + others, "one row per revision: {rows:?}");
        let revision = rows
            .iter()
            .find(|row| row["revId"] == rev_id)
            .expect("the disclosed revision is held");
        if let Some(own_id) = own_id {
            assert_eq!(
                revision["_id"], own_id,
                "a pulled copy lands on the device's own"
            );
        }
        assert_eq!(revision["rowId"], local_row.as_str());
        assert_eq!(revision["status"], *statuses.last().unwrap());
        assert_eq!(revision["value"], serde_json::json!({ "title": title }));
    })
    .settings(settings(50))
    .run();
}

/// The hosted copy of the revision `refused` lists, as a page read at `at` discloses it.
fn disclosed(store: &EmbeddedStore, rev_id: &str, title: &str, status: &str, at: i64) {
    let mut revision = serde_json::json!({
        "_id": "k57restoredrevision0000000000000", "_creationTime": 1, "revId": rev_id,
        "groupId": "first", "table": "issues", "rowId": "k17hostedrow0000000000000000000",
        "origin": "rejected", "status": status, "deleted": false, "value": { "title": title },
        "fingerprint": "f", "createdAt": 5,
    });
    if status == "active" {
        revision["parentRevId"] = "hosted".into();
    }
    store
        .remote()
        .page()
        .write(answered(
            "__e_revisions",
            "k57restoredrevision0000000000000",
            &revision,
            at,
        ))
        .unwrap();
}

/// Restores the one revision the device lists, as the queued push `restore`: its id, and the
/// sequence the push holds.
fn restore_queued(store: &EmbeddedStore, rev_id: &str) -> (String, i64) {
    let [mut restored] = listed(store)
        .try_into()
        .expect("the device lists its refused write");
    let fields = restored.as_object_mut().expect("a listed row");
    let id = fields
        .remove("_id")
        .and_then(|id| id.as_str().map(str::to_owned))
        .expect("a listed id");
    fields.remove("_creationTime");
    fields.insert("status".into(), "active".into());
    let call = MutationCall {
        args: storage::json::parse("{}").unwrap(),
        mutation_id: "restore".into(),
        name: "rev:restore".into(),
    };
    store.mutation().cache().read(&call).unwrap();
    let seq = store
        .doc()
        .commit(
            doc_writes(vec![DocWrite {
                table: "__e_revisions".into(),
                id: id.clone(),
                data: storage::testkit::data(&restored.to_string()),
                cols: vec![("revId".into(), ColValue::Text(rev_id.into()))],
                creation_time: store.clock().read().unwrap(),
            }]),
            &terminal_options(
                call,
                "null",
                false,
                Some((
                    r#"{"mutationId":"restore","commitSeq":0,"merge":[]}"#.into(),
                    5,
                )),
            ),
        )
        .unwrap()
        .commit_seq;
    (id, seq)
}

/// Settles the queued push `restore`: applied at `committed`, else refused.
fn settle_restore(store: &EmbeddedStore, seq: i64, committed: Option<i64>) {
    let outcome = match committed {
        Some(at) => RemoteSettlementOutcome::Applied {
            ids: Vec::new(),
            refused: Vec::new(),
            dropped: Vec::new(),
            schedules: Vec::new(),
            committed_at: Some(f64::from(u32::try_from(at).unwrap_or(0))),
            projections: Vec::new(),
            merge: Vec::new(),
        },
        None => RemoteSettlementOutcome::Rejected {
            rejection: Rejection::Rejected,
            schedules: Vec::new(),
            targets: Vec::new(),
            projections: Vec::new(),
        },
    };
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "restore".into(),
            expected_commit_seq: seq,
            now_ms: 9,
            outcome,
        })
        .unwrap();
}

/// A device's restore of a revision stands on its device while the push that wrote it is queued,
/// whatever pages disclose the revision meanwhile, as every other local write does. Once that push
/// settles, a page read before the deployment committed it never takes the restore back, the
/// deployment's copy read at or after the commit stands, and a refused restore leaves the copy the
/// deployment last disclosed.
#[test]
fn a_restored_revision_stands_on_its_device_until_its_push_settles() {
    const COMMITTED: i64 = 100;
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let applied = tc.draw(hegel::generators::booleans());
        let held_first = tc.draw(hegel::generators::booleans());
        let title = tc.draw(hegel::generators::text().alphabet("abcxyz 01").max_size(8));
        let count = || {
            hegel::generators::integers::<i64>()
                .min_value(0)
                .max_value(2)
        };
        let (stale_before, fresh_before) = (tc.draw(count()), tc.draw(count()));
        let (stale_after, fresh_after) = (tc.draw(count()), tc.draw(count()));
        let store = EmbeddedStore::open(
            storage::testkit::Scratch::path("rs_restored_revision.db")
                .to_str()
                .unwrap(),
            "",
            "",
        )
        .unwrap();
        store.setup(&listed_schema()).unwrap();
        let kept = refused(&store, &title);
        let rev_id = kept.as_str();
        if held_first {
            disclosed(&store, rev_id, &title, "retained", 10);
        }
        let (id, seq) = restore_queued(&store, rev_id);
        let status = |store: &EmbeddedStore| {
            read_doc(store, "__e_revisions", &id).expect("the revision is held")["status"].clone()
        };
        // A page read before the commit holds the revision as it was; one read at or after it
        // holds what the restore committed, unless the deployment refused it.
        let pages = |store: &EmbeddedStore, stale: i64, fresh: i64, from: i64| {
            for at in from..from + stale {
                disclosed(store, rev_id, &title, "retained", 20 + at);
                assert_eq!(
                    status(store),
                    "active",
                    "a stale page took the restore back"
                );
            }
            for at in from..from + fresh {
                let current = if applied { "active" } else { "retained" };
                disclosed(store, rev_id, &title, current, COMMITTED + at);
            }
        };
        pages(&store, stale_before, fresh_before, 0);
        assert_eq!(
            status(&store),
            "active",
            "the restore stands while it is queued"
        );
        settle_restore(&store, seq, applied.then_some(COMMITTED));
        // A refused restore leaves the copy the deployment last disclosed, and the device's own
        // where it disclosed none.
        let disclosed_any = held_first || stale_before + fresh_before > 0;
        let settled = if applied || !disclosed_any {
            "active"
        } else {
            "retained"
        };
        assert_eq!(status(&store), settled, "the settled restore");
        for at in 0..stale_after {
            disclosed(&store, rev_id, &title, "retained", 20 + stale_before + at);
            let expected = if applied { "active" } else { "retained" };
            assert_eq!(status(&store), expected, "a page read before the commit");
        }
        pages(&store, 0, fresh_after, fresh_before);
        let held = read_doc(&store, "__e_revisions", &id).expect("the revision is held");
        let last = stale_after + fresh_after > 0 || disclosed_any;
        let expected = if applied || !last {
            "active"
        } else {
            "retained"
        };
        assert_eq!(held["status"], expected);
        if applied && fresh_before + fresh_after > 0 {
            assert_eq!(
                held["parentRevId"], "hosted",
                "the deployment's copy stands"
            );
        }
        assert_eq!(listed(&store).len(), 1, "one row per revision");
    })
    .settings(settings(50))
    .run();
}

fn listed(store: &EmbeddedStore) -> Vec<serde_json::Value> {
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "__e_revisions".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    parse_docs(&page)
}

/// Every refusal a device settles lists the version it kept where `revisions(table)` reads it, in
/// the settlement's own transaction, journaled as the deployment's, as `rejected`, under the
/// revision id it was settled with or else the device's archive id, and whether or not a later
/// local write still stands on the row. A store no runtime set up
/// with the component's tables keeps its archive alone.
#[test]
fn a_refused_write_is_listed_among_its_rows_revisions_as_it_settles() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let rejection = [
            Rejection::Rejected,
            Rejection::Inadmissible(storage::Refusal::TargetNotLive),
            Rejection::Reclaimed,
        ][tc.draw(hegel::generators::integers::<usize>().max_value(2))];
        let title = tc.draw(hegel::generators::text().alphabet("abcxyz 01").max_size(8));
        let later = tc.draw(hegel::generators::booleans());
        let with_table = tc.draw(hegel::generators::booleans());
        let now = tc.draw(hegel::generators::integers::<u32>());
        let store = EmbeddedStore::open(
            storage::testkit::Scratch::path("rs_refused_listed.db")
                .to_str()
                .unwrap(),
            "",
            "",
        )
        .unwrap();
        store
            .setup(&if with_table {
                listed_schema()
            } else {
                schema()
            })
            .unwrap();
        let ran = tc
            .draw(hegel::generators::booleans())
            .then(|| tc.draw(hegel::generators::integers::<u32>()));
        let seq = queued_title_at(&store, "first", "row", &title, ran);
        if later {
            queued_title(&store, "second", "row", "later");
        }
        let journaled = || {
            store
                .entries()
                .unwrap()
                .iter()
                .filter(|(label, _, _)| label == "Commits")
                .count()
        };
        let before = journaled();
        let settled = store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                mutation_id: "first".into(),
                expected_commit_seq: seq,
                now_ms: i64::from(now),
                outcome: RemoteSettlementOutcome::Rejected {
                    rejection,
                    schedules: Vec::new(),
                    targets: vec![RemoteRowTarget {
                        table: "issues".into(),
                        local_document_id: "row".into(),
                        retain: true,
                    }],
                    projections: Vec::new(),
                },
            })
            .unwrap();
        let [reroot] = settled.projection.reroots.as_slice() else {
            panic!("one archive for one refused row");
        };
        assert_eq!(journaled() - before, settled.projection.committed.len());
        if !with_table {
            return;
        }
        assert!(settled.projection.committed.iter().any(|commit| commit
            .changed_tables
            .iter()
            .any(|table| table == "__e_revisions")));
        let rev_id = reroot.archived_rev_id.clone();
        let created = f64::from(ran.unwrap_or(now));
        assert_listed(&store, &rev_id, &title, created);
    })
    .settings(settings(50))
    .run();
}

/// The one revision `store` lists: the refused write of `title`, as it settled.
fn assert_listed(store: &EmbeddedStore, rev_id: &str, title: &str, created: f64) {
    let [revision] = listed(store)
        .try_into()
        .unwrap_or_else(|rows: Vec<_>| panic!("one listed revision for one refused row: {rows:?}"));
    assert_eq!(revision["revId"], rev_id);
    assert_eq!(revision["groupId"], "first");
    assert_eq!(revision["table"], "issues");
    assert_eq!(revision["rowId"], "row");
    assert_eq!(revision["origin"], "rejected");
    assert_eq!(revision["status"], "retained");
    assert_eq!(revision["deleted"], false);
    assert_eq!(revision["value"], serde_json::json!({ "title": title }));
    assert_eq!(revision["createdAt"], created);
}

/// Commits `title` over `LOCAL` as the queued push `mutation_id`; its commit sequence.
fn queued_issue(store: &EmbeddedStore, local: &str, mutation_id: &str, title: &str) -> i64 {
    let call = MutationCall {
        args: storage::json::parse("{}").unwrap(),
        mutation_id: mutation_id.into(),
        name: "issues:write".into(),
    };
    store.mutation().cache().read(&call).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![issue(store, local, title, "open")]),
            &terminal_options(
                call,
                "null",
                false,
                Some((
                    format!(r#"{{"mutationId":"{mutation_id}","commitSeq":0,"merge":[]}}"#),
                    5,
                )),
            ),
        )
        .unwrap()
        .commit_seq
}

/// The deployment's row for `server` titled `title` as of `clock`, bound to `local`.
fn deployed(local: &str, server: &str, title: &str, clock: f64) -> AuthoritativeRow {
    AuthoritativeRow {
        table: "issues".into(),
        local_document_id: Some(local.into()),
        server_document_id: server.into(),
        plain_hash: format!("plain:{title}"),
        projection_hash: format!("projection:{title}"),
        current_root_id: None,
        current_node_id: None,
        row: Some(
            storage::json::parse(&format!(
                r#"{{"_id":"{server}","_creationTime":1,"status":"open","title":"{title}"}}"#
            ))
            .unwrap(),
        ),
        logical_clock: Some(clock),
        received_time: 7,
    }
}

fn settle_applied(store: &EmbeddedStore, mutation_id: &str, seq: i64, row: AuthoritativeRow) {
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: mutation_id.into(),
            expected_commit_seq: seq,
            now_ms: 7,
            outcome: RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                refused: Vec::new(),
                dropped: Vec::new(),
                schedules: Vec::new(),
                committed_at: row.logical_clock,
                projections: vec![row],
                merge: Vec::new(),
            },
        })
        .unwrap();
}

/// A queued write is an optimistic update: a page that reaches the device while it is queued moves
/// only the row's base, and the write stands until its own settlement, which leaves the row as the
/// deployment last answered it — the settlement's row, or a newer page's — and never as the
/// device's optimistic write.
#[test]
fn a_queued_write_stands_over_a_page_until_its_settlement_replaces_it() {
    const SERVER: &str = "j575pnjjhzf95ze91djp5v26b188xreb";
    const LOCAL: &str = "issues|11111111111111111111111111111111";
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let paged = tc.draw(hegel::generators::booleans());
        let newer = tc.draw(hegel::generators::booleans());
        let unchanged = tc.draw(hegel::generators::booleans());
        let store = EmbeddedStore::open(
            storage::testkit::Scratch::path("rs_queued_write_over_page.db")
                .to_str()
                .unwrap(),
            "",
            "",
        )
        .unwrap();
        store.setup(&schema()).unwrap();
        let first = queued_issue(&store, LOCAL, "first", "sent");
        settle_applied(&store, "first", first, deployed(LOCAL, SERVER, "sent", 1.0));
        let second = queued_issue(&store, LOCAL, "second", "mine");
        let title =
            |store: &EmbeddedStore| read_doc(store, "issues", LOCAL).unwrap()["title"].clone();
        if paged {
            let theirs = serde_json::json!({
                "_id": SERVER, "_creationTime": 1, "status": "open", "title": "theirs",
            });
            let mut page = answered("issues", SERVER, &theirs, 5);
            page.projections[0].plain_hash = "plain:theirs".into();
            page.projections[0].projection_hash = "projection:theirs".into();
            store.remote().page().write(page).unwrap();
            assert_eq!(
                title(&store),
                "mine",
                "the queued write stands over the page"
            );
        }
        // The deployment's run either wrote the row or left it as it held it.
        let answered_title = if unchanged { "sent" } else { "settled" };
        let clock = if newer { 9.0 } else { 3.0 };
        settle_applied(
            &store,
            "second",
            second,
            deployed(LOCAL, SERVER, answered_title, clock),
        );
        let expected = if paged && !newer {
            "theirs"
        } else {
            answered_title
        };
        assert_eq!(
            title(&store),
            expected,
            "the row as the deployment last answered it"
        );
    })
    .settings(settings(30))
    .run();
}
