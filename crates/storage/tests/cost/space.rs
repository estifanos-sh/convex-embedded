//! A device row is stored once: its document and its index entries, with no second copy for
//! migration, which reads the source generation's documents. A Linear-shaped load stays within a
//! small multiple of its JSON.

use crate::support;

use storage::{
    ColValue, ColumnDef, DocWrite, EmbeddedStore, IndexDef, StoreSchema, TableDef, TablePlacement,
    WriteBatch,
};
use support::{device_options, stored_bytes};

const ROWS: usize = 5_000;
const BATCH: usize = 500;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "5".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".into(),
            placement: TablePlacement::Device,
            local_fields: vec![],
            columns: vec![
                ColumnDef {
                    name: "team".into(),
                    field: None,
                },
                ColumnDef {
                    name: "state".into(),
                    field: None,
                },
            ],
            merge_fields: vec![],
            document: None,
            indexes: vec![IndexDef {
                name: "by_team_state".into(),
                fields: vec!["team".into(), "state".into()],
                columns: None,
            }],
        }],
    }
}

fn issue(store: &EmbeddedStore, row: usize) -> DocWrite {
    let team = format!("team{}", row % 8);
    let state = format!("state{}", row % 5);
    let data = serde_json::json!({
        "team": team,
        "state": state,
        "title": "an issue",
        "description": "d".repeat(600),
        "priority": row % 4,
    })
    .to_string();
    DocWrite {
        table: "issues".into(),
        id: format!("issue{row:08}"),
        data,
        cols: vec![
            ("team".into(), ColValue::Text(team)),
            ("state".into(), ColValue::Text(state)),
        ],
        creation_time: store.clock().read().expect("clock"),
    }
}

#[test]
fn a_device_row_is_stored_once() {
    let path = storage::testkit::Scratch::path("space.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    let mut app = 0;
    for start in (0..ROWS).step_by(BATCH) {
        let writes: Vec<DocWrite> = (start..start + BATCH)
            .map(|row| issue(&store, row))
            .collect();
        app += writes
            .iter()
            .map(|write| write.data.len() as u64)
            .sum::<u64>();
        store
            .doc()
            .commit(
                WriteBatch {
                    doc_writes: writes,
                    ..WriteBatch::default()
                },
                &device_options(),
            )
            .expect("commit");
    }
    store.wal().write().expect("checkpoint");
    let origins = store
        .sql_count("SELECT COUNT(*) FROM __embedded_origin WHERE kind = 2")
        .expect("count")
        .unwrap_or(0);
    let stored = stored_bytes(&path);
    let tenths = stored * 10 / app;
    println!(
        "SPACE {ROWS} device rows: {stored} bytes stored for {app} bytes of JSON ({}.{}x), {origins} origin records",
        tenths / 10,
        tenths % 10
    );
    assert_eq!(origins, 0, "device rows were copied into the origin log");
    assert!(
        tenths <= 16,
        "{ROWS} device rows took {stored} bytes for {app} bytes of JSON"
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
