//! A default-order scan (a query with no index) walks the creation-order index every table
//! declares: the first page of a table costs the page, not the table. A plan that sorts the table
//! instead reads every row for every page, which made a full paginated read quadratic.

use crate::support;

use storage::{
    Bound, ColValue, CountSpec, DocWrite, EmbeddedStore, IndexDef, Order, ReadSpec, StoreSchema,
    TableDef, TablePlacement,
};

use support::{device_options, doc_writes};
use testkit::{Dimension, Scaling, Shape, Work};

const PAGE: usize = 100;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "7".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".to_owned(),
            placement: TablePlacement::Device,
            columns: Vec::new(),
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
    let path = storage::testkit::Scratch::path("default_scan.db");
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

/// engine keys of the first page of `page` rows and of the page after it, which resumes from a
/// cursor.
fn page_steps(store: &EmbeddedStore, page: usize) -> (u64, u64) {
    let spec = ReadSpec {
        table: "issues".to_owned(),
        order: Order::Asc,
        page_size: Some(page),
        ..ReadSpec::default()
    };
    let before = store.work();
    let first = store.doc().page().read(&spec).expect("first page");
    let first_steps = store.work() - before;
    assert_eq!(support::doc_ids(&first).len(), page);
    let before = store.work();
    let second = store
        .doc()
        .page()
        .read(&ReadSpec {
            cursor: first.cursor,
            ..spec
        })
        .expect("second page");
    assert_eq!(support::doc_ids(&second).len(), page);
    (first_steps, store.work() - before)
}

/// The table holds `rows` beside the two pages read.
fn paged(shape: &Shape) -> Work {
    let page = shape.count("page");
    let (first, next) = page_steps(&seeded(shape.count("rows") + 2 * page), page);
    Work::new().with("first", first).with("next", next)
}

#[test]
fn a_default_order_page_costs_the_page_not_the_table_as_it_scales() {
    Scaling::new(&[
        Dimension::flat("rows", 1_000, 1_600),
        Dimension::linear("page", 10, 100),
    ])
    .slack("first", 8)
    .slack("next", 8)
    .run(support::settings(4), paged);
}

/// A page of a device table reads its rows and nothing else: each document's default-order entry,
/// then its rows in one batched read, which seeks once per block the rows span rather than once
/// per row, whether they sit in the memtable or in segments. Device rows carry no projection
/// versions, so the page probes no projection per id.
#[test]
fn a_device_page_reads_no_projection_versions() {
    let store = seeded_with(1_000, minted);
    let resident = page_steps(&store, PAGE);
    store.maintenance().drain().expect("drain");
    let folded = page_steps(&store, PAGE);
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

/// Law: hydrating a table, page by page to its end, handing each document over as its stored row,
/// costs each row the same whatever the table's size. A row crosses as the bytes the store holds,
/// so the read materializes no value and a page carries only the lengths beside them; the scan
/// keeps each row's key columns, its id among them, and its stored bytes until the page is
/// written, and the row keys it reads by share one buffer.
fn hydrate(shape: &Shape) -> Work {
    let rows = shape.count("rows");
    let store = &seeded(rows);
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
    assert_eq!(materialized, 0, "a page read materialized values");
    assert!(
        overhead / read <= 2,
        "a page frames each row in more than its two lengths: {}",
        overhead / read
    );
    let total = rows as u64;
    assert!(
        usage.blocks / total <= 3,
        "hydrating a row took {} allocations",
        usage.blocks / total
    );
    Work::new()
        .with("work", store.work() - before)
        .with("blocks", usage.blocks)
}

#[test]
fn hydrating_a_table_costs_each_row_the_same_as_it_scales() {
    Scaling::new(&[Dimension::linear("rows", 1_000, 2_000)])
        .slack("work", 64)
        .slack("blocks", 64)
        .run(support::settings(4), hydrate);
}

/// Law: a point read hands its document over as the row its table stores, as a page does: it
/// materializes no value, frames the row in its two lengths, and allocates the same per read
/// whatever the table's size. `reads` ids spread over a table of `rows`.
fn points(shape: &Shape) -> Work {
    let rows = u32::try_from(shape.get("rows")).expect("rows");
    let reads = u32::try_from(shape.get("reads")).expect("reads");
    let store = &seeded(rows as usize);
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
    assert_eq!(materialized, 0, "a point read materialized values");
    assert!(
        overhead / reads as usize <= 2,
        "a point read frames its row in more than its two lengths: {}",
        overhead / reads as usize
    );
    Work::new().with("blocks", usage.blocks)
}

#[test]
fn a_point_read_answers_the_stored_row_as_it_scales() {
    Scaling::new(&[
        Dimension::flat("rows", 100, 1_000),
        Dimension::linear("reads", 10, 100),
    ])
    .slack("blocks", 16)
    .run(support::settings(4), points);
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
///
/// Law: a default-order page bounded by `_id` reads the ids within the bound, never the table,
/// and a count costs the rows it counts.
fn bounded(shape: &Shape) -> Work {
    let rows = u32::try_from(shape.get("rows")).expect("rows");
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
    let work = Work::new()
        .with("first", first_work)
        .with("next", next_work)
        .with("bounded", count(None))
        .with("indexed", count(Some("by_id")))
        .with("point", point_work);
    for counter in [first_work, next_work, point_work] {
        assert!(
            counter <= 2 * SPAN as u64 + 8,
            "an id-bounded read cost {counter} work"
        );
    }
    work
}

#[test]
fn an_id_bounded_page_and_count_cost_the_rows_within_the_bound_as_it_scales() {
    Scaling::new(&[Dimension::constant("rows", 100, 1_000)])
        .slack("first", 8)
        .slack("next", 8)
        .slack("bounded", 8)
        .slack("indexed", 8)
        .slack("point", 8)
        .run(support::settings(4), bounded);
}
