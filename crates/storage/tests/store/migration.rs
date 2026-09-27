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
        // The two generations' validators name different fields, so each keeps its rows under
        // another shape and migration re-encodes every row it copies.
        document: Some(if indexed {
            serde_json::json!({"type": "object", "value": {
                "kind": {"fieldType": {"type": "string"}, "optional": false},
                "theme": {"fieldType": {"type": "string"}, "optional": true},
            }})
        } else {
            serde_json::json!({"type": "object", "value": {
                "row": {"fieldType": {"type": "number"}, "optional": false},
                "zone": {"fieldType": {"type": "string"}, "optional": true},
            }})
        }),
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
        data: storage::testkit::data(
            &serde_json::json!({"kind": format!("k{}", row % 7), "row": row}).to_string(),
        ),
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
                data: storage::testkit::data(r#"{"theme":"dark"}"#),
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
    let note = read_doc(&store, "notes", &format!("notes|{:032}", 1_003)).unwrap();
    assert_eq!(
        (&note["kind"], &note["row"]),
        (&serde_json::json!("k2"), &serde_json::json!(1_003))
    );
}

fn local_field_schema(hash: char) -> StoreSchema {
    StoreSchema {
        hash: hash.to_string().repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "notes".to_owned(),
            placement: TablePlacement::Replicated,
            columns: vec![],
            merge_fields: vec![],
            local_fields: vec![storage::LocalFieldDef {
                field: "draft".to_owned(),
                validator: None,
            }],
            document: None,
            indexes: vec![],
        }],
    }
}

/// The local fields a candidate's origin log lists, as the target contract's checks read them.
fn candidate_local_fields(store: &EmbeddedStore, generation: i64) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cursor = None;
    loop {
        let page = store
            .origin()
            .page()
            .read(generation, cursor.as_ref(), 512)
            .unwrap();
        for record in page.records.iter().filter(|record| record.kind == 3) {
            let value: serde_json::Value = serde_json::from_slice(&record.payload).unwrap();
            fields.push(format!("{}={}", value["id"], value["value"]));
        }
        match page.cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    fields.sort();
    fields
}

#[test]
fn local_fields_carry_across_migrations_with_and_without_their_row() {
    let path = storage::testkit::Scratch::path("migration_local_fields.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&local_field_schema('0')).unwrap();
    store
        .doc()
        .commit(
            support::doc_writes(vec![storage::DocWrite {
                table: "notes".to_owned(),
                id: "notes|1".to_owned(),
                data: storage::testkit::data(r#"{"title":"pulled"}"#),
                cols: vec![],
                creation_time: store.clock().read().unwrap(),
            }]),
            &support::remote_options(),
        )
        .unwrap();
    store
        .doc()
        .commit(
            storage::WriteBatch {
                local_field_writes: ["notes|1", "notes|2"]
                    .iter()
                    .map(|id| storage::LocalFieldWrite {
                        table: "notes".to_owned(),
                        id: (*id).to_owned(),
                        field: "draft".to_owned(),
                        value: serde_json::json!(format!("draft of {id}")),
                    })
                    .collect(),
                ..storage::WriteBatch::default()
            },
            &support::device_options(),
        )
        .unwrap();
    let expected = vec![
        r#""notes|1"="draft of notes|1""#.to_owned(),
        r#""notes|2"="draft of notes|2""#.to_owned(),
    ];
    for hash in ['1', '2'] {
        let target = local_field_schema(hash);
        let candidate = support::prepare_migration(&store, &target).unwrap();
        assert!(candidate.required);
        assert_eq!(
            candidate_local_fields(&store, candidate.candidate_generation),
            expected,
            "the candidate's contract checks do not see every local field"
        );
        commit_candidate(&store, &target, candidate.candidate_generation).unwrap();
    }
}

fn with_drafts(hash: char, indexed: bool) -> StoreSchema {
    let mut schema = device_schema(hash, indexed);
    let mut drafts = local_field_schema(hash).tables.remove(0);
    "drafts".clone_into(&mut drafts.name);
    schema.tables.push(drafts);
    schema
}

/// What a setup writes into its candidate before first publication is only in the candidate:
/// finalization keeps it and publishes it, device rows and device fields alike, over what the
/// source held.
#[test]
fn a_setup_s_device_rows_and_fields_survive_finalization() {
    let path = storage::testkit::Scratch::path("migration_setup_writes.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&with_drafts('0', false)).unwrap();
    let note = |row: usize, text: &str| storage::DocWrite {
        table: "notes".to_owned(),
        id: format!("notes|{row:032}"),
        data: storage::testkit::data(&serde_json::json!({"kind": text, "row": row}).to_string()),
        cols: vec![],
        creation_time: store.clock().read().unwrap(),
    };
    store
        .doc()
        .commit(
            support::doc_writes((0..3).map(|row| note(row, "source")).collect()),
            &support::device_options(),
        )
        .unwrap();
    let draft = |id: &str, value: &str| storage::LocalFieldWrite {
        table: "drafts".to_owned(),
        id: id.to_owned(),
        field: "draft".to_owned(),
        value: serde_json::json!(value),
    };
    store
        .doc()
        .commit(
            storage::WriteBatch {
                local_field_writes: vec![draft("drafts|1", "source")],
                ..storage::WriteBatch::default()
            },
            &support::device_options(),
        )
        .unwrap();

    let mut target = with_drafts('1', true);
    target.setup_hash = "setup:writes".to_owned();
    let candidate = support::prepare_migration(&store, &target).unwrap();
    support::bind_migration(&store, &target, candidate.candidate_generation).unwrap();
    let mut setup = support::doc_writes(vec![note(1, "setup"), note(3, "setup")]);
    setup.deletes = vec![storage::DeleteIn {
        table: "notes".to_owned(),
        id: format!("notes|{:032}", 2),
    }];
    setup.local_field_writes = vec![draft("drafts|1", "setup"), draft("drafts|2", "setup")];
    store
        .doc()
        .commit(setup, &support::device_options())
        .unwrap();
    store
        .migration()
        .complete(candidate.candidate_generation)
        .unwrap();
    store.migration().unbind().unwrap();
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();

    let kinds: Vec<(String, String)> = (0..4)
        .filter_map(|row| {
            read_doc(&store, "notes", &format!("notes|{row:032}")).map(|doc| {
                (
                    doc["row"].to_string(),
                    doc["kind"].as_str().unwrap().to_owned(),
                )
            })
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("0".to_owned(), "source".to_owned()),
            ("1".to_owned(), "setup".to_owned()),
            ("3".to_owned(), "setup".to_owned()),
        ]
    );
    let setup_kind = support::paged_ids(
        &store,
        &storage::ReadSpec {
            table: "notes".to_owned(),
            index: Some("by_kind".to_owned()),
            bounds: Some(vec![storage::Bound::Eq {
                value: storage::ColValue::Text("setup".to_owned()),
            }]),
            ..storage::ReadSpec::default()
        },
        50,
    );
    assert_eq!(
        setup_kind,
        vec![format!("notes|{:032}", 1), format!("notes|{:032}", 3)]
    );
    let again = support::prepare_migration(&store, &with_drafts('2', true)).unwrap();
    assert_eq!(
        candidate_local_fields(&store, again.candidate_generation),
        vec![
            r#""drafts|1"="setup""#.to_owned(),
            r#""drafts|2"="setup""#.to_owned(),
        ]
    );
}

/// Reopening a store its schema already describes is judged on the stored contract's bytes: the
/// layout's manifests are digested once per process and the stored schema manifest is never
/// parsed, however many times the store opens, and the store is set up by the preparation alone.
#[test]
fn reopening_a_store_at_its_schema_digests_no_layout_and_parses_no_manifest() {
    use storage::testkit::{LAYOUT_DIGESTS, MANIFEST_PARSES};
    let path = storage::testkit::Scratch::path("migration_reopen_current.db");
    let path = path.to_str().unwrap();
    let schema = schema('c');
    let store = EmbeddedStore::open(path, "", "").unwrap();
    assert!(!store.migration().prepare(&schema).unwrap().required);
    store.close().unwrap();
    let counted = || {
        (
            LAYOUT_DIGESTS.with(std::cell::Cell::get),
            MANIFEST_PARSES.with(std::cell::Cell::get),
        )
    };
    for _ in 0..3 {
        let before = counted();
        let store = EmbeddedStore::open(path, "", "").unwrap();
        let prepared = store.migration().prepare(&schema).unwrap();
        store.fence().write().unwrap();
        assert!(!prepared.required);
        assert_eq!(
            counted(),
            before,
            "a reopen digested a layout or parsed the manifest"
        );
        store.close().unwrap();
    }
}

/// How many queue-policy records the store holds, in every generation.
fn policy_records(store: &EmbeddedStore) -> usize {
    store.origin_count(13).unwrap()
}

/// Law: a candidate's queue-policy records are temporary. Once its policy completes the store
/// holds none of them, and its cleanup deletes a full page (256) of them a step, however they
/// spread across identities: hundreds of identities holding a threshold each, and one whose queued
/// mutation left hundreds of markers.
#[test]
fn queue_policy_cleanup_deletes_every_policy_record_a_full_page_a_step() {
    const IDENTITIES: usize = 300;
    const INSERTS: usize = 300;
    const PAGE: usize = 256;
    let path = storage::testkit::Scratch::path("migration_policy_cleanup.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "writer").unwrap();
    store.setup(&schema('0')).unwrap();
    let inserts: Vec<String> = (0..INSERTS).map(|at| format!("local:{at:04}")).collect();
    storage::testkit::envelope_write(
        &store,
        "m-queued",
        1,
        &serde_json::json!({"mutationId": "m-queued", "commitSeq": 1, "localInserts": inserts})
            .to_string(),
        1,
    )
    .unwrap();
    let generation = support::prepare_migration(&store, &schema('1'))
        .unwrap()
        .candidate_generation;
    let policy = |complete: bool, identities: &[String]| {
        let thresholds: Vec<_> = identities
            .iter()
            .map(|identity| serde_json::json!({"identityKey": identity, "commitSeq": 1}))
            .collect();
        store
            .migration()
            .policy()
            .write(
                generation,
                &serde_json::json!({"collectComplete": complete, "thresholds": thresholds})
                    .to_string(),
            )
            .unwrap()
    };
    let mut identities: Vec<String> = (0..IDENTITIES)
        .map(|at| format!("identity:{at:03}"))
        .collect();
    identities.push("writer".to_owned());
    assert!(!policy(false, &identities[..150]));
    let mut done = policy(true, &identities[150..]);
    let mut most = policy_records(&store);
    let mut removed = Vec::new();
    for _ in 0..64 {
        if done {
            break;
        }
        let before = policy_records(&store);
        done = policy(true, &[]);
        let after = policy_records(&store);
        most = most.max(after);
        if after < before {
            removed.push((before, before - after));
        }
    }
    assert!(done, "the queue policy never completed");
    assert_eq!(most, IDENTITIES + 1 + INSERTS);
    assert_eq!(
        policy_records(&store),
        0,
        "a policy record outlived the policy"
    );
    for (held, step) in &removed {
        assert_eq!(
            *step,
            PAGE.min(*held),
            "a cleanup step deleted {step} of {held}"
        );
    }
}

/// Law: deleting an old generation sweeps exactly the payloads no record references: every
/// orphan goes, however many pages of payloads there are, every referenced payload stays, and each
/// step that deletes payloads reports how many.
#[test]
fn deleting_a_generation_sweeps_exactly_the_unreferenced_payloads() {
    const FILES: usize = 600;
    const KEPT: usize = 50;
    let path = storage::testkit::Scratch::path("migration_payload_sweep.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    let before = support::payloads(&store);
    for index in 0..FILES {
        support::file_write(
            &store,
            &format!("file-{index:04}"),
            format!("bytes {index}").as_bytes(),
        );
    }
    assert_eq!(support::payloads(&store), before + FILES);
    for index in KEPT..FILES {
        store.file().delete(&format!("file-{index:04}")).unwrap();
    }
    let target = schema('1');
    let candidate = support::prepare_migration(&store, &target).unwrap();
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();
    let old = *store
        .migration()
        .prepare(&target)
        .unwrap()
        .deleted_generations
        .first()
        .expect("the old generation to delete");
    let mut steps = 0;
    loop {
        steps += 1;
        assert!(steps <= 64, "deleting the old generation never finished");
        let held = support::payloads(&store);
        let step = store.migration().delete().step(old).unwrap();
        let swept = held - support::payloads(&store);
        if swept > 0 {
            assert_eq!(
                step.records, swept,
                "a sweep step misreported its deletions"
            );
        }
        if step.done {
            break;
        }
    }
    assert_eq!(support::payloads(&store), before + KEPT);
    for index in 0..KEPT {
        assert!(store
            .file()
            .read(&format!("file-{index:04}"))
            .unwrap()
            .is_some());
    }
}
