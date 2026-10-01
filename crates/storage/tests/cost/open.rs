//! Opening a store and its first reads cost what they touch, not what the store holds: from 1x to
//! 10x pulled rows, reopening, one point read and one first page stay flat in engine work, and a
//! reopen allocates nothing that grows with the rows beyond the engine's own open, which is
//! bounded by the segment block indexes and filters it keeps resident (read, parsed, and each key
//! its own allocation), and the blocks it decodes, at most two per segment.

use storage::{
    AuthoritativeRow, ColumnDef, EmbeddedStore, IndexDef, Order, ReadSpec, RemoteMember,
    RemotePageWrite, StoreSchema, TableDef, TablePlacement,
};

use crate::HEAP;

const PAGE_ROWS: usize = 500;
const FIRST_PAGE: usize = 20;
/// The bytes one decoded block may cost a reopen: written at 4 KiB, it is read whole and decoded
/// with each entry its own allocation.
const DECODED_BLOCK_MOST: u64 = 32 * 1024;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "8".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".to_owned(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "status".to_owned(),
                field: None,
            }],
            merge_fields: Vec::new(),
            local_fields: Vec::new(),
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
                    row: Some(format!(
                        r#"{{"_id":"{server_id}","_creationTime":{row},"status":"open","title":"row {row}"}}"#
                    )),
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

struct Opened {
    open_steps: u64,
    open_bytes: u64,
    /// Bytes the engine alone allocates to open the same files.
    engine_bytes: u64,
    /// Bytes of the segment block indexes and filters the reopened engine keeps.
    indexes: u64,
    /// Blocks the reopen decoded, and the segments it could decode them from.
    decoded: u64,
    segments: u64,
    point_steps: u64,
    page_steps: u64,
}

fn reopened(rows: usize) -> Opened {
    let path = storage::testkit::Scratch::path(&format!("open_cost_{rows}.db"))
        .to_str()
        .expect("utf-8 path")
        .to_owned();
    let store = EmbeddedStore::open(&path, "", "").expect("open");
    store.setup(&schema()).expect("setup");
    for first in (0..rows).step_by(PAGE_ROWS) {
        store.remote().page().write(&page(first)).expect("seed");
    }
    let local_id = store
        .id()
        .local()
        .read("issues", &server_id(rows / 2))
        .expect("mapping read")
        .expect("pulled row is mapped");
    store.wal().write().expect("checkpoint");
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
            page_size: Some(FIRST_PAGE),
            ..ReadSpec::default()
        })
        .expect("first page");
    assert_eq!(first.rows().count(), FIRST_PAGE);
    Opened {
        open_steps,
        open_bytes: usage.allocated,
        engine_bytes: engine.allocated,
        indexes: store.memory().expect("memory").indexes as u64,
        decoded,
        segments,
        point_steps,
        page_steps: store.work() - before,
    }
}

#[test]
fn opening_a_store_and_its_first_reads_cost_the_same_at_1x_and_10x_rows() {
    let small = reopened(1_000);
    let large = reopened(10_000);
    println!(
        "cost matrix: reopen work 1k={} 10k={}, bytes 1k={} 10k={} (resident indexes 1k={} \
         10k={}, engine open 1k={} 10k={}); point read 1k={} 10k={}; first page 1k={} 10k={}",
        small.open_steps,
        large.open_steps,
        small.open_bytes,
        large.open_bytes,
        small.indexes,
        large.indexes,
        small.engine_bytes,
        large.engine_bytes,
        small.point_steps,
        large.point_steps,
        small.page_steps,
        large.page_steps,
    );
    for (label, small, large) in [
        ("reopen work", small.open_steps, large.open_steps),
        ("point read work", small.point_steps, large.point_steps),
        ("first page work", small.page_steps, large.page_steps),
    ] {
        assert!(
            large <= small * 2,
            "{label} grows with the store: 1k={small} 10k={large}"
        );
    }
    assert!(
        small.point_steps == large.point_steps && large.point_steps <= 3,
        "a point read is its row's key and the names it resolves, typed: 1k={} 10k={}",
        small.point_steps,
        large.point_steps
    );
    assert!(
        large.page_steps <= 4 * FIRST_PAGE as u64 + 8,
        "a first page reads its entries and rows, typed: 10k={}",
        large.page_steps
    );
    for opened in [&small, &large] {
        // Opening finds the layout by scanning the bootstrap table, which visits every segment,
        // and the segment count grows with the log of the rows: so a reopen is held to the blocks
        // it decodes, and its bytes to those blocks, rather than to a ratio across sizes.
        assert!(
            opened.decoded <= 2 * opened.segments,
            "a reopen decodes {} blocks from {} segments",
            opened.decoded,
            opened.segments
        );
        let beyond = opened.open_bytes.saturating_sub(opened.engine_bytes);
        assert!(
            beyond <= opened.decoded * DECODED_BLOCK_MOST,
            "a reopen allocates {beyond} bytes beyond the engine's open for {} decoded blocks",
            opened.decoded
        );
        assert!(
            opened.engine_bytes <= 3 * opened.indexes,
            "the engine's open allocates {} bytes beyond its resident indexes' {}",
            opened.engine_bytes,
            opened.indexes
        );
    }
}
