//! An inline field past a Convex document's bounds answers the typed `limitExceeded` on the
//! device's row projection and value read, never a row that no write can stage; a paged field
//! holding the same history is never projected into its row and reads a bounded page (AGENTS.md,
//! "Bounds").

use serde_json::{json, Value};
use storage::{
    ColValue, DocWrite, EmbeddedStore, FieldAt, IdMapping, IdMappingContent,
    MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind, MergeMaterializedReadRequest, MergeOp,
    MergeOperation, MutationCall, RowKey, StorageError, StoreSchema, TableDef, TablePlacement,
    WriteBatch,
};

use crate::support::{plan, terminal_options};

const KEYS_PER_GROUP: usize = 128;

fn field(name: &str, paged: bool) -> MergeFieldDef {
    MergeFieldDef {
        field: name.to_owned(),
        kind: MergeFieldKind::Doc,
        optional: false,
        projection: None,
        paged,
        member: None,
    }
}

fn store(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store =
        EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "").expect("open");
    store
        .setup(&StoreSchema {
            hash: "b".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![field("inline", false), field("paged", true)],
                local_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup");
    store
        .id()
        .write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "n1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-n1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("row mapping");
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "notes".to_owned(),
                    id: "n1".to_owned(),
                    data: storage::testkit::data(r#"{"inline":{},"paged":{}}"#),
                    cols: Vec::<(String, ColValue)>::new(),
                    creation_time: 1.0,
                }],
                ..WriteBatch::default()
            },
            &terminal_options(call("seed"), "null", true, None),
        )
        .expect("row");
    store
}

fn call(mutation_id: &str) -> MutationCall {
    MutationCall {
        args: "{}".to_owned(),
        mutation_id: mutation_id.to_owned(),
        name: "notes:apply".to_owned(),
    }
}

/// Assign root keys `keys` of `name`, one group of at most `KEYS_PER_GROUP` keys per commit.
fn assign(store: &EmbeddedStore, name: &str, keys: std::ops::Range<usize>) {
    let keys = keys.collect::<Vec<_>>();
    for chunk in keys.chunks(KEYS_PER_GROUP) {
        let commands = chunk
            .iter()
            .enumerate()
            .map(|(slot, key)| {
                json!({"type": "mapAssign", "slot": slot, "target": {"type": "root"},
                       "key": format!("k{key}"), "value": {"type": "integer", "value": "1"}})
            })
            .collect::<Vec<_>>();
        let executed = store
            .merge()
            .author()
            .execute(
                MergeFieldAuthorRequest {
                    table: "notes".to_owned(),
                    row_id: "n1".to_owned(),
                    field: name.to_owned(),
                    kind: MergeFieldKind::Doc,
                },
                plan(json!({ "commands": commands })),
            )
            .expect("author");
        store
            .doc()
            .commit(
                WriteBatch {
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "notes".to_owned(),
                            document_id: "n1".to_owned(),
                        },
                        field: name.to_owned(),
                        seed: None,
                        operation: MergeOperation::FieldMerge {
                            update: executed.update,
                        },
                    }],
                    ..WriteBatch::default()
                },
                &terminal_options(call(&format!("{name}-{}", chunk[0])), "null", true, None),
            )
            .expect("commit");
    }
}

fn refused(result: Result<impl std::fmt::Debug, StorageError>) {
    match result {
        Err(error @ StorageError::Inadmissible(merge::Refusal::LimitExceeded)) => {
            assert_eq!(error.code(), "EMBEDDED_INADMISSIBLE");
        }
        other => panic!("expected the typed limitExceeded, got {other:?}"),
    }
}

#[test]
fn an_inline_field_past_its_key_bound_reads_typed_and_one_at_it_reads_whole() {
    let store = store("bounds-inline.db");
    assign(&store, "inline", 0..1024);
    let row: Value = storage::json::encode(
        &store
            .doc()
            .read("notes", "n1")
            .expect("a field at its bound reads")
            .expect("row")
            .document()
            .expect("row"),
    );
    assert_eq!(
        row["inline"].as_object().map(serde_json::Map::len),
        Some(1024)
    );
    assign(&store, "inline", 1024..1025);
    refused(store.doc().read("notes", "n1"));
    refused(
        store
            .doc()
            .read_fields("notes", "n1", Some(&["inline".to_owned()])),
    );
    refused(
        store
            .merge()
            .value()
            .read(&FieldAt::new("notes", "n1", "inline"), &[]),
    );
}

#[test]
fn a_paged_field_past_every_inline_bound_reads_its_handle_and_bounded_pages() {
    let store = store("bounds-paged.db");
    assign(&store, "paged", 0..2048);
    let row: Value = storage::json::encode(
        &store
            .doc()
            .read_fields("notes", "n1", Some(&["paged".to_owned()]))
            .expect("a paged field is never projected")
            .expect("row")
            .document()
            .expect("row"),
    );
    assert_eq!(row["paged"]["kind"], "docField");
    let page: Value = serde_json::from_str(
        &store
            .merge()
            .materialized()
            .read(
                &FieldAt::new("notes", "n1", "paged"),
                MergeMaterializedReadRequest::from_json(
                    &json!({
                        "address": {"kind": "map"},
                        "method": "list",
                        "args": {"paginationOpts": {"numItems": 64, "cursor": null}},
                    })
                    .to_string(),
                )
                .expect("request"),
            )
            .expect("read")
            .into_json(),
    )
    .expect("json");
    assert_eq!(page["page"].as_array().map(Vec::len), Some(64));
    assert_eq!(page["isDone"], false);
}
