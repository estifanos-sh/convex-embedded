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

#[test]
fn a_plan_resolving_a_conflict_holds_only_while_its_basis_does() {
    let store = store("edit-basis.db");
    let assign = |value: &str, basis: Option<&str>| {
        let mut command = json!({
            "type": "mapAssign", "slot": 0, "target": {"type": "root"}, "key": "a",
            "value": {"type": "string", "value": value},
        });
        if let Some(basis) = basis {
            command["basis"] = json!(basis);
        }
        edit("n1", "outline", &json!([command]))
    };
    commit(&store, vec![assign("x", None)]).expect("commit");
    let read = store
        .merge()
        .materialized()
        .read(
            &storage::FieldAt::new("notes", "n1", "outline"),
            MergeMaterializedReadRequest::from_json(
                &json!({
                    "address": {"kind": "map", "ref": null},
                    "method": "operation.list",
                    "args": {"key": "a", "maximal": true, "paginationOpts": {"numItems": 64, "cursor": null}},
                })
                .to_string(),
            )
            .expect("request"),
        )
        .expect("read");
    let page: Value = serde_json::from_str(&read.into_json()).expect("json");
    let basis = page["basis"].as_str().expect("basis").to_owned();
    commit(&store, vec![assign("y", None)]).expect("commit");
    assert!(commit(&store, vec![assign("z", Some(&basis))]).is_err());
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

#[test]
fn identical_intents_in_one_commit_are_distinct_effects() {
    let store = store("edit-ordinals.db");
    let add = || op("n1", "votes", MergeOperation::CountAdd { delta: 1.0 });
    let committed = commit(&store, vec![add(), add()]).expect("commit");
    assert_eq!(committed.len(), 2);
    assert_ne!(committed[0].effect_id, committed[1].effect_id);
}
