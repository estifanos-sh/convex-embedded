//! A device row is stored once: its document and its index entries, with no second copy for
//! migration, which reads the source generation's documents. A Linear-shaped load, its segment
//! blocks compressed, is stored in under half its JSON, and a one-field update appends one small
//! log frame.

use crate::support;

use storage::{EmbeddedStore, StoreSchema, TableDef, TablePlacement, WriteBatch};
use support::linear::{id, issue, load, schema, write, Random, ISSUES};
use support::{device_options, log_bytes, stored_bytes};

/// Where a store's bytes go: per file kind, per segment part, and per table the live keys and
/// values, the documents keyspace split by table ordinal and into rows, order and index entries.
fn report(store: &EmbeddedStore, path: &std::path::Path) -> String {
    use std::fmt::Write as _;
    let stored = store.stored().expect("stored");
    let mut out = String::new();
    writeln!(
        out,
        "files {} = log {} + segments {} + manifest {}",
        stored_bytes(path),
        log_bytes(path),
        stored.segments,
        stored_bytes(path) - log_bytes(path) - stored.segments
    )
    .expect("report");
    writeln!(
        out,
        "segments {} = blocks {} ({} blocks, {} bytes decoded: keys {} values {} framing {}) + table {} (filter {}) + footers {}",
        stored.segments,
        stored.block_bytes,
        stored.blocks,
        stored.decoded,
        stored.keys,
        stored.values,
        stored.decoded.saturating_sub(stored.keys + stored.values),
        stored.table,
        stored.filter,
        stored.footer
    ).expect("report");
    writeln!(out, "entries {} live {}", stored.entries, stored.live).expect("report");
    let mut tables: std::collections::BTreeMap<String, (u64, u64, u64)> =
        std::collections::BTreeMap::new();
    for (label, key, value) in store.entries().expect("entries") {
        let label = if label == "space 0x10" {
            let kind = match key.get(4) {
                Some(0) => "rows",
                Some(1) => "order",
                _ => "index",
            };
            let index = if kind == "index" {
                format!(" {}", key.get(5).copied().unwrap_or_default())
            } else {
                String::new()
            };
            format!(
                "documents t{} {kind}{index}",
                key.get(2).copied().unwrap_or_default()
            )
        } else {
            label
        };
        let held = tables.entry(label).or_default();
        held.0 += 1;
        held.1 += key.len() as u64;
        held.2 += value.len() as u64;
    }
    for (label, (count, keys, values)) in tables {
        writeln!(
            out,
            "  {label:<28} {count:>8} entries  keys {keys:>10}  values {values:>10}"
        )
        .expect("report");
    }
    out
}

/// A Linear load at 1x and 10x, closed as the bench closes it: the bytes stored per byte of its
/// rows' JSON stay flat, and below half of it, where the rows' JSON alone is the raw OPFS floor.
#[test]
fn a_linear_load_is_stored_in_under_half_its_json_at_any_size() {
    let mut ratios = Vec::new();
    for issues in [ISSUES / 10, ISSUES] {
        let path = storage::testkit::Scratch::path("space.db");
        let store = EmbeddedStore::open(path.to_str().expect("utf-8"), "", "").expect("open");
        store.setup(&schema()).expect("setup");
        let app = load(&store, issues);
        store.close().expect("close");
        let store = EmbeddedStore::open(path.to_str().expect("utf-8"), "", "").expect("reopen");
        let origins = store.origin_count(2).expect("count");
        let stored = stored_bytes(&path);
        let thousandths = stored * 1000 / app;
        println!(
            "SPACE Linear {issues} issues: {stored} bytes stored for {app} bytes of JSON (0.{thousandths:03}x), {origins} origin records\n{}",
            report(&store, &path)
        );
        assert_eq!(origins, 0, "device rows were copied into the origin log");
        assert!(
            thousandths < 500,
            "a Linear load of {issues} issues took {stored} bytes for {app} bytes of JSON"
        );
        ratios.push(thousandths);
    }
    assert!(
        ratios[1] * 20 <= ratios[0] * 21,
        "bytes stored per byte of JSON grew from 0.{:03}x to 0.{:03}x with ten times the rows",
        ratios[0],
        ratios[1]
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
                search_indexes: Vec::new(),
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
    let origins = store.origin_count(3).expect("count");
    println!("SPACE 1000 local fields: {origins} origin records");
    assert_eq!(origins, 0, "local fields were copied into the origin log");
}
