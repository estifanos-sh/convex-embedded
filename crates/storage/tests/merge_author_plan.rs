#![cfg(feature = "testkit")]

use serde_json::{json, Value};
use storage::FieldAt;
use storage::{
    CommitOptions, CommitPush, EmbeddedStore, IdMapping, IdMappingContent, MergeAuthorExecution,
    MergeAuthorPlan, MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind, MergeFieldManifest,
    MergeMaterializedReadRequest, MergeOp, MergeOperation, MergeScalarSelector, MergeToken,
    MutationCall, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};

fn store(name: &str, kind: MergeFieldKind) -> EmbeddedStore {
    let path = storage::testkit::tmp_path(name);
    let store = EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "")
        .expect("open plan test store");
    store
        .setup(&StoreSchema {
            hash: "7".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind,
                    optional: false,
                    projection: None,
                    member: None,
                }],
                local_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup plan test store");
    store
        .merge()
        .manifest()
        .write(&MergeFieldManifest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind,
            epoch: 7,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
            held: true,
        })
        .expect("install plan manifest");
    store
        .id()
        .write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "note-1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-note-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("install row mapping");
    store
}

fn request(kind: MergeFieldKind) -> MergeFieldAuthorRequest {
    MergeFieldAuthorRequest {
        table: "notes".to_owned(),
        row_id: "note-1".to_owned(),
        field: "body".to_owned(),
        kind,
    }
}

fn plan(mut value: Value) -> MergeAuthorPlan {
    if value.get("result").is_none() {
        value["result"] = json!({"type": "null"});
    }
    MergeAuthorPlan::from_json(&value.to_string()).expect("author plan JSON")
}

fn execute(store: &EmbeddedStore, kind: MergeFieldKind, value: Value) -> MergeAuthorExecution {
    store
        .merge()
        .author()
        .execute(request(kind), plan(value))
        .expect("execute author plan")
}

fn operation_types(execution: &MergeAuthorExecution) -> Vec<String> {
    merge::decode_group(&execution.update)
        .expect("decode author plan frame")
        .operations
        .into_iter()
        .map(|operation| {
            serde_json::to_value(operation).expect("operation JSON")["type"]
                .as_str()
                .expect("operation type")
                .to_owned()
        })
        .collect()
}

fn commit_update(store: &EmbeddedStore, update: Vec<u8>, mutation_id: &str) {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "note-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge { update },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::terminal(
                MutationCall {
                    args: "{}".to_owned(),
                    mutation_id: mutation_id.to_owned(),
                    name: "notes:applyNativeGroup".to_owned(),
                },
                "null",
                true,
                None,
            ),
        )
        .expect("commit author plan frame");
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "test request builders transfer JSON values into this one-shot helper"
)]
fn materialized(store: &EmbeddedStore, request: Value) -> Value {
    let result = store
        .merge()
        .materialized()
        .read(
            &FieldAt::new("notes", "note-1", "body"),
            MergeMaterializedReadRequest::from_json(&request.to_string())
                .expect("materialized request"),
        )
        .expect("materialized read")
        .expect("materialized field");
    serde_json::from_str(&result.into_json()).expect("materialized JSON")
}

fn root_map_value(store: &EmbeddedStore, key: &str) -> Value {
    materialized(
        store,
        json!({
            "address": {"kind": "map", "ref": null},
            "method": "get",
            "args": {"key": key},
        }),
    )["value"]
        .clone()
}

#[test]
fn stateless_plan_requires_a_strict_commands_and_result_envelope() {
    assert!(MergeAuthorPlan::from_json(r#"{"commands":[]}"#).is_err());
    assert!(
        MergeAuthorPlan::from_json(r#"{"commands":[],"result":{"type":"null"},"extra":true}"#)
            .is_err()
    );
    assert!(MergeAuthorPlan::from_json(r#"{"commands":[],"result":{"type":"null"}}"#).is_ok());
}

#[test]
fn stateless_plan_authors_each_declared_root_without_selecting_a_raw_kind() {
    storage::testkit::set_merge_actor_draws(vec![[0x71; 16], [0x72; 16], [0x73; 16], [0x74; 16]]);

    let cases = [
        (
            MergeFieldKind::Doc,
            json!({"commands": [{
                "type": "mapAssign",
                "slot": 0,
                "target": {"type": "root"},
                "key": "title",
                "value": {"type": "string", "value": "draft"},
            }]}),
            "mapAssign",
        ),
        (
            MergeFieldKind::Text,
            json!({"commands": [{
                "type": "textInsert",
                "slot": 0,
                "target": {"type": "root"},
                "anchor": {"type": "start"},
                "text": "draft",
            }]}),
            "textInsert",
        ),
        (
            MergeFieldKind::Count,
            json!({"commands": [{
                "type": "countAdd",
                "slot": 0,
                "target": {"type": "root"},
                "delta": "9007199254740993",
            }]}),
            "countAdd",
        ),
        (
            MergeFieldKind::Set,
            json!({"commands": [{
                "type": "setAdd",
                "slot": 0,
                "target": {"type": "root"},
                "value": {"type": "string", "value": "member"},
            }]}),
            "setAdd",
        ),
    ];

    for (index, (kind, commands, expected)) in cases.into_iter().enumerate() {
        let store = store(&format!("merge-author-plan-root-{index}.db"), kind);
        let execution = execute(&store, kind, commands);
        assert_eq!(operation_types(&execution), [expected]);
    }
}

#[test]
fn stateless_plan_stages_nothing_until_its_update_commits_through_the_mutation_queue() {
    storage::testkit::set_merge_actor_draws(vec![[0x74; 16]]);
    let store = store("merge-author-plan-apply-queue.db", MergeFieldKind::Doc);
    let execution = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [{
            "type": "mapAssign",
            "slot": 0,
            "target": {"type": "root"},
            "key": "title",
            "value": {"type": "string", "value": "durable"},
        }]}),
    );

    assert_eq!(root_map_value(&store, "title"), Value::Null);
    assert!(store
        .merge()
        .effect()
        .list_after(&FieldAt::new("notes", "note-1", "body"), 7, None, 64)
        .expect("read authored effects")
        .entries
        .is_empty());
    assert!(store
        .remote()
        .envelope()
        .list(1)
        .expect("read authored queue")
        .is_empty());

    let mutation_id = "author-plan-apply";
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "note-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: execution.update.clone(),
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::terminal(
                MutationCall {
                    args: "{}".to_owned(),
                    mutation_id: mutation_id.to_owned(),
                    name: "notes:applyNativeGroup".to_owned(),
                },
                "null",
                true,
                Some(CommitPush {
                    mutation_id: mutation_id.to_owned(),
                    json: format!(r#"{{"mutationId":"{mutation_id}","commitSeq":0,"merge":[]}}"#),
                    now_ms: 1,
                    after_images_commit_ts: false,
                }),
            ),
        )
        .expect("commit authored update");

    assert_eq!(root_map_value(&store, "title")["value"], "durable");
    let effects = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("notes", "note-1", "body"), 7, None, 64)
        .expect("read committed effects")
        .entries;
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0].payload, execution.update);
    assert_eq!(
        store
            .remote()
            .pending()
            .read()
            .expect("read pending")
            .mutations,
        1
    );
    let queued = store
        .remote()
        .envelope()
        .list(1)
        .expect("read committed queue");
    assert_eq!(queued.len(), 1);
    assert!(queued[0].contains(mutation_id));
}

#[test]
fn stateless_plan_publishes_dynamic_text_and_marks_its_symbolic_scalar() {
    storage::testkit::set_merge_actor_draws(vec![[0x75; 16]]);
    let store = store("merge-author-plan-symbolic-text.db", MergeFieldKind::Doc);
    let execution = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [
            {"type": "containerCreate", "slot": 0, "kind": "text"},
            {
                "type": "mapAssign",
                "slot": 1,
                "target": {"type": "root"},
                "key": "title",
                "value": {
                    "type": "container",
                    "kind": "text",
                    "ref": {"type": "slot", "slot": 0, "output": "container"},
                },
            },
            {
                "type": "textInsert",
                "slot": 2,
                "target": {"type": "slot", "slot": 0},
                "anchor": {"type": "start"},
                "text": "Hello",
            },
            {
                "type": "textMarkAssign",
                "slot": 3,
                "target": {"type": "slot", "slot": 0},
                "scalars": [{
                    "type": "slot",
                    "slot": 2,
                    "output": "scalar",
                    "scalarOffset": 0,
                }],
                "key": "bold",
                "value": {"type": "boolean", "value": true},
                "affinity": {"start": "fixed", "end": "fixed"},
            },
        ], "result": {"type": "slot", "slot": 0, "output": "container"}}),
    );
    assert_eq!(
        operation_types(&execution),
        [
            "containerCreate",
            "mapAssign",
            "textInsert",
            "textMarkAssign"
        ]
    );

    let result = execution.result.clone();
    commit_update(&store, execution.update, "symbolic-text");
    let title = root_map_value(&store, "title");
    assert_eq!(title["kind"], "text");
    assert_eq!(title["id"], result);
}

#[test]
fn stateless_plan_resolves_sequence_and_tree_position_symbols_in_order() {
    storage::testkit::set_merge_actor_draws(vec![[0x76; 16]]);
    let store = store("merge-author-plan-placement.db", MergeFieldKind::Doc);
    let execution = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [
            {"type": "containerCreate", "slot": 0, "kind": "sequence"},
            {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "sequence", "value": {"type": "container", "kind": "sequence", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            {"type": "sequenceInsert", "slot": 2, "target": {"type": "slot", "slot": 0}, "anchor": {"type": "start"}, "value": {"type": "string", "value": "first"}},
            {"type": "sequenceInsert", "slot": 3, "target": {"type": "slot", "slot": 0}, "anchor": {"type": "after", "ref": {"type": "slot", "slot": 2, "output": "position"}}, "value": {"type": "string", "value": "second"}},
            {"type": "sequenceInsert", "slot": 4, "target": {"type": "slot", "slot": 0}, "anchor": {"type": "before", "ref": {"type": "slot", "slot": 3, "output": "position"}}, "value": {"type": "string", "value": "middle"}},
            {"type": "containerCreate", "slot": 5, "kind": "tree"},
            {"type": "mapAssign", "slot": 6, "target": {"type": "root"}, "key": "tree", "value": {"type": "container", "kind": "tree", "ref": {"type": "slot", "slot": 5, "output": "container"}}},
            {"type": "treeInsert", "slot": 7, "target": {"type": "slot", "slot": 5}, "parent": null, "anchor": {"type": "start"}, "value": {"type": "string", "value": "parent"}},
            {"type": "treeInsert", "slot": 8, "target": {"type": "slot", "slot": 5}, "parent": {"type": "slot", "slot": 7, "output": "node"}, "anchor": {"type": "start"}, "value": {"type": "string", "value": "child"}},
        ]}),
    );
    assert_eq!(
        operation_types(&execution),
        [
            "containerCreate",
            "mapAssign",
            "sequenceInsert",
            "sequenceInsert",
            "sequenceInsert",
            "containerCreate",
            "mapAssign",
            "treeInsert",
            "treeInsert",
        ]
    );
}

#[test]
fn stateless_plan_exposes_moved_sequence_and_tree_placements() {
    storage::testkit::set_merge_actor_draws(vec![[0x7d; 16]]);
    let store = store("merge-author-plan-moved-placements.db", MergeFieldKind::Doc);
    let execution = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [
            {"type": "containerCreate", "slot": 0, "kind": "sequence"},
            {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "sequence", "value": {"type": "container", "kind": "sequence", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            {"type": "sequenceInsert", "slot": 2, "target": {"type": "slot", "slot": 0}, "anchor": {"type": "start"}, "value": {"type": "string", "value": "first"}},
            {"type": "sequenceInsert", "slot": 3, "target": {"type": "slot", "slot": 0}, "anchor": {"type": "after", "ref": {"type": "slot", "slot": 2, "output": "position"}}, "value": {"type": "string", "value": "second"}},
            {"type": "sequenceMove", "slot": 4, "target": {"type": "slot", "slot": 0}, "element": {"type": "slot", "slot": 3, "output": "element"}, "anchor": {"type": "after", "ref": {"type": "slot", "slot": 2, "output": "position"}}},
            {"type": "sequenceInsert", "slot": 5, "target": {"type": "slot", "slot": 0}, "anchor": {"type": "after", "ref": {"type": "slot", "slot": 4, "output": "position"}}, "value": {"type": "string", "value": "third"}},
            {"type": "containerCreate", "slot": 6, "kind": "tree"},
            {"type": "mapAssign", "slot": 7, "target": {"type": "root"}, "key": "tree", "value": {"type": "container", "kind": "tree", "ref": {"type": "slot", "slot": 6, "output": "container"}}},
            {"type": "treeInsert", "slot": 8, "target": {"type": "slot", "slot": 6}, "parent": null, "anchor": {"type": "start"}, "value": {"type": "string", "value": "first"}},
            {"type": "treeInsert", "slot": 9, "target": {"type": "slot", "slot": 6}, "parent": null, "anchor": {"type": "after", "ref": {"type": "slot", "slot": 8, "output": "position"}}, "value": {"type": "string", "value": "second"}},
            {"type": "treeMove", "slot": 10, "target": {"type": "slot", "slot": 6}, "node": {"type": "slot", "slot": 9, "output": "node"}, "parent": null, "anchor": {"type": "after", "ref": {"type": "slot", "slot": 8, "output": "position"}}},
            {"type": "treeInsert", "slot": 11, "target": {"type": "slot", "slot": 6}, "parent": null, "anchor": {"type": "after", "ref": {"type": "slot", "slot": 10, "output": "position"}}, "value": {"type": "string", "value": "third"}}
        ], "result": {"type": "object", "entries": [
            {"key": "sequence", "value": {"type": "slot", "slot": 0, "output": "container"}},
            {"key": "sequenceFirst", "value": {"type": "slot", "slot": 2, "output": "element"}},
            {"key": "sequenceSecond", "value": {"type": "slot", "slot": 3, "output": "element"}},
            {"key": "sequenceMoved", "value": {"type": "slot", "slot": 4, "output": "element"}},
            {"key": "sequencePosition", "value": {"type": "slot", "slot": 4, "output": "position"}},
            {"key": "tree", "value": {"type": "slot", "slot": 6, "output": "container"}},
            {"key": "treeFirst", "value": {"type": "slot", "slot": 8, "output": "node"}},
            {"key": "treeSecond", "value": {"type": "slot", "slot": 9, "output": "node"}},
            {"key": "treeMoved", "value": {"type": "slot", "slot": 10, "output": "node"}},
            {"key": "treePosition", "value": {"type": "slot", "slot": 10, "output": "position"}}
        ]}}),
    );
    assert_eq!(
        execution.result["sequenceSecond"],
        execution.result["sequenceMoved"]
    );
    assert_eq!(
        execution.result["treeSecond"],
        execution.result["treeMoved"]
    );
    assert_eq!(operation_types(&execution).len(), 12);
    commit_update(&store, execution.update, "moved-placements");

    let (sequence, sequence_positions) = listed(&store, "sequence", &execution.result["sequence"]);
    let (tree, tree_positions) = listed(&store, "tree", &execution.result["tree"]);
    assert_eq!(sequence, ["first", "second", "third"]);
    assert_eq!(tree, ["first", "second", "third"]);

    // The reader names a moved element by the placement its move authored, and a later group
    // anchors after exactly that token: the placement, not the element's first insertion.
    assert_eq!(sequence_positions[1], execution.result["sequencePosition"]);
    assert_eq!(tree_positions[1], execution.result["treePosition"]);
    let later = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [
            {"type": "sequenceInsert", "slot": 0, "target": {"type": "external", "token": execution.result["sequence"]}, "anchor": {"type": "after", "ref": {"type": "external", "token": sequence_positions[1]}}, "value": {"type": "string", "value": "after moved"}},
            {"type": "treeInsert", "slot": 1, "target": {"type": "external", "token": execution.result["tree"]}, "parent": null, "anchor": {"type": "after", "ref": {"type": "external", "token": tree_positions[1]}}, "value": {"type": "string", "value": "after moved"}}
        ]}),
    );
    commit_update(&store, later.update, "after-moved-placements");
    let (sequence, _) = listed(&store, "sequence", &execution.result["sequence"]);
    let (tree, _) = listed(&store, "tree", &execution.result["tree"]);
    assert_eq!(sequence, ["first", "second", "after moved", "third"]);
    assert_eq!(tree, ["first", "second", "after moved", "third"]);
}

/// The values and position tokens of one ordered container's root listing.
fn listed(store: &EmbeddedStore, kind: &str, container: &Value) -> (Vec<String>, Vec<Value>) {
    let mut args = json!({"paginationOpts": {"numItems": 64, "cursor": null}});
    if kind == "tree" {
        args["parentNodeId"] = Value::Null;
    }
    let page = materialized(
        store,
        json!({
            "address": {"kind": kind, "ref": {"id": container, "kind": kind}},
            "method": "list",
            "args": args,
        }),
    );
    let page = page["page"].as_array().expect("listed page");
    (
        page.iter()
            .map(|entry| entry["value"]["value"].as_str().expect("value").to_owned())
            .collect(),
        page.iter()
            .map(|entry| entry["positionId"].clone())
            .collect(),
    )
}

#[test]
fn stateless_plan_rejects_wrong_root_container_parent_and_forward_symbols() {
    storage::testkit::set_merge_actor_draws(vec![[0x77; 16], [0x78; 16], [0x79; 16], [0x7a; 16]]);

    let text = store("merge-author-plan-wrong-root.db", MergeFieldKind::Text);
    assert!(text
        .merge()
        .author()
        .execute(
            request(MergeFieldKind::Text),
            plan(json!({"commands": [{
                "type": "mapAssign",
                "slot": 0,
                "target": {"type": "root"},
                "key": "invalid",
                "value": {"type": "null"},
            }]})),
        )
        .is_err());

    let container = store("merge-author-plan-wrong-container.db", MergeFieldKind::Doc);
    assert!(container
        .merge()
        .author()
        .execute(
            request(MergeFieldKind::Doc),
            plan(json!({"commands": [
                {"type": "containerCreate", "slot": 0, "kind": "text"},
                {
                    "type": "treeInsert",
                    "slot": 1,
                    "target": {"type": "slot", "slot": 0},
                    "parent": null,
                    "anchor": {"type": "start"},
                    "value": {"type": "null"},
                },
            ]})),
        )
        .is_err());

    let parent = store("merge-author-plan-wrong-parent.db", MergeFieldKind::Doc);
    assert!(parent
        .merge()
        .author()
        .execute(
            request(MergeFieldKind::Doc),
            plan(json!({"commands": [
                {"type": "containerCreate", "slot": 0, "kind": "tree"},
                {"type": "containerCreate", "slot": 1, "kind": "sequence"},
                {
                    "type": "sequenceInsert",
                    "slot": 2,
                    "target": {"type": "slot", "slot": 1},
                    "anchor": {"type": "start"},
                    "value": {"type": "null"},
                },
                {
                    "type": "treeInsert",
                    "slot": 1,
                    "target": {"type": "slot", "slot": 0},
                    "parent": {"type": "slot", "slot": 2, "output": "element"},
                    "anchor": {"type": "start"},
                    "value": {"type": "null"},
                },
            ]})),
        )
        .is_err());

    let forward = store("merge-author-plan-forward-symbol.db", MergeFieldKind::Doc);
    let unused = forward
        .merge()
        .author()
        .open(request(MergeFieldKind::Doc))
        .expect("open lineage");
    drop(unused);
    let before = root_map_value(&forward, "title");
    assert!(forward
        .merge().author().execute(
            request(MergeFieldKind::Doc),
            plan(json!({"commands": [
                {
                    "type": "mapAssign",
                    "slot": 0,
                    "target": {"type": "root"},
                    "key": "title",
                    "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0}},
                },
                {"type": "containerCreate", "slot": 0, "kind": "text"},
            ]})),
        )
        .is_err());
    assert_eq!(root_map_value(&forward, "title"), before);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "retained and invalid anchor proofs share one durable field lifecycle"
)]
fn stateless_plan_preserves_retracted_anchors_and_rejects_unknown_foreign_or_stale_ones() {
    storage::testkit::set_merge_actor_draws(vec![[0x7b; 16], [0x7c; 16], [0x7d; 16]]);
    let store = store("merge-author-plan-retracted-anchor.db", MergeFieldKind::Doc);

    let mut seed = store
        .merge()
        .author()
        .open(request(MergeFieldKind::Doc))
        .expect("open seed author");
    let text = seed
        .create_container(merge::protocol::ContainerKind::Text)
        .expect("create text");
    seed.map_assign(
        None,
        "text",
        storage::MergeValue::Container {
            id: text.id.clone(),
            kind: merge::protocol::ContainerKind::Text,
        },
    )
    .expect("publish text");
    let inserted = seed.text_insert(&text.id, None, "x").expect("insert text");
    let encoded = store.merge().author().encode(seed).expect("encode seed");
    commit_update(&store, encoded.update, "seed-text");

    let mut retract = store
        .merge()
        .author()
        .open(request(MergeFieldKind::Doc))
        .expect("open retraction author");
    retract
        .text_retract(Some(&text.id), &inserted.scalars)
        .expect("retract text scalar");
    let encoded = store
        .merge()
        .author()
        .encode(retract)
        .expect("encode scalar retraction");
    commit_update(&store, encoded.update, "retract-text");

    let execution = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [{
            "type": "textInsert",
            "slot": 0,
            "target": {"type": "external", "token": text.id},
            "anchor": {
                "type": "after",
                "ref": {"type": "externalScalar", "selector": inserted.scalars[0]},
            },
            "text": "after",
        }]}),
    );
    assert_eq!(operation_types(&execution), ["textInsert"]);
    commit_update(&store, execution.update, "after-retracted");

    let text_page = || {
        materialized(
            &store,
            json!({
                "address": {"kind": "text", "ref": {"id": text.id, "kind": "text"}},
                "method": "list",
                "args": {"paginationOpts": {"numItems": 64, "cursor": null}},
            }),
        )
    };
    assert_eq!(text_page()["page"][0]["text"], "after");

    let before = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [{
            "type": "textInsert",
            "slot": 0,
            "target": {"type": "external", "token": text.id},
            "anchor": {
                "type": "before",
                "ref": {"type": "externalScalar", "selector": inserted.scalars[0]},
            },
            "text": "before",
        }]}),
    );
    commit_update(&store, before.update, "before-retracted");
    assert_eq!(text_page()["page"][0]["text"], "beforeafter");

    let mut unknown = inserted.scalars[0].clone();
    unknown.scalar_offset = 1;
    let unknown_result = store.merge().author().execute(
        request(MergeFieldKind::Doc),
        plan(json!({"commands": [{
            "type": "textInsert",
            "slot": 0,
            "target": {"type": "external", "token": text.id},
            "anchor": {
                "type": "after",
                "ref": {"type": "externalScalar", "selector": unknown},
            },
            "text": "must not publish",
        }]})),
    );
    assert!(unknown_result.is_err());

    let mut foreign_identity =
        merge::token::IdentityTokenValue::decode(&inserted.scalars[0].operation_id.bytes)
            .expect("scalar operation token");
    foreign_identity.field_lineage_key[0] ^= 1;
    let foreign_bytes = foreign_identity
        .encode()
        .expect("foreign scalar operation token")
        .to_vec();
    let foreign = MergeScalarSelector {
        operation_id: MergeToken {
            key: merge::token::IdentityTokenValue::key(&foreign_bytes),
            bytes: foreign_bytes,
        },
        scalar_offset: 0,
    };
    let foreign_result = store.merge().author().execute(
        request(MergeFieldKind::Doc),
        plan(json!({"commands": [{
            "type": "textInsert",
            "slot": 0,
            "target": {"type": "external", "token": text.id},
            "anchor": {
                "type": "after",
                "ref": {"type": "externalScalar", "selector": foreign},
            },
            "text": "must not publish",
        }]})),
    );
    assert!(foreign_result.is_err());

    let mut stale_identity =
        merge::token::IdentityTokenValue::decode(&inserted.scalars[0].operation_id.bytes)
            .expect("scalar operation token");
    stale_identity.epoch += 1;
    let stale_bytes = stale_identity
        .encode()
        .expect("stale scalar operation token")
        .to_vec();
    let stale = MergeScalarSelector {
        operation_id: MergeToken {
            key: merge::token::IdentityTokenValue::key(&stale_bytes),
            bytes: stale_bytes,
        },
        scalar_offset: 0,
    };
    let stale_result = store.merge().author().execute(
        request(MergeFieldKind::Doc),
        plan(json!({"commands": [{
            "type": "textInsert",
            "slot": 0,
            "target": {"type": "external", "token": text.id},
            "anchor": {
                "type": "after",
                "ref": {"type": "externalScalar", "selector": stale},
            },
            "text": "must not publish",
        }]})),
    );
    assert!(stale_result.is_err());
    assert_eq!(text_page()["page"][0]["text"], "beforeafter");
}

#[test]
fn stateless_plan_executes_every_command_family_with_dense_slots() {
    storage::testkit::set_merge_actor_draws(vec![[0x7e; 16]]);
    let store = store("merge-author-plan-families.db", MergeFieldKind::Doc);
    let execution = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [
            {"type":"containerCreate","slot":0,"kind":"register"},
            {"type":"mapAssign","slot":1,"target":{"type":"root"},"key":"register","value":{"type":"container","kind":"register","ref":{"type":"slot","slot":0,"output":"container"}}},
            {"type":"containerCreate","slot":2,"kind":"count"},
            {"type":"mapAssign","slot":3,"target":{"type":"root"},"key":"count","value":{"type":"container","kind":"count","ref":{"type":"slot","slot":2,"output":"container"}}},
            {"type":"containerCreate","slot":4,"kind":"set"},
            {"type":"mapAssign","slot":5,"target":{"type":"root"},"key":"set","value":{"type":"container","kind":"set","ref":{"type":"slot","slot":4,"output":"container"}}},
            {"type":"containerCreate","slot":6,"kind":"sequence"},
            {"type":"mapAssign","slot":7,"target":{"type":"root"},"key":"sequence","value":{"type":"container","kind":"sequence","ref":{"type":"slot","slot":6,"output":"container"}}},
            {"type":"containerCreate","slot":8,"kind":"text"},
            {"type":"mapAssign","slot":9,"target":{"type":"root"},"key":"text","value":{"type":"container","kind":"text","ref":{"type":"slot","slot":8,"output":"container"}}},
            {"type":"containerCreate","slot":10,"kind":"tree"},
            {"type":"mapAssign","slot":11,"target":{"type":"root"},"key":"tree","value":{"type":"container","kind":"tree","ref":{"type":"slot","slot":10,"output":"container"}}},
            {"type":"registerAssign","slot":12,"target":{"type":"slot","slot":0},"value":{"type":"integer","value":"9"}},
            {"type":"countAdd","slot":13,"target":{"type":"slot","slot":2},"delta":"-2"},
            {"type":"setAdd","slot":14,"target":{"type":"slot","slot":4},"value":{"type":"bytes","base64":"AQI="}},
            {"type":"setRetract","slot":15,"target":{"type":"slot","slot":4},"value":{"type":"string","value":"member"}},
            {"type":"mapAssign","slot":16,"target":{"type":"root"},"key":"ratio","value":{"type":"float","bits":"3ff8000000000000"}},
            {"type":"mapRetract","slot":17,"target":{"type":"root"},"key":"obsolete"},
            {"type":"sequenceInsert","slot":18,"target":{"type":"slot","slot":6},"anchor":{"type":"start"},"value":{"type":"string","value":"first"}},
            {"type":"sequenceInsert","slot":19,"target":{"type":"slot","slot":6},"anchor":{"type":"after","ref":{"type":"slot","slot":18,"output":"position"}},"value":{"type":"string","value":"second"}},
            {"type":"sequenceMove","slot":20,"target":{"type":"slot","slot":6},"element":{"type":"slot","slot":18,"output":"element"},"anchor":{"type":"after","ref":{"type":"slot","slot":19,"output":"position"}}},
            {"type":"sequenceRetract","slot":21,"target":{"type":"slot","slot":6},"element":{"type":"slot","slot":18,"output":"element"}},
            {"type":"treeInsert","slot":22,"target":{"type":"slot","slot":10},"parent":null,"anchor":{"type":"end"},"value":{"type":"string","value":"first"}},
            {"type":"treeInsert","slot":23,"target":{"type":"slot","slot":10},"parent":null,"anchor":{"type":"end"},"value":{"type":"string","value":"second"}},
            {"type":"treeMove","slot":24,"target":{"type":"slot","slot":10},"node":{"type":"slot","slot":22,"output":"node"},"parent":null,"anchor":{"type":"after","ref":{"type":"slot","slot":23,"output":"position"}}},
            {"type":"treeRetract","slot":25,"target":{"type":"slot","slot":10},"node":{"type":"slot","slot":22,"output":"node"}},
            {"type":"textInsert","slot":26,"target":{"type":"slot","slot":8},"anchor":{"type":"start"},"text":"x"},
            {"type":"textMarkAssign","slot":27,"target":{"type":"slot","slot":8},"scalars":[{"type":"slot","slot":26,"output":"scalar","scalarOffset":0}],"key":"bold","value":{"type":"boolean","value":true},"affinity":{"start":"fixed","end":"expand"}},
            {"type":"textMarkRetract","slot":28,"target":{"type":"slot","slot":8},"scalars":[{"type":"slot","slot":26,"output":"scalar","scalarOffset":0}],"key":"bold","affinity":{"start":"expand","end":"fixed"}},
            {"type":"textRetract","slot":29,"target":{"type":"slot","slot":8},"scalars":[{"type":"slot","slot":26,"output":"scalar","scalarOffset":0}]}
        ],"result":{"type":"object","entries":[
            {"key":"register","value":{"type":"slot","slot":0,"output":"container"}},
            {"key":"registerWrite","value":{"type":"slot","slot":12,"output":"operation"}},
            {"key":"element","value":{"type":"slot","slot":18,"output":"element"}},
            {"key":"placement","value":{"type":"slot","slot":19,"output":"position"}},
            {"key":"node","value":{"type":"slot","slot":22,"output":"node"}},
            {"key":"textWrite","value":{"type":"slot","slot":26,"output":"operation"}}
        ]}}),
    );
    assert_eq!(operation_types(&execution).len(), 30);
    assert!(execution.result["register"]["bytes"].is_array());
    assert!(execution.result["registerWrite"]["bytes"].is_array());
    assert!(execution.result["element"]["bytes"].is_array());
    assert!(execution.result["placement"]["bytes"].is_array());
    assert!(execution.result["node"]["bytes"].is_array());
    assert!(execution.result["textWrite"]["bytes"].is_array());
}

#[test]
fn stateless_plan_rolls_back_reservation_when_frame_finalization_fails() {
    storage::testkit::set_merge_actor_draws(vec![[0x7f; 16], [0x80; 16]]);
    let store = store(
        "merge-author-plan-atomic-finalization.db",
        MergeFieldKind::Doc,
    );
    let failed = store.merge().author().execute(
        request(MergeFieldKind::Doc),
        plan(json!({"commands": [
            {"type":"containerCreate","slot":0,"kind":"text"}
        ]})),
    );
    assert!(failed.is_err());
    let execution = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [
            {"type":"mapAssign","slot":0,"target":{"type":"root"},"key":"title","value":{"type":"string","value":"fresh"}}
        ]}),
    );
    assert_eq!(
        merge::decode_group(&execution.update)
            .expect("decode rolled-back writer group")
            .counter,
        "0"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the retained placement lifecycle needs one durable field"
)]
fn stateless_plan_keeps_retracted_and_hidden_sequence_tree_placements_traversable() {
    storage::testkit::set_merge_actor_draws(vec![[0x81; 16], [0x82; 16], [0x83; 16], [0x84; 16]]);
    let store = store(
        "merge-author-plan-retained-placements.db",
        MergeFieldKind::Doc,
    );

    let mut seed = store
        .merge()
        .author()
        .open(request(MergeFieldKind::Doc))
        .expect("open seed author");
    let sequence = seed
        .create_container(merge::protocol::ContainerKind::Sequence)
        .expect("create sequence");
    let tree = seed
        .create_container(merge::protocol::ContainerKind::Tree)
        .expect("create tree");
    seed.map_assign(
        None,
        "sequence",
        storage::MergeValue::Container {
            id: sequence.id.clone(),
            kind: merge::protocol::ContainerKind::Sequence,
        },
    )
    .expect("publish sequence");
    seed.map_assign(
        None,
        "tree",
        storage::MergeValue::Container {
            id: tree.id.clone(),
            kind: merge::protocol::ContainerKind::Tree,
        },
    )
    .expect("publish tree");
    let sequence_start = seed
        .position_capture(
            Some(&sequence.id),
            None,
            0,
            merge::token::PositionAffinity::Left,
        )
        .expect("capture sequence start");
    let element = seed
        .sequence_insert_at(
            Some(&sequence.id),
            &sequence_start,
            storage::MergeValue::String {
                value: "old".to_owned(),
            },
        )
        .expect("insert sequence element");
    let node = seed
        .tree_insert(
            &tree.id,
            None,
            None,
            storage::MergeValue::String {
                value: "old".to_owned(),
            },
        )
        .expect("insert tree node");
    let sibling = seed
        .tree_insert(
            &tree.id,
            None,
            Some(&node.id),
            storage::MergeValue::String {
                value: "sibling".to_owned(),
            },
        )
        .expect("insert tree sibling");
    let seed = store.merge().author().encode(seed).expect("encode seed");
    let seed_group = seed.group_id.clone();
    commit_update(&store, seed.update, "retained-placement-seed");

    let mut retract = store
        .merge()
        .author()
        .open(request(MergeFieldKind::Doc))
        .expect("open retraction author");
    retract
        .sequence_retract(Some(&sequence.id), &element.id)
        .expect("retract sequence element");
    retract
        .tree_retract(Some(&tree.id), &node.id)
        .expect("retract tree node");
    let retract = store
        .merge()
        .author()
        .encode(retract)
        .expect("encode retractions");
    commit_update(&store, retract.update, "retained-placement-retract");

    let hidden = store
        .merge()
        .visibility()
        .encode(request(MergeFieldKind::Doc), &seed_group, false)
        .expect("hide seed group");
    commit_update(&store, hidden.update, "retained-placement-hide");

    let sequence_execution = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [{
            "type": "sequenceInsert",
            "slot": 0,
            "target": {"type": "external", "token": sequence.id},
            "anchor": {"type": "before", "ref": {"type": "external", "token": element.position_id}},
            "value": {"type": "string", "value": "before"},
        }]}),
    );
    assert_eq!(operation_types(&sequence_execution), ["sequenceInsert"]);

    let sequence_after = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [{
            "type": "sequenceInsert",
            "slot": 0,
            "target": {"type": "external", "token": sequence.id},
            "anchor": {"type": "after", "ref": {"type": "external", "token": element.position_id}},
            "value": {"type": "string", "value": "after"},
        }]}),
    );
    assert_eq!(operation_types(&sequence_after), ["sequenceInsert"]);

    let tree_execution = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [{
            "type": "treeInsert",
            "slot": 0,
            "target": {"type": "external", "token": tree.id},
            "parent": null,
            "anchor": {"type": "after", "ref": {"type": "external", "token": node.position_id}},
            "value": {"type": "string", "value": "after"},
        }]}),
    );
    assert_eq!(operation_types(&tree_execution), ["treeInsert"]);

    let tree_before = execute(
        &store,
        MergeFieldKind::Doc,
        json!({"commands": [{
            "type": "treeInsert",
            "slot": 0,
            "target": {"type": "external", "token": tree.id},
            "parent": null,
            "anchor": {"type": "before", "ref": {"type": "external", "token": node.position_id}},
            "value": {"type": "string", "value": "before"},
        }]}),
    );
    assert_eq!(operation_types(&tree_before), ["treeInsert"]);

    let wrong_parent = store.merge().author().execute(
        request(MergeFieldKind::Doc),
        plan(json!({"commands": [{
            "type": "treeInsert",
            "slot": 0,
            "target": {"type": "external", "token": tree.id},
            "parent": {"type": "external", "token": sibling.id},
            "anchor": {"type": "before", "ref": {"type": "external", "token": node.position_id}},
            "value": {"type": "string", "value": "wrong parent"},
        }]})),
    );
    assert!(wrong_parent.is_err());
}

#[test]
fn a_mark_spans_a_visible_run_whose_middle_was_deleted() {
    storage::testkit::set_merge_actor_draws(vec![[0x3a; 16]]);
    let store = store(
        "merge-author-plan-mark-across-deletion.db",
        MergeFieldKind::Text,
    );
    let inserted = execute(
        &store,
        MergeFieldKind::Text,
        json!({"commands": [
            {"type": "textInsert", "slot": 0, "target": {"type": "root"}, "anchor": {"type": "start"}, "text": "abcd"}
        ], "result": {"type": "array", "items": [
            {"type": "slot", "slot": 0, "output": "scalar", "scalarOffset": 0},
            {"type": "slot", "slot": 0, "output": "scalar", "scalarOffset": 1},
            {"type": "slot", "slot": 0, "output": "scalar", "scalarOffset": 2},
            {"type": "slot", "slot": 0, "output": "scalar", "scalarOffset": 3}
        ]}}),
    );
    let scalars = inserted
        .result
        .as_array()
        .expect("scalar selectors")
        .clone();
    commit_update(&store, inserted.update, "insert-abcd");
    let deleted = execute(
        &store,
        MergeFieldKind::Text,
        json!({"commands": [
            {"type": "textRetract", "slot": 0, "target": {"type": "root"}, "scalars": [
                {"type": "externalScalar", "selector": scalars[1]},
                {"type": "externalScalar", "selector": scalars[2]}
            ]}
        ]}),
    );
    commit_update(&store, deleted.update, "delete-bc");
    // The visible run is "ad": a mark over it names the scalars a reader lists, which are
    // consecutive in the document even though a deleted span lies between them in its history.
    let marked = execute(
        &store,
        MergeFieldKind::Text,
        json!({"commands": [
            {"type": "textMarkAssign", "slot": 0, "target": {"type": "root"}, "scalars": [
                {"type": "externalScalar", "selector": scalars[0]},
                {"type": "externalScalar", "selector": scalars[3]}
            ], "key": "bold", "value": {"type": "boolean", "value": true}, "affinity": {"start": "fixed", "end": "fixed"}}
        ]}),
    );
    commit_update(&store, marked.update, "mark-ad");
    let page = materialized(
        &store,
        json!({
            "address": {"kind": "text", "ref": null},
            "method": "list",
            "args": {"paginationOpts": {"numItems": 64, "cursor": null}},
        }),
    );
    assert_eq!(page["page"][0]["text"], "ad");
    assert_eq!(page["page"][0]["marks"][0]["key"], "bold");
}
