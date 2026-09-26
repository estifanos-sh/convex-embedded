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

fn seeded(rows: usize) -> EmbeddedStore {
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
                // Ids out of creation order, as generated ids are.
                id: format!("{:08x}", row.wrapping_mul(2_654_435_761)),
                data: format!(r#"{{"title":"issue {row}"}}"#),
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

/// A page of a device table reads its rows and nothing else: device rows carry no projection
/// versions, so the page probes no projection per id.
#[test]
fn a_device_page_reads_no_projection_versions() {
    let (first, next) = page_steps(&seeded(1_000));
    println!("cost matrix: device page of {PAGE} work first={first} resumed={next}");
    assert!(
        first <= PAGE as u64 + 8 && next <= PAGE as u64 + 8,
        "a device page of {PAGE} rows cost {first} and {next} work"
    );
}
