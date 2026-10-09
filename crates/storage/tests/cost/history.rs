//! A field's history costs its length linearly, never its square: exporting it (the
//! materialization a revision carries) and pulling it as the deployment's log pages it, in the
//! groups it holds and the text each one writes.

use ::testkit::{Dimension, Scaling, Shape, Work};
use hegel::{generators as gs, tuples, Hegel, TestCase};
use storage::*;

use crate::support;
use crate::HEAP;

const SERVER_ID: &str = "j575pnjjhzf95ze91djp5v26b188xreb";

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            columns: vec![],
            merge_fields: vec![MergeFieldDef {
                field: "body".into(),
                kind: MergeFieldKind::Text,
                optional: false,
                projection: None,
                member: None,
                shape: None,
            }],
            document: None,
            indexes: vec![],
        }],
    }
}

fn open(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    store
}

/// A source store whose `source` body took `groups` drawn splices, each its own group.
fn written(name: &str, runs: &[(u8, String)], groups: usize) -> EmbeddedStore {
    let store = open(name);
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".into(),
                    id: "source".into(),
                    data: storage::testkit::data("{}"),
                    cols: vec![],
                    creation_time: store.clock().read().expect("clock"),
                }],
                fresh_ids: vec![RowKey {
                    table: "issues".into(),
                    document_id: "source".into(),
                }],
                ..WriteBatch::default()
            },
            &support::inserting("insert-source"),
        )
        .expect("insert");
    let at = storage::FieldAt::new("issues", "source", "body");
    let mut length = 0usize;
    for (fraction, run) in runs.iter().cycle().take(groups) {
        let operation = support::splice(&store, &at, length * usize::from(*fraction) / 255, 0, run);
        store
            .doc()
            .commit(
                WriteBatch {
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "issues".into(),
                            document_id: "source".into(),
                        },
                        field: "body".into(),
                        seed: None,
                        operation,
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .expect("splice");
        length += run.chars().count();
    }
    store
}

fn page(effects: Vec<RemoteMergeEffect>) -> RemotePageWrite {
    RemotePageWrite {
        subscription: "issues:merge".into(),
        members: vec![RemoteMember {
            table: "issues".into(),
            server_document_id: SERVER_ID.into(),
        }],
        projections: vec![AuthoritativeRow {
            table: "issues".into(),
            local_document_id: None,
            server_document_id: SERVER_ID.into(),
            plain_hash: "plain".into(),
            projection_hash: "projection".into(),
            current_root_id: None,
            current_node_id: None,
            row: Some(
                storage::json::parse(&format!(
                    r#"{{"_id":"{SERVER_ID}","_creationTime":1,"body":""}}"#
                ))
                .unwrap(),
            ),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: vec![RemoteMergeChange {
            table: "issues".into(),
            document_id: SERVER_ID.into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
            lineage: [0x1c; 32],
            checkpoint: None,
            effects,
            accepted_cursor: None,
            lazy: false,
        }],
        files: Vec::new(),
        received_time: 10,
        result: None,
    }
}

/// What `run` spent in engine work and heap.
fn spent<R>(store: &EmbeddedStore, run: impl FnOnce() -> R) -> ((u64, u64, u64), R) {
    let before = store.work();
    let (usage, out) = HEAP.measure(run);
    ((store.work() - before, usage.allocated, usage.blocks), out)
}

/// What exporting the field, then pulling its history into a fresh store, spends.
fn exchanged(shape: &Shape, runs: &[(u8, String)]) -> Work {
    let repeat = shape.count("width");
    let runs: Vec<(u8, String)> = runs
        .iter()
        .map(|(fraction, run)| (*fraction, run.repeat(repeat)))
        .collect();
    let source = written("history-source", &runs, shape.count("groups"));
    let (export, materialized) = spent(&source, || {
        storage::testkit::export(&source, "issues", "source", &[]).expect("materialization")
    });
    let body = materialized
        .into_iter()
        .find(|value| value.field == "body")
        .expect("body");
    let target = open("history-target");
    let effects = support::logged(&body.bytes, [0x1c; 32]);
    let (import, written) = spent(&target, || target.remote().page().write(page(effects)));
    written.expect("history page");
    Work::new()
        .with("export work", export.0)
        .with("export bytes", export.1)
        .with("export blocks", export.2)
        .with("import work", import.0)
        .with("import bytes", import.1)
        .with("import blocks", import.2)
}

#[test]
fn a_field_exports_and_pulls_its_history_linearly_as_it_scales() {
    let scaling = Scaling::new(&[
        Dimension::linear("groups", 10, 40),
        Dimension::linear("width", 1, 4),
    ])
    .slack("export work", 64)
    .slack("export bytes", 65_536)
    .slack("export blocks", 256)
    .slack("import work", 64)
    .slack("import bytes", 65_536)
    .slack("import blocks", 256);
    Hegel::new(|tc: TestCase| {
        let runs = tc.draw(
            gs::vecs(tuples!(
                gs::integers::<u8>(),
                gs::text().alphabet("abc ").min_size(1).max_size(6)
            ))
            .min_size(1)
            .max_size(8),
        );
        scaling.check(&tc, &mut |shape| exchanged(shape, &runs));
    })
    .settings(support::settings(4))
    .run();
}
