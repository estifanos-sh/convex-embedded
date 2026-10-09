//! Opening a store and its first reads cost what they touch, not what the store holds: whatever
//! rows were pulled, reopening and one point read stay flat in engine work, a first page costs its
//! rows, and a reopen allocates nothing that grows with the rows beyond the engine's own open, which is
//! bounded by the segment block indexes and filters it keeps resident (read, parsed, and each key
//! its own allocation), and the blocks it decodes, at most two per segment.

use storage::{
    AuthoritativeRow, ColumnDef, EmbeddedStore, IndexDef, Order, ReadSpec, RemoteMember,
    RemotePageWrite, StoreSchema, TableDef, TablePlacement,
};

use testkit::{Dimension, Scaling, Shape, Work};

use crate::support;
use crate::HEAP;

const PAGE_ROWS: usize = 500;
/// The bytes one decoded block may cost a reopen: written at 4 KiB, it is read whole and decoded
/// with each entry its own allocation.
const DECODED_BLOCK_MOST: u64 = 32 * 1024;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "8".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".to_owned(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "status".to_owned(),
                field: None,
            }],
            merge_fields: Vec::new(),
            document: None,
            indexes: vec![
                IndexDef {
                    name: "by_id".to_owned(),
                    fields: vec!["_id".to_owned()],
                    columns: Some(vec!["id".to_owned()]),
                },
                IndexDef {
                    name: "by_creation_time".to_owned(),
                    fields: vec!["_creationTime".to_owned()],
                    columns: Some(vec!["creation_time_ms".to_owned()]),
                },
                IndexDef {
                    name: "by_status".to_owned(),
                    fields: vec!["status".to_owned()],
                    columns: None,
                },
            ],
        }],
    }
}

fn server_id(row: usize) -> String {
    format!("j{row:07}hzf95ze91djp5v26b188xreb")
}

fn page(first: usize) -> RemotePageWrite {
    let rows = first..first + PAGE_ROWS;
    RemotePageWrite {
        subscription: format!("issues:page:{first}"),
        members: rows
            .clone()
            .map(|row| RemoteMember {
                table: "issues".into(),
                server_document_id: server_id(row),
            })
            .collect(),
        projections: rows
            .map(|row| {
                let server_id = server_id(row);
                AuthoritativeRow {
                    table: "issues".into(),
                    local_document_id: None,
                    server_document_id: server_id.clone(),
                    plain_hash: format!("plain:{server_id}"),
                    projection_hash: format!("projection:{server_id}"),
                    current_root_id: None,
                    current_node_id: None,
                    row: Some(storage::json::parse(&format!(
                        r#"{{"_id":"{server_id}","_creationTime":{row},"status":"open","title":"row {row}"}}"#
                    )).unwrap()),
                    logical_clock: Some(1.0),
                    received_time: 10,
                }
            })
            .collect(),
        merge: Vec::new(),
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

/// Reopen a store of `pages` pulled pages and read one row and its first `first` rows.
fn reopened(shape: &Shape) -> Work {
    let rows = shape.count("pages") * PAGE_ROWS;
    let first_page = shape.count("first");
    let path = storage::testkit::Scratch::path("open_cost.db")
        .to_str()
        .expect("utf-8 path")
        .to_owned();
    let store = EmbeddedStore::open(&path, "", "").expect("open");
    store.setup(&schema()).expect("setup");
    for first in (0..rows).step_by(PAGE_ROWS) {
        store.remote().page().write(page(first)).expect("seed");
    }
    let local_id = store
        .id()
        .local()
        .read("issues", &server_id(rows / 2))
        .expect("mapping read")
        .expect("pulled row is mapped");
    store.maintenance().drain().expect("drain");
    drop(store);

    let (engine, ()) = HEAP.measure(|| storage::testkit::engine_open(&path).expect("engine open"));
    let (usage, store) = HEAP.measure(|| {
        let store = EmbeddedStore::open(&path, "", "").expect("reopen");
        store.setup(&schema()).expect("setup");
        store
    });
    let open_steps = store.work();
    let decoded = store.decoded() as u64;
    let segments = store.stored().expect("stored").count;
    let before = store.work();
    assert!(store
        .doc()
        .read("issues", &local_id)
        .expect("read")
        .is_some());
    let point_steps = store.work() - before;
    let before = store.work();
    let first = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".to_owned(),
            order: Order::Asc,
            page_size: Some(first_page),
            ..ReadSpec::default()
        })
        .expect("first page");
    assert_eq!(first.rows().count(), first_page);
    let page_steps = store.work() - before;
    let indexes = store.memory().expect("memory").indexes as u64;
    assert!(
        point_steps <= 3,
        "a point read is its row's key and the names it resolves, typed: {point_steps}"
    );
    assert!(
        page_steps <= 4 * first_page as u64 + 8,
        "a first page reads its entries and rows, typed: {page_steps}"
    );
    // Opening finds the layout by scanning the bootstrap table, which visits every segment, and
    // the segment count grows with the log of the rows: so a reopen is held to the blocks it
    // decodes, and its bytes to those blocks, beside its ratio across sizes.
    assert!(
        decoded <= 2 * segments,
        "a reopen decodes {decoded} blocks from {segments} segments"
    );
    let beyond = usage.allocated.saturating_sub(engine.allocated);
    assert!(
        beyond <= decoded * DECODED_BLOCK_MOST,
        "a reopen allocates {beyond} bytes beyond the engine's open for {decoded} decoded blocks"
    );
    assert!(
        engine.allocated <= 3 * indexes,
        "the engine's open allocates {} bytes beyond its resident indexes' {indexes}",
        engine.allocated
    );
    Work::new()
        .with("open", open_steps)
        .with("point", point_steps)
        .with("page", page_steps)
}

#[test]
fn opening_a_store_and_its_first_reads_cost_what_they_touch_as_it_scales() {
    Scaling::new(&[
        Dimension::flat("pages", 1, 2),
        Dimension::linear("first", 4, 20),
    ])
    .run(support::settings(3), reopened);
}
