//! A pull imports a page of merge effects at a cost that does not grow with the field's history.
//! Release-only gate: the thresholds are physical and fail in debug on purpose.

mod support;

use std::time::Instant;

use storage::*;
use support::*;

const SERVER_ID: &str = "j575pnjjhzf95ze91djp5v26b188xreb";
const EFFECTS: usize = 64;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![],
            merge_fields: vec![MergeFieldDef {
                field: "body".into(),
                kind: MergeFieldKind::Text,
                optional: false,
                projection: None,
                member: None,
            }],
            document: None,
            indexes: vec![],
        }],
    }
}

fn open(name: &str) -> EmbeddedStore {
    let store =
        EmbeddedStore::open(tmp_path(name).to_str().expect("utf-8 path"), "", name).expect("open");
    store.setup(&schema()).expect("setup");
    store
}

fn splice(store: &EmbeddedStore, index: usize) -> MergeWireOp {
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: if index == 0 {
                    vec![DocWrite {
                        table: "issues".into(),
                        id: "source".into(),
                        data: r#"{"title":"source"}"#.into(),
                        cols: vec![],
                        creation_time: store.clock().read().expect("clock"),
                    }]
                } else {
                    Vec::new()
                },
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".into(),
                        document_id: "source".into(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: MergeOperation::TextSplice {
                        index: i64::try_from(index).expect("index"),
                        delete: 0,
                        insert: "x".into(),
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("splice")
        .merge_ops
        .into_iter()
        .next()
        .expect("one merge op")
}

/// The field after `history` groups as a checkpoint, and the next `EFFECTS` groups as effects.
fn history(history: usize) -> (RemoteMergeCheckpoint, Vec<RemoteMergeEffect>) {
    let source = open(&format!("pull-merge-source-{history}.db"));
    for index in 0..history {
        splice(&source, index);
    }
    let materialized = source
        .merge()
        .materialization()
        .read("issues", "source", &[])
        .expect("materialization")
        .into_iter()
        .find(|value| value.field == "body")
        .expect("body");
    let checkpoint = RemoteMergeCheckpoint {
        bytes: materialized.bytes,
        hash: materialized.hash,
        through_cursor: None,
    };
    let effects = (0..EFFECTS)
        .map(|offset| {
            let effect = splice(&source, history + offset);
            RemoteMergeEffect {
                effect_id: effect.effect_id,
                cursor: format!("cursor:{offset:08}"),
                payload: effect.payload,
                hash: effect.hash,
            }
        })
        .collect();
    (checkpoint, effects)
}

fn page(
    checkpoint: Option<RemoteMergeCheckpoint>,
    effects: Vec<RemoteMergeEffect>,
) -> RemotePageWrite {
    RemotePageWrite {
        subscription: "issues:merge:{}".into(),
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
                r#"{{"_id":"{SERVER_ID}","_creationTime":1,"title":"remote","body":""}}"#
            )),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: vec![RemoteMergeChange {
            table: "issues".into(),
            document_id: SERVER_ID.into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
            // The source authored its history at epoch 0, and pulled groups stand on the epoch
            // they name.
            epoch: 0,
            checkpoint,
            effects,
            accepted_cursor: None,
            lazy: false,
        }],
        blobs: Vec::new(),
        cursor: Some("cursor:page".into()),
        received_time: 10,
        result: None,
    }
}

/// Microseconds per imported effect on a field already holding `size` groups.
fn import(size: usize) -> u128 {
    let (checkpoint, effects) = history(size);
    let store = open(&format!("pull-merge-target-{size}.db"));
    store
        .remote()
        .page()
        .write(&page(Some(checkpoint), Vec::new()))
        .expect("checkpoint page");
    let started = Instant::now();
    store
        .remote()
        .page()
        .write(&page(None, effects))
        .expect("effect page");
    let per_effect = started.elapsed().as_micros() / EFFECTS as u128;
    println!("history={size} per_effect={per_effect}us");
    per_effect
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release-only cost gate")]
fn a_pull_imports_merge_effects_at_a_cost_independent_of_history() {
    let small = import(100);
    let medium = import(1_000);
    let large = import(10_000);
    assert!(
        large <= small.max(1) * 3,
        "importing an effect grows with history: 100={small}us 1k={medium}us 10k={large}us"
    );
}

/// Microseconds per local keystroke on a pulled field whose checkpoint holds `size` groups.
fn keystroke(size: usize) -> u128 {
    let (checkpoint, _) = history(size);
    let store = open(&format!("pull-merge-keystroke-{size}.db"));
    store
        .remote()
        .page()
        .write(&page(Some(checkpoint), Vec::new()))
        .expect("checkpoint page");
    let rows = parse_docs(
        &store
            .doc()
            .page()
            .read(&ReadSpec {
                table: "issues".into(),
                ..ReadSpec::default()
            })
            .expect("rows"),
    );
    let local_id = rows[0]["_id"].as_str().expect("the pulled row").to_owned();
    let commit = |index: i64| {
        store
            .doc()
            .commit(
                WriteBatch {
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "issues".into(),
                            document_id: local_id.clone(),
                        },
                        field: "body".into(),
                        seed: None,
                        operation: MergeOperation::TextSplice {
                            index,
                            delete: 0,
                            insert: "y".into(),
                        },
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .expect("keystroke");
    };
    commit(0);
    let started = Instant::now();
    for index in 1..=EFFECTS {
        commit(i64::try_from(index).expect("index"));
    }
    let per_keystroke = started.elapsed().as_micros() / EFFECTS as u128;
    println!("history={size} per_keystroke={per_keystroke}us");
    per_keystroke
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release-only cost gate")]
fn a_keystroke_on_a_pulled_field_costs_the_same_whatever_its_checkpoint_holds() {
    let small = keystroke(100);
    let medium = keystroke(1_000);
    let large = keystroke(10_000);
    assert!(
        large <= small.max(1) * 3,
        "a keystroke grows with the checkpoint: 100={small}us 1k={medium}us 10k={large}us"
    );
}
