//! Reference and ownership laws for collaborative fields at the storage boundary: a dynamic
//! container is created and published exactly once in its creating group, and only within its
//! owning field. Run with `--features testkit`.

mod support;
use serde_json::{json, Value};
use storage::*;
use support::*;

fn store(name: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(tmp_path(name).to_str().unwrap(), "", "").unwrap();
    store
        .setup(&StoreSchema {
            hash: "8".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "lists".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    projection: None,
                    member: None,
                }],
                local_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
            }],
        })
        .unwrap();
    for row in ["list-1", "list-2"] {
        store
            .id()
            .write(&IdMapping {
                table: "lists".to_owned(),
                local_id: row.to_owned(),
                mapping: IdMappingContent::Mapped {
                    convex_id: format!("hosted-{row}"),
                },
                created_time: 1,
                updated_time: 1,
            })
            .unwrap();
    }
    store
}

fn author(store: &EmbeddedStore, row: &str, commands: &Value) -> Result<Vec<u8>, StorageError> {
    Ok(store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "lists".to_owned(),
                row_id: row.to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
            },
            MergeAuthorPlan::from_json(
                &json!({ "commands": commands, "result": {"type": "null"} }).to_string(),
            )?,
        )?
        .update)
}

fn apply(
    store: &EmbeddedStore,
    row: &str,
    update: Vec<u8>,
    mutation: &str,
) -> Result<CommitResult, StorageError> {
    store.doc().commit(
        WriteBatch {
            merge_ops: vec![MergeOp {
                row: RowKey {
                    table: "lists".to_owned(),
                    document_id: row.to_owned(),
                },
                field: "body".to_owned(),
                seed: None,
                operation: MergeOperation::FieldMerge { update },
            }],
            ..WriteBatch::default()
        },
        &terminal_options(
            MutationCall {
                args: "{}".to_owned(),
                mutation_id: mutation.to_owned(),
                name: "lists:apply".to_owned(),
            },
            "null",
            true,
            None,
        ),
    )
}

fn published(kind: &str) -> Value {
    json!([
        {"type": "containerCreate", "slot": 0, "kind": kind},
        {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "child",
         "value": {"type": "container", "kind": kind,
                   "ref": {"type": "slot", "slot": 0, "output": "container"}}},
    ])
}

#[test]
fn a_container_created_but_never_published_is_refused_at_authoring() {
    let store = store("reference_unpublished.db");
    assert!(author(
        &store,
        "list-1",
        &json!([{"type": "containerCreate", "slot": 0, "kind": "text"}]),
    )
    .is_err());
}

#[test]
fn a_container_published_twice_in_its_group_is_refused_at_authoring() {
    let store = store("reference_twice.db");
    let mut commands = published("text").as_array().unwrap().clone();
    commands.push(json!({
        "type": "mapAssign", "slot": 2, "target": {"type": "root"}, "key": "copy",
        "value": {"type": "container", "kind": "text",
                  "ref": {"type": "slot", "slot": 0, "output": "container"}},
    }));
    assert!(author(&store, "list-1", &json!(commands)).is_err());
}

#[test]
fn a_container_published_under_the_wrong_kind_is_refused_at_authoring() {
    let store = store("reference_kind.db");
    let mut commands = published("text");
    commands[1]["value"]["kind"] = json!("sequence");
    assert!(author(&store, "list-1", &commands).is_err());
}

#[test]
#[ignore = "open violation: group frames carry no field lineage, and a local commit checks only the \
            epoch, so a group authored for one field is admitted into another; see the \
            guarantees page"]
fn a_group_authored_for_one_field_is_refused_by_another() {
    let store = store("reference_cross_field.db");
    let update = author(&store, "list-1", &published("text")).unwrap();
    assert!(
        apply(&store, "list-2", update.clone(), "cross").is_err(),
        "a group authored for list-1 was admitted into list-2",
    );
    apply(&store, "list-1", update, "own").unwrap();
}
