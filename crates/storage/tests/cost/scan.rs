//! A default-order scan (a query with no index) walks the creation-order index every table
//! declares: the first page of a table costs the page, not the table. A plan that sorts the table
//! instead reads every row for every page, which made a full paginated read quadratic.

use crate::support;

use storage::{
    ColValue, DocWrite, EmbeddedStore, IndexDef, Order, ReadSpec, StoreSchema, TableDef,
    TablePlacement,
};
use support::{device_options, doc_writes};

const PAGE: usize = 100;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "7".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".to_owned(),
            placement: TablePlacement::Device,
            columns: Vec::new(),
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
            ],
        }],
    }
}

/// Ids out of creation order, as hosted ids a pull delivers are.
fn scattered(row: u32) -> String {
    format!("{:08x}", row.wrapping_mul(2_654_435_761))
}

/// Ids in creation order, as the runtime mints them: one prefix, then a counter.
fn minted(row: u32) -> String {
    format!("issues|{:016x}{row:016x}", 0x5eed_u64)
}

fn seeded(rows: usize) -> EmbeddedStore {
    seeded_with(rows, scattered)
}

fn seeded_with(rows: usize, id: fn(u32) -> String) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(&format!("default_scan_{rows}.db"));
    let store = EmbeddedStore::open(path.to_str().expect("path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    for chunk in (0..u32::try_from(rows).expect("rows"))
        .collect::<Vec<_>>()
        .chunks(1_000)
    {
        let writes = chunk
            .iter()
            .map(|row| DocWrite {
                table: "issues".to_owned(),
                id: id(*row),
                data: storage::testkit::data(&format!(r#"{{"title":"issue {row}"}}"#)),
                cols: Vec::<(String, ColValue)>::new(),
                creation_time: 1_000.0 + f64::from(*row),
            })
            .collect::<Vec<_>>();
        store
            .doc()
            .commit(doc_writes(writes), &device_options())
            .expect("seed");
    }
    store
}

/// engine keys of the first page and of the page after it, which resumes from a cursor.
fn page_steps(store: &EmbeddedStore) -> (u64, u64) {
    let spec = ReadSpec {
        table: "issues".to_owned(),
        order: Order::Asc,
        page_size: Some(PAGE),
        ..ReadSpec::default()
    };
    let before = store.work();
    let first = store.doc().page().read(&spec).expect("first page");
    let first_steps = store.work() - before;
    assert_eq!(support::doc_ids(&first).len(), PAGE);
    let before = store.work();
    let second = store
        .doc()
        .page()
        .read(&ReadSpec {
            cursor: first.cursor,
            ..spec
        })
        .expect("second page");
    assert_eq!(support::doc_ids(&second).len(), PAGE);
    (first_steps, store.work() - before)
}

#[test]
fn a_default_order_page_costs_the_page_not_the_table() {
    let (small_first, small_next) = page_steps(&seeded(1_000));
    let (large_first, large_next) = page_steps(&seeded(16_000));
    println!(
        "cost matrix: default-order page work first 1k={small_first} 16k={large_first}, \
         resumed 1k={small_next} 16k={large_next}"
    );
    assert!(
        large_first <= small_first * 2,
        "a default-order first page grows with the table: 1k={small_first} 16k={large_first}"
    );
    assert!(
        large_next <= small_next * 2,
        "a resumed default-order page grows with the table: 1k={small_next} 16k={large_next}"
    );
}

/// A page of a device table reads its rows and nothing else: each document's default-order entry,
/// then its rows in one batched read, which seeks once per block the rows span rather than once
/// per row, whether they sit in the memtable or in segments. Device rows carry no projection
/// versions, so the page probes no projection per id.
#[test]
fn a_device_page_reads_no_projection_versions() {
    let store = seeded_with(1_000, minted);
    let resident = page_steps(&store);
    store.wal().write().expect("checkpoint");
    let folded = page_steps(&store);
    println!(
        "cost matrix: device page of {PAGE} work memtable first={} resumed={}, \
         segments first={} resumed={}",
        resident.0, resident.1, folded.0, folded.1
    );
    for (label, (first, next)) in [("memtable", resident), ("segments", folded)] {
        assert!(
            first <= PAGE as u64 + 8 && next <= PAGE as u64 + 8,
            "a device page of {PAGE} rows from the {label} cost {first} and {next} work"
        );
    }
}

/// Hydrating a table, page by page to its end, returning each document as its value: the engine
/// work and the heap blocks it takes per row.
fn hydrate(store: &EmbeddedStore, rows: usize) -> (u64, u64) {
    let before = store.work();
    let (usage, read) = crate::HEAP.measure(|| {
        let mut read = 0;
        let mut cursor = None;
        loop {
            let page = store
                .doc()
                .page()
                .read(&ReadSpec {
                    table: "issues".to_owned(),
                    order: Order::Asc,
                    page_size: Some(PAGE),
                    cursor,
                    ..ReadSpec::default()
                })
                .expect("page");
            read += page.docs.len();
            cursor = page.cursor;
            if cursor.is_none() {
                return read;
            }
        }
    });
    assert_eq!(read, rows);
    let rows = rows as u64;
    ((store.work() - before) / rows, usage.blocks / rows)
}

/// Law: hydrating a table costs each row the same whatever the table's size: the engine work and
/// the allocations per row stay flat from 1k to 10k rows.
#[test]
fn hydrating_a_table_costs_each_row_the_same_at_any_size() {
    let (small_work, small_blocks) = hydrate(&seeded(1_000), 1_000);
    let (large_work, large_blocks) = hydrate(&seeded(10_000), 10_000);
    println!(
        "cost matrix: hydrate per row work 1k={small_work} 10k={large_work}, \
         blocks 1k={small_blocks} 10k={large_blocks}"
    );
    assert!(
        large_work <= small_work + 1,
        "hydrate work per row grows with the table: 1k={small_work} 10k={large_work}"
    );
    assert!(
        large_blocks <= small_blocks + small_blocks / 4,
        "hydrate allocations per row grow with the table: 1k={small_blocks} 10k={large_blocks}"
    );
    // A scan and a row read hand the engine's bytes over borrowed, and the row is copied once,
    // into the document it becomes.
    assert!(
        large_blocks <= 14,
        "hydrating a row took {large_blocks} allocations"
    );
}
