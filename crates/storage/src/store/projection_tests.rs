use std::cell::Cell;

use serde_json::{json, Value as Json};

use super::{HYDRATIONS, PAGED_OFF, PAGE_READS, PAGE_WRITES};
use crate::{
    CommitOptions, DocWrite, EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeFieldDef,
    MergeFieldKind, MergeMaterializedReadRequest, MergeOp, MergeOperation, RowKey, StoreSchema,
    TableDef, TablePlacement, WriteBatch,
};

const AT: FieldAt<'static> = FieldAt::new("notes", "note-1", "body");

fn open(path: &std::path::Path) -> EmbeddedStore {
    let store =
        EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "").expect("open");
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
                    kind: MergeFieldKind::Text,
                    optional: false,
                    projection: None,
                    member: None,
                }],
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
            local_id: "note-1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-note-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("row mapping");
    store
}

fn splice(store: &EmbeddedStore, index: i64, delete: i64, insert: &str, first: bool) {
    if first {
        store
            .doc()
            .commit(
                WriteBatch {
                    doc_writes: vec![DocWrite {
                        table: "notes".to_owned(),
                        id: "note-1".to_owned(),
                        data: "{}".to_owned(),
                        cols: Vec::new(),
                        creation_time: 1.0,
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .expect("row commits");
        // The first read of a row's field establishes its lineage, as a device's first open does.
        page(store, None);
    }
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
                    operation: MergeOperation::TextSplice {
                        index,
                        delete,
                        insert: insert.to_owned(),
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("splice commits");
}

fn page(store: &EmbeddedStore, cursor: Option<&str>) -> Json {
    let result = store
        .merge()
        .materialized()
        .read(
            &AT,
            MergeMaterializedReadRequest::from_json(
                &json!({
                    "address": {"kind": "text"},
                    "method": "list",
                    "args": {"paginationOpts": {"numItems": 64, "cursor": cursor}},
                })
                .to_string(),
            )
            .expect("request"),
        )
        .expect("read")
        .expect("field");
    serde_json::from_str(&result.into_json()).expect("json")
}

/// Every page of the text, following continuation cursors.
fn pages(store: &EmbeddedStore) -> Vec<Json> {
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = page(store, cursor.as_deref());
        let done = page["isDone"].as_bool().expect("isDone");
        cursor = page["continueCursor"].as_str().map(str::to_owned);
        out.push(page);
        if done {
            return out;
        }
    }
}

fn hydrated(store: &EmbeddedStore) -> Vec<Json> {
    PAGED_OFF.with(|off| off.set(true));
    let read = pages(store);
    PAGED_OFF.with(|off| off.set(false));
    read
}

/// A text of `size` scalars on a fresh store at `path`, written in splices of 1,024.
fn written(path: &std::path::Path, size: usize) -> EmbeddedStore {
    let store = open(path);
    for at in (0..size).step_by(1_024) {
        let chunk: String = (0..1_024)
            .map(|offset| char::from(b'a' + u8::try_from((at + offset) % 26).expect("letter")))
            .collect();
        splice(
            &store,
            i64::try_from(at).expect("index"),
            0,
            &chunk,
            at == 0,
        );
    }
    store
}

/// A fresh store open and the first page of a text read its projection's pages alone: no field
/// is hydrated at 4k or 100k scalars, and the pages read are the leaves the page lists plus its
/// interior — a page holds runs up to its byte bound, so an unmarked text under that bound lists
/// whole.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_fresh_open_pages_a_long_text_without_hydrating_it() {
    let mut rows = Vec::new();
    for size in [4_096, 102_400] {
        let path = tmp_path(&format!("projection_open_{size}.db"));
        drop(written(&path, size));
        let store = open(&path);
        HYDRATIONS.with(|count| count.set(0));
        PAGE_READS.with(|count| count.set(0));
        let first = page(&store, None);
        let hydrations = HYDRATIONS.with(Cell::get);
        let reads = PAGE_READS.with(Cell::get);
        let listed: usize = first["page"]
            .as_array()
            .expect("runs")
            .iter()
            .map(|run| run["text"].as_str().map_or(0, |text| text.chars().count()))
            .sum();
        eprintln!(
            "PROJECTION_OPEN N={size} hydrations={hydrations} page_reads={reads} listed={listed}"
        );
        assert_eq!(hydrations, 0, "N={size}: the open hydrated the field");
        assert!(
            reads * 64 <= listed + 1_024,
            "N={size}: {reads} pages read for {listed} scalars listed"
        );
        rows.push(reads);
        PAGED_OFF.with(|off| off.set(true));
        assert_eq!(
            page(&store, None),
            first,
            "N={size}: paged and hydrated reads differ"
        );
        PAGED_OFF.with(|off| off.set(false));
    }
    assert_eq!(rows.len(), 2);
}

/// After every edit — appends, inserts at the start and the middle, deletions — every page read
/// through the projection is the page hydration reads.
#[test]
fn every_edit_leaves_the_projection_equal_to_the_hydrated_read() {
    let path = tmp_path("projection_edits.db");
    let store = open(&path);
    splice(&store, 0, 0, &"x".repeat(700), true);
    let edits: [(i64, i64, &str); 8] = [
        (700, 0, "appended"),
        (0, 0, "front"),
        (350, 0, "middle"),
        (10, 40, ""),
        (300, 0, &"y".repeat(300)),
        (0, 5, "z"),
        (600, 200, "tail"),
        (129, 1, "boundary"),
    ];
    for (index, delete, insert) in edits {
        splice(&store, index, delete, insert, false);
        HYDRATIONS.with(|count| count.set(0));
        let paged = pages(&store);
        assert_eq!(HYDRATIONS.with(Cell::get), 0, "edit at {index} hydrated");
        assert_eq!(paged, hydrated(&store), "edit at {index}");
    }
    drop(store);
    let reopened = open(&path);
    assert_eq!(pages(&reopened), hydrated(&reopened));
}

/// A root naming another manifest version, or another layout, is never served; a corrupt page
/// refuses and the read falls back to hydration, which answers correctly.
#[test]
fn stale_roots_are_never_served_and_corrupt_pages_fall_back() {
    for (sql, what) in [
        (
            "UPDATE \"__embedded_merge_projection_roots\" SET \"manifest_version\" = \"manifest_version\" - 1",
            "a root of an older version",
        ),
        (
            "UPDATE \"__embedded_merge_projection_roots\" SET \"layout\" = 'retired'",
            "a root of another layout",
        ),
        (
            "UPDATE \"__embedded_merge_projection_pages\" SET \"bytes\" = CAST(REPLACE(CAST(\"bytes\" AS TEXT), 'q', 'r') AS BLOB)",
            "a corrupt page",
        ),
    ] {
        let path = tmp_path(&format!("projection_hostile_{}.db", what.len()));
        let store = open(&path);
        splice(&store, 0, 0, &"q".repeat(500), true);
        let expected = hydrated(&store);
        drop(store);
        let store = open(&path);
        store
            .read(|txn| txn.driver.execute(sql, Vec::new()))
            .expect("tamper");
        HYDRATIONS.with(|count| count.set(0));
        assert_eq!(pages(&store), expected, "{what}");
        assert!(HYDRATIONS.with(Cell::get) > 0, "{what} was served");
    }
}

fn tmp_path(name: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("{}-{name}", std::process::id()));
    for suffix in ["", "-wal", "-shm"] {
        std::fs::remove_file(format!("{}{suffix}", path.display())).ok();
    }
    path
}

/// An edit rewrites the pages under the order chunks it wrote, plus an interior page and the
/// root: a front insert costs the same pages at 100k scalars as at 4k.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_front_insert_rewrites_the_pages_it_touched() {
    let mut rows = Vec::new();
    for size in [4_096_usize, 102_400] {
        let path = tmp_path(&format!("projection_front_{size}.db"));
        let store = open(&path);
        for at in (0..size).step_by(256) {
            let chunk: String = (0..256)
                .map(|offset| char::from(b'a' + u8::try_from((at + offset) % 26).expect("letter")))
                .collect();
            splice(
                &store,
                i64::try_from(at).expect("index"),
                0,
                &chunk,
                at == 0,
            );
        }
        let mut written = Vec::new();
        for (index, insert) in [
            (0, "front"),
            (i64::try_from(size / 2).expect("index"), "middle"),
        ] {
            PAGE_WRITES.with(|count| count.set(0));
            splice(&store, index, 0, insert, false);
            written.push(PAGE_WRITES.with(Cell::get));
        }
        let stored = store
            .read(|txn| {
                txn.driver.run_row(
                    "SELECT COUNT(*) FROM \"__embedded_merge_projection_pages\"",
                    Vec::new(),
                    |row| row.int(0),
                )
            })
            .expect("count")
            .unwrap_or_default();
        // The rank rebuild this replaces rewrote every page from the edit's rank onward: for a
        // front insert, all `stored` of them.
        eprintln!(
            "PROJECTION_EDIT N={size} front_pages={} middle_pages={} all_pages={stored}",
            written[0], written[1]
        );
        rows.push(written);
        assert_eq!(pages(&store), hydrated(&store));
    }
    for (small, large) in rows[0].iter().zip(&rows[1]) {
        assert!(*large <= 8, "an edit at 100k wrote {large} pages");
        assert!(
            *large <= small + 2,
            "an edit wrote {large} pages at 100k vs {small} at 4k"
        );
    }
}
