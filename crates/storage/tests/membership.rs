//! Durable remote subscription membership and atomic snapshot reconciliation.
#![cfg(feature = "testkit")]

use storage::testkit::*;
use storage::FieldAt;
use storage::*;

#[test]
fn revision_lifecycle_rejects_impossible_graph_metadata() {
    assert!(RevLifecycle::decode(
        "current",
        Some("parent".into()),
        None,
        None,
        None,
        None,
        None,
    )
    .is_none());
    assert!(
        RevLifecycle::decode("current", None, Some("rev".into()), None, None, None, None).is_none()
    );
    assert!(RevLifecycle::decode("archived", None, None, None, None, None, None).is_none());
    assert!(RevLifecycle::decode("fork", None, None, None, None, None, None).is_none());
}

const SERVER_ID: &str = "j575pnjjhzf95ze91djp5v26b188xreb";
const STALE_SERVER_ID: &str = "k575pnjjhzf95ze91djp5v26b188xrec";

fn projection(server_id: &str, title: &str, clock: f64, received_time: i64) -> AuthoritativeRow {
    AuthoritativeRow {
        table: "issues".into(),
        local_document_id: None,
        server_document_id: server_id.into(),
        plain_hash: format!("plain:{server_id}:{clock}"),
        projection_hash: format!("projection:{server_id}:{clock}"),
        current_root_id: None,
        current_node_id: None,
        row: Some(format!(
            r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"{title}"}}"#
        )),
        logical_clock: Some(clock),
        received_time,
    }
}

fn snapshot(
    subscription: &str,
    members: Vec<RemoteMember>,
    projections: Vec<AuthoritativeRow>,
    cursor: &str,
    received_time: i64,
) -> RemotePageWrite {
    RemotePageWrite {
        subscription: subscription.into(),
        members,
        projections,
        merge: Vec::new(),
        blobs: Vec::new(),
        cursor: Some(cursor.into()),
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

fn retained_result(key: &str, server_id: Option<&str>, revision: usize) -> ResultEntry {
    let paths = server_id.map_or_else(
        || b"[]".to_vec(),
        |server_id| {
            serde_json::to_vec(&serde_json::json!([{
                "path": "/value",
                "table": "issues",
                "rowId": server_id,
            }]))
            .unwrap()
        },
    );
    ResultEntry {
        key: key.into(),
        function: "issues:read".into(),
        args: "{}".into(),
        schema_hash: "schema".into(),
        module_hash: "module".into(),
        skeleton: if server_id.is_some() {
            br#"{"value":null}"#.to_vec()
        } else {
            b"null".to_vec()
        },
        paths,
        skeleton_hash: format!("{key}:{revision}"),
        clock: f64::from(u32::try_from(revision).unwrap()),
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

#[test]
fn large_subscription_cursor_and_candidate_upgrade_stay_within_native_budget() {
    const MEMBER_COUNT: usize = 512;
    const CURSOR_BUDGET: std::time::Duration = std::time::Duration::from_secs(1);
    const UPGRADE_BUDGET: std::time::Duration = std::time::Duration::from_secs(20);

    let store = EmbeddedStore::open(
        tmp_path("membership_large_budget.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    let active = schema();
    store.setup(&active).unwrap();
    let mut members = Vec::with_capacity(MEMBER_COUNT);
    let mut projections = Vec::with_capacity(MEMBER_COUNT);
    for index in 0..MEMBER_COUNT {
        let server_id = format!("{index:032x}");
        members.push(member(&server_id));
        projections.push(projection(
            &server_id,
            "bulk",
            f64::from(u32::try_from(index).unwrap()),
            1,
        ));
    }
    store
        .remote()
        .page()
        .write(&snapshot(
            "issues:large",
            members,
            projections,
            "cursor:seed",
            1,
        ))
        .unwrap();

    let cursor_started = std::time::Instant::now();
    store
        .remote()
        .cursor()
        .write("issues:large", Some("cursor:next"), 2)
        .unwrap();
    let cursor_elapsed = cursor_started.elapsed();
    assert!(
        cursor_elapsed <= CURSOR_BUDGET,
        "binding a {MEMBER_COUNT}-member cursor took {cursor_elapsed:?}, budget {CURSOR_BUDGET:?}"
    );

    let mut target = active.clone();
    target.hash = "1".repeat(64);
    target.tables[0].local_fields.push(LocalFieldDef {
        field: "migrated".into(),
        validator: None,
    });
    let upgrade_started = std::time::Instant::now();
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    let mut policy = r#"{"collectComplete":true,"thresholds":[]}"#.to_owned();
    while !store
        .migration()
        .policy()
        .write(candidate.candidate_generation, &policy)
        .unwrap()
    {
        policy = r#"{"collectComplete":true,"thresholds":[]}"#.to_owned();
    }
    storage::testkit::cutover_migration(&store, &target, candidate.candidate_generation).unwrap();
    let upgrade_elapsed = upgrade_started.elapsed();
    assert!(
        upgrade_elapsed <= UPGRADE_BUDGET,
        "upgrading a {MEMBER_COUNT}-member subscription took {upgrade_elapsed:?}, budget {UPGRADE_BUDGET:?}"
    );
    assert_eq!(
        store.remote().member().list("issues:large").unwrap().len(),
        MEMBER_COUNT
    );
    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:large")
            .unwrap()
            .as_deref(),
        Some("cursor:next")
    );
}

fn merge_schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![ColumnDef {
                name: "status".into(),
                field: None,
            }],
            merge_fields: vec![MergeFieldDef {
                field: "body".into(),
                kind: MergeFieldKind::Text,
                optional: false,
                projection: None,
                member: None,
            }],
            document: None,
            indexes: vec![IndexDef {
                name: "by_status".into(),
                fields: vec!["status".into()],
                columns: None,
            }],
        }],
    }
}

fn text_checkpoint(text: &str) -> RemoteMergeCheckpoint {
    let source = EmbeddedStore::open(
        tmp_path("membership_merge_source.db").to_str().unwrap(),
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
                    data: r#"{"title":"source"}"#.into(),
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
                    operation: MergeOperation::TextSplice {
                        index: 0,
                        delete: 0,
                        insert: text.into(),
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    // A checkpoint is the whole field, not one effect: the store's own materialization is what a
    // server would have folded, and it is the only thing `admit_checkpoint` reads.
    let materialized = source
        .merge()
        .materialization()
        .read("issues", "source", &[])
        .unwrap()
        .into_iter()
        .find(|value| value.field == "body")
        .expect("the source row holds the body field");
    RemoteMergeCheckpoint {
        bytes: materialized.bytes,
        hash: materialized.hash,
        through_cursor: None,
    }
}

fn merge_pull(server_id: &str, checkpoint: &RemoteMergeCheckpoint, clock: f64) -> RemotePageWrite {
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
            row: Some(format!(
                r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"remote","body":""}}"#
            )),
            logical_clock: Some(clock),
            received_time: 10,
        }],
        merge: vec![RemoteMergeChange {
            table: "issues".into(),
            document_id: server_id.into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
            epoch: 1,
            checkpoint: Some(checkpoint.clone()),
            effects: Vec::new(),
            accepted_cursor: None,
            lazy: false,
        }],
        blobs: Vec::new(),
        cursor: Some("cursor:merge".into()),
        received_time: 10,
        result: None,
    }
}

fn text_increment(checkpoint: &RemoteMergeCheckpoint) -> RemoteMergeEffect {
    let source = EmbeddedStore::open(
        tmp_path("membership_merge_increment_source.db")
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
        .write(&merge_pull(SERVER_ID, checkpoint, 1.0))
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
                    operation: MergeOperation::TextSplice {
                        index: 6,
                        delete: 0,
                        insert: "A".into(),
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    let effect = &committed.merge_ops[0];
    RemoteMergeEffect {
        effect_id: effect.effect_id.clone(),
        cursor: "cursor:incremental".to_owned(),
        payload: effect.payload.clone(),
        hash: effect.hash.clone(),
    }
}

fn text_increment_pair(checkpoint: &RemoteMergeCheckpoint) -> [RemoteMergeEffect; 2] {
    let source = EmbeddedStore::open(
        tmp_path("membership_merge_increment_pair_source.db")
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
        .write(&merge_pull(SERVER_ID, checkpoint, 1.0))
        .unwrap();
    let source_id = rows(&source)[0]["_id"].as_str().unwrap().to_owned();
    let commit = |index, insert| {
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
                        operation: MergeOperation::TextSplice {
                            index,
                            delete: 0,
                            insert,
                        },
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
        effect_id: effect.effect_id,
        cursor: String::new(),
        payload: effect.payload,
        hash: effect.hash,
    })
}

#[test]
fn one_remote_page_assigns_each_imported_group_a_distinct_version() {
    let checkpoint = text_checkpoint("remote");
    let store = EmbeddedStore::open(
        tmp_path("membership_merge_import_versions.db")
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
        .write(&merge_pull(SERVER_ID, &checkpoint, 1.0))
        .unwrap();

    let [mut first, mut second] = text_increment_pair(&checkpoint);
    assert_ne!(first.effect_id, second.effect_id);
    first.cursor = "cursor:incremental:1".to_owned();
    second.cursor = "cursor:incremental:2".to_owned();
    let mut page = merge_pull(SERVER_ID, &checkpoint, 1.0);
    page.cursor = Some("cursor:incremental".to_owned());
    page.merge[0].checkpoint = None;
    page.merge[0].effects = vec![first, second];
    page.merge[0].accepted_cursor = Some("cursor:incremental:2".to_owned());
    store.remote().page().write(&page).unwrap();

    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    let manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .unwrap()
        .unwrap();
    assert_eq!(manifest.version, 3);
}

/// The effects one hosted commit applied to a field share its commit timestamp as their cursor
/// and travel together; a page carrying that run is ordered, not a protocol violation.
#[test]
fn effects_one_commit_applied_share_a_cursor_and_hydrate_in_page_order() {
    let checkpoint = text_checkpoint("remote");
    let store = EmbeddedStore::open(
        tmp_path("membership_merge_shared_cursor.db")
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
        .write(&merge_pull(SERVER_ID, &checkpoint, 1.0))
        .unwrap();

    let [mut first, mut second] = text_increment_pair(&checkpoint);
    first.cursor = "cursor:commit".to_owned();
    second.cursor = "cursor:commit".to_owned();
    let mut page = merge_pull(SERVER_ID, &checkpoint, 1.0);
    page.cursor = Some("cursor:incremental".to_owned());
    page.merge[0].checkpoint = None;
    page.merge[0].effects = vec![first, second];
    page.merge[0].accepted_cursor = Some("cursor:commit".to_owned());
    store.remote().page().write(&page).unwrap();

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

#[test]
#[allow(clippy::too_many_lines)]
fn queued_merge_effects_restart_from_exact_causal_log_references() {
    let path = tmp_path("membership_merge_effect_references.db");
    let checkpoint = text_checkpoint("remote");
    let (first, second, local_id) = {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&merge_schema()).unwrap();
        store
            .remote()
            .page()
            .write(&merge_pull(SERVER_ID, &checkpoint, 1.0))
            .unwrap();
        let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
        let first = store
            .doc()
            .commit(
                WriteBatch {
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "issues".into(),
                            document_id: local_id.clone(),
                        },
                        field: "body".into(),
                        seed: None,
                        operation: MergeOperation::TextSplice {
                            index: 6,
                            delete: 0,
                            insert: "A".into(),
                        },
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .unwrap();
        let second = store
            .doc()
            .commit(
                WriteBatch {
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "issues".into(),
                            document_id: local_id.clone(),
                        },
                        field: "body".into(),
                        seed: None,
                        operation: MergeOperation::TextSplice {
                            index: 7,
                            delete: 0,
                            insert: "B".into(),
                        },
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .unwrap();
        for (mutation_id, committed) in [("effect-a", &first), ("effect-b", &second)] {
            let effect = &committed.merge_ops[0];
            store
                .remote()
                .envelope()
                .write(
                    mutation_id,
                    committed.commit_seq,
                    &serde_json::json!({
                        "mutationId": mutation_id,
                        "commitSeq": committed.commit_seq,
                        "merge": [{
                            "effectId": effect.effect_id,
                            "actorId": effect.actor_id,
                            "table": effect.table,
                            "rowId": effect.row_id,
                            "field": effect.field,
                            "kind": effect.kind.as_wire(),
                            "hash": effect.hash,
                            "intent": effect.intent,
                        }],
                        "revisionCheckpoints": [],
                    })
                    .to_string(),
                    2,
                )
                .unwrap();
        }
        assert_eq!(rows(&store)[0]["body"], "remoteAB");
        (
            first.merge_ops.into_iter().next().unwrap(),
            second.merge_ops.into_iter().next().unwrap(),
            local_id,
        )
    };

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&merge_schema()).unwrap();
    assert_eq!(rows(&reopened)[0]["body"], "remoteAB");
    let raw: Vec<serde_json::Value> = reopened
        .remote()
        .envelope()
        .list_raw(10)
        .unwrap()
        .into_iter()
        .map(|json| serde_json::from_str(&json).unwrap())
        .collect();
    assert_eq!(raw.len(), 2);
    assert!(raw
        .iter()
        .all(|envelope| envelope["merge"][0].get("payload").is_none()));
    let hydrated: Vec<serde_json::Value> = reopened
        .remote()
        .envelope()
        .list(10)
        .unwrap()
        .into_iter()
        .map(|json| serde_json::from_str(&json).unwrap())
        .collect();
    for (effect, envelope) in [first, second].iter().zip(hydrated) {
        let bytes =
            base64::decode(envelope["merge"][0]["payload"]["$bytes"].as_str().unwrap()).unwrap();
        assert_eq!(bytes, effect.payload);
        assert_eq!(envelope["merge"][0]["effectId"], effect.effect_id);
    }
    let value = reopened
        .merge()
        .field(FieldAt::new("issues", &local_id, "body"))
        .value(MergeFieldKind::Text)
        .unwrap()
        .expect("field value");
    assert_eq!(value.as_json(), &serde_json::json!("remoteAB"));
}

/// The release that stopped declaring `issues.body` as a collaborative field.
fn dropped_merge_schema() -> StoreSchema {
    StoreSchema {
        hash: "1".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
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
    let checkpoint = text_checkpoint("remote");
    let store = EmbeddedStore::open(
        tmp_path("membership_merge_dropped_field.db")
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
        .write(&merge_pull(SERVER_ID, &checkpoint, 1.0))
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
fn a_projection_is_deleted_only_after_its_final_membership_edge_exits() {
    let store =
        EmbeddedStore::open(tmp_path("membership_edges.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();

    store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            vec![member(SERVER_ID)],
            vec![projection(SERVER_ID, "shared", 1.0, 1)],
            "all:1",
            1,
        ))
        .unwrap();
    assert_eq!(
        store.remote().membership().read("issues:all:{}").unwrap(),
        vec![member(SERVER_ID)]
    );
    store
        .remote()
        .page()
        .write(&snapshot(
            "issues:open:{}",
            vec![member(SERVER_ID)],
            vec![projection(SERVER_ID, "shared", 1.0, 2)],
            "open:1",
            2,
        ))
        .unwrap();
    assert_eq!(
        store.remote().membership().read("issues:open:{}").unwrap(),
        vec![member(SERVER_ID)]
    );

    let first_exit = store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            Vec::new(),
            Vec::new(),
            "all:2",
            3,
        ))
        .unwrap();
    assert_eq!(first_exit.projection_deleted, 0);
    assert_eq!(rows(&store).len(), 1);
    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:all:{}")
            .unwrap()
            .as_deref(),
        Some("all:2")
    );
    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:open:{}")
            .unwrap()
            .as_deref(),
        Some("open:1")
    );

    let final_exit = store
        .remote()
        .page()
        .write(&snapshot(
            "issues:open:{}",
            Vec::new(),
            Vec::new(),
            "open:2",
            4,
        ))
        .unwrap();
    assert_eq!(final_exit.projection_deleted, 1);
    assert!(rows(&store).is_empty());
}

#[test]
fn a_projection_is_deleted_only_after_membership_and_retained_result_edges_exit() {
    let store = EmbeddedStore::open(
        tmp_path("membership_result_edges.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();

    let mut list = snapshot(
        "issues:list:{}",
        vec![member(SERVER_ID)],
        vec![projection(SERVER_ID, "shared", 1.0, 1)],
        "list:1",
        1,
    );
    list.result = Some(Box::new(retained_result("result:list", Some(SERVER_ID), 1)));
    store.remote().page().write(&list).unwrap();

    let mut point = snapshot("issues:point:{}", Vec::new(), Vec::new(), "point:1", 2);
    point.result = Some(Box::new(retained_result(
        "result:point",
        Some(SERVER_ID),
        1,
    )));
    store.remote().page().write(&point).unwrap();

    let mut list_exit = snapshot("issues:list:{}", Vec::new(), Vec::new(), "list:2", 3);
    list_exit.result = Some(Box::new(retained_result("result:list", None, 2)));
    let first_exit = store.remote().page().write(&list_exit).unwrap();
    assert_eq!(first_exit.projection_deleted, 0);
    assert_eq!(rows(&store).len(), 1, "the point result still owns the row");

    let mut point_exit = snapshot("issues:point:{}", Vec::new(), Vec::new(), "point:2", 4);
    point_exit.result = Some(Box::new(retained_result("result:point", None, 2)));
    let final_exit = store.remote().page().write(&point_exit).unwrap();
    assert_eq!(final_exit.projection_deleted, 1);
    assert!(rows(&store).is_empty());
    assert_eq!(
        store.result().read("result:point").unwrap().unwrap().paths,
        br#"{"rows":[],"members":[]}"#
    );
}

#[test]
fn an_unchanged_projection_is_materialized_when_membership_reenters() {
    let store =
        EmbeddedStore::open(tmp_path("membership_reentry.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let authoritative = projection(SERVER_ID, "returned", 1.0, 1);

    store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            vec![member(SERVER_ID)],
            vec![authoritative.clone()],
            "all:1",
            1,
        ))
        .unwrap();
    let exit = store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            Vec::new(),
            Vec::new(),
            "all:2",
            2,
        ))
        .unwrap();
    assert_eq!(exit.projection_deleted, 1);
    assert!(rows(&store).is_empty());

    let reentry = store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            vec![member(SERVER_ID)],
            vec![authoritative],
            "all:3",
            3,
        ))
        .unwrap();

    assert_eq!(reentry.projection.committed.len(), 1);
    assert_eq!(rows(&store).len(), 1);
    assert_eq!(rows(&store)[0]["title"], "returned");
    assert_eq!(
        store.remote().membership().read("issues:all:{}").unwrap(),
        vec![member(SERVER_ID)]
    );
}

#[test]
fn an_unchanged_membership_accepts_only_changed_projections() {
    let store =
        EmbeddedStore::open(tmp_path("membership_delta.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let members = vec![member(SERVER_ID), member(STALE_SERVER_ID)];

    store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            members.clone(),
            vec![
                projection(SERVER_ID, "before", 1.0, 1),
                projection(STALE_SERVER_ID, "stable", 1.0, 1),
            ],
            "cursor:1",
            1,
        ))
        .unwrap();

    let delta = store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            members.clone(),
            vec![projection(SERVER_ID, "after", 2.0, 2)],
            "cursor:2",
            2,
        ))
        .unwrap();

    assert_eq!(delta.projection.committed.len(), 1);
    assert_eq!(
        store.remote().membership().read("issues:all:{}").unwrap(),
        members
    );
    let current = rows(&store);
    assert_eq!(current.len(), 2);
    assert!(current.iter().any(|row| row["title"] == "after"));
    assert!(current.iter().any(|row| row["title"] == "stable"));

    let unchanged = store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            vec![member(SERVER_ID), member(STALE_SERVER_ID)],
            Vec::new(),
            "cursor:3",
            3,
        ))
        .unwrap();
    assert!(unchanged.projection.committed.is_empty());
    assert_eq!(rows(&store), current);
}

#[test]
fn an_invalid_snapshot_rolls_back_projection_membership_and_cursor_together() {
    let store =
        EmbeddedStore::open(tmp_path("membership_atomic.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            vec![member(SERVER_ID)],
            vec![projection(SERVER_ID, "before", 1.0, 1)],
            "cursor:1",
            1,
        ))
        .unwrap();

    let missing_id = "jx77missingauthoritativeprojection";
    let rejected = store.remote().page().write(&snapshot(
        "issues:all:{}",
        vec![member(missing_id)],
        vec![projection(SERVER_ID, "must roll back", 2.0, 2)],
        "cursor:2",
        2,
    ));
    assert!(rejected.is_err());
    assert_eq!(rows(&store)[0]["title"], "before");
    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:all:{}")
            .unwrap()
            .as_deref(),
        Some("cursor:1")
    );

    let exit = store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            Vec::new(),
            Vec::new(),
            "cursor:3",
            3,
        ))
        .unwrap();
    assert_eq!(
        exit.projection_deleted, 1,
        "the original edge survived the rollback"
    );
}

#[test]
fn final_membership_exit_archives_dirty_state_before_removing_the_projection() {
    let store =
        EmbeddedStore::open(tmp_path("membership_dirty.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            vec![member(SERVER_ID)],
            vec![projection(SERVER_ID, "server", 1.0, 1)],
            "cursor:1",
            1,
        ))
        .unwrap();
    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, &local_id, "local", "dirty")]),
            &CommitOptions::default(),
        )
        .unwrap();

    let exit = store
        .remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            Vec::new(),
            Vec::new(),
            "cursor:2",
            2,
        ))
        .unwrap();
    assert_eq!(exit.projection_deleted, 1);
    assert_eq!(exit.projection.reroots.len(), 1);
    assert!(rows(&store).is_empty());
    let revisions = store
        .rev()
        .read(&RowKey {
            table: "issues".into(),
            document_id: local_id,
        })
        .unwrap();
    assert!(revisions
        .iter()
        .any(|revision| matches!(revision.lifecycle, RevLifecycle::Archived(_))));
    assert!(!revisions
        .iter()
        .any(|revision| revision.lifecycle == RevLifecycle::Current));
}

#[test]
fn warm_and_fresh_stores_converge_after_the_same_complete_snapshot() {
    let warm =
        EmbeddedStore::open(tmp_path("membership_warm.db").to_str().unwrap(), "", "").unwrap();
    let fresh =
        EmbeddedStore::open(tmp_path("membership_fresh.db").to_str().unwrap(), "", "").unwrap();
    warm.setup(&schema()).unwrap();
    fresh.setup(&schema()).unwrap();

    warm.remote()
        .page()
        .write(&snapshot(
            "issues:all:{}",
            vec![member(SERVER_ID), member(STALE_SERVER_ID)],
            vec![
                projection(SERVER_ID, "old current", 1.0, 1),
                projection(STALE_SERVER_ID, "stale", 1.0, 1),
            ],
            "cursor:old",
            1,
        ))
        .unwrap();
    let current = snapshot(
        "issues:all:{}",
        vec![member(SERVER_ID)],
        vec![projection(SERVER_ID, "current", 2.0, 2)],
        "cursor:current",
        2,
    );
    warm.remote().page().write(&current).unwrap();
    fresh.remote().page().write(&current).unwrap();

    assert_eq!(rows(&warm), rows(&fresh));
    assert_eq!(rows(&warm).len(), 1);
    assert_eq!(rows(&warm)[0]["title"], "current");
    assert_eq!(
        warm.remote().membership().read("issues:all:{}").unwrap(),
        fresh.remote().membership().read("issues:all:{}").unwrap()
    );
    assert_eq!(
        warm.remote().cursor().read("issues:all:{}").unwrap(),
        fresh.remote().cursor().read("issues:all:{}").unwrap()
    );
}

#[test]
fn mixed_projection_membership_merge_and_invalidation_commit_together() {
    let checkpoint = text_checkpoint("remote");
    let path = tmp_path("membership_merge_atomic.db");
    {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&merge_schema()).unwrap();
        let applied = store
            .remote()
            .page()
            .write(&merge_pull(SERVER_ID, &checkpoint, 20.0))
            .unwrap();
        assert_eq!(applied.projection.committed.len(), 1);
        assert_eq!(applied.projection.committed[0].changed_tables, ["issues"]);
        assert_eq!(applied.merge.len(), 1);
        assert_eq!(applied.merge[0].table, "issues");
        let documents = rows(&store);
        assert_eq!(documents.len(), 1);
        assert_eq!(documents[0]["body"], "remote");
        let local_id = documents[0]["_id"].as_str().unwrap();
        let manifest = store
            .merge()
            .manifest()
            .read(&FieldAt::new("issues", local_id, "body"))
            .unwrap()
            .unwrap();
        assert_eq!(manifest.epoch, 1);
        assert_eq!(
            manifest.checkpoint.unwrap().hash,
            checkpoint.hash,
            "the manifest references the immutable checkpoint bytes"
        );
    }
    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&merge_schema()).unwrap();
    assert_eq!(rows(&reopened)[0]["body"], "remote");
    assert_eq!(
        reopened
            .remote()
            .membership()
            .read("issues:merge:{}")
            .unwrap(),
        vec![member(SERVER_ID)]
    );
    assert_eq!(
        reopened
            .remote()
            .cursor()
            .read("issues:merge:{}")
            .unwrap()
            .as_deref(),
        Some("cursor:merge")
    );
}

#[test]
fn merge_pull_does_not_resurrect_or_wedge_a_pending_local_delete() {
    let checkpoint = text_checkpoint("remote");
    let store = EmbeddedStore::open(
        tmp_path("membership_merge_pending_delete.db")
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
        .write(&merge_pull(SERVER_ID, &checkpoint, 1.0))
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
    assert!(rows(&store).is_empty());
    assert_eq!(
        store.id().local().read("issues", SERVER_ID).unwrap(),
        Some(local_id.clone()),
        "the optimistic delete keeps its remote id mapping until settlement",
    );

    let mut repeated = merge_pull(SERVER_ID, &checkpoint, 2.0);
    repeated.cursor = Some("cursor:while-delete-pending".into());
    store.remote().page().write(&repeated).unwrap();

    assert!(
        rows(&store).is_empty(),
        "the repeated authoritative projection must not resurrect the optimistic delete",
    );
    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:merge:{}")
            .unwrap()
            .as_deref(),
        Some("cursor:while-delete-pending"),
        "the merge pull completes instead of wedging later membership exits",
    );
    assert!(store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .unwrap()
        .is_some());
}

/// A list subscription that does not disclose a field lands its manifest alone; the subscription
/// that discloses it then brings the field's effects into that held, empty field.
#[test]
fn a_lazy_manifest_is_held_empty_until_a_disclosing_page_brings_its_effects() {
    let checkpoint = text_checkpoint("remote");
    let update = text_increment(&checkpoint);

    let store = EmbeddedStore::open(
        tmp_path("membership_merge_lazy.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    let mut lazy = merge_pull(SERVER_ID, &checkpoint, 1.0);
    lazy.subscription = "issues:list:{}".into();
    lazy.merge = vec![RemoteMergeChange {
        table: "issues".into(),
        document_id: SERVER_ID.into(),
        field: "body".into(),
        kind: MergeFieldKind::Text,
        epoch: 1,
        checkpoint: None,
        effects: Vec::new(),
        accepted_cursor: None,
        lazy: true,
    }];
    store.remote().page().write(&lazy).unwrap();
    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    let manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .unwrap()
        .expect("the lazy manifest is held");
    assert_eq!(manifest.epoch, 1);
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
    assert!(refused.to_string().contains("not held"), "{refused}");

    let mut disclosed = merge_pull(SERVER_ID, &checkpoint, 2.0);
    disclosed.cursor = Some("cursor:disclosed".into());
    disclosed.received_time = 20;
    disclosed.merge = vec![RemoteMergeChange {
        table: "issues".into(),
        document_id: SERVER_ID.into(),
        field: "body".into(),
        kind: MergeFieldKind::Text,
        epoch: 1,
        checkpoint: Some(checkpoint.clone()),
        effects: vec![update],
        accepted_cursor: Some("cursor:incremental".to_owned()),
        lazy: false,
    }];
    store.remote().page().write(&disclosed).unwrap();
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

    let mut again = lazy.clone();
    again.cursor = Some("cursor:lazy-again".into());
    again.received_time = 30;
    store.remote().page().write(&again).unwrap();
    assert_eq!(rows(&store)[0]["body"], "remoteA");
}

#[test]
fn duplicate_and_stale_merge_heads_are_idempotent_and_divergence_fails_closed() {
    let checkpoint = text_checkpoint("remote");
    let update = text_increment(&checkpoint);

    let store = EmbeddedStore::open(
        tmp_path("membership_merge_idempotent.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    store
        .remote()
        .page()
        .write(&merge_pull(SERVER_ID, &checkpoint, 1.0))
        .unwrap();
    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();

    let mut incremental = merge_pull(SERVER_ID, &checkpoint, 2.0);
    incremental.cursor = Some("cursor:incremental".into());
    incremental.received_time = 20;
    incremental.merge = vec![RemoteMergeChange {
        table: "issues".into(),
        document_id: SERVER_ID.into(),
        field: "body".into(),
        kind: MergeFieldKind::Text,
        epoch: 1,
        checkpoint: None,
        effects: vec![update],
        accepted_cursor: Some("cursor:incremental".to_owned()),
        lazy: false,
    }];
    store.remote().page().write(&incremental).unwrap();
    let effects = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", &local_id, "body"), 1, None, 8)
        .unwrap();
    assert_eq!(effects.entries.len(), 1);
    assert_eq!(effects.entries[0].epoch, 1);
    let hydrated = store
        .merge()
        .field(FieldAt::new("issues", &local_id, "body"))
        .forked()
        .unwrap()
        .unwrap();
    assert_eq!(
        hydrated.value(MergeFieldKind::Text).unwrap(),
        serde_json::json!("remoteA")
    );
    assert_eq!(rows(&store)[0]["body"], "remoteA");
    assert_eq!(
        store
            .merge()
            .manifest()
            .read(&FieldAt::new("issues", &local_id, "body"))
            .unwrap()
            .unwrap()
            .accepted_cursor
            .as_deref(),
        Some("cursor:incremental")
    );

    let mut duplicate = incremental.clone();
    duplicate.cursor = Some("cursor:duplicate".into());
    duplicate.received_time = 21;
    store.remote().page().write(&duplicate).unwrap();
    assert_eq!(rows(&store)[0]["body"], "remoteA");

    let mut stale = incremental.clone();
    stale.cursor = Some("cursor:stale".into());
    stale.received_time = 22;
    store.remote().page().write(&stale).unwrap();
    assert_eq!(rows(&store)[0]["body"], "remoteA");

    let mut divergent = duplicate;
    divergent.cursor = Some("cursor:divergent".into());
    divergent.received_time = 23;
    divergent.merge[0].effects[0].hash = "0".repeat(64);
    assert!(matches!(
        store.remote().page().write(&divergent),
        Err(StorageError::Unsatisfiable(_))
    ));
    assert_eq!(rows(&store)[0]["body"], "remoteA");
    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:merge:{}")
            .unwrap()
            .as_deref(),
        Some("cursor:stale")
    );
}

#[test]
fn first_remote_merge_cursor_is_written_with_its_manifest() {
    let checkpoint = text_checkpoint("remote");
    let store = EmbeddedStore::open(
        tmp_path("membership_merge_initial_cursor.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    let mut pull = merge_pull(SERVER_ID, &checkpoint, 1.0);
    pull.merge[0].checkpoint = None;
    pull.merge[0].accepted_cursor = Some("cursor:accepted".into());
    store.remote().page().write(&pull).unwrap();

    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    let manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .unwrap()
        .unwrap();
    assert_eq!(manifest.version, 1);
    assert_eq!(manifest.accepted_cursor.as_deref(), Some("cursor:accepted"));
}

#[test]
fn merge_pull_materializes_only_at_the_read_boundary() {
    let checkpoint = text_checkpoint("remote");
    let store = EmbeddedStore::open(
        tmp_path("membership_merge_pull_bytes_only.db")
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
        .write(&merge_pull(SERVER_ID, &checkpoint, 1.0))
        .unwrap();

    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    let durable: serde_json::Value = serde_json::from_str(
        &store
            .doc()
            .data()
            .read("issues", &local_id)
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert!(durable.get("body").is_none());
    assert_eq!(rows(&store)[0]["body"], "remote");
}

#[test]
fn corrupt_merge_rolls_back_projection_mapping_membership_cursor_and_clock() {
    let checkpoint = text_checkpoint("remote");
    let path = tmp_path("membership_merge_rollback.db");
    {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&merge_schema()).unwrap();
        let mut rejected = merge_pull(SERVER_ID, &checkpoint, DOMINATING_CLOCK);
        rejected.merge[0].checkpoint.as_mut().unwrap().hash = "0".repeat(64);
        let rejected = store.remote().page().write(&rejected);
        assert!(matches!(rejected, Err(StorageError::Unsatisfiable(_))));
        assert!(rows(&store).is_empty());
        assert!(store.id().list("issues").unwrap().is_empty());
        assert!(store
            .remote()
            .membership()
            .read("issues:merge:{}")
            .unwrap()
            .is_empty());
        assert_eq!(
            store.remote().cursor().read("issues:merge:{}").unwrap(),
            None
        );
        assert!(store.clock().read().unwrap() < DOMINATING_CLOCK);
    }
    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&merge_schema()).unwrap();
    assert!(rows(&reopened).is_empty());
    assert!(reopened.id().list("issues").unwrap().is_empty());
    assert!(reopened
        .remote()
        .membership()
        .read("issues:merge:{}")
        .unwrap()
        .is_empty());
}

#[test]
fn failed_pull_restores_dirty_projection_and_discards_displacement_archive() {
    let checkpoint = text_checkpoint("remote");
    let store = EmbeddedStore::open(
        tmp_path("membership_dirty_rollback.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    store
        .remote()
        .page()
        .write(&merge_pull(SERVER_ID, &checkpoint, 1.0))
        .unwrap();
    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    store
        .doc()
        .commit(
            doc_writes(vec![DocWrite {
                table: "issues".into(),
                id: local_id.clone(),
                data: r#"{"title":"local dirty"}"#.into(),
                cols: vec![("status".into(), ColValue::Text("open".into()))],
                creation_time: 1.0,
            }]),
            &CommitOptions::default(),
        )
        .unwrap();

    let mut rejected = merge_pull(SERVER_ID, &checkpoint, DOMINATING_CLOCK);
    rejected.merge[0].checkpoint.as_mut().unwrap().hash = "0".repeat(64);
    rejected.projections[0].plain_hash = "plain:server-winner".into();
    rejected.projections[0].projection_hash = "projection:server-winner".into();
    rejected.projections[0].row = Some(format!(
        r#"{{"_id":"{SERVER_ID}","_creationTime":1,"status":"open","title":"server winner","body":""}}"#
    ));
    assert!(matches!(
        store.remote().page().write(&rejected),
        Err(StorageError::Unsatisfiable(_))
    ));

    let documents = rows(&store);
    assert_eq!(documents[0]["title"], "local dirty");
    assert_eq!(store.probe().dirty_heads().unwrap().len(), 1);
    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:merge:{}")
            .unwrap()
            .as_deref(),
        Some("cursor:merge")
    );
    let revisions = store
        .rev()
        .read(&RowKey {
            table: "issues".into(),
            document_id: local_id,
        })
        .unwrap();
    assert!(!revisions
        .iter()
        .any(|revision| matches!(revision.lifecycle, RevLifecycle::Archived(_))));
}

#[test]
fn commit_fault_rolls_back_the_complete_mixed_pull_page() {
    let checkpoint = text_checkpoint("remote");
    let blob_key = format!("checkpoint.{}", checkpoint.hash);
    let path = tmp_path("membership_merge_commit_fault.db");
    {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&merge_schema()).unwrap();
        let mut pull = merge_pull(SERVER_ID, &checkpoint, DOMINATING_CLOCK);
        pull.blobs.push(RemoteBlob {
            key: blob_key.clone(),
            bytes: checkpoint.bytes.clone(),
        });
        fail_next_commit();
        let rejected = store.remote().page().write(&pull);
        assert!(matches!(rejected, Err(StorageError::Turso(_))));
        assert!(rows(&store).is_empty());
        assert!(store.id().list("issues").unwrap().is_empty());
        assert!(store
            .remote()
            .membership()
            .read("issues:merge:{}")
            .unwrap()
            .is_empty());
        assert_eq!(
            store.remote().cursor().read("issues:merge:{}").unwrap(),
            None
        );
        assert_eq!(store.blob().read(&blob_key).unwrap(), None);
        assert!(store.clock().read().unwrap() < DOMINATING_CLOCK);
    }
    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&merge_schema()).unwrap();
    assert!(rows(&reopened).is_empty());
    assert!(reopened.id().list("issues").unwrap().is_empty());
    assert_eq!(reopened.blob().read(&blob_key).unwrap(), None);
}

#[test]
#[allow(clippy::too_many_lines)]
fn applied_push_settlement_is_one_crash_atomic_state() {
    let path = tmp_path("push_applied_atomic.db");
    let mutation_id = "push-applied-atomic";
    let local_id = "issues|11111111111111111111111111111111";
    let committed;
    {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&merge_schema()).unwrap();
        store
            .schedule()
            .write(&ScheduledJob {
                job_id: "schedule:applied".into(),
                kind: ScheduledFunctionKind::Mutation,
                name: "issues:scheduled".into(),
                args: "{}".into(),
                due_time: 100,
                state: ScheduledState::Pending,
                created_time: 1,
                updated_time: 1,
            })
            .unwrap();
        committed = store
            .doc()
            .commit(
                WriteBatch {
                    doc_writes: vec![DocWrite {
                        table: "issues".into(),
                        id: local_id.into(),
                        data: r#"{"title":"local"}"#.into(),
                        cols: vec![("status".into(), ColValue::Text("open".into()))],
                        creation_time: 1.0,
                    }],
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "issues".into(),
                            document_id: local_id.into(),
                        },
                        field: "body".into(),
                        seed: None,
                        operation: MergeOperation::TextSplice {
                            index: 0,
                            delete: 0,
                            insert: "accepted".into(),
                        },
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .unwrap();
        store
            .remote()
            .envelope()
            .write(
                mutation_id,
                committed.commit_seq,
                &serde_json::json!({
                    "mutationId": mutation_id,
                    "merge": [{
                        "effectId": committed.merge_ops[0].effect_id,
                        "actorId": committed.merge_ops[0].actor_id,
                        "table": committed.merge_ops[0].table,
                        "rowId": committed.merge_ops[0].row_id,
                        "field": committed.merge_ops[0].field,
                        "kind": committed.merge_ops[0].kind.as_wire(),
                        "hash": committed.merge_ops[0].hash,
                        "intent": committed.merge_ops[0].intent,
                    }],
                    "revisionCheckpoints": [],
                })
                .to_string(),
                2,
            )
            .unwrap();

        fail_next_commit();
        let failed = store.remote().settlement().write(&applied_settlement(
            mutation_id,
            committed.commit_seq,
            local_id,
            &committed.merge_ops[0],
        ));
        assert!(
            matches!(failed, Err(StorageError::Turso(_))),
            "unexpected settlement result: {failed:?}"
        );
        assert_applied_settlement_before(&store, mutation_id, local_id);
    }

    {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&merge_schema()).unwrap();
        assert_applied_settlement_before(&store, mutation_id, local_id);
        store
            .remote()
            .settlement()
            .write(&applied_settlement(
                mutation_id,
                committed.commit_seq,
                local_id,
                &committed.merge_ops[0],
            ))
            .unwrap();
        assert_applied_settlement_after(&store, local_id);
    }

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&merge_schema()).unwrap();
    assert_applied_settlement_after(&reopened, local_id);
}

fn applied_settlement(
    mutation_id: &str,
    commit_seq: i64,
    local_id: &str,
    effect: &MergeWireOp,
) -> RemoteSettlementWrite {
    RemoteSettlementWrite {
        mutation_id: mutation_id.into(),
        expected_commit_seq: commit_seq,
        now_ms: 3,
        outcome: RemoteSettlementOutcome::Applied {
            ids: vec![RemoteIdMapping {
                table: "issues".into(),
                server_document_id: SERVER_ID.into(),
                local_document_id: local_id.into(),
            }],
            schedules: vec![RemoteScheduleMapping {
                local_id: "schedule:applied".into(),
                server_id: "hosted:schedule:applied".into(),
            }],
            projections: vec![AuthoritativeRow {
                table: "issues".into(),
                local_document_id: Some(local_id.into()),
                server_document_id: SERVER_ID.into(),
                plain_hash: "plain:accepted".into(),
                projection_hash: "projection:accepted".into(),
                current_root_id: None,
                current_node_id: None,
                row: Some(format!(
                    r#"{{"_id":"{SERVER_ID}","_creationTime":1,"status":"open","title":"accepted","body":"accepted"}}"#
                )),
                logical_clock: Some(100.0),
                received_time: 3,
            }],
            merge: vec![MergeRemoteWrite {
                table: "issues".into(),
                id: local_id.into(),
                field: "body".into(),
                kind: MergeFieldKind::Text,
                effect_id: effect.effect_id.clone(),
                payload: effect.payload.clone(),
                hash: effect.hash.clone(),
            }],
        },
    }
}

fn assert_applied_settlement_before(store: &EmbeddedStore, mutation_id: &str, local_id: &str) {
    assert_eq!(
        store.schedule().list().unwrap()[0].state,
        ScheduledState::Pending
    );
    assert!(store.id().read("issues", local_id).unwrap().is_none());
    let epoch = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", local_id, "body"))
        .unwrap()
        .unwrap()
        .epoch;
    let effect = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", local_id, "body"), epoch, None, 8)
        .unwrap()
        .entries
        .pop()
        .unwrap();
    assert_eq!(effect.status, MergeEffectStatus::Pending);
    assert!(effect.append_cursor.is_none());
    assert_eq!(
        store
            .origin()
            .page()
            .read(1, None, 1_000)
            .unwrap()
            .records
            .iter()
            .filter(|record| record.kind == OriginKind::MergeEffect as i64)
            .count(),
        1,
        "the pending effect has one causal origin before settlement"
    );
    assert_eq!(store.probe().dirty_heads().unwrap().len(), 1);
    assert_eq!(store.remote().envelope().list(10).unwrap().len(), 1);
    assert!(store.remote().envelope().list(10).unwrap()[0].contains(mutation_id));
}

fn assert_applied_settlement_after(store: &EmbeddedStore, local_id: &str) {
    assert_eq!(
        store.schedule().list().unwrap()[0].state,
        ScheduledState::Complete
    );
    assert_eq!(
        store
            .id()
            .read("issues", local_id)
            .unwrap()
            .unwrap()
            .convex_id(),
        Some(SERVER_ID)
    );
    assert_eq!(rows(store)[0]["title"], "accepted");
    let effect = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", local_id, "body"), 0, None, 8)
        .map(|page| page.entries)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(effect.status, MergeEffectStatus::Accepted);
    assert!(effect.append_cursor.is_none());
    assert!(
        !store
            .origin()
            .page()
            .read(1, None, 1_000)
            .unwrap()
            .records
            .iter()
            .any(|record| record.kind == OriginKind::MergeEffect as i64),
        "successful settlement retires the exact causal effect origin"
    );
    assert!(store.probe().dirty_heads().unwrap().is_empty());
    assert!(store.remote().envelope().list(10).unwrap().is_empty());
}

fn batched_splice_settlement(
    mutation_id: &str,
    commit_seq: i64,
    local_id: &str,
    effects: &[MergeWireOp],
) -> RemoteSettlementWrite {
    RemoteSettlementWrite {
        mutation_id: mutation_id.into(),
        expected_commit_seq: commit_seq,
        now_ms: 3,
        outcome: RemoteSettlementOutcome::Applied {
            ids: Vec::new(),
            schedules: Vec::new(),
            projections: Vec::new(),
            merge: effects
                .iter()
                .map(|effect| MergeRemoteWrite {
                    table: "issues".into(),
                    id: local_id.into(),
                    field: "body".into(),
                    kind: MergeFieldKind::Text,
                    effect_id: effect.effect_id.clone(),
                    payload: effect.payload.clone(),
                    hash: effect.hash.clone(),
                })
                .collect(),
        },
    }
}

fn batched_splice_store(
    path: &std::path::Path,
    mutation_id: &str,
    local_id: &str,
) -> (EmbeddedStore, Vec<MergeWireOp>, i64) {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&merge_schema()).unwrap();
    let committed = store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".into(),
                    id: local_id.into(),
                    data: r#"{"title":"local"}"#.into(),
                    cols: vec![("status".into(), ColValue::Text("open".into()))],
                    creation_time: 1.0,
                }],
                merge_ops: ["one", "two", "three"]
                    .into_iter()
                    .map(|insert| MergeOp {
                        row: RowKey {
                            table: "issues".into(),
                            document_id: local_id.into(),
                        },
                        field: "body".into(),
                        seed: None,
                        operation: MergeOperation::TextSplice {
                            index: 0,
                            delete: 0,
                            insert: insert.into(),
                        },
                    })
                    .collect(),
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    assert_eq!(
        committed.merge_ops.len(),
        3,
        "one mutation batching three splices into one field produces three distinct effects"
    );
    store
        .remote()
        .envelope()
        .write(
            mutation_id,
            committed.commit_seq,
            &serde_json::json!({
                "mutationId": mutation_id,
                "merge": committed
                    .merge_ops
                    .iter()
                    .map(|op| serde_json::json!({
                        "effectId": op.effect_id,
                        "actorId": op.actor_id,
                        "table": op.table,
                        "rowId": op.row_id,
                        "field": op.field,
                        "kind": op.kind.as_wire(),
                        "hash": op.hash,
                        "intent": op.intent,
                    }))
                    .collect::<Vec<_>>(),
                "revisionCheckpoints": [],
            })
            .to_string(),
            2,
        )
        .unwrap();
    let commit_seq = committed.commit_seq;
    (store, committed.merge_ops, commit_seq)
}

#[test]
fn settlement_accepts_an_effect_batch_on_one_field_without_placing_it() {
    let path = tmp_path("push_batched_splices_accepted.db");
    let local_id = "issues|22222222222222222222222222222222";
    let (store, effects, commit_seq) = batched_splice_store(&path, "push-batched", local_id);
    store
        .remote()
        .settlement()
        .write(&batched_splice_settlement(
            "push-batched",
            commit_seq,
            local_id,
            &effects,
        ))
        .unwrap();
    let held = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", local_id, "body"), 0, None, 8)
        .map(|page| page.entries)
        .unwrap();
    assert_eq!(
        held.iter()
            .filter(|effect| effect.status == MergeEffectStatus::Accepted)
            .count(),
        3,
        "a settlement says the deployment applied the effects; their cursors come with a pull"
    );
    assert!(
        !store
            .merge()
            .field(FieldAt::new("issues", local_id, "body"))
            .has_pending()
            .unwrap(),
        "accepted effects no longer hold the push lane"
    );
}

#[test]
fn settlement_rejects_a_repeated_effect_id_on_one_field() {
    let path = tmp_path("push_batched_splices_repeated.db");
    let local_id = "issues|33333333333333333333333333333333";
    let (store, effects, commit_seq) = batched_splice_store(&path, "push-repeated", local_id);
    let repeated = vec![effects[0].clone(), effects[1].clone(), effects[0].clone()];
    let rejected = store
        .remote()
        .settlement()
        .write(&batched_splice_settlement(
            "push-repeated",
            commit_seq,
            local_id,
            &repeated,
        ));
    assert!(
        matches!(rejected, Err(StorageError::Unsatisfiable(ref message))
            if message.contains("invalid or duplicate merge effect")),
        "unexpected settlement result: {rejected:?}"
    );
}

#[test]
fn rejected_push_settlement_is_one_crash_atomic_state() {
    let path = tmp_path("push_rejected_atomic.db");
    let mutation_id = "push-rejected-atomic";
    let local_id;
    let commit_seq;
    {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&schema()).unwrap();
        store
            .remote()
            .page()
            .write(&snapshot(
                "issues:rejected:{}",
                vec![member(SERVER_ID)],
                vec![projection(SERVER_ID, "server base", 1.0, 1)],
                "cursor:rejected",
                1,
            ))
            .unwrap();
        local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
        store
            .schedule()
            .write(&ScheduledJob {
                job_id: "schedule:rejected".into(),
                kind: ScheduledFunctionKind::Mutation,
                name: "issues:scheduled".into(),
                args: "{}".into(),
                due_time: 100,
                state: ScheduledState::Pending,
                created_time: 1,
                updated_time: 1,
            })
            .unwrap();
        commit_seq = store
            .doc()
            .commit(
                doc_writes(vec![DocWrite {
                    table: "issues".into(),
                    id: local_id.clone(),
                    data: r#"{"title":"local rejected"}"#.into(),
                    cols: vec![("status".into(), ColValue::Text("open".into()))],
                    creation_time: 1.0,
                }]),
                &CommitOptions::default(),
            )
            .unwrap()
            .commit_seq;
        store
            .remote()
            .envelope()
            .write(
                mutation_id,
                commit_seq,
                &serde_json::json!({
                    "mutationId": mutation_id,
                    "merge": [],
                    "revisionCheckpoints": [],
                })
                .to_string(),
                2,
            )
            .unwrap();

        fail_next_commit();
        let failed = store.remote().settlement().write(&rejected_settlement(
            mutation_id,
            commit_seq,
            &local_id,
        ));
        assert!(
            matches!(failed, Err(StorageError::Turso(_))),
            "unexpected settlement result: {failed:?}"
        );
        assert_rejected_settlement_before(&store, mutation_id, &local_id);
    }

    {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&schema()).unwrap();
        assert_rejected_settlement_before(&store, mutation_id, &local_id);
        let result = store
            .remote()
            .settlement()
            .write(&rejected_settlement(mutation_id, commit_seq, &local_id))
            .unwrap();
        assert_eq!(result.projection.reroots.len(), 1);
        assert_rejected_settlement_after(&store, &local_id);
    }

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema()).unwrap();
    assert_rejected_settlement_after(&reopened, &local_id);
}

#[test]
#[allow(clippy::too_many_lines)]
fn rejected_local_resurrection_deletes_the_carried_tombstone_projection() {
    let store = EmbeddedStore::open(
        tmp_path("push_rejected_resurrection.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    store
        .remote()
        .page()
        .write(&snapshot(
            "issues:resurrection:{}",
            vec![member(SERVER_ID)],
            vec![projection(SERVER_ID, "present", 1.0, 1)],
            "cursor:present",
            1,
        ))
        .unwrap();
    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    let delete_seq = store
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
        .unwrap()
        .commit_seq;
    store
        .remote()
        .envelope()
        .write("settle-tombstone", delete_seq, "{}", 2)
        .unwrap();
    let mut tombstone = projection(SERVER_ID, "gone", 2.0, 2);
    tombstone.local_document_id = Some(local_id.clone());
    tombstone.row = None;
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "settle-tombstone".into(),
            expected_commit_seq: delete_seq,
            now_ms: 2,
            outcome: RemoteSettlementOutcome::Applied {
                ids: vec![],
                schedules: vec![],
                projections: vec![tombstone],
                merge: vec![],
            },
        })
        .unwrap();
    assert!(store
        .origin()
        .page()
        .read(1, None, 1_000)
        .unwrap()
        .records
        .iter()
        .any(|record| record.kind == OriginKind::RemoteProjection as i64));

    let commit_seq = store
        .doc()
        .commit(
            doc_writes(vec![DocWrite {
                table: "issues".into(),
                id: local_id.clone(),
                data: r#"{"title":"resurrected"}"#.into(),
                cols: vec![("status".into(), ColValue::Text("open".into()))],
                creation_time: 2.0,
            }]),
            &CommitOptions::default(),
        )
        .unwrap()
        .commit_seq;
    store
        .remote()
        .envelope()
        .write("reject-resurrection", commit_seq, "{}", 2)
        .unwrap();
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "reject-resurrection".into(),
            expected_commit_seq: commit_seq,
            now_ms: 3,
            outcome: RemoteSettlementOutcome::Rejected {
                schedules: vec![],
                targets: vec![RemoteRowTarget {
                    table: "issues".into(),
                    local_document_id: local_id.clone(),
                    server_rev_id: None,
                    retain: false,
                }],
                projections: vec![],
            },
        })
        .unwrap();

    assert!(rows(&store).is_empty());
    assert!(!store
        .origin()
        .page()
        .read(1, None, 1_000)
        .unwrap()
        .records
        .iter()
        .any(|record| record.kind == OriginKind::RemoteProjection as i64));
}

fn rejected_settlement(
    mutation_id: &str,
    commit_seq: i64,
    local_id: &str,
) -> RemoteSettlementWrite {
    RemoteSettlementWrite {
        mutation_id: mutation_id.into(),
        expected_commit_seq: commit_seq,
        now_ms: 3,
        outcome: RemoteSettlementOutcome::Rejected {
            schedules: vec!["schedule:rejected".into()],
            targets: vec![RemoteRowTarget {
                table: "issues".into(),
                local_document_id: local_id.into(),
                server_rev_id: Some("rev:rejected".into()),
                retain: true,
            }],
            projections: Vec::new(),
        },
    }
}

fn assert_rejected_settlement_before(store: &EmbeddedStore, mutation_id: &str, local_id: &str) {
    assert_eq!(rows(store)[0]["title"], "local rejected");
    assert_eq!(store.probe().dirty_heads().unwrap().len(), 1);
    assert_eq!(
        store.schedule().list().unwrap()[0].state,
        ScheduledState::Pending
    );
    assert!(store
        .rev()
        .read(&RowKey {
            table: "issues".into(),
            document_id: local_id.into(),
        })
        .unwrap()
        .iter()
        .all(|revision| !matches!(revision.lifecycle, RevLifecycle::Archived(_))));
    assert!(store.remote().envelope().list(10).unwrap()[0].contains(mutation_id));
}

fn assert_rejected_settlement_after(store: &EmbeddedStore, local_id: &str) {
    assert_eq!(rows(store)[0]["title"], "server base");
    assert!(store.probe().dirty_heads().unwrap().is_empty());
    assert_eq!(
        store.schedule().list().unwrap()[0].state,
        ScheduledState::Failed
    );
    let revisions = store
        .rev()
        .read(&RowKey {
            table: "issues".into(),
            document_id: local_id.into(),
        })
        .unwrap();
    assert_eq!(
        revisions
            .iter()
            .filter(|revision| matches!(revision.lifecycle, RevLifecycle::Archived(_)))
            .count(),
        1
    );
    assert!(revisions.iter().any(|revision| matches!(
        &revision.lifecycle,
        RevLifecycle::Archived(metadata)
            if metadata.server_rev_id.as_deref() == Some("rev:rejected")
    )));
    assert!(store.remote().envelope().list(10).unwrap().is_empty());
}

#[test]
fn older_rejection_preserves_a_newer_dirty_head_and_updates_its_server_base() {
    let path = tmp_path("push_rejected_older.db");
    let mutation_id = "push-rejected-older";
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
        .remote()
        .page()
        .write(&snapshot(
            "issues:rejected-older:{}",
            vec![member(SERVER_ID)],
            vec![projection(SERVER_ID, "server base", 1.0, 1)],
            "cursor:rejected-older",
            1,
        ))
        .unwrap();
    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    let older = store
        .doc()
        .commit(
            doc_writes(vec![DocWrite {
                table: "issues".into(),
                id: local_id.clone(),
                data: r#"{"title":"older local"}"#.into(),
                cols: vec![("status".into(), ColValue::Text("open".into()))],
                creation_time: 1.0,
            }]),
            &CommitOptions::default(),
        )
        .unwrap();
    store
        .remote()
        .envelope()
        .write(mutation_id, older.commit_seq, "{}", 2)
        .unwrap();
    let newer = store
        .doc()
        .commit(
            doc_writes(vec![DocWrite {
                table: "issues".into(),
                id: local_id.clone(),
                data: r#"{"title":"newer local"}"#.into(),
                cols: vec![("status".into(), ColValue::Text("open".into()))],
                creation_time: 1.0,
            }]),
            &CommitOptions::default(),
        )
        .unwrap();
    let mut authoritative = projection(SERVER_ID, "new server base", 2.0, 3);
    authoritative.local_document_id = Some(local_id.clone());

    let result = store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: mutation_id.into(),
            expected_commit_seq: older.commit_seq,
            now_ms: 3,
            outcome: RemoteSettlementOutcome::Rejected {
                schedules: Vec::new(),
                targets: vec![RemoteRowTarget {
                    table: "issues".into(),
                    local_document_id: local_id.clone(),
                    server_rev_id: None,
                    retain: false,
                }],
                projections: vec![authoritative],
            },
        })
        .unwrap();

    assert!(result.projection.reroots.is_empty());
    assert_eq!(rows(&store)[0]["title"], "newer local");
    let dirty = store.probe().dirty_heads().unwrap();
    assert_eq!(dirty.len(), 1);
    assert_eq!(dirty[0].updated_commit_seq, newer.commit_seq);
    let projection = store
        .remote()
        .doc()
        .read("issues", &local_id)
        .unwrap()
        .unwrap();
    assert!(projection
        .server_row
        .as_deref()
        .is_some_and(|row| row.contains("new server base")));
    assert!(store.remote().envelope().list(10).unwrap().is_empty());
}

#[test]
fn rejected_merge_settlement_restores_the_accepted_opaque_state() {
    let path = tmp_path("push_rejected_merge.db");
    let mutation_id = "push-rejected-merge";
    let checkpoint = text_checkpoint("remote");
    let local_id;
    {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&merge_schema()).unwrap();
        store
            .remote()
            .page()
            .write(&merge_pull(SERVER_ID, &checkpoint, 1.0))
            .unwrap();
        local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
        let committed = store
            .doc()
            .commit(
                WriteBatch {
                    doc_writes: vec![DocWrite {
                        table: "issues".into(),
                        id: local_id.clone(),
                        data: r#"{"title":"local"}"#.into(),
                        cols: vec![("status".into(), ColValue::Text("open".into()))],
                        creation_time: 1.0,
                    }],
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "issues".into(),
                            document_id: local_id.clone(),
                        },
                        field: "body".into(),
                        seed: None,
                        operation: MergeOperation::TextSplice {
                            index: 6,
                            delete: 0,
                            insert: "-local".into(),
                        },
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .unwrap();
        let commit_seq = committed.commit_seq;
        assert_eq!(rows(&store)[0]["body"], "remote-local");
        store
            .remote()
            .envelope()
            .write(
                mutation_id,
                commit_seq,
                &serde_json::json!({
                    "mutationId": mutation_id,
                    "merge": [{
                        "effectId": committed.merge_ops[0].effect_id,
                        "actorId": committed.merge_ops[0].actor_id,
                        "table": committed.merge_ops[0].table,
                        "rowId": committed.merge_ops[0].row_id,
                        "field": committed.merge_ops[0].field,
                        "kind": committed.merge_ops[0].kind.as_wire(),
                        "hash": committed.merge_ops[0].hash,
                        "intent": committed.merge_ops[0].intent,
                    }],
                    "revisionCheckpoints": [],
                })
                .to_string(),
                2,
            )
            .unwrap();
        let result = store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                mutation_id: mutation_id.into(),
                expected_commit_seq: commit_seq,
                now_ms: 3,
                outcome: RemoteSettlementOutcome::Rejected {
                    schedules: Vec::new(),
                    targets: vec![RemoteRowTarget {
                        table: "issues".into(),
                        local_document_id: local_id.clone(),
                        server_rev_id: None,
                        retain: true,
                    }],
                    projections: Vec::new(),
                },
            })
            .unwrap();
        assert_eq!(result.projection.reroots.len(), 1);
        assert_rejected_merge_base(&store, &local_id);
    }

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&merge_schema()).unwrap();
    assert_rejected_merge_base(&reopened, &local_id);
}

fn assert_rejected_merge_base(store: &EmbeddedStore, local_id: &str) {
    assert_eq!(rows(store)[0]["body"], "remote");
    let value = store
        .merge()
        .field(FieldAt::new("issues", local_id, "body"))
        .value(MergeFieldKind::Text)
        .unwrap()
        .expect("field value");
    assert_eq!(value.as_json(), &serde_json::json!("remote"));
    let epoch = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", local_id, "body"))
        .unwrap()
        .unwrap()
        .epoch;
    let effect = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", local_id, "body"), epoch, None, 8)
        .unwrap()
        .entries
        .pop()
        .unwrap();
    assert_eq!(effect.status, MergeEffectStatus::Rejected);
    assert!(store.probe().dirty_heads().unwrap().is_empty());
}

const PROJECTED_SERVER_ID: &str = "m575pnjjhzf95ze91djp5v26b188xred";

/// A retained entry the server could only match one of its two rows whole: index 0 is the row the
/// handler returned verbatim, index 1 the row it reshaped, which lands inlined in the skeleton and
/// therefore never appears in `resultRows`.
fn projected_result(key: &str, whole: &str, projected: &str, revision: usize) -> ResultEntry {
    let paths = serde_json::to_vec(&serde_json::json!([{
        "path": "/0",
        "table": "issues",
        "rowId": whole,
    }]))
    .unwrap();
    let skeleton = serde_json::to_vec(&serde_json::json!([
        null,
        {"_id": projected, "_creationTime": 1, "title": "projected"},
    ]))
    .unwrap();
    ResultEntry {
        key: key.into(),
        function: "issues:list".into(),
        args: "{}".into(),
        schema_hash: "schema".into(),
        module_hash: "module".into(),
        skeleton,
        paths,
        skeleton_hash: format!("{key}:{revision}"),
        clock: f64::from(u32::try_from(revision).unwrap()),
    }
}

#[test]
fn a_projected_row_the_retained_result_inlines_keeps_its_projection() {
    let store = EmbeddedStore::open(
        tmp_path("membership_projected_edges.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();

    let mut page = snapshot(
        "issues:list:{}",
        vec![member(SERVER_ID), member(PROJECTED_SERVER_ID)],
        vec![
            projection(SERVER_ID, "whole", 1.0, 1),
            projection(PROJECTED_SERVER_ID, "projected", 1.0, 1),
        ],
        "list:1",
        1,
    );
    page.result = Some(Box::new(projected_result(
        "result:list",
        SERVER_ID,
        PROJECTED_SERVER_ID,
        1,
    )));
    store.remote().page().write(&page).unwrap();
    assert_eq!(rows(&store).len(), 2);

    let narrowing = store
        .remote()
        .page()
        .write(&snapshot(
            "issues:list:{}",
            vec![member(SERVER_ID)],
            Vec::new(),
            "list:2",
            2,
        ))
        .unwrap();

    let entry = store.result().read("result:list").unwrap().unwrap();
    let inlined = String::from_utf8(entry.skeleton).unwrap();
    assert!(
        inlined.contains(PROJECTED_SERVER_ID),
        "the retained entry still carries the projected row's hosted id"
    );
    assert!(
        store
            .id()
            .local()
            .read("issues", PROJECTED_SERVER_ID)
            .unwrap()
            .is_some(),
        "the hosted id the retained skeleton carries still has a local twin"
    );
    assert_eq!(
        narrowing.projection_deleted, 0,
        "a row the retained entry inlines is not reclaimable"
    );
    assert_eq!(rows(&store).len(), 2);
}

#[test]
fn clear_removes_durable_subscription_memberships() {
    let store =
        EmbeddedStore::open(tmp_path("membership_clear.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();

    store
        .remote()
        .page()
        .write(&snapshot(
            "issues:list:{}",
            vec![member(SERVER_ID)],
            vec![projection(SERVER_ID, "kept", 1.0, 1)],
            "list:1",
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

/// A settlement places this replica's own effect at a server cursor; it says nothing about the
/// other authors' effects appended before it. Observation of the server tail advances only by
/// pulling it, so a page planned before the settlement — carrying the peer's effect under an
/// older accepted cursor — is still new history here and must be imported, not dropped.
#[test]
fn a_settlement_does_not_advance_observation_past_unseen_peer_effects() {
    let checkpoint = text_checkpoint("remote");
    let peer = text_increment(&checkpoint);
    let store = EmbeddedStore::open(
        tmp_path("membership_merge_settlement_observation.db")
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
        .write(&merge_pull(SERVER_ID, &checkpoint, 1.0))
        .unwrap();
    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();

    let committed = store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".into(),
                        document_id: local_id.clone(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: MergeOperation::TextSplice {
                        index: 0,
                        delete: 0,
                        insert: "L".into(),
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    let own = &committed.merge_ops[0];
    store
        .remote()
        .envelope()
        .write(
            "mutation:own",
            committed.commit_seq,
            &serde_json::json!({ "mutationId": "mutation:own", "merge": [{
                "effectId": own.effect_id, "actorId": own.actor_id, "table": own.table,
                "rowId": own.row_id, "field": own.field, "kind": own.kind.as_wire(),
                "hash": own.hash, "intent": own.intent,
            }], "revisionCheckpoints": [] })
            .to_string(),
            2,
        )
        .unwrap();
    // The peer's effect landed at cursor 1 before this replica's push was accepted at cursor 2.
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "mutation:own".into(),
            expected_commit_seq: committed.commit_seq,
            now_ms: 3,
            outcome: RemoteSettlementOutcome::Applied {
                ids: vec![],
                schedules: vec![],
                projections: vec![],
                merge: vec![MergeRemoteWrite {
                    table: "issues".into(),
                    id: local_id.clone(),
                    field: "body".into(),
                    kind: MergeFieldKind::Text,
                    effect_id: own.effect_id.clone(),
                    payload: own.payload.clone(),
                    hash: own.hash.clone(),
                }],
            },
        })
        .unwrap();
    let manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .unwrap()
        .unwrap();
    assert_eq!(
        manifest.accepted_cursor, None,
        "a settlement is not an observation of the server tail"
    );

    let mut page = merge_pull(SERVER_ID, &checkpoint, 2.0);
    page.cursor = Some("cursor:tail".into());
    page.merge[0].checkpoint = None;
    page.merge[0].effects = vec![RemoteMergeEffect {
        cursor: "cursor:tail:1".to_owned(),
        ..peer
    }];
    page.merge[0].accepted_cursor = Some("cursor:tail:1".to_owned());
    store.remote().page().write(&page).unwrap();
    assert_peer_effect_imported(&store, &local_id);
}

fn assert_peer_effect_imported(store: &EmbeddedStore, local_id: &str) {
    let body = rows(store)[0]["body"].as_str().unwrap().to_owned();
    assert!(
        body.contains('A') && body.contains('L'),
        "peer effect was lost: {body}"
    );
    assert_eq!(
        store
            .merge()
            .manifest()
            .read(&FieldAt::new("issues", local_id, "body"))
            .unwrap()
            .unwrap()
            .accepted_cursor
            .as_deref(),
        Some("cursor:tail:1")
    );
}

/// Hydrating a field is linear in its history. A settlement changes no held group and a page adds
/// only the effects it carries, so neither may hydrate when the field is already held: both work
/// from the cached field and hand the result back to the cache.
#[test]
#[allow(clippy::too_many_lines)]
fn settlements_and_pages_extend_the_cached_field_without_rehydrating() {
    let checkpoint = text_checkpoint("remote");
    let peer = text_increment(&checkpoint);
    let store = EmbeddedStore::open(
        tmp_path("membership_merge_cached_field.db")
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
        .write(&merge_pull(SERVER_ID, &checkpoint, 1.0))
        .unwrap();
    let local_id = rows(&store)[0]["_id"].as_str().unwrap().to_owned();
    // Read once so the field is held; every write below must build on it.
    assert_eq!(rows(&store)[0]["body"], "remote");
    let warm = merge_hydrations(&store);

    let committed = store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".into(),
                        document_id: local_id.clone(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: MergeOperation::TextSplice {
                        index: 0,
                        delete: 0,
                        insert: "L".into(),
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    let own = &committed.merge_ops[0];
    assert_eq!(
        merge_hydrations(&store),
        warm,
        "a local commit extends the held field instead of hydrating it"
    );
    store
        .remote()
        .envelope()
        .write(
            "mutation:own",
            committed.commit_seq,
            &serde_json::json!({ "mutationId": "mutation:own", "merge": [{
                "effectId": own.effect_id, "actorId": own.actor_id, "table": own.table,
                "rowId": own.row_id, "field": own.field, "kind": own.kind.as_wire(),
                "hash": own.hash, "intent": own.intent,
            }], "revisionCheckpoints": [] })
            .to_string(),
            2,
        )
        .unwrap();
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "mutation:own".into(),
            expected_commit_seq: committed.commit_seq,
            now_ms: 3,
            outcome: RemoteSettlementOutcome::Applied {
                ids: vec![],
                schedules: vec![],
                projections: vec![],
                merge: vec![MergeRemoteWrite {
                    table: "issues".into(),
                    id: local_id.clone(),
                    field: "body".into(),
                    kind: MergeFieldKind::Text,
                    effect_id: own.effect_id.clone(),
                    payload: own.payload.clone(),
                    hash: own.hash.clone(),
                }],
            },
        })
        .unwrap();
    assert_eq!(
        merge_hydrations(&store),
        warm,
        "a settlement extends the held field instead of hydrating it"
    );

    let mut page = merge_pull(SERVER_ID, &checkpoint, 2.0);
    page.cursor = Some("cursor:tail".into());
    page.merge[0].checkpoint = None;
    page.merge[0].effects = vec![RemoteMergeEffect {
        cursor: "cursor:tail:1".to_owned(),
        ..peer
    }];
    page.merge[0].accepted_cursor = Some("cursor:tail:2".to_owned());
    store.remote().page().write(&page).unwrap();
    assert_eq!(
        merge_hydrations(&store),
        warm,
        "a page extends the held field instead of hydrating it"
    );
    let body = rows(&store)[0]["body"].as_str().unwrap().to_owned();
    assert!(body.contains('A') && body.contains('L'), "{body}");
}
