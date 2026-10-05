//! A replicated load costs work linear in its batch: a commit looks each row up in the batch's
//! fresh, data-only and seeded sets once, never by scanning the batch per row, and authors each
//! row's text in work linear in the text.

use crate::support;

use storage::{ColValue, DocWrite, EmbeddedStore, MergeOp, RowKey, WriteBatch};
use support::{inserting, merge_schema};
use testkit::{Dimension, Scaling, Shape, Work};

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

/// Counted work of inserting `batch` fresh rows, each authoring a text of `words` words, in one
/// commit, then rewriting their data alone in another.
fn load(shape: &Shape) -> Work {
    let (batch, words) = (shape.count("batch"), shape.count("words"));
    let text = "fox ".repeat(words);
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
                        operation: support::insert_text("start", &text),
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
    Work::new().with("work", store.work() - before)
}

#[test]
fn a_replicated_load_costs_work_linear_in_its_batch_as_it_scales() {
    Scaling::new(&[
        Dimension::linear("batch", 5, 50),
        Dimension::linear("words", 1, 16),
    ])
    .slack("work", 64)
    .run(support::settings(6), load);
}
