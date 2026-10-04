//! A large document held as rows, as Convex normalizes one (AGENTS.md, "Fields"): each block a
//! row of its own with its own rich text, read a page at a time over its document's index.
//! Reopening the store and reading one page of blocks reads that page, its rows and their texts,
//! never the document: flat in engine work from 1k to 10k blocks, and its decoded blocks within
//! the log factor the store's levels add.

use storage::{
    Bound, ColValue, ColumnDef, DocWrite, EmbeddedStore, FieldAt, IdMapping, IdMappingContent,
    IndexDef, MergeFieldDef, MergeFieldKind, MergeOp, Order, ReadSpec, RowKey, StoreSchema,
    TableDef, TablePlacement, WriteBatch,
};

use crate::support;

const PAGE: usize = 20;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "b".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "blocks".to_owned(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "documentId".to_owned(),
                field: None,
            }],
            merge_fields: vec![MergeFieldDef {
                field: "content".to_owned(),
                kind: MergeFieldKind::Text,
                optional: false,
                projection: None,
                member: None,
                shape: None,
            }],
            document: None,
            indexes: vec![IndexDef {
                name: "by_documentId".to_owned(),
                fields: vec!["documentId".to_owned()],
                columns: None,
            }],
        }],
    }
}

/// One block: its row, mapped as a pulled row is, and its text seeded in the same commit.
fn block(store: &EmbeddedStore, index: usize) {
    let id = format!("b{index}");
    store
        .id()
        .write(&IdMapping {
            table: "blocks".to_owned(),
            local_id: id.clone(),
            mapping: IdMappingContent::Mapped {
                convex_id: format!("server{index}"),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("map the block");
    let at = FieldAt::new("blocks", &id, "content");
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "blocks".to_owned(),
                    id: id.clone(),
                    data: storage::testkit::data(r#"{"documentId":"d1","type":"paragraph"}"#),
                    cols: vec![("documentId".to_owned(), ColValue::Text("d1".to_owned()))],
                    creation_time: store.clock().read().expect("clock"),
                }],
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "blocks".to_owned(),
                        document_id: id.clone(),
                    },
                    field: "content".to_owned(),
                    seed: None,
                    operation: support::splice(store, &at, 0, 0, &format!("block {index} text")),
                }],
                ..WriteBatch::default()
            },
            &storage::CommitOptions::default(),
        )
        .expect("write the block");
}

struct Paged {
    work: u64,
    decoded: usize,
}

fn first_page(blocks: usize) -> Paged {
    let path = storage::testkit::Scratch::path(&format!("blocks_cost_{blocks}.db"))
        .to_str()
        .expect("utf-8 path")
        .to_owned();
    let store = EmbeddedStore::open(&path, "", "").expect("open");
    store.setup(&schema()).expect("setup");
    for index in 0..blocks {
        block(&store, index);
    }
    store.wal().write().expect("checkpoint");
    drop(store);

    let store = EmbeddedStore::open(&path, "", "").expect("reopen");
    store.setup(&schema()).expect("setup");
    let (work, decoded) = (store.work(), store.decoded());
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "blocks".to_owned(),
            index: Some("by_documentId".to_owned()),
            bounds: Some(vec![Bound::Eq {
                value: ColValue::Text("d1".to_owned()),
            }]),
            order: Order::Asc,
            page_size: Some(PAGE),
            ..ReadSpec::default()
        })
        .expect("a page of blocks");
    let rows = support::parse_docs(&page);
    assert_eq!(rows.len(), PAGE);
    assert!(
        rows.iter().all(|row| row["content"]
            .as_str()
            .is_some_and(|text| text.ends_with(" text"))),
        "each block of the page reads its text: {rows:?}"
    );
    Paged {
        work: store.work() - work,
        decoded: store.decoded() - decoded,
    }
}

#[test]
fn a_reopened_store_reads_one_page_of_a_large_document_s_blocks_and_nothing_more() {
    let small = first_page(1_000);
    let large = first_page(10_000);
    println!(
        "blocks page after reopen: work 1k={} 10k={}, decoded blocks 1k={} 10k={}",
        small.work, large.work, small.decoded, large.decoded
    );
    assert!(
        large.work <= small.work + small.work / 4,
        "a page's work grows with the document: 1k={} 10k={}",
        small.work,
        large.work
    );
    // A key lookup decodes a block per level it reaches, and levels grow with the log of the
    // store: so decoded blocks may grow by that factor, never with the document.
    assert!(
        large.decoded <= 2 * small.decoded,
        "a page decodes blocks that grow with the document: 1k={} 10k={}",
        small.decoded,
        large.decoded
    );
}
