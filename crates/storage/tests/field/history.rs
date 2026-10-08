//! A field's history on the device is read whole however long it grows: hydration reads its
//! effects a bounded page at a time and refuses none of them for their number or their bytes.
//!
//! - Any length: a field written offline far past what one Convex value holds reads and writes
//!   after a cold open.
//! - Linear: hydrating a field cold costs its history once, so ten times the groups cost at most
//!   ten times the work, whatever page they fall on.

use ::testkit::{Dimension, Scaling, Shape, Work};
use serde_json::json;
use storage::*;

use crate::support;
use crate::HEAP;

fn schema(kind: MergeFieldKind) -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            columns: vec![],
            merge_fields: vec![MergeFieldDef {
                field: "body".into(),
                kind,
                optional: false,
                projection: None,
                member: None,
                shape: None,
            }],
            document: None,
            indexes: vec![],
        }],
    }
}

fn open(path: &std::path::Path, kind: MergeFieldKind) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema(kind)).expect("setup");
    store
}

fn insert(store: &EmbeddedStore) {
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".into(),
                    id: "source".into(),
                    data: storage::testkit::data("{}"),
                    cols: vec![],
                    creation_time: store.clock().read().expect("clock"),
                }],
                fresh_ids: vec![RowKey {
                    table: "issues".into(),
                    document_id: "source".into(),
                }],
                ..WriteBatch::default()
            },
            &support::inserting("insert-source"),
        )
        .expect("insert");
}

fn edit(store: &EmbeddedStore, operation: MergeOperation) {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".into(),
                        document_id: "source".into(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation,
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("edit");
}

/// Assigns `value` to the document's `title`.
fn assign(value: &str) -> MergeOperation {
    MergeOperation::Plan {
        plan: storage::testkit::plan(
            &json!({
                "commands": [{
                    "type": "mapAssign", "slot": 0, "target": {"type": "root"}, "key": "title",
                    "value": {"type": "string", "value": value},
                }],
                "result": {"type": "null"},
            })
            .to_string(),
        )
        .expect("plan"),
        group: None,
    }
}

fn value(store: &EmbeddedStore) -> serde_json::Value {
    store
        .merge()
        .value()
        .read(&FieldAt::new("issues", "source", "body"), &[])
        .expect("the field reads")
        .map(|value| storage::json::text(&value))
        .map(|json| serde_json::from_str(&json).expect("a JSON value"))
        .expect("a value")
}

/// A field written offline with more history than one Convex value holds (a long session's
/// worth: 13 MiB of assignments to one key) opens cold, reads its value, and takes the next
/// write.
#[test]
fn a_field_whose_history_passes_what_one_value_holds_reads_and_writes_cold() {
    let path = storage::testkit::Scratch::path("history-long.db");
    {
        let store = open(&path, MergeFieldKind::Doc);
        insert(&store);
        for round in 0..56_u8 {
            edit(
                &store,
                assign(&char::from(b'a' + round % 26).to_string().repeat(250_000)),
            );
        }
        edit(&store, assign("kept"));
    }
    let store = open(&path, MergeFieldKind::Doc);
    assert_eq!(value(&store), json!({"title": "kept"}));
    edit(&store, assign("next"));
    assert_eq!(value(&store), json!({"title": "next"}));
}

/// What opening the field cold and writing one more group spends, with `groups` before it.
fn hydrated(shape: &Shape) -> Work {
    let path =
        storage::testkit::Scratch::path(&format!("history-scale-{}.db", shape.count("groups")));
    {
        let store = open(&path, MergeFieldKind::Text);
        insert(&store);
        for _ in 0..shape.count("groups") {
            edit(&store, support::insert_text("end", "y"));
        }
    }
    let store = open(&path, MergeFieldKind::Text);
    let before = store.work();
    let (usage, ()) = HEAP.measure(|| edit(&store, support::insert_text("end", "z")));
    Work::new()
        .with("hydrate work", store.work() - before)
        .with("hydrate bytes", usage.allocated)
        .with("hydrate blocks", usage.blocks)
}

#[test]
fn a_cold_field_hydrates_its_history_linearly_as_it_scales() {
    Scaling::new(&[Dimension::linear("groups", 100, 300)])
        .slack("hydrate work", 256)
        .slack("hydrate bytes", 1 << 20)
        .slack("hydrate blocks", 4_096)
        .run(support::settings(2), hydrated);
}
