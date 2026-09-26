use crate::support;
use storage::{EmbeddedStore, ResultEntry, StoreSchema, TableDef, TablePlacement};
use support::read_doc;

fn schema(hash: char) -> StoreSchema {
    StoreSchema {
        hash: hash.to_string().repeat(64),
        setup_hash: String::new(),
        tables: vec![
            TableDef {
                name: "preferences".to_owned(),
                placement: TablePlacement::Device,
                columns: vec![],
                merge_fields: vec![],
                local_fields: vec![],
                document: None,
                indexes: vec![],
            },
            TableDef {
                name: "issues".to_owned(),
                placement: TablePlacement::Replicated,
                columns: vec![],
                merge_fields: vec![],
                local_fields: vec![],
                document: None,
                indexes: vec![],
            },
        ],
    }
}

fn complete_queue_policy(store: &EmbeddedStore, generation: i64, policy: &str) {
    let mut request = policy.to_owned();
    loop {
        if store
            .migration()
            .policy()
            .write(generation, &request)
            .unwrap()
        {
            return;
        }
        r#"{"collectComplete":true,"thresholds":[]}"#.clone_into(&mut request);
    }
}

/// The stored form of a retained entry the page transaction owned: the addresses the pull carried,
/// plus the membership that page disclosed.
fn owned(entry: &ResultEntry, members: &[&str]) -> ResultEntry {
    let rows = std::str::from_utf8(&entry.paths).unwrap();
    let members = members
        .iter()
        .map(|server_id| format!(r#"{{"table":"issues","rowId":"{server_id}"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    ResultEntry {
        paths: format!(r#"{{"rows":{rows},"members":[{members}]}}"#).into_bytes(),
        ..entry.clone()
    }
}

fn commit_candidate(
    store: &EmbeddedStore,
    schema: &StoreSchema,
    generation: i64,
) -> Result<(), storage::StorageError> {
    complete_queue_policy(
        store,
        generation,
        r#"{"collectComplete":true,"thresholds":[]}"#,
    );
    support::cutover_migration(store, schema, generation)
}

fn write_remote_view(store: &EmbeddedStore, local_id: &str, server_id: &str, result: &ResultEntry) {
    store
        .remote()
        .page()
        .write(&storage::RemotePageWrite {
            subscription: "issues:list:{}".to_owned(),
            members: vec![storage::RemoteMember {
                table: "issues".to_owned(),
                server_document_id: server_id.to_owned(),
            }],
            projections: vec![storage::AuthoritativeRow {
                table: "issues".to_owned(),
                local_document_id: Some(local_id.to_owned()),
                server_document_id: server_id.to_owned(),
                plain_hash: "plain:remote".to_owned(),
                projection_hash: "projection:remote".to_owned(),
                current_root_id: Some("root:remote".to_owned()),
                current_node_id: Some("node:remote".to_owned()),
                row: Some(format!(
                    r#"{{"_id":"{server_id}","_creationTime":1,"value":"offline"}}"#
                )),
                logical_clock: Some(7.0),
                received_time: 100,
            }],
            merge: vec![],
            blobs: vec![],
            cursor: Some("cursor:remote".to_owned()),
            received_time: 100,
            result: Some(Box::new(result.clone())),
        })
        .unwrap();
}

#[test]
fn remote_authoritative_view_survives_candidate_cutover_without_network() {
    let path = storage::testkit::Scratch::path("migration_remote_view.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    store
        .identity()
        .write("identity:offline", Some(r#"{"subject":"offline"}"#))
        .unwrap();
    let local_id = "issues|11111111111111111111111111111111";
    let server_id = "j575pnjjhzf95ze91djp5v26b188xreb";
    let result = ResultEntry {
        key: "result:issues:list".to_owned(),
        function: "issues:list".to_owned(),
        args: "{}".to_owned(),
        schema_hash: active.hash.clone(),
        module_hash: "module:baseline".to_owned(),
        skeleton: br#"{"items":[null]}"#.to_vec(),
        paths: serde_json::to_vec(&serde_json::json!([{
            "path": "/items/0",
            "table": "issues",
            "rowId": server_id,
        }]))
        .unwrap(),
        skeleton_hash: "skeleton:issues:list".to_owned(),
        clock: 7.0,
    };
    write_remote_view(&store, local_id, server_id, &result);

    let source = store.origin().page().read(1, None, 1_000).unwrap();
    for kind in 14..=17 {
        assert!(source.records.iter().any(|record| record.kind == kind));
    }
    let mut target = active;
    target.setup_hash = "setup:package-only".to_owned();
    let candidate = support::prepare_migration(&store, &target).unwrap();
    let carried = store
        .origin()
        .page()
        .read(candidate.candidate_generation, None, 1_000)
        .unwrap();
    assert!(carried
        .records
        .iter()
        .filter(|record| (14..=17).contains(&record.kind))
        .all(|record| record.flags == 0));
    support::bind_migration(&store, &target, candidate.candidate_generation).unwrap();
    store
        .migration()
        .complete(candidate.candidate_generation)
        .unwrap();
    store.migration().unbind().unwrap();
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();

    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:list:{}")
            .unwrap()
            .as_deref(),
        Some("cursor:remote")
    );
    assert_eq!(
        store
            .remote()
            .member()
            .list("issues:list:{}")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        read_doc(&store, "issues", local_id).unwrap()["value"],
        "offline"
    );
    assert_eq!(
        store.result().read(&result.key).unwrap(),
        Some(owned(&result, &[server_id]))
    );
    assert_eq!(store.identity().read().unwrap().0, "identity:offline");
    assert_eq!(store.origin().page().read(1, None, 1_000).unwrap(), source);
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&target).unwrap();
    assert_eq!(reopened.identity().read().unwrap().0, "identity:offline");
    assert_eq!(
        read_doc(&reopened, "issues", local_id).unwrap()["value"],
        "offline"
    );
    assert_eq!(
        reopened
            .remote()
            .cursor()
            .read("issues:list:{}")
            .unwrap()
            .as_deref(),
        Some("cursor:remote")
    );
}

#[test]
fn public_contract_persists_a_monotonic_leader_fence() {
    let path = storage::testkit::Scratch::path("migration_public_leader_fence.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    assert_eq!(store.fence().write().unwrap(), "1");
    assert_eq!(store.fence().write().unwrap(), "2");
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema('0')).unwrap();
    assert_eq!(reopened.fence().write().unwrap(), "3");
}

#[test]
fn deleting_remote_subscription_deletes_its_carried_cursor_membership_and_projection() {
    let path = storage::testkit::Scratch::path("migration_remote_delete.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    let local_id = "issues|22222222222222222222222222222222";
    let server_id = "k575pnjjhzf95ze91djp5v26b188xreb";
    store
        .remote()
        .page()
        .write(&storage::RemotePageWrite {
            subscription: "issues:deleted".to_owned(),
            members: vec![storage::RemoteMember {
                table: "issues".to_owned(),
                server_document_id: server_id.to_owned(),
            }],
            projections: vec![storage::AuthoritativeRow {
                table: "issues".to_owned(),
                local_document_id: Some(local_id.to_owned()),
                server_document_id: server_id.to_owned(),
                plain_hash: "plain:deleted".to_owned(),
                projection_hash: "projection:deleted".to_owned(),
                current_root_id: None,
                current_node_id: None,
                row: Some(format!(r#"{{"_id":"{server_id}","_creationTime":1}}"#)),
                logical_clock: Some(1.0),
                received_time: 10,
            }],
            merge: vec![],
            blobs: vec![],
            cursor: Some("cursor:deleted".to_owned()),
            received_time: 10,
            result: None,
        })
        .unwrap();
    store
        .remote()
        .subscription()
        .delete("issues:deleted", 20)
        .unwrap();
    let records = store.origin().page().read(1, None, 1_000).unwrap().records;
    assert!(!records
        .iter()
        .any(|record| (14..=17).contains(&record.kind)));
}

#[test]
fn carried_cursor_cannot_publish_without_its_projection_and_source_stays_active() {
    let path = storage::testkit::Scratch::path("migration_remote_cursor_guard.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    let local_id = "issues|33333333333333333333333333333333";
    let server_id = "m575pnjjhzf95ze91djp5v26b188xreb";
    store
        .remote()
        .page()
        .write(&storage::RemotePageWrite {
            subscription: "issues:guard".to_owned(),
            members: vec![storage::RemoteMember {
                table: "issues".to_owned(),
                server_document_id: server_id.to_owned(),
            }],
            projections: vec![storage::AuthoritativeRow {
                table: "issues".to_owned(),
                local_document_id: Some(local_id.to_owned()),
                server_document_id: server_id.to_owned(),
                plain_hash: "plain:guard".to_owned(),
                projection_hash: "projection:guard".to_owned(),
                current_root_id: None,
                current_node_id: None,
                row: Some(format!(r#"{{"_id":"{server_id}","_creationTime":1}}"#)),
                logical_clock: Some(1.0),
                received_time: 10,
            }],
            merge: vec![],
            blobs: vec![],
            cursor: Some("cursor:guard".to_owned()),
            received_time: 10,
            result: None,
        })
        .unwrap();
    let target = schema('1');
    let candidate = support::prepare_migration(&store, &target).unwrap();
    let projection = store
        .origin()
        .page()
        .read(candidate.candidate_generation, None, 1_000)
        .unwrap()
        .records
        .into_iter()
        .find(|record| record.kind == 14)
        .unwrap();
    store
        .migration()
        .disposition()
        .write(
            candidate.candidate_generation,
            &projection.identity_key,
            projection.kind,
            &projection.record_key,
            "bad-migration",
            "attempted projection quarantine",
            false,
        )
        .unwrap();
    let error = commit_candidate(&store, &target, candidate.candidate_generation).unwrap_err();
    assert!(error.to_string().contains("has no carried projection"));
    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:guard")
            .unwrap()
            .as_deref(),
        Some("cursor:guard")
    );
    assert!(read_doc(&store, "issues", local_id).is_some());
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one linear scenario reads best unsplit"
)]
fn result_only_cursor_cannot_publish_without_every_disclosed_projection() {
    let path = storage::testkit::Scratch::path("migration_result_projection_guard.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    let local_id = "issues|44444444444444444444444444444444";
    let server_id = "n575pnjjhzf95ze91djp5v26b188xreb";
    let result = ResultEntry {
        key: "result:projection-guard".to_owned(),
        function: "issues:read".to_owned(),
        args: "{}".to_owned(),
        schema_hash: active.hash,
        module_hash: "module:guard".to_owned(),
        skeleton: br#"{"value":null}"#.to_vec(),
        paths: serde_json::to_vec(&serde_json::json!([{
            "path": "/value",
            "table": "issues",
            "rowId": server_id,
        }]))
        .unwrap(),
        skeleton_hash: "skeleton:projection-guard".to_owned(),
        clock: 1.0,
    };
    let projection = storage::AuthoritativeRow {
        table: "issues".to_owned(),
        local_document_id: Some(local_id.to_owned()),
        server_document_id: server_id.to_owned(),
        plain_hash: "plain:result-guard".to_owned(),
        projection_hash: "projection:result-guard".to_owned(),
        current_root_id: None,
        current_node_id: None,
        row: Some(format!(r#"{{"_id":"{server_id}","_creationTime":1}}"#)),
        logical_clock: Some(1.0),
        received_time: 10,
    };
    store
        .remote()
        .page()
        .write(&storage::RemotePageWrite {
            subscription: "issues:result-projection-guard".to_owned(),
            members: vec![storage::RemoteMember {
                table: "issues".to_owned(),
                server_document_id: server_id.to_owned(),
            }],
            projections: vec![projection],
            merge: vec![],
            blobs: vec![],
            cursor: Some("cursor:member-seed".to_owned()),
            received_time: 9,
            result: None,
        })
        .unwrap();
    store
        .remote()
        .page()
        .write(&storage::RemotePageWrite {
            subscription: "issues:result-projection-guard".to_owned(),
            members: vec![],
            projections: vec![],
            merge: vec![],
            blobs: vec![],
            cursor: Some("cursor:projection-guard".to_owned()),
            received_time: 10,
            result: Some(Box::new(result.clone())),
        })
        .unwrap();

    let target = schema('1');
    let candidate = support::prepare_migration(&store, &target).unwrap();
    let projection = store
        .origin()
        .page()
        .read(candidate.candidate_generation, None, 1_000)
        .unwrap()
        .records
        .into_iter()
        .find(|record| record.kind == 14)
        .unwrap();
    store
        .migration()
        .disposition()
        .write(
            candidate.candidate_generation,
            &projection.identity_key,
            projection.kind,
            &projection.record_key,
            "bad-result-migration",
            "attempted result projection quarantine",
            false,
        )
        .unwrap();

    let error = commit_candidate(&store, &target, candidate.candidate_generation).unwrap_err();
    assert!(error
        .to_string()
        .contains("references missing projection issues:"));
    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:result-projection-guard")
            .unwrap()
            .as_deref(),
        Some("cursor:projection-guard")
    );
    assert_eq!(
        store.result().read(&result.key).unwrap(),
        Some(owned(&result, &[]))
    );
    assert!(read_doc(&store, "issues", local_id).is_some());
}

#[test]
fn cursorless_result_paths_are_cache_only_and_do_not_claim_projection_dependencies() {
    let path = storage::testkit::Scratch::path("migration_cursorless_result_paths.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    let result = ResultEntry {
        key: "result:cursorless".to_owned(),
        function: "issues:read".to_owned(),
        args: "{}".to_owned(),
        schema_hash: active.hash,
        module_hash: "module:cursorless".to_owned(),
        skeleton: br#"{"value":null}"#.to_vec(),
        paths: serde_json::to_vec(&serde_json::json!([{
            "path": "/value",
            "table": "issues",
            "rowId": "n575pnjjhzf95ze91djp5v26b188xreb",
        }]))
        .unwrap(),
        skeleton_hash: "skeleton:cursorless".to_owned(),
        clock: 1.0,
    };
    store
        .remote()
        .page()
        .write(&storage::RemotePageWrite {
            subscription: "issues:cursorless-result".to_owned(),
            members: vec![],
            projections: vec![],
            merge: vec![],
            blobs: vec![],
            cursor: None,
            received_time: 10,
            result: Some(Box::new(result.clone())),
        })
        .unwrap();

    let target = schema('1');
    let candidate = support::prepare_migration(&store, &target).unwrap();
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();
    assert_eq!(
        store.result().read(&result.key).unwrap(),
        Some(owned(&result, &[]))
    );
    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:cursorless-result")
            .unwrap(),
        None,
        "a cursorless cache entry cannot publish a carried cursor"
    );
}

#[test]
fn queue_policy_rejects_an_oversized_threshold_page_at_the_store_boundary() {
    let path = storage::testkit::Scratch::path("migration_queue_threshold_limit.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    let target = schema('1');
    let candidate = support::prepare_migration(&store, &target).unwrap();
    let thresholds = (0..257)
        .map(|ordinal| {
            serde_json::json!({
                "identityKey": format!("identity:{ordinal}"),
                "commitSeq": ordinal,
            })
        })
        .collect::<Vec<_>>();
    let error = store
        .migration()
        .policy()
        .write(
            candidate.candidate_generation,
            &serde_json::json!({
                "collectComplete": false,
                "thresholds": thresholds,
            })
            .to_string(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("at most 256 thresholds"));
}

#[test]
fn completed_setup_resumes_at_finalization_and_can_be_deleted_later() {
    let path = storage::testkit::Scratch::path("migration_setup_complete.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();

    let mut target = schema('0');
    target.setup_hash = "setup:complete".to_owned();
    let candidate = support::prepare_migration(&store, &target).unwrap();
    assert!(!candidate.setup_complete);
    support::bind_migration(&store, &target, candidate.candidate_generation).unwrap();
    store
        .migration()
        .complete(candidate.candidate_generation)
        .unwrap();
    store.migration().unbind().unwrap();
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let resumed = support::prepare_migration(&reopened, &target).unwrap();
    assert!(resumed.resumed);
    assert!(resumed.setup_complete);
    commit_candidate(&reopened, &target, resumed.candidate_generation).unwrap();

    let deleted = support::prepare_migration(&reopened, &active).unwrap();
    assert!(!deleted.required);
    reopened.setup(&active).unwrap();
}

#[test]
fn one_native_runtime_owns_a_physical_store_for_its_lifetime() {
    let path = storage::testkit::Scratch::path("migration_owner.db");
    let owner = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let error = EmbeddedStore::open(path.to_str().unwrap(), "", "")
        .err()
        .unwrap();
    assert!(error.is_transient());
    drop(owner);
    EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
}

fn wire_schema(hash: char, setup_hash: &str, drop_legacy: bool) -> StoreSchema {
    let string = serde_json::json!({ "type": "string" });
    let document = |field: &str| {
        serde_json::json!({
            "type": "object",
            "value": { field: { "fieldType": string, "optional": false } },
        })
    };
    let mut tables = vec![serde_json::json!({
        "name": "issues",
        "placement": "replicated",
        "columns": [],
        "mergeFields": [],
        "localFields": if drop_legacy {
            serde_json::json!([])
        } else {
            serde_json::json!([{ "field": "draft", "validator": string }])
        },
        "document": document("value"),
        "indexes": [],
    })];
    if !drop_legacy {
        tables.insert(
            0,
            serde_json::json!({
                "name": "preferences",
                "placement": "device",
                "columns": [],
                "mergeFields": [],
                "localFields": [],
                "document": document("value"),
                "indexes": [],
            }),
        );
    }
    serde_json::from_value(serde_json::json!({
        "hash": hash.to_string().repeat(64),
        "setupHash": setup_hash,
        "tables": tables,
    }))
    .unwrap()
}

/// The wire schema TypeScript sends carries a per-table `document` validator and a per-local-field
/// `validator`; the candidate reports the stored source schema back, and the setup workspace is
/// built from that report. A table or local field the target no longer declares has no target copy
/// to fall back on, so anything this round trip drops is unrecoverable on the TypeScript side.
#[test]
fn migration_source_schema_carries_document_and_local_field_validators() {
    let path = storage::testkit::Scratch::path("migration_source_schema_validators.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&wire_schema('0', "", false)).unwrap();

    let target = wire_schema('1', "setup:drop-legacy", true);
    let candidate = support::prepare_migration(&store, &target).unwrap();
    assert!(candidate.required);
    let source = serde_json::to_value(&candidate.source_schema).unwrap();
    let table = |name: &str| {
        source["tables"]
            .as_array()
            .unwrap()
            .iter()
            .find(|table| table["name"] == name)
            .unwrap()
            .clone()
    };

    assert_eq!(
        table("preferences")["document"],
        serde_json::json!({
            "type": "object",
            "value": { "value": { "fieldType": { "type": "string" }, "optional": false } },
        }),
    );
    assert_eq!(
        table("issues")["localFields"],
        serde_json::json!([{ "field": "draft", "validator": { "type": "string" } }]),
    );
}

fn device_schema(hash: char, indexed: bool) -> StoreSchema {
    let device = |name: &str, indexed: bool| TableDef {
        name: name.to_owned(),
        placement: TablePlacement::Device,
        columns: if indexed {
            vec![storage::ColumnDef {
                name: "kind".to_owned(),
                field: None,
            }]
        } else {
            vec![]
        },
        merge_fields: vec![],
        local_fields: vec![],
        document: None,
        indexes: if indexed {
            vec![storage::IndexDef {
                name: "by_kind".to_owned(),
                fields: vec!["kind".to_owned()],
                columns: None,
            }]
        } else {
            vec![]
        },
    };
    StoreSchema {
        hash: hash.to_string().repeat(64),
        setup_hash: String::new(),
        tables: vec![device("notes", indexed), device("preferences", false)],
    }
}

#[test]
fn device_rows_carry_across_a_migration_that_indexes_them() {
    let path = storage::testkit::Scratch::path("migration_device_rows.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&device_schema('0', false)).unwrap();
    let note = |row: usize| storage::DocWrite {
        table: "notes".to_owned(),
        id: format!("notes|{row:032}"),
        data: serde_json::json!({"kind": format!("k{}", row % 7), "row": row}).to_string(),
        cols: vec![],
        creation_time: store.clock().read().unwrap(),
    };
    for start in (0..1_100).step_by(250) {
        store
            .doc()
            .commit(
                support::doc_writes((start..(start + 250).min(1_100)).map(note).collect()),
                &support::device_options(),
            )
            .unwrap();
    }
    store
        .doc()
        .commit(
            support::doc_writes(vec![storage::DocWrite {
                table: "preferences".to_owned(),
                id: "preferences|1".to_owned(),
                data: r#"{"theme":"dark"}"#.to_owned(),
                cols: vec![],
                creation_time: store.clock().read().unwrap(),
            }]),
            &support::device_options(),
        )
        .unwrap();

    let target = device_schema('1', true);
    let candidate = support::prepare_migration(&store, &target).unwrap();
    assert!(candidate.required);
    support::bind_migration(&store, &target, candidate.candidate_generation).unwrap();
    store
        .migration()
        .complete(candidate.candidate_generation)
        .unwrap();
    store.migration().unbind().unwrap();
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();

    let all = support::paged_ids(
        &store,
        &storage::ReadSpec {
            table: "notes".to_owned(),
            ..storage::ReadSpec::default()
        },
        200,
    );
    assert_eq!(
        all,
        (0..1_100)
            .map(|row| format!("notes|{row:032}"))
            .collect::<Vec<_>>()
    );
    let kind = support::paged_ids(
        &store,
        &storage::ReadSpec {
            table: "notes".to_owned(),
            index: Some("by_kind".to_owned()),
            bounds: Some(vec![storage::Bound::Eq {
                value: storage::ColValue::Text("k3".to_owned()),
            }]),
            ..storage::ReadSpec::default()
        },
        50,
    );
    assert_eq!(
        kind,
        (0..1_100)
            .filter(|row| row % 7 == 3)
            .map(|row| format!("notes|{row:032}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        read_doc(&store, "preferences", "preferences|1").unwrap()["theme"],
        "dark"
    );
}
