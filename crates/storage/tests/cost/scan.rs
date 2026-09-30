//! A default-order scan (a query with no index) walks the creation-order index every table
//! declares: the first page of a table costs the page, not the table. A plan that sorts the table
//! instead reads every row for every page, which made a full paginated read quadratic.

use crate::support;

use storage::{
    Bound, ColValue, CountSpec, DocWrite, EmbeddedStore, IndexDef, Order, ReadSpec, StoreSchema,
    TableDef, TablePlacement,
};
use support::{device_options, doc_writes};

const PAGE: usize = 100;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "7".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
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

/// Hydrating a table, page by page to its end, handing each document over as its stored row: the
/// engine work and heap blocks per row, the values the read materialized, and the bytes a page
/// carries beyond each row's own id, creation time and stored fields.
fn hydrate(store: &EmbeddedStore, rows: usize) -> (u64, u64, u64, usize) {
    let before = store.work();
    let materialized = value::testkit::materialized();
    let (usage, pages) = crate::HEAP.measure(|| {
        let mut pages = Vec::new();
        let mut cursor = None;
        loop {
            let page = store
                .doc()
                .page()
                .read(&ReadSpec {
                    table: "issues".to_owned(),
                    order: Order::Asc,
                    page_size: Some(PAGE),
                    cursor: cursor.take(),
                    ..ReadSpec::default()
                })
                .expect("page");
            cursor.clone_from(&page.cursor);
            pages.push(page);
            if cursor.is_none() {
                return pages;
            }
        }
    });
    let materialized = value::testkit::materialized() - materialized;
    let mut read = 0;
    let mut overhead = 0;
    for page in &pages {
        let mut held = 0;
        for row in page.rows() {
            let (id, _, data) = row.expect("row");
            held += id.len() + 8 + data.len();
            read += 1;
        }
        overhead += page.rows.len() - held;
    }
    assert_eq!(read, rows);
    let rows = rows as u64;
    (
        (store.work() - before) / rows,
        usage.blocks / rows,
        materialized,
        overhead / read,
    )
}

/// Law: hydrating a table costs each row the same whatever the table's size: the engine work and
/// the allocations per row stay flat from 1k to 10k rows. A row crosses as the bytes the store
/// holds, so the read materializes no value and a page carries only the lengths beside them.
#[test]
fn hydrating_a_table_costs_each_row_the_same_at_any_size() {
    let (small_work, small_blocks, small_values, small_bytes) = hydrate(&seeded(1_000), 1_000);
    let (large_work, large_blocks, large_values, large_bytes) = hydrate(&seeded(10_000), 10_000);
    println!(
        "cost matrix: hydrate per row work 1k={small_work} 10k={large_work}, \
         blocks 1k={small_blocks} 10k={large_blocks}, values 1k={small_values} \
         10k={large_values}, framing bytes 1k={small_bytes} 10k={large_bytes}"
    );
    assert!(
        large_work <= small_work + 1,
        "hydrate work per row grows with the table: 1k={small_work} 10k={large_work}"
    );
    assert!(
        large_blocks <= small_blocks + small_blocks / 4,
        "hydrate allocations per row grow with the table: 1k={small_blocks} 10k={large_blocks}"
    );
    assert_eq!(
        (small_values, large_values),
        (0, 0),
        "a page read materialized values"
    );
    assert!(
        small_bytes <= 2 && large_bytes <= 2,
        "a page frames each row in more than its two lengths: 1k={small_bytes} 10k={large_bytes}"
    );
    // The scan keeps each row's key columns, its id among them, and its stored bytes until the
    // page is written; the row keys it reads by share one buffer.
    assert!(
        large_blocks <= 3,
        "hydrating a row took {large_blocks} allocations"
    );
}

/// Point reads of `reads` ids spread over the table: heap blocks per read, the values the reads
/// materialized, and the bytes a read's row carries beyond its id, creation time and stored
/// fields.
fn points(store: &EmbeddedStore, rows: u32, reads: u32) -> (u64, u64, usize) {
    let ids: Vec<String> = (0..reads)
        .map(|at| scattered(at * (rows / reads)))
        .collect();
    let materialized = value::testkit::materialized();
    let (usage, found) = crate::HEAP.measure(|| {
        ids.iter()
            .map(|id| store.doc().read("issues", id).expect("read").expect("row"))
            .collect::<Vec<_>>()
    });
    let materialized = value::testkit::materialized() - materialized;
    let mut overhead = 0;
    for found in found {
        let page = storage::Page {
            rows: found.row,
            ..storage::Page::default()
        };
        for row in page.rows() {
            let (id, _, data) = row.expect("row");
            overhead += page.rows.len() - (id.len() + 8 + data.len());
        }
    }
    (
        usage.blocks / u64::from(reads),
        materialized,
        overhead / reads as usize,
    )
}

/// Law: a point read hands its document over as the row its table stores, as a page does: it
/// materializes no value, frames the row in its two lengths, and allocates the same per read
/// whatever the table's size.
#[test]
fn a_point_read_answers_the_stored_row() {
    let (small_blocks, small_values, small_bytes) = points(&seeded(1_000), 1_000, 100);
    let (large_blocks, large_values, large_bytes) = points(&seeded(10_000), 10_000, 100);
    println!(
        "cost matrix: point read blocks 1k={small_blocks} 10k={large_blocks}, values \
         1k={small_values} 10k={large_values}, framing bytes 1k={small_bytes} 10k={large_bytes}"
    );
    assert_eq!(
        (small_values, large_values),
        (0, 0),
        "a point read materialized values"
    );
    assert!(
        small_bytes <= 2 && large_bytes <= 2,
        "a point read frames its row in more than its two lengths: 1k={small_bytes} \
         10k={large_bytes}"
    );
    assert!(
        large_blocks <= small_blocks + small_blocks / 4,
        "point read allocations grow with the table: 1k={small_blocks} 10k={large_blocks}"
    );
}

const SPAN: usize = 20;

/// A bound holding exactly `SPAN` of the table's ids, from the middle of their id order.
fn span(rows: u32) -> Bound {
    let mut ids: Vec<String> = (0..rows).map(scattered).collect();
    ids.sort();
    let from = ids.len() / 2;
    Bound::Range {
        lower: Some(ColValue::Text(ids[from].clone())),
        lower_inclusive: true,
        upper: Some(ColValue::Text(ids[from + SPAN - 1].clone())),
        upper_inclusive: true,
    }
}

/// Engine work of a default-order page of 5 bounded by `_id` to `SPAN` rows, of the page after
/// it, of counting those rows by the bound and by `by_id`, and of a page bounded to one id.
fn bounded(rows: u32) -> (u64, u64, u64, u64, u64) {
    let store = seeded(rows as usize);
    let spec = ReadSpec {
        table: "issues".to_owned(),
        order: Order::Asc,
        bounds: Some(vec![span(rows)]),
        page_size: Some(5),
        ..ReadSpec::default()
    };
    let before = store.work();
    let first = store.doc().page().read(&spec).expect("first page");
    let first_work = store.work() - before;
    let ids = support::doc_ids(&first);
    assert_eq!(ids.len(), 5);
    let before = store.work();
    let next = store
        .doc()
        .page()
        .read(&ReadSpec {
            cursor: first.cursor,
            ..spec.clone()
        })
        .expect("next page");
    let next_work = store.work() - before;
    let later = support::doc_ids(&next);
    assert_eq!(later.len(), 5);
    assert!(ids.iter().all(|id| !later.contains(id)));
    let count = |index: Option<&str>| {
        let bounds = Some(vec![span(rows)]);
        let before = store.work();
        let (usage, counted) = crate::HEAP.measure(|| {
            store.doc().count().read(&CountSpec {
                table: "issues".to_owned(),
                index: index.map(str::to_owned),
                bounds,
            })
        });
        assert_eq!(
            counted.expect("count"),
            Some(i64::try_from(SPAN).expect("span"))
        );
        // A count reads no row's body (74 and 290 heap blocks at either size; a body is one more
        // per row).
        let bound = if index.is_some() { 80 } else { 300 };
        assert!(
            usage.blocks <= bound,
            "a count of {SPAN} rows allocated {} heap blocks",
            usage.blocks
        );
        store.work() - before
    };
    let before = store.work();
    let point = store
        .doc()
        .page()
        .read(&ReadSpec {
            bounds: Some(vec![Bound::Eq {
                value: ColValue::Text(scattered(rows / 2)),
            }]),
            cursor: None,
            ..spec
        })
        .expect("point page");
    let point_work = store.work() - before;
    assert_eq!(support::doc_ids(&point).len(), 1);
    (
        first_work,
        next_work,
        count(None),
        count(Some("by_id")),
        point_work,
    )
}

/// Law: a default-order page bounded by `_id` reads the ids within the bound, never the table,
/// and a count costs the rows it counts: the same work beside 10x the table.
#[test]
fn an_id_bounded_page_and_count_cost_the_rows_within_the_bound() {
    let small = bounded(1_000);
    let large = bounded(10_000);
    println!(
        "cost matrix: id-bounded default-order page work 1k={} 10k={}, resumed 1k={} 10k={}; \
         count of {SPAN} by bound 1k={} 10k={}, by_id 1k={} 10k={}; one id 1k={} 10k={}",
        small.0, large.0, small.1, large.1, small.2, large.2, small.3, large.3, small.4, large.4
    );
    for (label, small, large) in [
        ("first page", small.0, large.0),
        ("resumed page", small.1, large.1),
        ("bounded count", small.2, large.2),
        ("by_id count", small.3, large.3),
        ("one-id page", small.4, large.4),
    ] {
        assert!(
            large <= small + 8 && large <= 2 * SPAN as u64 + 8,
            "an id-bounded {label} grows with the table: 1k={small} 10k={large}"
        );
    }
}
