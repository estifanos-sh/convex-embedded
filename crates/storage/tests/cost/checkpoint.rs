//! A field's checkpoint costs its history linearly, never its square: exporting it (the
//! materialization a revision or a hosted fold carries) and importing it from a pulled page, from
//! 1x to 10x drawn history.

use hegel::{generators as gs, tuples, Hegel, TestCase};
use sha2::Digest;
use storage::*;

use crate::support;
use crate::HEAP;

const SERVER_ID: &str = "j575pnjjhzf95ze91djp5v26b188xreb";

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![],
            merge_fields: vec![MergeFieldDef {
                field: "body".into(),
                kind: MergeFieldKind::Text,
                optional: false,
                projection: None,
                paged: false,
                member: None,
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

fn page(checkpoint: RemoteMergeCheckpoint) -> RemotePageWrite {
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
            row: Some(format!(
                r#"{{"_id":"{SERVER_ID}","_creationTime":1,"body":""}}"#
            )),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: vec![RemoteMergeChange {
            table: "issues".into(),
            document_id: SERVER_ID.into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
            epoch: 0,
            lineage: [0x1c; 32],
            checkpoint: Some(checkpoint),
            effects: Vec::new(),
            accepted_cursor: None,
            lazy: false,
        }],
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

#[derive(Debug, Clone, Copy)]
struct Spent {
    work: u64,
    bytes: u64,
    blocks: u64,
}

impl Spent {
    fn measure<R>(store: &EmbeddedStore, run: impl FnOnce() -> R) -> (Self, R) {
        let before = store.work();
        let (usage, out) = HEAP.measure(run);
        let spent = Self {
            work: store.work() - before,
            bytes: usage.allocated,
            blocks: usage.blocks,
        };
        (spent, out)
    }

    /// Ten times the history spends at most a fifth more than ten times as much.
    fn linear(self, small: Self) -> bool {
        self.work <= 12 * small.work + 64
            && self.bytes <= 12 * small.bytes + 65_536
            && self.blocks <= 12 * small.blocks + 256
    }
}

/// What exporting the field's checkpoint, then importing it into a fresh store, spends.
fn exchanged(case: usize, runs: &[(u8, String)], groups: usize) -> (Spent, Spent) {
    let source = written(
        &format!("checkpoint-source-{case}-{groups}.db"),
        runs,
        groups,
    );
    let (export, materialized) = Spent::measure(&source, || {
        source
            .merge()
            .materialization()
            .read("issues", "source", &[])
            .expect("materialization")
    });
    let body = materialized
        .into_iter()
        .find(|value| value.field == "body")
        .expect("body");
    let target = open(&format!("checkpoint-target-{case}-{groups}.db"));
    // Carried to the lineage the pulled page names, as the deployment scopes it.
    let bytes = storage::testkit::relineage(&body.bytes, [0x1c; 32]);
    let checkpoint = RemoteMergeCheckpoint {
        hash: merge::bytes::hex(&sha2::Sha256::digest(&bytes)),
        bytes,
        through_cursor: None,
    };
    let (import, written) =
        Spent::measure(&target, || target.remote().page().write(&page(checkpoint)));
    written.expect("checkpoint page");
    (export, import)
}

#[test]
fn a_checkpoint_exports_and_imports_linearly_at_1x_and_10x_history() {
    let mut case = 0;
    Hegel::new(|tc: TestCase| {
        let runs = tc.draw(
            gs::vecs(tuples!(
                gs::integers::<u8>(),
                gs::text().alphabet("abc ").min_size(1).max_size(6)
            ))
            .min_size(1)
            .max_size(8),
        );
        case += 1;
        let (export_one, import_one) = exchanged(case, &runs, 40);
        let (export_ten, import_ten) = exchanged(case, &runs, 400);
        eprintln!(
            "CHECKPOINT export 40={export_one:?} 400={export_ten:?}; import 40={import_one:?} \
             400={import_ten:?}"
        );
        assert!(
            export_ten.linear(export_one),
            "a checkpoint export grew faster than its history: {export_one:?}, then {export_ten:?}"
        );
        assert!(
            import_ten.linear(import_one),
            "a checkpoint import grew faster than its history: {import_one:?}, then {import_ten:?}"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(4)
            .derandomize(true)
            .database(None),
    )
    .run();
}
