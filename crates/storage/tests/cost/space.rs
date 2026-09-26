//! A device row is stored once: its document and its index entries, with no second copy for
//! migration, which reads the source generation's documents. A Linear-shaped load stays within a
//! small multiple of its JSON, and a one-field update appends one small log frame.

use crate::support;

use storage::{EmbeddedStore, StoreSchema, TableDef, TablePlacement, WriteBatch};
use support::linear::{id, issue, load, schema, write, Random, ISSUES};
use support::{device_options, log_bytes, stored_bytes};

#[test]
fn a_linear_load_is_stored_within_its_json() {
    let path = storage::testkit::Scratch::path("space.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    let app = load(&store, ISSUES);
    store.wal().write().expect("checkpoint");
    let origins = store
        .sql_count("SELECT COUNT(*) FROM __embedded_origin WHERE kind = 2")
        .expect("count")
        .unwrap_or(0);
    let stored = stored_bytes(&path);
    let hundredths = stored * 100 / app;
    println!(
        "SPACE Linear {ISSUES} issues: {stored} bytes stored for {app} bytes of JSON ({}.{:02}x), {origins} origin records",
        hundredths / 100,
        hundredths % 100
    );
    assert_eq!(origins, 0, "device rows were copied into the origin log");
    // Binary values under their table's shape, rows keyed by id and names as ordinals hold it at
    // 1.12x.
    assert!(
        hundredths <= 112,
        "a Linear load of {ISSUES} issues took {stored} bytes for {app} bytes of JSON"
    );
}

/// An update of one field of one row appends one log frame of about the row: no index entry the
/// update leaves unchanged is rewritten, and neither is the row's id entry.
#[test]
fn a_one_field_update_appends_about_its_row() {
    let path = storage::testkit::Scratch::path("update.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    load(&store, 1_000);
    store.wal().write().expect("checkpoint");
    let mut random = Random(7);
    let mut data = issue(&mut random, 500);
    data["title"] = serde_json::json!("an updated title");
    let update = write(
        &store,
        "issues",
        id("issues", 500),
        &data,
        &["team", "state", "sortOrder", "assignee", "updatedAt"],
    );
    let created = update.creation_time;
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![update],
                ..WriteBatch::default()
            },
            &device_options(),
        )
        .expect("seed the row's index entries");
    data["title"] = serde_json::json!("an updated title, again");
    let mut update = write(
        &store,
        "issues",
        id("issues", 500),
        &data,
        &["team", "state", "sortOrder", "assignee", "updatedAt"],
    );
    update.creation_time = created;
    // The row as the store keeps it: its values under the table's shape, without field names.
    let storage::Value::Object(fields) = storage::Value::decode(&update.data).expect("data") else {
        panic!("an issue is an object");
    };
    let row = value::Shape::new(fields.keys().cloned())
        .encode(&fields)
        .len() as u64;
    let before = log_bytes(&path);
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![update],
                ..WriteBatch::default()
            },
            &device_options(),
        )
        .expect("update");
    let frame = log_bytes(&path) - before;
    println!("UPDATE one field of a {row} byte row appended {frame} log bytes");
    // The design's bound: the row, its key, the frame header and the commit-sequence mark.
    assert!(
        frame <= row + 64,
        "a one-field update of a {row} byte row appended {frame} log bytes"
    );
}

/// A local field is stored once too: its row in the local-fields table, with no origin record;
/// migration reads the source generation's local fields.
#[test]
fn a_local_field_is_stored_once() {
    let store = EmbeddedStore::open(":memory:", "", "").expect("open");
    store
        .setup(&StoreSchema {
            hash: "6".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "notes".into(),
                placement: TablePlacement::Replicated,
                local_fields: vec![storage::LocalFieldDef {
                    field: "draft".into(),
                    validator: None,
                }],
                columns: vec![],
                merge_fields: vec![],
                document: None,
                indexes: vec![],
            }],
        })
        .expect("setup");
    store
        .doc()
        .commit(
            WriteBatch {
                local_field_writes: (0..1_000)
                    .map(|row| storage::LocalFieldWrite {
                        table: "notes".into(),
                        id: format!("notes|{row:032}"),
                        field: "draft".into(),
                        value: serde_json::json!(format!("draft {row}")),
                    })
                    .collect(),
                ..WriteBatch::default()
            },
            &device_options(),
        )
        .expect("commit");
    let origins = store
        .sql_count("SELECT COUNT(*) FROM __embedded_origin WHERE kind = 3")
        .expect("count")
        .unwrap_or(0);
    println!("SPACE 1000 local fields: {origins} origin records");
    assert_eq!(origins, 0, "local fields were copied into the origin log");
}
