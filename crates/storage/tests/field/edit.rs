//! A mutation's edits to a field commit as one plan the commit authors: one group under the
//! field's writer, byte for byte the group the field's author drafts from the same plan, carried
//! as the authored bytes it is, and judged by the plan's bases, requirements and member schema.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use storage::{
    CommitOptions, EmbeddedStore, IdMapping, IdMappingContent, MergeAuthorPlan,
    MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind, MergeMaterializedReadRequest, MergeOp,
    MergeOperation, MergeWireOp, RowKey, StorageError, StoreSchema, TableDef, TablePlacement,
    WriteBatch,
};

fn field(name: &str, kind: MergeFieldKind, member: Option<Value>) -> MergeFieldDef {
    MergeFieldDef {
        field: name.to_owned(),
        kind,
        optional: false,
        paged: false,
        projection: None,
        member: member.map(|member| serde_json::from_value(member).expect("member validator")),
    }
}

fn store(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store =
        EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "").expect("open");
    store
        .setup(&StoreSchema {
            hash: "8".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![
                    field("body", MergeFieldKind::Text, None),
                    field("outline", MergeFieldKind::Doc, None),
                    field("votes", MergeFieldKind::Count, None),
                    field("tags", MergeFieldKind::Set, Some(json!({"type": "string"}))),
                ],
                local_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup");
    for row in ["n1", "n2"] {
        store
            .id()
            .write(&IdMapping {
                table: "notes".to_owned(),
                local_id: row.to_owned(),
                mapping: IdMappingContent::Mapped {
                    convex_id: format!("hosted-{row}"),
                },
                created_time: 1,
                updated_time: 1,
            })
            .expect("row mapping");
    }
    store
}

fn plan(commands: &Value) -> String {
    json!({"commands": commands, "result": {"type": "null"}}).to_string()
}

fn op(row: &str, field: &str, operation: MergeOperation) -> MergeOp {
    MergeOp {
        row: RowKey {
            table: "notes".to_owned(),
            document_id: row.to_owned(),
        },
        field: field.to_owned(),
        seed: None,
        operation,
    }
}

fn edit(row: &str, field: &str, commands: &Value) -> MergeOp {
    op(
        row,
        field,
        MergeOperation::Plan {
            plan: plan(commands),
            group: None,
        },
    )
}

fn commit(
    store: &EmbeddedStore,
    merge_ops: Vec<MergeOp>,
) -> Result<Vec<MergeWireOp>, StorageError> {
    Ok(store
        .doc()
        .commit(
            WriteBatch {
                merge_ops,
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )?
        .merge_ops)
}

fn insert(text: &str) -> Value {
    json!([{
        "type": "textInsert", "slot": 0, "target": {"type": "root"},
        "anchor": {"type": "end"}, "text": text,
    }])
}

fn group(payload: &[u8]) -> (String, u64) {
    let group = merge::decode_group(payload).expect("one canonical group");
    (group.actor_id, group.counter.parse().expect("counter"))
}

#[test]
fn a_committed_plan_is_the_group_the_fields_author_drafts_under_its_writer() {
    let store = store("edit-drafted.db");
    let commands = insert("hello");
    let drafted = store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "notes".to_owned(),
                row_id: "n1".to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Text,
            },
            MergeAuthorPlan::from_json(&plan(&commands)).expect("plan"),
        )
        .expect("draft");
    let committed = commit(&store, vec![edit("n1", "body", &commands)]).expect("commit");
    let [wire] = committed.as_slice() else {
        panic!("one group per edited field");
    };
    assert_eq!(wire.payload, drafted.update);
    let hash = merge::bytes::hex(&Sha256::digest(&wire.payload));
    assert_eq!(wire.hash, hash);
    assert_eq!(wire.intent, json!({"op": "merge", "updateHash": hash}));
    let (actor, counter) = group(&wire.payload);
    assert_eq!(actor, wire.actor_id);
    assert_eq!(counter, 0);

    let next = commit(&store, vec![edit("n1", "body", &insert(" world"))]).expect("commit");
    assert_eq!(group(&next[0].payload), (actor.clone(), 1));
    let other = commit(
        &store,
        vec![edit(
            "n1",
            "votes",
            &json!([{
                "type": "countAdd", "slot": 0, "target": {"type": "root"}, "delta": "2",
            }]),
        )],
    )
    .expect("commit");
    assert_ne!(other[0].actor_id, actor, "an actor writes one field");
}

#[test]
fn a_refused_plan_lands_nothing_and_spends_no_counter() {
    let store = store("edit-refused.db");
    commit(&store, vec![edit("n1", "tags", &json!([{
        "type": "setAdd", "slot": 0, "target": {"type": "root"}, "value": {"type": "string", "value": "a"},
    }]))])
    .expect("commit");
    let refused = commit(
        &store,
        vec![edit(
            "n1",
            "tags",
            &json!([{
                "type": "setAdd", "slot": 0, "target": {"type": "root"}, "value": {"type": "integer", "value": "1"},
            }]),
        )],
    );
    assert!(matches!(
        refused,
        Err(StorageError::Inadmissible(
            merge::Refusal::MemberSchemaMismatch
        ))
    ));
    let next = commit(&store, vec![edit("n1", "tags", &json!([{
        "type": "setAdd", "slot": 0, "target": {"type": "root"}, "value": {"type": "string", "value": "b"},
    }]))])
    .expect("commit");
    assert_eq!(group(&next[0].payload).1, 1);
}

/// A slot's maximal set as `operation.list({ maximal: true })` seals it: the root map's key, or
/// the one slot of a cell the doc publishes under a key.
fn basis(store: &EmbeddedStore, address: &Value, args: Value) -> String {
    let mut args = args;
    args["maximal"] = json!(true);
    args["paginationOpts"] = json!({"numItems": 64, "cursor": null});
    let read = store
        .merge()
        .materialized()
        .read(
            &storage::FieldAt::new("notes", "n1", "outline"),
            MergeMaterializedReadRequest::from_json(
                &json!({"address": address, "method": "operation.list", "args": args}).to_string(),
            )
            .expect("request"),
        )
        .expect("read");
    let page: Value = serde_json::from_str(&read.into_json()).expect("json");
    page["basis"].as_str().expect("basis").to_owned()
}

/// A resolution is an assignment naming the basis it read: it commits while the slot's maximal
/// set is still that basis and is refused once another assignment has landed there since, for a
/// key of the doc's root map and for a cell alike, after any drawn number of assignments.
#[test]
fn a_plan_resolving_a_conflict_holds_only_while_its_basis_does() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let store = store("edit-basis.db");
        let cell = tc.draw(hegel::generators::booleans());
        let (target, address, args) = if cell {
            let commands = json!([
                {"type": "containerCreate", "slot": 0, "kind": "cell"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "c",
                 "value": {"type": "container", "kind": "cell", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            ]);
            let created = store
                .merge()
                .author()
                .execute(
                    request("outline", MergeFieldKind::Doc),
                    MergeAuthorPlan::from_json(
                        &json!({"commands": commands, "result": {"type": "slot", "slot": 0, "output": "container"}})
                            .to_string(),
                    )
                    .expect("plan"),
                )
                .expect("draft");
            commit(&store, vec![edit("n1", "outline", &commands)]).expect("create the cell");
            let token = created.result;
            (
                json!({"type": "external", "token": token}),
                json!({"kind": "cell", "ref": {"id": token, "kind": "cell"}}),
                json!({}),
            )
        } else {
            (json!({"type": "root"}), json!({"kind": "map", "ref": null}), json!({"key": "a"}))
        };
        let assign = |value: usize, basis: Option<&str>| {
            let mut command = if cell {
                json!({"type": "cellAssign", "slot": 0, "target": target})
            } else {
                json!({"type": "mapAssign", "slot": 0, "target": target, "key": "a"})
            };
            command["value"] = json!({"type": "string", "value": value.to_string()});
            if let Some(basis) = basis {
                command["basis"] = json!(basis);
            }
            edit("n1", "outline", &json!([command]))
        };
        let before = tc.draw(hegel::generators::integers::<usize>().min_value(1).max_value(3));
        for value in 0..before {
            commit(&store, vec![assign(value, None)]).expect("assign");
        }
        let read = basis(&store, &address, args);
        let stale = tc.draw(hegel::generators::booleans());
        if stale {
            commit(&store, vec![assign(before, None)]).expect("assign");
        }
        let resolved = commit(&store, vec![assign(before + 1, Some(&read))]);
        assert_eq!(resolved.is_ok(), !stale, "{resolved:?}");
    })
    .settings(
        hegel::Settings::new()
            .test_cases(40)
            .derandomize(true)
            .database(None),
    )
    .run();
}

#[test]
fn a_plan_naming_another_fields_identity_is_an_invalid_argument() {
    let store = store("edit-scope.db");
    let drafted = store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "notes".to_owned(),
                row_id: "n2".to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Text,
            },
            MergeAuthorPlan::from_json(
                &json!({
                    "commands": insert("elsewhere"),
                    "result": {"type": "slot", "slot": 0, "output": "operation"},
                })
                .to_string(),
            )
            .expect("plan"),
        )
        .expect("draft");
    let refused = commit(&store, vec![edit("n1", "body", &json!([{
        "type": "textInsert", "slot": 0, "target": {"type": "root"},
        "anchor": {"type": "after", "ref": {"type": "externalScalar", "selector": {"operationId": drafted.result, "scalarOffset": 0}}},
        "text": "x",
    }]))])
    .expect_err("another field's identity");
    assert_eq!(refused.code(), "EMBEDDED_INVALID_ARGUMENT");
    assert!(refused.to_string().contains("scopeMismatch"));
}

fn request(field: &str, kind: MergeFieldKind) -> MergeFieldAuthorRequest {
    MergeFieldAuthorRequest {
        table: "notes".to_owned(),
        row_id: "n1".to_owned(),
        field: field.to_owned(),
        kind,
    }
}

fn bound(field: &str, commands: &Value, group: Vec<u8>) -> MergeOp {
    op(
        "n1",
        field,
        MergeOperation::Plan {
            plan: plan(commands),
            group: Some(group),
        },
    )
}

fn text(store: &EmbeddedStore) -> String {
    let value: Value = serde_json::from_str(
        &store
            .merge()
            .value()
            .read(&storage::FieldAt::new("notes", "n1", "body"), &[])
            .expect("value")
            .expect("a written field")
            .into_json(),
    )
    .expect("json");
    value.as_str().expect("text").to_owned()
}

/// The field's text after one committed insertion of "hello", and the group that inserted it.
fn hello(store: &EmbeddedStore) -> storage::MergeToken {
    let drafted = store
        .merge()
        .author()
        .execute(
            request("body", MergeFieldKind::Text),
            MergeAuthorPlan::from_json(&plan(&insert("hello"))).expect("plan"),
        )
        .expect("draft");
    let committed = commit(store, vec![edit("n1", "body", &insert("hello"))]).expect("commit");
    assert_eq!(committed[0].payload, drafted.update);
    drafted.group_id
}

fn visibility(target: &Value, visible: bool, commands: &Value) -> String {
    json!({
        "commands": commands, "result": {"type": "null"},
        "visibility": {"target": target, "visible": visible},
    })
    .to_string()
}

#[test]
fn the_writer_names_the_group_its_committed_plan_authors_and_refuses_one_it_moved_past() {
    let store = store("edit-writer.db");
    let writer = store
        .merge()
        .author()
        .writer(request("body", MergeFieldKind::Text))
        .expect("writer");
    assert_eq!(writer.group.len(), 24);
    let committed = commit(
        &store,
        vec![bound("body", &insert("a"), writer.group.clone())],
    )
    .expect("the writer's own group commits");
    let (actor, counter) = group(&committed[0].payload);
    assert_eq!(actor, merge::bytes::hex(&writer.group[..16]));
    assert_eq!(counter.to_be_bytes(), writer.group[16..]);

    let stale = commit(
        &store,
        vec![bound("body", &insert("b"), writer.group.clone())],
    );
    assert!(stale.is_err(), "a group its writer moved past is refused");
    assert_eq!(text(&store), "a");
    let next = store
        .merge()
        .author()
        .writer(request("body", MergeFieldKind::Text))
        .expect("writer");
    assert_eq!(next.group[..16], writer.group[..16]);
    assert_eq!(next.group[16..], 1u64.to_be_bytes());
    commit(&store, vec![bound("body", &insert("b"), next.group)]).expect("the next group");
    assert_eq!(text(&store), "ab");
}

#[test]
fn a_visibility_plan_hides_and_shows_its_target_by_either_token_spelling() {
    let store = store("edit-visibility.db");
    let target = hello(&store);
    let base64 = serde_json::to_value(&target).expect("token");
    assert!(base64["bytes"].is_string());
    let array = json!({"bytes": target.bytes, "key": target.key});
    assert!(array["bytes"].is_array());

    let hide = |spelled: &Value, visible: bool| {
        op(
            "n1",
            "body",
            MergeOperation::Plan {
                plan: visibility(spelled, visible, &json!([])),
                group: None,
            },
        )
    };
    commit(&store, vec![hide(&base64, false)]).expect("hide");
    assert_eq!(text(&store), "");
    commit(&store, vec![hide(&array, true)]).expect("show");
    assert_eq!(text(&store), "hello");

    let beside = op(
        "n1",
        "body",
        MergeOperation::Plan {
            plan: visibility(&base64, false, &insert("!")),
            group: None,
        },
    );
    assert!(
        commit(&store, vec![beside]).is_err(),
        "a visibility edit is a group of its own"
    );
    let malformed = op(
        "n1",
        "body",
        MergeOperation::Plan {
            plan: visibility(&json!({"bytes": 7, "key": target.key}), false, &json!([])),
            group: None,
        },
    );
    assert!(commit(&store, vec![malformed]).is_err());
    assert_eq!(text(&store), "hello");
}

#[test]
fn a_preview_of_a_writer_bound_plan_authors_as_that_group() {
    let store = store("edit-preview.db");
    let target = hello(&store);
    let writer = store
        .merge()
        .author()
        .writer(request("body", MergeFieldKind::Text))
        .expect("writer");
    let at = storage::FieldAt::new("notes", "n1", "body");
    let hide = op(
        "n1",
        "body",
        MergeOperation::Plan {
            plan: visibility(
                &serde_json::to_value(&target).expect("token"),
                false,
                &json!([]),
            ),
            group: Some(writer.group),
        },
    );
    let previewed: Value = serde_json::from_str(
        &store
            .merge()
            .value()
            .read(&at, &[hide])
            .expect("preview")
            .expect("value")
            .into_json(),
    )
    .expect("json");
    assert_eq!(previewed, json!(""));
    assert_eq!(text(&store), "hello");

    let preview = |group: Option<Vec<u8>>| {
        store
            .merge()
            .materialization()
            .read(
                "notes",
                "n1",
                &[op(
                    "n1",
                    "body",
                    MergeOperation::Plan {
                        plan: plan(&insert("!")),
                        group,
                    },
                )],
            )
            .expect("preview")
            .into_iter()
            .find(|field| field.field == "body")
            .expect("body")
            .hash
    };
    assert_eq!(
        preview(Some(vec![7; 16])),
        preview(None),
        "a group no writer names previews as the replica's own edit"
    );
}

#[test]
fn a_count_plan_whose_sum_would_leave_i64_is_refused_and_spends_no_counter() {
    let store = store("edit-count.db");
    let add = |delta: &str| {
        edit(
            "n1",
            "votes",
            &json!([{"type": "countAdd", "slot": 0, "target": {"type": "root"}, "delta": delta}]),
        )
    };
    commit(&store, vec![add(&i64::MAX.to_string())]).expect("the largest count");
    let refused = commit(&store, vec![add("1")]).expect_err("past i64");
    assert!(refused.to_string().contains("representable"));
    let back = commit(&store, vec![add("-1")]).expect("back inside");
    assert_eq!(group(&back[0].payload).1, 1);
}

#[test]
fn a_sequence_locates_the_element_it_renders_at_an_index() {
    let store = store("edit-locate.db");
    let commands = json!([
        {"type": "containerCreate", "slot": 0, "kind": "sequence"},
        {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "list",
         "value": {"type": "container", "kind": "sequence",
                   "ref": {"type": "slot", "slot": 0, "output": "container"}}},
        {"type": "sequenceInsert", "slot": 2, "target": {"type": "slot", "slot": 0},
         "anchor": {"type": "start"}, "value": {"type": "string", "value": "a"}},
        {"type": "sequenceInsert", "slot": 3, "target": {"type": "slot", "slot": 0},
         "anchor": {"type": "after", "ref": {"type": "slot", "slot": 2, "output": "position"}},
         "value": {"type": "string", "value": "b"}},
    ]);
    let body =
        json!({"commands": commands, "result": {"type": "slot", "slot": 0, "output": "container"}})
            .to_string();
    let drafted = store
        .merge()
        .author()
        .execute(
            request("outline", MergeFieldKind::Doc),
            MergeAuthorPlan::from_json(&body).expect("plan"),
        )
        .expect("draft");
    commit(&store, vec![edit("n1", "outline", &commands)]).expect("commit");
    let locate = |index: usize| -> Value {
        let read = store
            .merge()
            .materialized()
            .read(
                &storage::FieldAt::new("notes", "n1", "outline"),
                MergeMaterializedReadRequest::from_json(
                    &json!({
                        "address": {"kind": "sequence", "ref": {"id": drafted.result, "kind": "sequence"}},
                        "method": "locate",
                        "args": {"index": index.to_string()},
                    })
                    .to_string(),
                )
                .expect("request"),
            )
            .expect("locate");
        serde_json::from_str(&read.into_json()).expect("json")
    };
    assert_eq!(locate(0)["value"]["value"], json!("a"));
    assert_eq!(locate(1)["value"]["value"], json!("b"));
    assert_ne!(locate(0)["id"], locate(1)["id"]);
    assert_eq!(locate(2), Value::Null);
}
