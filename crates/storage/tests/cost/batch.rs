//! A replicated load costs work linear in its batch: a commit looks each row up in the batch's
//! fresh, data-only and seeded sets once, never by scanning the batch per row. The same rows
//! land in batches of 50 and of 500, and the counted work of the larger batch stays within ten
//! times the smaller, plus slack for per-commit work.

use crate::support;

use storage::{ColValue, DocWrite, EmbeddedStore, MergeOp, MergeOperation, RowKey, WriteBatch};
use support::{inserting, merge_schema};

fn row(index: usize) -> RowKey {
    RowKey {
        table: "issues".into(),
        document_id: format!("doc{index:05}"),
    }
}

fn write(store: &EmbeddedStore, index: usize, title: &str) -> DocWrite {
    DocWrite {
        table: "issues".into(),
        id: format!("doc{index:05}"),
        data: storage::testkit::data(&format!(r#"{{"body":"","title":"{title}"}}"#)),
        cols: vec![("status".into(), ColValue::Text("open".into()))],
        creation_time: store.clock().read().expect("clock"),
    }
}

/// Counted work of inserting `batch` fresh rows, each authoring its text, in one commit, then
/// rewriting their data alone in another.
fn load(batch: usize) -> u64 {
    let store = EmbeddedStore::open(":memory:", "", "").expect("open");
    store.setup(&merge_schema()).expect("setup");
    let before = store.work();
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: (0..batch).map(|index| write(&store, index, "t")).collect(),
                merge_ops: (0..batch)
                    .map(|index| MergeOp {
                        row: row(index),
                        field: "body".into(),
                        seed: None,
                        operation: MergeOperation::TextSplice {
                            index: 0,
                            delete: 0,
                            insert: "the quick brown fox".into(),
                        },
                    })
                    .collect(),
                fresh_ids: (0..batch).map(row).collect(),
                ..WriteBatch::default()
            },
            &inserting("m-insert"),
        )
        .expect("insert");
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: (0..batch).map(|index| write(&store, index, "u")).collect(),
                data_only_ids: (0..batch).map(row).collect(),
                ..WriteBatch::default()
            },
            &inserting("m-update"),
        )
        .expect("update");
    store.work() - before
}

#[test]
fn a_replicated_load_costs_work_linear_in_its_batch() {
    let small = load(50);
    let large = load(500);
    println!("cost matrix: replicated load work batch 50={small} 500={large}");
    assert!(
        large <= small * 12,
        "a batch ten times larger cost {large} work against {small}"
    );
}
