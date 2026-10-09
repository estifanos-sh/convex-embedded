//! Durable remote subscription membership and atomic snapshot reconciliation.

use crate::support;
use storage::FieldAt;
use storage::*;
use support::*;

const SERVER_ID: &str = "j575pnjjhzf95ze91djp5v26b188xreb";
fn projection(server_id: &str, title: &str, clock: f64, received_time: i64) -> AuthoritativeRow {
    AuthoritativeRow {
        table: "issues".into(),
        local_document_id: None,
        server_document_id: server_id.into(),
        plain_hash: format!("plain:{server_id}:{clock}"),
        projection_hash: format!("projection:{server_id}:{clock}"),
        current_root_id: None,
        current_node_id: None,
        row: Some(
            storage::json::parse(&format!(
                r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"{title}"}}"#
            ))
            .unwrap(),
        ),
        logical_clock: Some(clock),
        received_time,
    }
}

fn snapshot(
    subscription: &str,
    members: Vec<RemoteMember>,
    projections: Vec<AuthoritativeRow>,
    received_time: i64,
) -> RemotePageWrite {
    RemotePageWrite {
        subscription: subscription.into(),
        members,
        projections,
        merge: Vec::new(),
        files: Vec::new(),
        received_time,
        result: None,
    }
}

fn member(server_id: &str) -> RemoteMember {
    RemoteMember {
        table: "issues".into(),
        server_document_id: server_id.into(),
    }
}

fn rows(store: &EmbeddedStore) -> Vec<serde_json::Value> {
    parse_docs(
        &store
            .doc()
            .page()
            .read(&ReadSpec {
                table: "issues".into(),
                ..ReadSpec::default()
            })
            .unwrap(),
    )
}

fn reopen(path: &std::path::Path) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
}

/// Applies the first page under its receipt, then records the second page's attempt and fails
/// its write: the attempt stays unresolved.
fn fail_second_page(
    store: &EmbeddedStore,
    first: &RemotePageWrite,
    first_id: &str,
    second_id: &str,
) -> RemotePageAttempt {
    store
        .remote()
        .page()
        .attempt()
        .write("issues:list", first_id)
        .unwrap();
    store
        .remote()
        .page()
        .receipt()
        .write(
            first.clone(),
            &RemotePageReceipt {
                page_id: first_id.to_owned(),
            },
        )
        .unwrap();
    let attempt = store
        .remote()
        .page()
        .attempt()
        .write("issues:list", second_id)
        .unwrap();
    assert_eq!(attempt.previous_page_id.as_deref(), Some(first_id));
    assert_eq!(
        store.remote().page().attempt().unresolved().read().unwrap(),
        Some(attempt)
    );
    let invalid = snapshot("issues:list", vec![member("other")], vec![], 2);
    assert!(store
        .remote()
        .page()
        .receipt()
        .write(
            invalid,
            &RemotePageReceipt {
                page_id: second_id.to_owned()
            }
        )
        .is_err());
    // The instance that made the attempt resolves it from its own receipt: not applied.
    assert_eq!(
        store
            .remote()
            .page()
            .attempt()
            .resolve("issues:list")
            .unwrap(),
        Some(RemotePageAttemptResolution::NotApplied)
    );
    store
        .remote()
        .page()
        .attempt()
        .read("issues:list")
        .unwrap()
        .unwrap()
}

/// After reopen the failed attempt is still recorded, the first page is still the baseline, and
/// the attempt resolves as not applied; a replacement attempt then names the first page.
fn resolve_failed_page(
    reopened: &EmbeddedStore,
    first: &RemotePageWrite,
    first_id: &str,
    second_id: &str,
    attempt: RemotePageAttempt,
) {
    assert_eq!(
        reopened
            .remote()
            .page()
            .attempt()
            .read("issues:list")
            .unwrap(),
        Some(attempt)
    );
    assert!(reopened
        .remote()
        .page()
        .attempt()
        .unresolved()
        .read()
        .unwrap()
        .is_some());
    assert_eq!(
        reopened
            .remote()
            .page()
            .receipt()
            .read("issues:list")
            .unwrap(),
        Some(RemotePageReceipt {
            page_id: first_id.to_owned()
        })
    );
    assert_eq!(rows(reopened)[0]["title"], "first");
    assert_eq!(
        reopened
            .remote()
            .page()
            .attempt()
            .resolve("issues:list")
            .unwrap(),
        Some(RemotePageAttemptResolution::NotApplied)
    );
    assert!(reopened
        .remote()
        .page()
        .receipt()
        .write(
            first.clone(),
            &RemotePageReceipt {
                page_id: second_id.to_owned()
            }
        )
        .is_err());
    assert_eq!(
        reopened
            .remote()
            .page()
            .attempt()
            .resolve("issues:list")
            .unwrap(),
        Some(RemotePageAttemptResolution::NotApplied),
        "resolving again answers the same"
    );
    let replacement = reopened
        .remote()
        .page()
        .attempt()
        .write("issues:list", &"c".repeat(64))
        .unwrap();
    assert_eq!(replacement.previous_page_id.as_deref(), Some(first_id));
}

/// The abandoned replacement resolves as not applied; a recovered page then applies.
fn recover_page(path: &std::path::Path) {
    let reopened = reopen(path);
    assert_eq!(
        reopened
            .remote()
            .page()
            .attempt()
            .resolve("issues:list")
            .unwrap(),
        Some(RemotePageAttemptResolution::NotApplied)
    );
    let recovered = snapshot(
        "issues:list",
        vec![member(SERVER_ID)],
        vec![projection(SERVER_ID, "recovered", 3.0, 3)],
        3,
    );
    let recovered_receipt = RemotePageReceipt {
        page_id: "d".repeat(64),
    };
    reopened
        .remote()
        .page()
        .attempt()
        .write("issues:list", &recovered_receipt.page_id)
        .unwrap();
    reopened
        .remote()
        .page()
        .receipt()
        .write(recovered, &recovered_receipt)
        .unwrap();
    drop(reopened);
    let completed = reopen(path);
    assert_eq!(
        completed
            .remote()
            .page()
            .attempt()
            .resolve("issues:list")
            .unwrap(),
        Some(RemotePageAttemptResolution::Applied)
    );
    assert_eq!(rows(&completed)[0]["title"], "recovered");
}

#[test]
fn a_failed_second_page_keeps_its_prior_receipt_as_the_expected_baseline() {
    let path = storage::testkit::Scratch::path("remote-page-attempt-baseline.db");
    let first = snapshot(
        "issues:list",
        vec![member(SERVER_ID)],
        vec![projection(SERVER_ID, "first", 1.0, 1)],
        1,
    );
    let first_id = "a".repeat(64);
    let second_id = "b".repeat(64);
    let attempt = fail_second_page(&reopen(&path), &first, &first_id, &second_id);
    resolve_failed_page(&reopen(&path), &first, &first_id, &second_id, attempt);
    recover_page(&path);
}

#[test]
fn page_receipt_distinguishes_payloads_at_the_same_cursor_after_reopen() {
    let path = storage::testkit::Scratch::path("remote-page-receipt.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let mut page = snapshot(
        "issues:list",
        vec![member(SERVER_ID)],
        vec![projection(SERVER_ID, "first", 1.0, 1)],
        1,
    );
    let first = RemotePageReceipt {
        page_id: "1".repeat(64),
    };
    store
        .remote()
        .page()
        .attempt()
        .write("issues:list", &first.page_id)
        .unwrap();
    store
        .remote()
        .page()
        .receipt()
        .write(page.clone(), &first)
        .unwrap();
    assert_eq!(
        store.remote().page().attempt().unresolved().read().unwrap(),
        None
    );
    page.projections = vec![projection(SERVER_ID, "second", 2.0, 2)];
    page.received_time = 2;
    let second = RemotePageReceipt {
        page_id: "2".repeat(64),
    };
    store
        .remote()
        .page()
        .attempt()
        .write("issues:list", &second.page_id)
        .unwrap();
    store
        .remote()
        .page()
        .receipt()
        .write(page, &second)
        .unwrap();
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema()).unwrap();
    assert_eq!(
        reopened
            .remote()
            .page()
            .receipt()
            .read("issues:list")
            .unwrap(),
        Some(second.clone())
    );
    assert_eq!(rows(&reopened)[0]["title"], "second");
    let attempt = reopened
        .remote()
        .page()
        .attempt()
        .read("issues:list")
        .unwrap()
        .unwrap();
    assert_eq!(attempt.subscription, "issues:list");
    assert_eq!(attempt.page_id, second.page_id);
    assert_eq!(attempt.previous_page_id, Some(first.page_id));
    assert_eq!(
        reopened
            .remote()
            .page()
            .attempt()
            .unresolved()
            .read()
            .unwrap(),
        None
    );
    assert_eq!(
        reopened
            .remote()
            .page()
            .attempt()
            .resolve("issues:list")
            .unwrap(),
        Some(RemotePageAttemptResolution::Applied)
    );
}

#[test]
fn page_receipt_is_absent_when_page_effects_roll_back() {
    let path = storage::testkit::Scratch::path("remote-page-receipt-rollback.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let page = snapshot("issues:list", vec![member(SERVER_ID)], vec![], 1);
    let receipt = RemotePageReceipt {
        page_id: "3".repeat(64),
    };
    store
        .remote()
        .page()
        .attempt()
        .write("issues:list", &receipt.page_id)
        .unwrap();
    assert!(store
        .remote()
        .page()
        .receipt()
        .write(page, &receipt)
        .is_err());
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema()).unwrap();
    assert_eq!(
        reopened
            .remote()
            .page()
            .receipt()
            .read("issues:list")
            .unwrap(),
        None
    );
    let attempt = reopened
        .remote()
        .page()
        .attempt()
        .unresolved()
        .read()
        .unwrap()
        .unwrap();
    assert_eq!(attempt.subscription, "issues:list");
    assert_eq!(attempt.page_id, receipt.page_id);
    assert_eq!(attempt.previous_page_id, None);
    assert_eq!(rows(&reopened), Vec::<serde_json::Value>::new());
    assert_eq!(
        reopened
            .remote()
            .page()
            .attempt()
            .resolve("issues:list")
            .unwrap(),
        Some(RemotePageAttemptResolution::NotApplied)
    );
}

#[test]
fn page_receipt_and_projection_survive_reopen_together() {
    let path = storage::testkit::Scratch::path("remote-page-receipt-reopen.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let page = snapshot(
        "issues:list",
        vec![member(SERVER_ID)],
        vec![projection(SERVER_ID, "committed", 1.0, 1)],
        1,
    );
    let receipt = RemotePageReceipt {
        page_id: "4".repeat(64),
    };
    store
        .remote()
        .page()
        .attempt()
        .write("issues:list", &receipt.page_id)
        .unwrap();
    store
        .remote()
        .page()
        .receipt()
        .write(page, &receipt)
        .unwrap();
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema()).unwrap();
    assert_eq!(
        reopened
            .remote()
            .page()
            .receipt()
            .read("issues:list")
            .unwrap(),
        Some(receipt)
    );
    assert_eq!(rows(&reopened)[0]["title"], "committed");
}

#[test]
fn an_untracked_page_clears_the_previous_receipt() {
    let path = storage::testkit::Scratch::path("remote-page-receipt-untracked.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let page = snapshot(
        "issues:list",
        vec![member(SERVER_ID)],
        vec![projection(SERVER_ID, "first", 1.0, 1)],
        1,
    );
    let receipt = RemotePageReceipt {
        page_id: "5".repeat(64),
    };
    store
        .remote()
        .page()
        .attempt()
        .write("issues:list", &receipt.page_id)
        .unwrap();
    store
        .remote()
        .page()
        .receipt()
        .write(page.clone(), &receipt)
        .unwrap();
    store.remote().page().write(page).unwrap();
    assert_eq!(
        store.remote().page().receipt().read("issues:list").unwrap(),
        None
    );
    assert_eq!(
        store.remote().page().attempt().read("issues:list").unwrap(),
        None
    );
}

fn text_history(text: &str) -> Vec<RemoteMergeEffect> {
    let source = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_merge_source.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    source.setup(&merge_schema()).unwrap();
    source
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".into(),
                    id: "source".into(),
                    data: storage::testkit::data(r#"{"title":"source"}"#),
                    cols: vec![("status".into(), ColValue::Text("open".into()))],
                    creation_time: source.clock().read().unwrap(),
                }],
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".into(),
                        document_id: "source".into(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: support::insert_text("start", text),
                }],
                fresh_ids: vec![RowKey {
                    table: "issues".into(),
                    document_id: "source".into(),
                }],
                ..WriteBatch::default()
            },
            &inserting("m-source"),
        )
        .unwrap();
    let materialized = storage::testkit::export(&source, "issues", "source", &[])
        .unwrap()
        .into_iter()
        .find(|value| value.field == "body")
        .expect("the source row holds the body field");
    support::logged(&materialized.bytes, [0x1c; 32])
}

fn merge_pull(server_id: &str, history: &[RemoteMergeEffect], clock: f64) -> RemotePageWrite {
    RemotePageWrite {
        subscription: "issues:merge:{}".into(),
        members: vec![member(server_id)],
        projections: vec![AuthoritativeRow {
            table: "issues".into(),
            local_document_id: None,
            server_document_id: server_id.into(),
            plain_hash: format!("plain:{server_id}"),
            projection_hash: format!("projection:{server_id}"),
            current_root_id: None,
            current_node_id: None,
            row: Some(storage::json::parse(&format!(
                r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"remote","body":""}}"#
            )).unwrap()),
            logical_clock: Some(clock),
            received_time: 10,
        }],
        merge: vec![RemoteMergeChange {
            table: "issues".into(),
            document_id: server_id.into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
            lineage: [0x1c; 32],
            checkpoint: None,
            effects: history.to_vec(),
            accepted_cursor: None,
            lazy: false,
        }],
        files: Vec::new(),
        received_time: 10,
        result: None,
    }
}

fn text_increment(history: &[RemoteMergeEffect]) -> RemoteMergeEffect {
    let source = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_merge_increment_source.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    source.setup(&merge_schema()).unwrap();
    source
        .remote()
        .page()
        .write(merge_pull(SERVER_ID, history, 1.0))
        .unwrap();
    let source_id = rows(&source)[0]["_id"].as_str().unwrap().to_owned();
    let committed = source
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".into(),
                        document_id: source_id.clone(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: support::splice(
                        &source,
                        &storage::FieldAt::new("issues", &source_id, "body"),
                        6,
                        0,
                        "A",
                    ),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    let effect = &committed.merge_ops[0];
    RemoteMergeEffect {
        learned: None,
        effect_id: effect.effect_id.clone(),
        cursor: "cursor:incremental".to_owned(),
        payload: effect.payload.clone(),
        hash: effect.hash.clone(),
    }
}

fn text_increment_pair(history: &[RemoteMergeEffect]) -> [RemoteMergeEffect; 2] {
    let source = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_merge_increment_pair_source.db")
            .to_str()
            .unwrap(),
        "",
        "increment-pair",
    )
    .unwrap();
    source.setup(&merge_schema()).unwrap();
    source
        .remote()
        .page()
        .write(merge_pull(SERVER_ID, history, 1.0))
        .unwrap();
    let source_id = rows(&source)[0]["_id"].as_str().unwrap().to_owned();
    let commit = |index: i64, insert: String| {
        source
            .doc()
            .commit(
                WriteBatch {
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "issues".into(),
                            document_id: source_id.clone(),
                        },
                        field: "body".into(),
                        seed: None,
                        operation: support::splice(
                            &source,
                            &storage::FieldAt::new("issues", &source_id, "body"),
                            index,
                            0,
                            &insert,
                        ),
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .unwrap()
            .merge_ops
            .into_iter()
            .next()
            .unwrap()
    };
    let effects = [commit(6, "A".into()), commit(0, "B".into())];
    effects.map(|effect| RemoteMergeEffect {
        learned: None,
        effect_id: effect.effect_id,
        cursor: String::new(),
        payload: effect.payload,
        hash: effect.hash,
    })
}

#[test]
fn one_remote_page_assigns_each_imported_group_a_distinct_version() {
    let history = text_history("remote");
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_merge_import_versions.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    store
        .remote()
        .page()
        .write(merge_pull(SERVER_ID, &history, 1.0))
        .unwrap();

    let [mut first, mut second] = text_increment_pair(&history);
    assert_ne!(first.effect_id, second.effect_id);
    first.cursor = "cursor:incremental:1".to_owned();
    second.cursor = "cursor:incremental:2".to_owned();
    let mut page = merge_pull(SERVER_ID, &history, 1.0);
    page.merge[0].effects = vec![first, second];
    page.merge[0].accepted_cursor = Some("cursor:incremental:2".to_owned());
    store.remote().page().write(page).unwrap();

    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    let manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .unwrap()
        .unwrap();
    // The field's baseline, then a version for each pulled group: the history's and the two after.
    assert_eq!(manifest.version, i64::try_from(history.len()).unwrap() + 3);
}

/// The effects one hosted commit applied to a field share its commit timestamp as their cursor
/// and travel together; a page carrying that run is ordered, not a protocol violation.
#[test]
fn effects_one_commit_applied_share_a_cursor_and_hydrate_in_page_order() {
    let history = text_history("remote");
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_merge_shared_cursor.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    store
        .remote()
        .page()
        .write(merge_pull(SERVER_ID, &history, 1.0))
        .unwrap();

    let [mut first, mut second] = text_increment_pair(&history);
    first.cursor = "cursor:commit".to_owned();
    second.cursor = "cursor:commit".to_owned();
    let mut page = merge_pull(SERVER_ID, &history, 1.0);
    page.merge[0].effects = vec![first, second];
    page.merge[0].accepted_cursor = Some("cursor:commit".to_owned());
    store.remote().page().write(page).unwrap();

    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    let manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .unwrap()
        .unwrap();
    assert_eq!(manifest.accepted_cursor.as_deref(), Some("cursor:commit"));
    assert_eq!(rows(&store)[0]["body"], "BremoteA");
}

/// The release that stopped declaring `issues.body` as a collaborative field.
fn dropped_merge_schema() -> StoreSchema {
    StoreSchema {
        hash: "1".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "status".into(),
                field: None,
            }],
            merge_fields: vec![],
            document: None,
            indexes: vec![IndexDef {
                name: "by_status".into(),
                fields: vec!["status".into()],
                columns: None,
            }],
        }],
    }
}

/// The deployment computes a page's merge disclosure from its own schema, and nothing between the
/// wire and here narrows it to the fields this device declares, so a device whose bundle dropped a
/// field — or has not yet added one the deployment gained — receives it on every page for that
/// table. Refusing the page would take every other row's projection, membership, and cursor with
/// it, and `record_pull_failure` would then hold the subscription until the manifest moved.
#[test]
fn a_pull_of_a_merge_field_the_schema_no_longer_declares_leaves_the_rest_of_the_page_standing() {
    let history = text_history("remote");
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_merge_dropped_field.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&dropped_merge_schema()).unwrap();

    store
        .remote()
        .page()
        .write(merge_pull(SERVER_ID, &history, 1.0))
        .unwrap();

    let rows = rows(&store);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["title"], "remote");
    let local_id = rows[0]["_id"].as_str().unwrap();
    assert!(store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", local_id, "body"))
        .unwrap()
        .is_none());
}

#[test]
fn merge_pull_does_not_resurrect_or_wedge_a_pending_local_delete() {
    let history = text_history("remote");
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_merge_pending_delete.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    store
        .remote()
        .page()
        .write(merge_pull(SERVER_ID, &history, 1.0))
        .unwrap();
    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();

    store
        .doc()
        .commit(
            WriteBatch {
                deletes: vec![DeleteIn {
                    table: "issues".into(),
                    id: local_id.clone(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    assert_eq!(rows(&store), Vec::<serde_json::Value>::new());
    assert_eq!(
        store.id().local().read("issues", SERVER_ID).unwrap(),
        Some(local_id.clone()),
        "the optimistic delete keeps its remote id mapping until settlement",
    );

    let repeated = merge_pull(SERVER_ID, &history, 2.0);
    store.remote().page().write(repeated).unwrap();

    assert!(
        rows(&store).is_empty(),
        "the repeated authoritative projection must not resurrect the optimistic delete",
    );
    assert!(store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .unwrap()
        .is_some());
}

/// A read of `local_id`'s body, alone or in a page, is refused `EMBEDDED_FIELD_PENDING`: the
/// field is held as a manifest, and there is no value to answer.
fn assert_field_pending(store: &EmbeddedStore, local_id: &str) {
    let refused = store
        .doc()
        .read_fields("issues", local_id, None)
        .expect_err("a field held as a manifest has no value to read");
    assert_eq!(refused.code(), "EMBEDDED_FIELD_PENDING", "{refused}");
    let refused = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            ..ReadSpec::default()
        })
        .expect_err("a page reading a field held as a manifest");
    assert_eq!(refused.code(), "EMBEDDED_FIELD_PENDING", "{refused}");
}

/// A list subscription that does not disclose a field lands its manifest alone, and the field's
/// state is not on this replica: a read or a write of it is refused `EMBEDDED_FIELD_PENDING`,
/// never answered with the empty field, until the subscription that discloses it brings its
/// effects.
#[test]
fn a_lazy_manifest_refuses_reads_and_writes_until_a_disclosing_page_brings_its_effects() {
    let history = text_history("remote");
    let update = text_increment(&history);

    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_merge_lazy.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    let mut lazy = merge_pull(SERVER_ID, &history, 1.0);
    lazy.subscription = "issues:list:{}".into();
    lazy.merge = vec![RemoteMergeChange {
        table: "issues".into(),
        document_id: SERVER_ID.into(),
        field: "body".into(),
        kind: MergeFieldKind::Text,
        lineage: [0x1c; 32],
        checkpoint: None,
        effects: Vec::new(),
        accepted_cursor: None,
        lazy: true,
    }];
    store.remote().page().write(lazy.clone()).unwrap();
    let local_id = store
        .id()
        .local()
        .read("issues", SERVER_ID)
        .unwrap()
        .expect("the pulled row is held");
    assert_field_pending(&store, &local_id);
    let manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .unwrap()
        .expect("the lazy manifest is held");
    assert!(manifest.accepted_cursor.is_none() && manifest.checkpoint.is_none());
    assert!(
        !manifest.held,
        "a lazy manifest holds none of the field's history"
    );
    let Err(refused) = store.merge().author().execute(
        MergeFieldAuthorRequest {
            table: "issues".to_owned(),
            row_id: local_id.clone(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Text,
        },
        MergeAuthorPlan::from_json(
            &serde_json::json!({"commands": [{"type": "textInsert", "slot": 0,
                    "target": {"type": "root"}, "anchor": {"type": "end"}, "text": "x"}],
                    "result": {"type": "null"}})
            .to_string(),
        )
        .expect("plan"),
    ) else {
        panic!("a field whose history is not held cannot be authored into");
    };
    assert_eq!(refused.code(), "EMBEDDED_FIELD_PENDING", "{refused}");

    let mut disclosed = merge_pull(SERVER_ID, &history, 2.0);
    disclosed.received_time = 20;
    disclosed.merge = vec![RemoteMergeChange {
        table: "issues".into(),
        document_id: SERVER_ID.into(),
        field: "body".into(),
        kind: MergeFieldKind::Text,
        lineage: [0x1c; 32],
        checkpoint: None,
        effects: history.iter().cloned().chain([update]).collect(),
        accepted_cursor: Some("cursor:incremental".to_owned()),
        lazy: false,
    }];
    store.remote().page().write(disclosed).unwrap();
    assert_eq!(rows(&store)[0]["body"], "remoteA");
    assert!(
        store
            .merge()
            .manifest()
            .read(&FieldAt::new("issues", &local_id, "body"))
            .unwrap()
            .expect("the disclosed manifest")
            .held,
        "the disclosing page hands the field's history to this replica"
    );

    let mut again = lazy;
    again.received_time = 30;
    store.remote().page().write(again).unwrap();
    assert_eq!(rows(&store)[0]["body"], "remoteA");
}

/// A pulled checkpoint is the deployment's state image, never the history behind it: a page whose
/// checkpoint carries a field's frames is refused whole, and the store holds nothing it carried.
#[test]
fn a_pulled_checkpoint_of_frames_is_refused_and_lands_nothing() {
    use sha2::Digest as _;
    let history = text_history("remote");
    let bytes = merge::checkpoint::Checkpoint::new(
        history
            .iter()
            .map(|effect| effect.payload.as_slice())
            .collect(),
    )
    .encode();
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_merge_frames_checkpoint.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    let mut page = merge_pull(SERVER_ID, &[], 1.0);
    page.merge[0].checkpoint = Some(RemoteMergeCheckpoint {
        hash: merge::bytes::hex(&sha2::Sha256::digest(&bytes)),
        bytes,
        through_cursor: None,
    });
    let refused = store
        .remote()
        .page()
        .write(page)
        .expect_err("a checkpoint of frames is no state image");
    assert!(refused.to_string().contains("malformed"), "{refused}");
    assert_eq!(rows(&store), Vec::<serde_json::Value>::new());
}

#[test]
fn first_remote_merge_cursor_is_written_with_its_manifest() {
    let history = text_history("remote");
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_merge_initial_cursor.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    let mut pull = merge_pull(SERVER_ID, &history, 1.0);
    pull.merge[0].accepted_cursor = Some("cursor:accepted".into());
    store.remote().page().write(pull).unwrap();

    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    let manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .unwrap()
        .unwrap();
    // The field's baseline, then a version for each group the history carries.
    assert_eq!(manifest.version, i64::try_from(history.len()).unwrap() + 1);
    assert_eq!(manifest.accepted_cursor.as_deref(), Some("cursor:accepted"));
}

#[test]
fn a_failed_page_preserves_the_merge_frontier_for_a_fresh_pull() {
    let history = text_history("remote");
    let path = storage::testkit::Scratch::path("remote-page-attempt-merge-frontier.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&merge_schema()).unwrap();
    let first = merge_pull(SERVER_ID, &history, 1.0);
    let first_id = "a".repeat(64);
    store
        .remote()
        .page()
        .attempt()
        .write(&first.subscription, &first_id)
        .unwrap();
    store
        .remote()
        .page()
        .receipt()
        .write(first.clone(), &RemotePageReceipt { page_id: first_id })
        .unwrap();
    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    let before = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .unwrap();

    let second_id = "b".repeat(64);
    store
        .remote()
        .page()
        .attempt()
        .write(&first.subscription, &second_id)
        .unwrap();
    let mut invalid = merge_pull(SERVER_ID, &history, 2.0);
    invalid.members = vec![member("other")];
    invalid.projections.clear();
    invalid.merge.clear();
    assert!(store
        .remote()
        .page()
        .receipt()
        .write(invalid, &RemotePageReceipt { page_id: second_id })
        .is_err());
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&merge_schema()).unwrap();
    assert_eq!(
        reopened
            .merge()
            .manifest()
            .read(&FieldAt::new("issues", &local_id, "body"))
            .unwrap(),
        before
    );
}

#[test]
fn clear_removes_durable_subscription_memberships() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_clear.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();

    store
        .remote()
        .page()
        .write(snapshot(
            "issues:list:{}",
            vec![member(SERVER_ID)],
            vec![projection(SERVER_ID, "kept", 1.0, 1)],
            1,
        ))
        .unwrap();
    assert_eq!(
        store
            .remote()
            .member()
            .list("issues:list:{}")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(rows(&store).len(), 1);

    store.identity().clear().unwrap();

    assert!(rows(&store).is_empty(), "clear removed the document rows");
    assert!(
        store
            .remote()
            .member()
            .list("issues:list:{}")
            .unwrap()
            .is_empty(),
        "clear left durable membership edges behind"
    );
    assert!(
        store.remote().subscription().list().unwrap().is_empty(),
        "clear left the subscription reachable through its surviving memberships"
    );
}

fn authored_lineage(store: &EmbeddedStore, row_id: &str) -> Result<[u8; 32], StorageError> {
    let executed = store.merge().author().execute(
        MergeFieldAuthorRequest {
            table: "issues".into(),
            row_id: row_id.into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
        },
        MergeAuthorPlan::from_json(
            r#"{"commands":[{"type":"textInsert","slot":0,"target":{"type":"root"},"anchor":{"type":"start"},"text":"x"}],"result":{"type":"null"}}"#,
        )?,
    )?;
    let token = merge::token::GroupTokenValue::decode(&executed.group_id.bytes)
        .expect("group token decodes");
    Ok(token.field_lineage_key)
}

#[test]
fn a_pulled_field_adopts_the_disclosed_canonical_lineage_across_reopen() {
    let history = text_history("remote");
    let path = storage::testkit::Scratch::path("membership_canonical_lineage.db");
    let local_id = {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&merge_schema()).unwrap();
        store
            .remote()
            .page()
            .write(merge_pull(SERVER_ID, &history, 1.0))
            .unwrap();
        let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
        assert_eq!(authored_lineage(&store, &local_id).unwrap(), [0x1c; 32]);
        local_id
    };
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&merge_schema()).unwrap();
    assert_eq!(
        authored_lineage(&store, &local_id).unwrap(),
        [0x1c; 32],
        "the adopted lineage survives reopen",
    );
}

#[test]
fn a_field_neither_created_nor_pulled_refuses_to_author_until_its_lineage_is_disclosed() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_lineage_pending.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    assert!(matches!(
        authored_lineage(&store, "issues|000000000000400080000000000000ff"),
        Err(error @ StorageError::LineagePending(_)) if error.code() == "EMBEDDED_LINEAGE_PENDING"
    ));
}

#[test]
fn a_non_creator_writes_a_history_less_field_first_under_its_disclosed_canonical_lineage() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_history_less_lineage.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    let mut page = merge_pull(SERVER_ID, &text_history("unused"), 1.0);
    page.merge = vec![RemoteMergeChange {
        table: "issues".into(),
        document_id: SERVER_ID.into(),
        field: "body".into(),
        kind: MergeFieldKind::Text,
        lineage: [0x2d; 32],
        checkpoint: None,
        effects: Vec::new(),
        accepted_cursor: None,
        lazy: false,
    }];
    store.remote().page().write(page).unwrap();
    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    assert_eq!(authored_lineage(&store, &local_id).unwrap(), [0x2d; 32]);
}

/// A field's lineage belongs to the row, not to the local id a replica first gave it: when a later
/// page reconciles the pulled row onto the local id its creator proposed, the disclosed canonical
/// key moves with it, and nothing is re-derived from the hosted id.
#[test]
fn a_reconciled_row_keeps_the_lineage_its_field_adopted() {
    let history = text_history("remote");
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_reconciled_lineage.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    store
        .remote()
        .page()
        .write(merge_pull(SERVER_ID, &history, 1.0))
        .unwrap();
    let generated = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    let proposed = "issues|000000000000400080000000000000ff";
    assert_ne!(generated, proposed);
    let mut reconciled = projection(SERVER_ID, "remote", 2.0, 11);
    reconciled.local_document_id = Some(proposed.to_owned());
    store
        .remote()
        .page()
        .write(snapshot(
            "issues:merge:{}",
            vec![member(SERVER_ID)],
            vec![reconciled],
            11,
        ))
        .unwrap();
    assert_eq!(rows(&store)[0]["_id"], proposed);
    assert_eq!(authored_lineage(&store, proposed).unwrap(), [0x1c; 32]);
}

/// A page is diffed against the membership the store keeps resident. One refused after its
/// membership was written (a member it discloses nothing for) rolls that membership back with
/// the rest of the page, so the next page still writes the member entering, and a later page
/// still deletes the member leaving; the durable membership matches after a reopen.
#[test]
fn a_refused_page_leaves_the_membership_the_next_page_diffs_against() {
    const OTHER: &str = "j575pnjjhzf95ze91djp5v26b188xrec";
    let path = storage::testkit::Scratch::path("membership_refused_diff.db");
    let store = reopen(&path);
    let subscription = "issues:list:{}";
    let listed = |store: &EmbeddedStore| {
        store
            .remote()
            .member()
            .list(subscription)
            .unwrap()
            .into_iter()
            .map(|member| member.server_document_id)
            .collect::<Vec<_>>()
    };
    store
        .remote()
        .page()
        .write(snapshot(
            subscription,
            vec![member(SERVER_ID)],
            vec![projection(SERVER_ID, "first", 1.0, 1)],
            1,
        ))
        .unwrap();
    let refused = store.remote().page().write(snapshot(
        subscription,
        vec![member(SERVER_ID), member(OTHER)],
        Vec::new(),
        2,
    ));
    assert!(
        matches!(refused, Err(StorageError::Desync { .. })),
        "a member the page discloses nothing for is refused: {refused:?}"
    );
    assert_eq!(listed(&store), vec![SERVER_ID.to_owned()]);

    store
        .remote()
        .page()
        .write(snapshot(
            subscription,
            vec![member(SERVER_ID), member(OTHER)],
            vec![projection(OTHER, "second", 1.0, 3)],
            3,
        ))
        .unwrap();
    assert_eq!(listed(&store), vec![SERVER_ID.to_owned(), OTHER.to_owned()]);
    store
        .remote()
        .page()
        .write(snapshot(subscription, vec![member(OTHER)], Vec::new(), 4))
        .unwrap();
    assert_eq!(listed(&store), vec![OTHER.to_owned()]);
    drop(store);
    assert_eq!(listed(&reopen(&path)), vec![OTHER.to_owned()]);
}

/// A retained result under `key` disclosing `rows`.
fn disclosing(key: &str, rows: &[&str]) -> ResultEntry {
    ResultEntry {
        key: key.to_owned(),
        skeleton: storage::Value::Object(std::collections::BTreeMap::new()),
        rows: Vec::new(),
        members: rows.iter().map(|id| member(id)).collect(),
        skeleton_hash: format!("skeleton:{key}"),
    }
}

/// `subscription`'s page holding `rows`, carrying `result` as the page's own result.
fn owning(subscription: &str, rows: &[&str], result: Option<&str>, at: i64) -> RemotePageWrite {
    RemotePageWrite {
        result: result.map(|key| Box::new(disclosing(key, &[]))),
        ..snapshot(
            subscription,
            rows.iter().map(|id| member(id)).collect(),
            rows.iter().map(|id| projection(id, id, 1.0, at)).collect(),
            at,
        )
    }
}

/// Whether the store holds the row `owning` wrote for `server_id`, which it titles by that id.
fn held(store: &EmbeddedStore, server_id: &str) -> bool {
    rows(store).iter().any(|row| row["title"] == server_id)
}

/// Law: a row that leaves a subscription keeps its projection exactly while a retained result
/// other than the leaving page's own still discloses it; the page's own result, which the page
/// replaces, never keeps it.
#[test]
fn a_leaving_row_is_kept_exactly_while_another_retained_result_discloses_it() {
    const A: &str = "a575pnjjhzf95ze91djp5v26b188xreb";
    const B: &str = "b575pnjjhzf95ze91djp5v26b188xreb";
    const C: &str = "c575pnjjhzf95ze91djp5v26b188xreb";
    const D: &str = "d575pnjjhzf95ze91djp5v26b188xreb";
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("membership_disclosed_exit.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let write = |page: &RemotePageWrite| store.remote().page().write(page.clone()).unwrap();

    write(&owning("issues:list", &[A, B], None, 1));
    assert!(store
        .result()
        .write(&disclosing("issues:get:a", &[A]))
        .unwrap());
    let left = write(&owning("issues:list", &[], None, 2));
    assert_eq!(left.projection_deleted, 1, "only the undisclosed row goes");
    assert!(held(&store, A), "a row another result discloses went");
    assert!(!held(&store, B));

    // The page's own result discloses C and D as its members; another result discloses D, and
    // sorts after it among D's disclosures.
    write(&owning("issues:own", &[C, D], Some("issues:get:own"), 3));
    assert!(store
        .result()
        .write(&disclosing("issues:get:zzz", &[D]))
        .unwrap());
    let left = write(&owning("issues:own", &[], Some("issues:get:own"), 4));
    assert_eq!(
        left.projection_deleted, 1,
        "the page's own result kept a row"
    );
    assert!(
        !held(&store, C),
        "the replaced result kept a row it no longer discloses"
    );
    assert!(held(&store, D), "a row another result discloses went");
}

/// A row a page stops naming, and no other page holds, leaves the replica whole: its document and
/// its projection head.
#[test]
fn a_member_that_leaves_every_page_leaves_its_projection() {
    let path = storage::testkit::Scratch::path("membership-exit-projection.db");
    let store = reopen(&path);
    store
        .remote()
        .page()
        .write(snapshot(
            "issues:exit",
            vec![member(SERVER_ID)],
            vec![projection(SERVER_ID, "held", 1.0, 1)],
            1,
        ))
        .unwrap();
    assert!(store
        .remote()
        .projection()
        .read("issues", SERVER_ID)
        .unwrap()
        .is_some());
    store
        .remote()
        .page()
        .write(snapshot("issues:exit", Vec::new(), Vec::new(), 2))
        .unwrap();
    assert_eq!(rows(&store), Vec::<serde_json::Value>::new());
    assert_eq!(
        store
            .remote()
            .projection()
            .read("issues", SERVER_ID)
            .unwrap(),
        None
    );
}

/// Commits the delete of `local_id` as the queued push `mutation_id`; its commit sequence.
fn queued_delete(store: &EmbeddedStore, mutation_id: &str, local_id: &str) -> i64 {
    let call = MutationCall {
        args: storage::json::parse("{}").unwrap(),
        mutation_id: mutation_id.into(),
        name: "issues:remove".into(),
    };
    store.mutation().cache().read(&call).unwrap();
    store
        .doc()
        .commit(
            WriteBatch {
                deletes: vec![DeleteIn {
                    table: "issues".into(),
                    id: local_id.into(),
                }],
                ..WriteBatch::default()
            },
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

/// Settles the queued delete of `local_id` as applied: the deployment deleted `SERVER_ID`.
fn settle_delete(store: &EmbeddedStore, seq: i64, local_id: String) {
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "remove".into(),
            expected_commit_seq: seq,
            now_ms: 3,
            outcome: RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                refused: Vec::new(),
                dropped: Vec::new(),
                schedules: Vec::new(),
                committed_at: Some(3.0),
                projections: vec![AuthoritativeRow {
                    local_document_id: Some(local_id),
                    row: None,
                    ..projection(SERVER_ID, "first", 3.0, 3)
                }],
                merge: Vec::new(),
            },
        })
        .unwrap();
}

/// A page answer read before this replica's own delete settled still names the deleted row,
/// live (AGENTS.md, "Pages": Converge, Taken): it is stale, so it writes nothing and says so,
/// and the answer read after the delete lands as any other page does.
#[test]
fn a_page_read_before_the_replicas_settled_delete_is_stale_and_the_next_one_lands() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let others = tc.draw(hegel::generators::integers::<usize>().max_value(3));
        let retitled = tc.draw(hegel::generators::booleans());
        let receipted = tc.draw(hegel::generators::booleans());
        let store = reopen(&storage::testkit::Scratch::path(
            "membership_stale_delete.db",
        ));
        let subscription = "issues:list:{}";
        let other = |index: usize| format!("j575pnjjhzf95ze91djp5v26b188xr{index:02}");
        let ids = std::iter::once(SERVER_ID.to_owned())
            .chain((0..others).map(other))
            .collect::<Vec<_>>();
        let page = |ids: &[String], title: &str, clock: f64, at: i64| {
            snapshot(
                subscription,
                ids.iter().map(|id| member(id)).collect(),
                ids.iter()
                    .map(|id| projection(id, title, clock, at))
                    .collect(),
                at,
            )
        };
        // A page re-run under a receipt resolves its attempt whether or not it was taken, so the
        // next attempt can be staged.
        let write = |pull: &RemotePageWrite, page_id: &str| {
            if !receipted {
                return store.remote().page().write(pull.clone());
            }
            store
                .remote()
                .page()
                .attempt()
                .write(subscription, page_id)
                .unwrap();
            store.remote().page().receipt().write(
                pull.clone(),
                &RemotePageReceipt {
                    page_id: page_id.to_owned(),
                },
            )
        };
        write(&page(&ids, "first", 1.0, 1), &"1".repeat(64)).unwrap();
        let deleted = store
            .id()
            .local()
            .read("issues", SERVER_ID)
            .unwrap()
            .unwrap();
        let seq = queued_delete(&store, "remove", &deleted);
        settle_delete(&store, seq, deleted);
        let titles = |store: &EmbeddedStore| {
            rows(store)
                .into_iter()
                .map(|row| row["title"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let listed = |store: &EmbeddedStore| {
            store
                .remote()
                .member()
                .list(subscription)
                .unwrap()
                .into_iter()
                .map(|member| member.server_document_id)
                .collect::<Vec<_>>()
        };
        let held = (titles(&store), listed(&store));
        assert_eq!(held.0, vec!["first".to_owned(); others]);

        let stale = write(
            &page(&ids, if retitled { "stale" } else { "first" }, 2.0, 4),
            &"2".repeat(64),
        )
        .unwrap();
        assert!(
            stale.stale,
            "an answer naming a row this replica's settled delete removed"
        );
        assert_eq!(
            (titles(&store), listed(&store)),
            held,
            "a stale answer writes nothing"
        );

        let next = write(&page(&ids[1..], "next", 4.0, 5), &"3".repeat(64)).unwrap();
        assert!(!next.stale);
        assert_eq!(titles(&store), vec!["next".to_owned(); others]);
        assert_eq!(listed(&store), ids[1..].to_vec());
    })
    .settings(settings(20))
    .run();
}

/// Commits `rows` written to `local_id` as the queued push `mutation_id`; its commit sequence.
fn queued_write(store: &EmbeddedStore, mutation_id: &str, local_id: &str, title: &str) -> i64 {
    let call = MutationCall {
        args: storage::json::parse("{}").unwrap(),
        mutation_id: mutation_id.into(),
        name: "issues:write".into(),
    };
    store.mutation().cache().read(&call).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![issue(store, local_id, title, "open")]),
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

/// A row an applied settlement wrote stays on the device only while a held query lists it or
/// the device's own write to it is pending: once every held page has answered after the
/// settlement's deployment time without it, it leaves. An answer at the very time the settlement
/// committed is no proof it was read after, so the row stays (AGENTS.md, "Pages" and
/// "References").
#[test]
fn a_settled_row_no_held_query_lists_leaves_once_every_page_answered_after_it() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let listed = tc.draw(hegel::generators::booleans());
        let through = tc.draw(hegel::generators::sampled_from(vec![5.0, 10.0, 20.0]));
        let early = through <= 10.0;
        let pending = tc.draw(hegel::generators::booleans());
        let store = reopen(&storage::testkit::Scratch::path("membership_settled.db"));
        let local = "issues|00000000000000000000000000000001";
        let seq = queued_write(&store, "insert", local, "first");
        store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                mutation_id: "insert".into(),
                expected_commit_seq: seq,
                now_ms: 10,
                outcome: RemoteSettlementOutcome::Applied {
                    ids: vec![RemoteIdMapping {
                        table: "issues".into(),
                        server_document_id: SERVER_ID.into(),
                        local_document_id: local.into(),
                    }],
                    refused: Vec::new(),
                    dropped: Vec::new(),
                    schedules: Vec::new(),
                    committed_at: Some(10.0),
                    projections: vec![AuthoritativeRow {
                        local_document_id: Some(local.into()),
                        ..projection(SERVER_ID, "first", 10.0, 10)
                    }],
                    merge: Vec::new(),
                },
            })
            .unwrap();
        let other = "j575pnjjhzf95ze91djp5v26b188xr00";
        let ids = if listed {
            vec![other, SERVER_ID]
        } else {
            vec![other]
        };
        store
            .remote()
            .page()
            .write(snapshot(
                "issues:list:{}",
                ids.iter().map(|id| member(id)).collect(),
                ids.iter()
                    .map(|id| projection(id, "first", 20.0, 20))
                    .collect(),
                20,
            ))
            .unwrap();
        if pending {
            queued_write(&store, "edit", local, "edited");
        }
        store.remote().settled().release(through, 256, 30).unwrap();
        let held = store.doc().read("issues", local).unwrap().is_some();
        assert_eq!(
            held,
            listed || early || pending,
            "listed={listed} through={through} pending={pending}"
        );
    })
    .settings(support::settings(16))
    .run();
}

const FILE_ID: &str = "kg2575pnjjhzf95ze91djp5v26b188xr";

fn hosted_file(storage_id: &str) -> RemoteFile {
    RemoteFile {
        storage_id: storage_id.into(),
        file: Some(HostedFile {
            sha256: "00".repeat(32),
            size: 1,
            content_type: None,
            created_time: 1,
            url: format!("https://files.test/{storage_id}"),
        }),
    }
}

/// A device holds a hosted file only while a held page names it: a page that stops naming it
/// keeps it while another page does, and the last page to drop it takes its bytes off the device.
#[test]
fn a_hosted_file_leaves_once_no_held_page_names_it() {
    let path = storage::testkit::Scratch::path("remote-file-holders.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let named = |subscription: &str, files: Vec<RemoteFile>, time| {
        let mut page = snapshot(subscription, Vec::new(), Vec::new(), time);
        page.files = files;
        store.remote().page().write(page).unwrap()
    };
    named("a", vec![hosted_file(FILE_ID)], 1);
    named("b", vec![hosted_file(FILE_ID)], 1);
    let download = store.download().page(None, 1).unwrap().remove(0);
    assert!(store.download().install(&download, vec![7]).unwrap());
    let local = download.local_storage_id;

    assert_eq!(named("a", Vec::new(), 2).files, Vec::<String>::new());
    assert!(store.file().read(&local).unwrap().is_some());
    let dropped = store.remote().subscription().delete("b", 3).unwrap();
    assert_eq!(dropped.files, vec![local.clone()]);
    assert_eq!(store.file().read(&local).unwrap(), None);
}
