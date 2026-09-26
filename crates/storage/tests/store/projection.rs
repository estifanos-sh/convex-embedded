use base64::Engine as _;
use std::cell::Cell;

use serde_json::{json, Value as Json};

use storage::testkit::{HYDRATIONS, PAGED_OFF, PAGE_BYTES, PAGE_READS, PAGE_WRITES};
use storage::{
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
                    paged: false,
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
                        data: storage::testkit::data("{}"),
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
        let path = storage::testkit::Scratch::path(&format!("projection_open_{size}.db"));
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
    let path = storage::testkit::Scratch::path("projection_edits.db");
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
/// Rewrites every stored projection page's `q`s as `r`s: pages that still parse, but not as
/// the digests that name them.
fn corrupt_pages(store: &EmbeddedStore) -> Result<(), storage::StorageError> {
    let pages = storage::testkit::rows(
        store,
        "SELECT \"identity_key\", \"table_name\", \"document_id\", \"field\", \"digest\", \"bytes\" FROM \"__embedded_merge_projection_pages\"",
    )?;
    for mut page in pages {
        let Some(storage::testkit::Cell::Blob(bytes)) = page.pop() else {
            continue;
        };
        let rewritten = bytes
            .into_iter()
            .map(|byte| if byte == b'q' { b'r' } else { byte })
            .collect();
        page.insert(0, storage::testkit::Cell::Blob(rewritten));
        store.sql_execute_with(
            "UPDATE \"__embedded_merge_projection_pages\" SET \"bytes\" = ? WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \"document_id\" = ? AND \"field\" = ? AND \"digest\" = ?",
            page,
        )?;
    }
    Ok(())
}

#[test]
fn stale_roots_are_never_served_and_corrupt_pages_fall_back() {
    type Tamper = fn(&EmbeddedStore) -> Result<(), storage::StorageError>;
    let tampers: [(Tamper, &str); 3] = [
        (
            |store| {
                store.sql_execute("UPDATE \"__embedded_merge_projection_roots\" SET \"manifest_version\" = \"manifest_version\" - 1")
            },
            "a root of an older version",
        ),
        (
            |store| {
                store.sql_execute(
                    "UPDATE \"__embedded_merge_projection_roots\" SET \"layout\" = 'retired'",
                )
            },
            "a root of another layout",
        ),
        (corrupt_pages, "a corrupt page"),
    ];
    for (tamper, what) in tampers {
        let path =
            storage::testkit::Scratch::path(&format!("projection_hostile_{}.db", what.len()));
        let store = open(&path);
        splice(&store, 0, 0, &"q".repeat(500), true);
        let expected = hydrated(&store);
        drop(store);
        let store = open(&path);
        tamper(&store).expect("tamper");
        HYDRATIONS.with(|count| count.set(0));
        assert_eq!(pages(&store), expected, "{what}");
        assert!(HYDRATIONS.with(Cell::get) > 0, "{what} was served");
    }
}

/// An edit rewrites the pages under the order chunks it wrote, plus an interior page and the
/// root: a front insert costs the same pages at 100k scalars as at 4k.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_front_insert_rewrites_the_pages_it_touched() {
    let mut rows = Vec::new();
    for size in [4_096_usize, 102_400] {
        let path = storage::testkit::Scratch::path(&format!("projection_front_{size}.db"));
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
            .sql_count("SELECT COUNT(*) FROM \"__embedded_merge_projection_pages\"")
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

/// Past the page byte bound a text list page is the same page whatever the text's length, so a
/// fresh open and its first page read the same pages and bytes at 1M scalars as at 4M, and no
/// more than the bound allows.
#[test]
#[ignore = "release past-cap gate: builds 1M and 4M scalar texts"]
fn past_the_page_cap_a_first_page_reads_a_constant() {
    let mut rows = Vec::new();
    for size in [1_048_576_usize, 4_194_304] {
        let path = storage::testkit::Scratch::path(&format!("projection_cap_{size}.db"));
        let store = open(&path);
        for at in (0..size).step_by(4_096) {
            let chunk: String = (0..4_096)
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
        drop(store);
        let store = open(&path);
        HYDRATIONS.with(|count| count.set(0));
        PAGE_READS.with(|count| count.set(0));
        PAGE_BYTES.with(|count| count.set(0));
        let first = page(&store, None);
        let reads = PAGE_READS.with(Cell::get);
        let bytes = PAGE_BYTES.with(Cell::get);
        eprintln!("PROJECTION_CAP N={size} page_reads={reads} page_bytes={bytes}");
        assert_eq!(HYDRATIONS.with(Cell::get), 0, "N={size} hydrated");
        assert_eq!(first["isDone"], false);
        rows.push((reads, bytes));
    }
    // The page lists the same scalars at both lengths; where the order happened to split the
    // chunks holding them may differ by a few leaves, never with the text's length.
    let within = |small: usize, large: usize| large.abs_diff(small) * 20 <= small;
    assert!(
        within(rows[0].0, rows[1].0) && within(rows[0].1, rows[1].1),
        "the first page read differs between 1M and 4M: {rows:?}"
    );
    // A page lists at most MAX_PAGE_BYTES of text; each leaf holds at least one scalar and each
    // chunk page and interior at least one leaf, so three pages per listed scalar is the ceiling,
    // and the bytes read are the pages' encodings of those scalars.
    let (reads, bytes) = rows[0];
    assert!(reads <= 3 * storage::testkit::field::MAX_PAGE_BYTES / 64 + 8);
    assert!(bytes <= 256 * storage::testkit::field::MAX_PAGE_BYTES);
}

/// Every scalar the text lists, as the identity a point read names it by.
fn ids(listed: &[Json]) -> Vec<Json> {
    let mut out = Vec::new();
    for page in listed {
        for run in page["page"].as_array().expect("runs") {
            for span in run["scalars"].as_array().expect("spans") {
                let token: storage::MergeToken =
                    serde_json::from_value(span["operationId"].clone()).expect("token");
                let first = span["scalarOffset"].as_u64().expect("offset");
                for at in 0..span["count"].as_u64().expect("count") {
                    let offset = u16::try_from(first + at).expect("offset");
                    out.push(json!({
                        "bytes": base64::engine::general_purpose::STANDARD.encode(
                            merge::token::IdentityTokenValue::scalar(&token.bytes, offset).expect("scalar")
                        ),
                        "key": merge::token::IdentityTokenValue::scalar_key(&token.bytes, offset).expect("key"),
                        "operationId": span["operationId"],
                        "scalarOffset": offset,
                    }));
                }
            }
        }
    }
    out
}

fn get(store: &EmbeddedStore, id: &Json) -> Json {
    let result = store
        .merge()
        .materialized()
        .read(
            &AT,
            MergeMaterializedReadRequest::from_json(
                &json!({"address": {"kind": "text"}, "method": "get", "args": {"id": id}})
                    .to_string(),
            )
            .expect("request"),
        )
        .expect("read")
        .expect("field");
    serde_json::from_str(&result.into_json()).expect("json")
}

/// A point read by identity answers from the projection exactly what hydration answers, for
/// every listed scalar, and for one an edit retracted.
#[test]
fn point_reads_by_identity_equal_the_hydrated_read() {
    let path = storage::testkit::Scratch::path("projection_get.db");
    let store = open(&path);
    splice(&store, 0, 0, &"g".repeat(300), true);
    splice(&store, 0, 0, "front", false);
    splice(&store, 150, 0, "middle", false);
    let before = ids(&pages(&store));
    splice(&store, 100, 20, "", false);
    for id in before.iter().step_by(3) {
        HYDRATIONS.with(|count| count.set(0));
        let paged = get(&store, id);
        assert_eq!(HYDRATIONS.with(Cell::get), 0, "a point read hydrated");
        PAGED_OFF.with(|off| off.set(true));
        let hydrated = get(&store, id);
        PAGED_OFF.with(|off| off.set(false));
        assert_eq!(paged, hydrated, "{id}");
    }
    assert!(
        before.iter().any(|id| get(&store, id).is_null()),
        "a retracted scalar reads as absent"
    );
}

/// A point read by identity reads the root, one interior, one chunk page and the leaves of one
/// chunk, never hydrating: the same at 100k scalars as at 4k, where hydration reads the history.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_point_read_costs_one_chunk_not_the_text() {
    let mut rows = Vec::new();
    for size in [4_096_usize, 102_400] {
        let path = storage::testkit::Scratch::path(&format!("projection_point_{size}.db"));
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
        let listed = ids(&pages(&store));
        let id = &listed[listed.len() / 2];
        drop(store);
        let store = open(&path);
        HYDRATIONS.with(|count| count.set(0));
        PAGE_READS.with(|count| count.set(0));
        let paged = get(&store, id);
        let (reads, hydrations) = (PAGE_READS.with(Cell::get), HYDRATIONS.with(Cell::get));
        PAGED_OFF.with(|off| off.set(true));
        assert_eq!(get(&store, id), paged);
        PAGED_OFF.with(|off| off.set(false));
        eprintln!("PROJECTION_GET N={size} page_reads={reads} hydrations={hydrations}");
        assert_eq!(hydrations, 0);
        rows.push(reads);
    }
    assert!(
        rows[1] <= rows[0] + 2,
        "a point read grew with the text: {rows:?}"
    );
}
