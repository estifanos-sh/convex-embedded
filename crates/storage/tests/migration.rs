#![cfg(feature = "testkit")]

use storage::testkit::{doc_writes, fail_next_commit, read_doc, tmp_path};
use storage::{
    ArchivedRev, ColValue, CommitChanges, CommitMutation, CommitOptions, CommitPush, CommitSource,
    DeleteIn, DocWrite, EmbeddedStore, FileMetadata, FileStore, MutationCall, OriginKind,
    ResultEntry, RevKey, RevLifecycle, RevState, RowKey, ScheduledFunctionKind, ScheduledJob,
    ScheduledState, StoreSchema, TableDef, TablePlacement, WriteBatch,
};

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

fn options(source: CommitSource) -> CommitOptions {
    CommitOptions {
        source,
        mutation: CommitMutation::None,
        push: None,
        changes: CommitChanges::Include,
        commit_ts: false,
        mutation_result_commit_ts: false,
    }
}

fn write(table: &str, id: &str, value: &str, creation_time: f64) -> DocWrite {
    DocWrite {
        table: table.to_owned(),
        id: id.to_owned(),
        data: format!(r#"{{"value":"{value}"}}"#),
        cols: Vec::<(String, ColValue)>::new(),
        creation_time,
    }
}

fn queue_mutation(store: &EmbeddedStore, ordinal: i64, with_schedule: bool) -> MutationCall {
    let mutation_id = format!("mutation:{ordinal}");
    let call = MutationCall {
        args: "{}".to_owned(),
        mutation_id: mutation_id.clone(),
        name: "issues:update".to_owned(),
    };
    let job_id = format!("job:{ordinal}");
    let schedules = if with_schedule {
        vec![ScheduledJob {
            job_id: job_id.clone(),
            kind: ScheduledFunctionKind::Mutation,
            name: "issues:followup".to_owned(),
            args: "{}".to_owned(),
            due_time: 100 + ordinal,
            state: ScheduledState::Pending,
            created_time: 80 + ordinal,
            updated_time: 80 + ordinal,
        }]
    } else {
        Vec::new()
    };
    let local_schedules = if with_schedule {
        serde_json::json!([job_id])
    } else {
        serde_json::json!([])
    };
    store
        .doc()
        .commit(
            WriteBatch {
                schedules,
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Local,
                mutation: CommitMutation::Terminal {
                    call: call.clone(),
                    result: "null".to_owned(),
                    fresh: true,
                },
                push: Some(CommitPush {
                    mutation_id,
                    json: serde_json::json!({
                        "mutationId": call.mutation_id,
                        "mutationTime": 80 + ordinal,
                        "afterImages": [{
                            "content": "value",
                            "table": "issues",
                            "rowId": format!("issues:{ordinal}"),
                            "value": { "value": ordinal.to_string() },
                        }],
                        "merge": [],
                        "localInserts": [],
                        "localSchedules": local_schedules,
                    })
                    .to_string(),
                    now_ms: 80 + ordinal,
                    after_images_commit_ts: false,
                }),
                changes: CommitChanges::Include,
                commit_ts: false,
                mutation_result_commit_ts: false,
            },
        )
        .unwrap();
    call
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

fn retry_wounded_disposition_write(store: &EmbeddedStore, generation: i64) {
    let device = store
        .origin()
        .page()
        .read(generation, None, 1_000)
        .unwrap()
        .records
        .into_iter()
        .find(|record| record.kind == OriginKind::DeviceDocument as i64)
        .unwrap();
    fail_next_commit();
    assert!(store
        .migration()
        .disposition()
        .write(
            generation,
            &device.identity_key,
            device.kind,
            &device.record_key,
            "wound-matrix",
            "test quarantine",
            false,
        )
        .is_err());
    store
        .migration()
        .disposition()
        .write(
            generation,
            &device.identity_key,
            device.kind,
            &device.record_key,
            "wound-matrix",
            "test quarantine",
            false,
        )
        .unwrap();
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
    storage::testkit::cutover_migration(store, schema, generation)
}

fn delete_generation(store: &EmbeddedStore, generation: i64) {
    while !store.migration().delete().step(generation).unwrap().done {}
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
    let path = tmp_path("migration_remote_view.db");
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
    let mut target = active.clone();
    target.setup_hash = "setup:package-only".to_owned();
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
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
    storage::testkit::bind_migration(&store, &target, candidate.candidate_generation).unwrap();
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
fn physical_contract_separates_setup_plan_and_publishes_it_with_candidate_cutover() {
    let path = tmp_path("migration_physical_contract_setup_plan.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let mut current = schema('0');
    current.setup_hash = "setup:one".to_owned();
    // First install seeds an empty base generation, then carries setup through the ordinary
    // candidate path rather than putting it in the durable StoreContract.
    let candidate = storage::testkit::prepare_migration(&store, &current).unwrap();
    if candidate.required {
        storage::testkit::bind_migration(&store, &current, candidate.candidate_generation).unwrap();
        store
            .migration()
            .complete(candidate.candidate_generation)
            .unwrap();
        store.migration().unbind().unwrap();
        commit_candidate(&store, &current, candidate.candidate_generation).unwrap();
    }
    let contract = store.probe().contract().read().unwrap();
    assert_eq!(contract.app_schema_hash, current.hash);
    assert_eq!(contract.bootstrap_layout_hash.len(), 64);
    let contract_json = serde_json::to_value(&contract).unwrap();
    assert!(contract_json.get("bootstrapLayoutHash").is_some());
    assert_eq!(contract.generation_layout_hash.len(), 64);
    assert!(contract.setup_hash.is_none());
    assert_eq!(store.probe().setup_hash().unwrap(), "setup:one");

    let mut next = current.clone();
    next.setup_hash = "setup:two".to_owned();
    assert!(store.setup(&next).is_err());
    let candidate = storage::testkit::prepare_migration(&store, &next).unwrap();
    assert!(candidate.required);
    storage::testkit::bind_migration(&store, &next, candidate.candidate_generation).unwrap();
    store
        .migration()
        .complete(candidate.candidate_generation)
        .unwrap();
    store.migration().unbind().unwrap();
    commit_candidate(&store, &next, candidate.candidate_generation).unwrap();
    assert_eq!(store.probe().setup_hash().unwrap(), "setup:two");
    assert!(store
        .probe()
        .contract()
        .read()
        .unwrap()
        .setup_hash
        .is_none());
}

#[test]
fn public_contract_persists_a_monotonic_leader_fence() {
    let path = tmp_path("migration_public_leader_fence.db");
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
fn public_leader_fence_fails_closed_without_consuming_a_term() {
    let path = tmp_path("migration_public_leader_fence_failures.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();

    for value in [
        b"01".as_slice(),
        b"-1".as_slice(),
        b"not-a-counter".as_slice(),
    ] {
        store.fence().write_raw(value).unwrap();
        assert!(store.fence().write().is_err());
    }
    store
        .fence()
        .write_raw(i64::MAX.to_string().as_bytes())
        .unwrap();
    assert!(store.fence().write().is_err());
    store.fence().delete().unwrap();
    assert!(store.fence().write().is_err());

    store.fence().write_raw(b"0").unwrap();
    fail_next_commit();
    assert!(store.fence().write().is_err());
    assert_eq!(store.fence().write().unwrap(), "1");
}

#[test]
fn deleting_remote_subscription_deletes_its_carried_cursor_membership_and_projection() {
    let path = tmp_path("migration_remote_delete.db");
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
    let path = tmp_path("migration_remote_cursor_guard.db");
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
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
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
fn carried_cursor_cannot_publish_with_different_retained_result_content() {
    let path = tmp_path("migration_remote_result_guard.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    let result = ResultEntry {
        key: "result:guard".to_owned(),
        function: "issues:list".to_owned(),
        args: "{}".to_owned(),
        schema_hash: active.hash.clone(),
        module_hash: "module:guard".to_owned(),
        skeleton: br#"{"items":[]}"#.to_vec(),
        paths: b"[]".to_vec(),
        skeleton_hash: "skeleton:guard".to_owned(),
        clock: 1.0,
    };
    store
        .remote()
        .page()
        .write(&storage::RemotePageWrite {
            subscription: "issues:result-guard".to_owned(),
            members: vec![],
            projections: vec![],
            merge: vec![],
            blobs: vec![],
            cursor: Some("cursor:guard".to_owned()),
            received_time: 10,
            result: Some(Box::new(result.clone())),
        })
        .unwrap();

    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    let carried_result = store
        .origin()
        .page()
        .read(candidate.candidate_generation, None, 1_000)
        .unwrap()
        .records
        .into_iter()
        .find(|record| record.kind == 16)
        .unwrap();
    let mut payload: serde_json::Value = serde_json::from_slice(&carried_result.payload).unwrap();
    payload["clock"] = serde_json::json!(99.0);
    let payload = serde_json::to_vec(&payload).unwrap();
    store
        .origin()
        .payload()
        .write(
            candidate.candidate_generation,
            &carried_result.identity_key,
            carried_result.kind,
            &carried_result.record_key,
            &payload,
        )
        .unwrap();

    let error = commit_candidate(&store, &target, candidate.candidate_generation).unwrap_err();
    assert!(error
        .to_string()
        .contains("does not match retained result result:guard"));
    assert_eq!(
        store
            .remote()
            .cursor()
            .read("issues:result-guard")
            .unwrap()
            .as_deref(),
        Some("cursor:guard")
    );
    assert_eq!(
        store.result().read("result:guard").unwrap(),
        Some(owned(&result, &[]))
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn result_only_cursor_cannot_publish_without_every_disclosed_projection() {
    let path = tmp_path("migration_result_projection_guard.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    let local_id = "issues|44444444444444444444444444444444";
    let server_id = "n575pnjjhzf95ze91djp5v26b188xreb";
    let result = ResultEntry {
        key: "result:projection-guard".to_owned(),
        function: "issues:read".to_owned(),
        args: "{}".to_owned(),
        schema_hash: active.hash.clone(),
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
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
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
    let path = tmp_path("migration_cursorless_result_paths.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    let result = ResultEntry {
        key: "result:cursorless".to_owned(),
        function: "issues:read".to_owned(),
        args: "{}".to_owned(),
        schema_hash: active.hash.clone(),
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
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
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
#[allow(clippy::too_many_lines)]
fn candidate_quarantines_an_incompatible_queue_bundle_before_materialization() {
    let path = tmp_path("migration_candidate.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "preferences",
                "device-1",
                "dark",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();

    let queued_call = MutationCall {
        args: "{}".to_owned(),
        mutation_id: "mutation:queued".to_owned(),
        name: "preferences:update".to_owned(),
    };
    store
        .doc().commit(
            WriteBatch {
                schedules: vec![ScheduledJob {
                    job_id: "job:queued".to_owned(),
                    kind: ScheduledFunctionKind::Mutation,
                    name: "preferences:cleanup".to_owned(),
                    args: "{}".to_owned(),
                    due_time: 100,
                    state: ScheduledState::Pending,
                    created_time: 80,
                    updated_time: 80,
                }],
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Local,
                mutation: CommitMutation::Terminal {
                    call: queued_call.clone(),
                    result: "null".to_owned(),
                    fresh: true,
                },
                push: Some(CommitPush {
                    mutation_id: queued_call.mutation_id.clone(),
                    json: r#"{"mutationId":"mutation:queued","mutationTime":80,"afterImages":[{"content":"value","table":"issues","rowId":"local:queued","value":{"value":"optimistic"},"creationTime":80}],"merge":[],"localInserts":["local:queued"],"localSchedules":["job:queued"]}"#.to_owned(),
                    now_ms: 80,
                    after_images_commit_ts: false,
                }),
                changes: CommitChanges::Include,
                commit_ts: false,
                mutation_result_commit_ts: false,
            },
        )
        .unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "issues",
                "server-1",
                "derived",
                store.clock().read().unwrap(),
            )]),
            &CommitOptions::remote(),
        )
        .unwrap();

    let mut target = schema('1');
    target.tables.retain(|table| table.name != "issues");
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    assert!(candidate.required);
    let (queue_identity, queue_seq) = store
        .origin()
        .page()
        .read(candidate.candidate_generation, None, 100)
        .unwrap()
        .records
        .into_iter()
        .find(|record| record.kind == 5)
        .map(|record| {
            let commit_seq = serde_json::from_slice::<serde_json::Value>(&record.payload).unwrap()
                ["commitSeq"]
                .as_i64()
                .unwrap();
            (record.identity_key, commit_seq)
        })
        .unwrap();
    let policy = serde_json::json!({
        "collectComplete": true,
        "thresholds": [{ "identityKey": queue_identity, "commitSeq": queue_seq }]
    })
    .to_string();
    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "dark"
    );

    complete_queue_policy(&store, candidate.candidate_generation, &policy);
    // Reapplying after a restart is a no-op over the already quarantined bundle.
    assert!(store
        .migration()
        .policy()
        .write(candidate.candidate_generation, &policy,)
        .unwrap());
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();

    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "dark"
    );
    assert!(store.doc().read("issues", "server-1").is_err());
    assert!(store.schedule().list().unwrap().is_empty());
    assert_eq!(
        store.mutation().cache().read(&queued_call).unwrap().status,
        storage::MutationStatus::Committed
    );
    assert!(store.remote().envelope().list(10).unwrap().is_empty());
    assert!(!store
        .origin()
        .page()
        .read(candidate.active_generation, None, 100)
        .unwrap()
        .records
        .is_empty());
}

#[test]
fn queue_policy_keeps_the_compatible_prefix_and_quarantines_the_causal_suffix() {
    let path = tmp_path("migration_queue_suffix.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    let first = queue_mutation(&store, 1, false);
    let second = queue_mutation(&store, 2, true);
    let third = queue_mutation(&store, 3, true);

    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    let records = store
        .origin()
        .page()
        .read(candidate.candidate_generation, None, 200)
        .unwrap()
        .records;
    let (identity_key, threshold) = records
        .iter()
        .filter(|record| record.kind == 5)
        .find_map(|record| {
            let value = serde_json::from_slice::<serde_json::Value>(&record.payload).ok()?;
            (value["mutationId"] == second.mutation_id).then(|| {
                (
                    record.identity_key.clone(),
                    value["commitSeq"].as_i64().unwrap(),
                )
            })
        })
        .unwrap();
    let policy = serde_json::json!({
        "collectComplete": true,
        "thresholds": [{ "identityKey": identity_key, "commitSeq": threshold }]
    })
    .to_string();

    // Persist the threshold and stop before the first association page. Reopening must resume from
    // that original boundary even if later pages have already changed flags on another crash.
    assert!(!store
        .migration()
        .policy()
        .write(candidate.candidate_generation, &policy)
        .unwrap());
    assert!(
        storage::testkit::cutover_migration(&store, &target, candidate.candidate_generation)
            .unwrap_err()
            .to_string()
            .contains("queued-mutation policy has not completed")
    );
    drop(store);
    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let resumed = storage::testkit::prepare_migration(&reopened, &target).unwrap();
    assert!(resumed.resumed);
    complete_queue_policy(
        &reopened,
        resumed.candidate_generation,
        r#"{"collectComplete":true,"thresholds":[]}"#,
    );
    commit_candidate(&reopened, &target, resumed.candidate_generation).unwrap();

    let queue = reopened.remote().envelope().list(10).unwrap();
    assert_eq!(queue.len(), 1);
    assert!(queue[0].contains(&first.mutation_id));
    assert!(reopened.schedule().list().unwrap().is_empty());
    assert_eq!(
        reopened.mutation().cache().read(&first).unwrap().status,
        storage::MutationStatus::Committed
    );
    for call in [&second, &third] {
        assert_eq!(
            reopened.mutation().cache().read(call).unwrap().status,
            storage::MutationStatus::Committed
        );
    }
    let quarantined = reopened
        .origin()
        .page()
        .read(candidate.candidate_generation, None, 200)
        .unwrap()
        .records
        .into_iter()
        .filter(|record| record.kind == 5 && record.flags == 1)
        .collect::<Vec<_>>();
    assert_eq!(quarantined.len(), 2);
    for record in quarantined {
        let wrapper: serde_json::Value = serde_json::from_slice(&record.payload).unwrap();
        assert!(wrapper["priorPayload"]
            .as_str()
            .is_some_and(|value| !value.is_empty()));
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn queue_policy_bounds_one_envelope_fanout_and_resumes_its_subpage() {
    let path = tmp_path("migration_queue_fanout.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    let mutation_id = "mutation:fanout".to_owned();
    let call = MutationCall {
        args: "{}".to_owned(),
        mutation_id: mutation_id.clone(),
        name: "issues:fanout".to_owned(),
    };
    let job_ids = (0..300)
        .map(|ordinal| format!("job:fanout:{ordinal}"))
        .collect::<Vec<_>>();
    let schedules = job_ids
        .iter()
        .enumerate()
        .map(|(ordinal, job_id)| ScheduledJob {
            job_id: job_id.clone(),
            kind: ScheduledFunctionKind::Mutation,
            name: "issues:followup".to_owned(),
            args: "{}".to_owned(),
            due_time: 100 + i64::try_from(ordinal).unwrap(),
            state: ScheduledState::Pending,
            created_time: 80,
            updated_time: 80,
        })
        .collect();
    store
        .doc()
        .commit(
            WriteBatch {
                schedules,
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Local,
                mutation: CommitMutation::Terminal {
                    call: call.clone(),
                    result: "null".to_owned(),
                    fresh: true,
                },
                push: Some(CommitPush {
                    mutation_id,
                    json: serde_json::json!({
                        "mutationId": call.mutation_id,
                        "mutationTime": 80,
                        "afterImages": [],
                        "merge": [],
                        "localInserts": [],
                        "localSchedules": job_ids,
                    })
                    .to_string(),
                    now_ms: 80,
                    after_images_commit_ts: false,
                }),
                changes: CommitChanges::Include,
                commit_ts: false,
                mutation_result_commit_ts: false,
            },
        )
        .unwrap();

    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    let envelope = store
        .origin()
        .page()
        .read(candidate.candidate_generation, None, 1_000)
        .unwrap()
        .records
        .into_iter()
        .find(|record| record.kind == 5)
        .unwrap();
    let commit_seq = serde_json::from_slice::<serde_json::Value>(&envelope.payload).unwrap()
        ["commitSeq"]
        .as_i64()
        .unwrap();
    let policy = serde_json::json!({
        "collectComplete": true,
        "thresholds": [{
            "identityKey": envelope.identity_key,
            "commitSeq": commit_seq,
        }],
    })
    .to_string();
    // Collection only transitions phases. The next call writes exactly one 256-marker subpage,
    // not all 300 derived schedule associations in one transaction.
    assert!(!store
        .migration()
        .policy()
        .write(candidate.candidate_generation, &policy)
        .unwrap());
    assert!(!store
        .migration()
        .policy()
        .write(
            candidate.candidate_generation,
            r#"{"collectComplete":true,"thresholds":[]}"#,
        )
        .unwrap());
    assert_eq!(
        store
            .origin()
            .page()
            .read(candidate.candidate_generation, None, 1_000)
            .unwrap()
            .records
            .into_iter()
            .filter(|record| record.kind == 13)
            .count(),
        257
    );
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let resumed = storage::testkit::prepare_migration(&reopened, &target).unwrap();
    complete_queue_policy(
        &reopened,
        resumed.candidate_generation,
        r#"{"collectComplete":true,"thresholds":[]}"#,
    );
    commit_candidate(&reopened, &target, resumed.candidate_generation).unwrap();
    assert!(reopened.schedule().list().unwrap().is_empty());
    assert!(reopened.remote().envelope().list(10).unwrap().is_empty());
    assert_eq!(
        reopened.mutation().cache().read(&call).unwrap().status,
        storage::MutationStatus::Committed
    );
}

#[test]
fn queue_policy_rejects_an_oversized_threshold_page_at_the_store_boundary() {
    let path = tmp_path("migration_queue_threshold_limit.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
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
fn abandoned_candidate_never_changes_the_active_generation() {
    let path = tmp_path("migration_abandon.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "preferences",
                "device-1",
                "kept",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();
    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    assert_ne!(candidate.active_generation, candidate.candidate_generation);
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema('0')).unwrap();
    assert_eq!(
        read_doc(&reopened, "preferences", "device-1").unwrap()["value"],
        "kept"
    );
}

#[test]
fn bound_candidate_routes_ordinary_document_commits_until_cutover() {
    let path = tmp_path("migration_bound_candidate.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "preferences",
                "device-1",
                "old",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();

    let mut target = schema('0');
    target.setup_hash = "setup:preferences-current".to_owned();
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    assert!(candidate.required);
    storage::testkit::bind_migration(&store, &target, candidate.candidate_generation).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "preferences",
                "device-1",
                "new",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();
    store
        .migration()
        .complete(candidate.candidate_generation)
        .unwrap();
    store.migration().unbind().unwrap();

    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "old"
    );
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();
    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "new"
    );
}

#[test]
fn skipped_release_can_read_a_dropped_table_in_the_candidate_workspace() {
    let path = tmp_path("migration_dropped_table_workspace.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "preferences",
                "device-1",
                "from-skipped-release",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();

    // The app skipped an intermediate release that would have copied preferences into its local
    // issues table; its current target has already removed the legacy table.
    let mut target = schema('1');
    target.tables.retain(|table| table.name != "preferences");
    target
        .tables
        .iter_mut()
        .find(|table| table.name == "issues")
        .unwrap()
        .placement = TablePlacement::Device;
    target.setup_hash = "setup:delete-preferences".to_owned();
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    assert!(candidate.required);
    assert!(candidate
        .source_schema
        .tables
        .iter()
        .any(|table| table.name == "preferences"));

    let mut workspace = target.clone();
    workspace.tables.push(
        candidate
            .source_schema
            .tables
            .iter()
            .find(|table| table.name == "preferences")
            .unwrap()
            .clone(),
    );
    storage::testkit::bind_migration(&store, &workspace, candidate.candidate_generation).unwrap();
    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "from-skipped-release"
    );
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "issues",
                "copied-1",
                "from-skipped-release",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![],
                local_field_writes: vec![],
                local_field_deletes: vec![],
                merge_ops: vec![],
                merge_restores: vec![],
                deletes: vec![DeleteIn {
                    table: "preferences".to_owned(),
                    id: "device-1".to_owned(),
                }],
                fresh_ids: vec![],
                data_only_ids: vec![],
                commit_ts_doc_writes: vec![],
                commit_ts_local_field_writes: vec![],
                id_mappings: vec![],
                schedules: vec![],
            },
            &options(CommitSource::Device),
        )
        .unwrap();
    store
        .migration()
        .complete(candidate.candidate_generation)
        .unwrap();
    store.migration().unbind().unwrap();

    // The active generation still has the legacy data until atomic cutover.
    assert!(read_doc(&store, "issues", "copied-1").is_none());
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();
    assert_eq!(
        read_doc(&store, "issues", "copied-1").unwrap()["value"],
        "from-skipped-release"
    );
}

#[test]
fn resumed_setup_does_not_recopy_origins_over_transformed_or_deleted_records() {
    let path = tmp_path("migration_setup_resume_origin_copy.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "preferences",
                "device-1",
                "legacy",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();

    let mut target = schema('1');
    target.tables.retain(|table| table.name != "preferences");
    target
        .tables
        .iter_mut()
        .find(|table| table.name == "issues")
        .unwrap()
        .placement = TablePlacement::Device;
    target.setup_hash = "setup:resume-origin-copy".to_owned();
    let first = storage::testkit::prepare_migration(&store, &target).unwrap();
    let mut workspace = target.clone();
    workspace.tables.push(
        first
            .source_schema
            .tables
            .iter()
            .find(|table| table.name == "preferences")
            .unwrap()
            .clone(),
    );
    storage::testkit::bind_migration(&store, &workspace, first.candidate_generation).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "issues",
                "copied-1",
                "transformed",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![],
                local_field_writes: vec![],
                local_field_deletes: vec![],
                merge_ops: vec![],
                merge_restores: vec![],
                deletes: vec![DeleteIn {
                    table: "preferences".to_owned(),
                    id: "device-1".to_owned(),
                }],
                fresh_ids: vec![],
                data_only_ids: vec![],
                commit_ts_doc_writes: vec![],
                commit_ts_local_field_writes: vec![],
                id_mappings: vec![],
                schedules: vec![],
            },
            &options(CommitSource::Device),
        )
        .unwrap();
    store.migration().unbind().unwrap();
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let resumed = storage::testkit::prepare_migration(&reopened, &target).unwrap();
    assert!(resumed.resumed);
    assert_eq!(resumed.candidate_generation, first.candidate_generation);
    storage::testkit::bind_migration(&reopened, &workspace, resumed.candidate_generation).unwrap();
    assert!(read_doc(&reopened, "preferences", "device-1").is_none());
    assert_eq!(
        read_doc(&reopened, "issues", "copied-1").unwrap()["value"],
        "transformed"
    );
}

#[test]
fn completed_setup_resumes_at_finalization_and_can_be_deleted_later() {
    let path = tmp_path("migration_setup_complete.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();

    let mut target = schema('0');
    target.setup_hash = "setup:complete".to_owned();
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    assert!(!candidate.setup_complete);
    storage::testkit::bind_migration(&store, &target, candidate.candidate_generation).unwrap();
    store
        .migration()
        .complete(candidate.candidate_generation)
        .unwrap();
    store.migration().unbind().unwrap();
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let resumed = storage::testkit::prepare_migration(&reopened, &target).unwrap();
    assert!(resumed.resumed);
    assert!(resumed.setup_complete);
    commit_candidate(&reopened, &target, resumed.candidate_generation).unwrap();

    let deleted = storage::testkit::prepare_migration(&reopened, &active).unwrap();
    assert!(!deleted.required);
    reopened.setup(&active).unwrap();
}

#[test]
fn setup_bearing_candidate_cannot_publish_without_setup_completion() {
    let path = tmp_path("migration_setup_required.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write("preferences", "device-1", "active", 1.0)]),
            &options(CommitSource::Device),
        )
        .unwrap();

    let mut target = active.clone();
    target.setup_hash = "setup:required".to_owned();
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    let error = commit_candidate(&store, &target, candidate.candidate_generation).unwrap_err();

    assert!(error.to_string().contains("app setup has not completed"));
    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "active"
    );
    assert!(
        !storage::testkit::prepare_migration(&store, &target)
            .unwrap()
            .setup_complete
    );
}

#[test]
fn every_candidate_transaction_is_retryable_across_deterministic_commit_wounds() {
    let path = tmp_path("migration_phase_wounds.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write("preferences", "device-1", "active", 1.0)]),
            &options(CommitSource::Device),
        )
        .unwrap();
    let mut target = schema('1');
    target.setup_hash = "setup:wound-matrix".to_owned();
    let candidate = store.migration().prepare(&target).unwrap();
    let generation = candidate.candidate_generation;

    fail_next_commit();
    assert!(store.migration().copy().step(generation).is_err());
    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "active"
    );
    while !store.migration().copy().step(generation).unwrap().done {}

    fail_next_commit();
    assert!(store
        .migration()
        .policy()
        .write(
            generation,
            r#"{"collectComplete":true,"thresholds":[],"cursor":null}"#,
        )
        .is_err());
    complete_queue_policy(
        &store,
        generation,
        r#"{"collectComplete":true,"thresholds":[],"cursor":null}"#,
    );

    retry_wounded_disposition_write(&store, generation);

    store.migration().bind(&target, generation).unwrap();
    while !store
        .migration()
        .materialize()
        .step(generation)
        .unwrap()
        .done
    {}
    fail_next_commit();
    assert!(store.migration().complete(generation).is_err());
    store.migration().complete(generation).unwrap();
    store.migration().unbind().unwrap();

    fail_next_commit();
    assert!(store.migration().finalize(&target, generation).is_err());
    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "active"
    );
    store.migration().finalize(&target, generation).unwrap();
    store.migration().bind(&target, generation).unwrap();
    fail_next_commit();
    assert!(store.migration().materialize().step(generation).is_err());
    store.migration().unbind().unwrap();
    store.migration().bind(&target, generation).unwrap();
    while !store
        .migration()
        .materialize()
        .step(generation)
        .unwrap()
        .done
    {}
    store.migration().unbind().unwrap();

    fail_next_commit();
    assert!(store.migration().cutover(&target, generation).is_err());
    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "active"
    );
    store.migration().cutover(&target, generation).unwrap();
    assert!(read_doc(&store, "preferences", "device-1").is_none());

    fail_next_commit();
    assert!(store
        .migration()
        .delete()
        .step(candidate.active_generation)
        .is_err());
    while !store
        .migration()
        .delete()
        .step(candidate.active_generation)
        .unwrap()
        .done
    {}
    assert!(storage::testkit::prepare_migration(&store, &target)
        .unwrap()
        .deleted_generations
        .is_empty());
}

#[test]
fn quarantine_retains_the_candidate_record_without_materializing_it() {
    let path = tmp_path("migration_quarantine.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "preferences",
                "device-1",
                "legacy",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();
    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    let record = store
        .origin()
        .page()
        .read(candidate.candidate_generation, None, 100)
        .unwrap()
        .records
        .into_iter()
        .find(|record| record.kind == 2)
        .unwrap();
    store
        .migration()
        .disposition()
        .write(
            candidate.candidate_generation,
            &record.identity_key,
            record.kind,
            &record.record_key,
            "001-remove-preference",
            "unclaimed",
            false,
        )
        .unwrap();
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();
    assert!(read_doc(&store, "preferences", "device-1").is_none());
}

#[test]
fn foreign_layout_contract_is_preserved_and_rejected_without_repair() {
    let path = tmp_path("migration_foreign_layout.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let source = schema('0');
    store.setup(&source).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "preferences",
                "device-1",
                "preserved",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();
    let before = store.origin().page().read(1, None, 100).unwrap();
    store
        .probe()
        .layout_hash()
        .write("sha256:foreign-layout")
        .unwrap();

    let error = storage::testkit::prepare_migration(&store, &schema('1')).unwrap_err();
    assert!(matches!(error, storage::StorageError::IncompatibleStore(_)));
    assert_eq!(store.origin().page().read(1, None, 100).unwrap(), before);
    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "preserved"
    );
    drop(store);
    assert!(matches!(
        EmbeddedStore::open(path.to_str().unwrap(), "", "")
            .err()
            .unwrap(),
        storage::StorageError::IncompatibleStore(_)
    ));
}

#[test]
#[allow(clippy::too_many_lines)]
fn quarantine_copy_keeps_a_selector_free_prior_payload() {
    let path = tmp_path("migration_selector_free_quarantine.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    store
        .file()
        .write(&FileStore {
            bytes: vec![1, 2, 3],
            metadata: FileMetadata {
                storage_id: "quarantine:file".to_owned(),
                sha256: "sha256:quarantine".to_owned(),
                size: 3,
                content_type: None,
                source: None,
                created_time: 1,
                updated_time: 1,
            },
        })
        .unwrap();
    store
        .rev()
        .write(&RevState {
            key: RevKey {
                row: RowKey {
                    table: "issues".to_owned(),
                    document_id: "quarantine:row".to_owned(),
                },
                rev_id: "archive:quarantine".to_owned(),
            },
            frontier: vec![1],
            snapshot: vec![2],
            lifecycle: RevLifecycle::Archived(ArchivedRev {
                parent: "main".to_owned(),
                server_rev_id: None,
                server_root_id: None,
                server_node_id: None,
                base_root_id: None,
                base_node_id: None,
            }),
            updated_time: 1,
        })
        .unwrap();
    let source = store.origin().page().read(1, None, 1_000).unwrap();
    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    let copied = store
        .origin()
        .page()
        .read(candidate.candidate_generation, None, 1_000)
        .unwrap();
    let record = copied
        .records
        .iter()
        .find(|record| record.kind == 9)
        .unwrap();
    store
        .migration()
        .disposition()
        .write(
            candidate.candidate_generation,
            &record.identity_key,
            record.kind,
            &record.record_key,
            "quarantine-policy",
            "fixture disposition",
            false,
        )
        .unwrap();
    let dispositions = store
        .origin()
        .page()
        .read(candidate.candidate_generation, None, 1_000)
        .unwrap();
    for record in dispositions
        .records
        .iter()
        .filter(|record| record.kind == 9)
    {
        let wrapper: serde_json::Value = serde_json::from_slice(&record.payload).unwrap();
        assert!(wrapper.get("priorCodec").is_none());
        assert!(wrapper.get("priorPayload").is_some());
    }
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();
    assert_eq!(store.origin().page().read(1, None, 1_000).unwrap(), source);
    delete_generation(&store, candidate.active_generation);
}

#[test]
fn missing_active_contract_is_not_fabricated_from_target() {
    let path = tmp_path("migration_missing_active_contract.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let current = schema('0');
    store.setup(&current).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "preferences",
                "device-1",
                "preserved",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();
    store.probe().contract().delete().unwrap();

    let error = storage::testkit::prepare_migration(&store, &current).unwrap_err();
    assert!(error.to_string().contains("no active contract"));
    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "preserved"
    );
}

#[test]
fn failed_materialization_page_resumes_without_cutting_over() {
    let path = tmp_path("migration_materialize_resume.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write(
                "preferences",
                "device-1",
                "preserved",
                store.clock().read().unwrap(),
            )]),
            &options(CommitSource::Device),
        )
        .unwrap();
    let pending = MutationCall {
        args: "{}".to_owned(),
        mutation_id: "mutation:resume".to_owned(),
        name: "issues:update".to_owned(),
    };
    store.mutation().write(&pending).unwrap();
    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    complete_queue_policy(
        &store,
        candidate.candidate_generation,
        r#"{"collectComplete":true,"thresholds":[]}"#,
    );

    fail_next_commit();
    assert!(
        storage::testkit::cutover_migration(&store, &target, candidate.candidate_generation)
            .is_err()
    );
    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "preserved"
    );
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let resumed = storage::testkit::prepare_migration(&reopened, &target).unwrap();
    assert!(resumed.resumed);
    storage::testkit::bind_migration(&reopened, &target, resumed.candidate_generation).unwrap();
    assert_eq!(
        read_doc(&reopened, "preferences", "device-1").unwrap()["value"],
        "preserved"
    );
    assert_eq!(
        reopened.mutation().cache().read(&pending).unwrap().status,
        storage::MutationStatus::Accepted
    );
    reopened.migration().unbind().unwrap();
    commit_candidate(&reopened, &target, resumed.candidate_generation).unwrap();
    assert_eq!(
        read_doc(&reopened, "preferences", "device-1").unwrap()["value"],
        "preserved"
    );
}

#[test]
fn one_native_runtime_owns_a_physical_store_for_its_lifetime() {
    let path = tmp_path("migration_owner.db");
    let owner = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let error = EmbeddedStore::open(path.to_str().unwrap(), "", "")
        .err()
        .unwrap();
    assert!(error.is_transient());
    drop(owner);
    EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
}

#[test]
fn foreign_layout_contract_cannot_rebuild_store() {
    let path = tmp_path("migration_foreign_layout_rebuild.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let current = schema('0');
    store.setup(&current).unwrap();
    let local_id = "issues|11111111111111111111111111111111";
    let server_id = "j575pnjjhzf95ze91djp5v26b188xreb";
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
                plain_hash: "plain:newer".to_owned(),
                projection_hash: "sha256:newer".to_owned(),
                current_root_id: None,
                current_node_id: None,
                row: Some(format!(
                    r#"{{"_id":"{server_id}","_creationTime":1,"value":"remote"}}"#
                )),
                logical_clock: Some(1.0),
                received_time: 10,
            }],
            merge: vec![],
            blobs: vec![],
            cursor: Some("newer:cursor".to_owned()),
            received_time: 10,
            result: None,
        })
        .unwrap();
    store.id().delete("issues", local_id).unwrap();
    store
        .probe()
        .layout_hash()
        .write("sha256:foreign-layout")
        .unwrap();

    let error = storage::testkit::prepare_migration(&store, &current)
        .err()
        .unwrap();
    assert!(error.to_string().contains("exact physical layout"));
    assert!(store.id().read("issues", local_id).unwrap().is_none());
}

#[test]
fn deleted_generation_cleanup_keeps_reachable_payloads_and_reclaims_orphans() {
    let path = tmp_path("migration_payload_cleanup.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    for (storage_id, bytes) in [("live", vec![1, 2, 3]), ("orphan", vec![4, 5, 6])] {
        store
            .file()
            .write(&FileStore {
                bytes,
                metadata: FileMetadata {
                    storage_id: storage_id.to_owned(),
                    sha256: format!("sha256:{storage_id}"),
                    size: 3,
                    content_type: None,
                    source: None,
                    created_time: 1,
                    updated_time: 1,
                },
            })
            .unwrap();
    }
    store.file().delete("orphan").unwrap();
    assert_eq!(store.origin().payload().count().unwrap(), 2);

    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();
    delete_generation(&store, candidate.active_generation);

    assert_eq!(store.origin().payload().count().unwrap(), 1);
    assert_eq!(store.blob().read("live").unwrap(), Some(vec![1, 2, 3]));
}

#[test]
fn stale_candidate_cleanup_is_explicit_bounded_and_reprepared() {
    let path = tmp_path("migration_stale_candidate_cleanup.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![write("preferences", "device-1", "active", 1.0)]),
            &options(CommitSource::Device),
        )
        .unwrap();

    let first = store.migration().prepare(&schema('1')).unwrap();
    assert_eq!(first.candidate_generation, 2);
    assert!(store
        .migration()
        .delete()
        .step(first.candidate_generation)
        .unwrap_err()
        .to_string()
        .contains("live candidate"));

    store
        .migration()
        .bind(&schema('1'), first.candidate_generation)
        .unwrap();
    assert!(store
        .migration()
        .delete()
        .step(first.active_generation)
        .unwrap_err()
        .to_string()
        .contains("published active"));
    store.migration().unbind().unwrap();

    let cleanup = store.migration().prepare(&schema('2')).unwrap();
    assert_eq!(cleanup.cleanup_generation, Some(first.candidate_generation));
    assert!(!cleanup.required);
    assert!(store
        .migration()
        .copy()
        .step(first.candidate_generation)
        .unwrap_err()
        .to_string()
        .contains("authorized only for deletion"));
    while !store
        .migration()
        .delete()
        .step(cleanup.cleanup_generation.unwrap())
        .unwrap()
        .done
    {}

    let second = store.migration().prepare(&schema('2')).unwrap();
    assert_eq!(second.cleanup_generation, None);
    assert_eq!(second.candidate_generation, 3);
    assert!(second.required);
    assert_eq!(
        read_doc(&store, "preferences", "device-1").unwrap()["value"],
        "active"
    );
}

#[test]
fn payload_cleanup_rewinds_marking_after_process_restart() {
    let path = tmp_path("migration_payload_cleanup_restart.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    for (storage_id, bytes) in [("live", vec![1, 2, 3]), ("orphan", vec![4, 5, 6])] {
        store
            .file()
            .write(&FileStore {
                bytes,
                metadata: FileMetadata {
                    storage_id: storage_id.to_owned(),
                    sha256: format!("sha256:{storage_id}"),
                    size: 3,
                    content_type: None,
                    source: None,
                    created_time: 1,
                    updated_time: 1,
                },
            })
            .unwrap();
    }
    store.file().delete("orphan").unwrap();
    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();

    loop {
        let step = store
            .migration()
            .delete()
            .step(candidate.active_generation)
            .unwrap();
        assert!(!step.done);
        if step.records == 0 {
            break;
        }
    }
    let marked = store
        .migration()
        .delete()
        .step(candidate.active_generation)
        .unwrap();
    assert!(marked.records >= 1);
    assert_eq!(store.origin().payload().count().unwrap(), 2);
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let rewound = reopened
        .migration()
        .delete()
        .step(candidate.active_generation)
        .unwrap();
    assert!(!rewound.done);
    assert_eq!(rewound.records, 0);
    assert_eq!(reopened.origin().payload().count().unwrap(), 2);
    while !reopened
        .migration()
        .delete()
        .step(candidate.active_generation)
        .unwrap()
        .done
    {}
    assert_eq!(reopened.origin().payload().count().unwrap(), 1);
    assert_eq!(reopened.blob().read("live").unwrap(), Some(vec![1, 2, 3]));
}

#[test]
fn every_deletion_cleanup_step_is_retryable_after_commit_wounds() {
    let path = tmp_path("migration_deletion_wounds.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    store
        .file()
        .write(&FileStore {
            bytes: vec![1, 2, 3],
            metadata: FileMetadata {
                storage_id: "live".to_owned(),
                sha256: "sha256:live".to_owned(),
                size: 3,
                content_type: None,
                source: None,
                created_time: 1,
                updated_time: 1,
            },
        })
        .unwrap();
    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();

    loop {
        fail_next_commit();
        assert!(store
            .migration()
            .delete()
            .step(candidate.active_generation)
            .is_err());
        if store
            .migration()
            .delete()
            .step(candidate.active_generation)
            .unwrap()
            .done
        {
            break;
        }
    }
    assert_eq!(store.origin().payload().validate().unwrap(), 1);
    assert_eq!(store.blob().read("live").unwrap(), Some(vec![1, 2, 3]));
}

#[test]
fn a_corrupt_content_addressed_payload_cannot_cut_over() {
    let path = tmp_path("migration_payload_corrupt.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema('0')).unwrap();
    store
        .file()
        .write(&FileStore {
            bytes: vec![1, 2, 3],
            metadata: FileMetadata {
                storage_id: "file".to_owned(),
                sha256: "sha256:file".to_owned(),
                size: 3,
                content_type: None,
                source: None,
                created_time: 1,
                updated_time: 1,
            },
        })
        .unwrap();
    store.origin().payload().corrupt().unwrap();

    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    complete_queue_policy(
        &store,
        candidate.candidate_generation,
        r#"{"collectComplete":true,"thresholds":[]}"#,
    );
    let error =
        storage::testkit::cutover_migration(&store, &target, candidate.candidate_generation)
            .err()
            .unwrap();
    assert!(error.to_string().contains("payload checksum mismatch"));
    assert_eq!(store.blob().read("file").unwrap(), Some(vec![1, 2, 3]));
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
    let path = tmp_path("migration_source_schema_validators.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&wire_schema('0', "", false)).unwrap();

    let target = wire_schema('1', "setup:drop-legacy", true);
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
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
