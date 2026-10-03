//! A revision restore reinstates only a consistent cut of history the field itself holds: every
//! group of its snapshot byte-identical to one the field holds at the snapshot's one epoch, and
//! every group any of its contexts names present. Anything else is refused and lands nothing.

use crate::support;
use sha2::{Digest, Sha256};
use storage::*;
use support::*;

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

fn store(name: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path(name).to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    store
}

fn row(id: &str) -> RowKey {
    RowKey {
        table: "issues".into(),
        document_id: id.into(),
    }
}

fn insert(store: &EmbeddedStore, id: &str) {
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".into(),
                    id: id.into(),
                    data: storage::testkit::data("{}"),
                    cols: vec![],
                    creation_time: store.clock().read().unwrap(),
                }],
                fresh_ids: vec![row(id)],
                ..WriteBatch::default()
            },
            &inserting(format!("insert-{id}")),
        )
        .unwrap();
}

fn splice(store: &EmbeddedStore, id: &str, index: i64, insert: &str) -> MergeOp {
    MergeOp {
        row: row(id),
        field: "body".into(),
        seed: None,
        operation: support::splice(store, &FieldAt::new("issues", id, "body"), index, 0, insert),
    }
}

fn write(store: &EmbeddedStore, op: MergeOp) {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![op],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
}

/// The body as a revision would snapshot it: the field folded with `staged` ops not yet committed.
fn snapshot(store: &EmbeddedStore, id: &str, staged: &[MergeOp]) -> Vec<u8> {
    store
        .merge()
        .materialization()
        .read("issues", id, staged)
        .unwrap()
        .into_iter()
        .find(|value| value.field == "body")
        .unwrap()
        .bytes
}

fn frames(snapshot: &[u8]) -> Vec<Vec<u8>> {
    merge::checkpoint::Checkpoint::decode(snapshot)
        .unwrap()
        .frames()
        .iter()
        .map(|frame| frame.to_vec())
        .collect()
}

fn joined(frames: &[Vec<u8>]) -> Vec<u8> {
    merge::checkpoint::Checkpoint::new(frames.iter().map(Vec::as_slice).collect()).encode()
}

/// A history's frames carried into `epoch`: each root is rebuilt from its witness against the
/// frames before it, so a history rekeys whole.
fn rekeyed(history: &[Vec<u8>], epoch: u64) -> Vec<Vec<u8>> {
    frames(
        &merge::checkpoint::Checkpoint::decode(&joined(history))
            .unwrap()
            .rekey(epoch)
            .unwrap(),
    )
}

fn restore(store: &EmbeddedStore, id: &str, bytes: Vec<u8>) -> Result<(), StorageError> {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_restores: vec![MergeRestore {
                    row: row(id),
                    field: "body".into(),
                    kind: MergeFieldKind::Text,
                    clear: false,
                    hash: Some(merge::bytes::hex(&Sha256::digest(&bytes))),
                    bytes: Some(bytes),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .map(|_| ())
}

fn body(store: &EmbeddedStore, id: &str) -> serde_json::Value {
    read_doc(store, "issues", id).unwrap()["body"].clone()
}

fn epoch(store: &EmbeddedStore, id: &str) -> i64 {
    store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", id, "body"))
        .unwrap()
        .unwrap()
        .epoch
}

/// `bytes` restored into `id` is refused with `code`, and the field reads and stands at its epoch
/// exactly as before.
fn refused(store: &EmbeddedStore, id: &str, bytes: Vec<u8>, code: &str) {
    let before = (body(store, id), epoch(store, id));
    let outcome = restore(store, id, bytes);
    assert!(
        matches!(&outcome, Err(StorageError::Inadmissible(refusal)) if refusal.code() == code),
        "expected {code}, got {outcome:?}",
    );
    assert_eq!((body(store, id), epoch(store, id)), before);
}

/// A store whose `a` body was written twice by one actor: `hello`, then ` world`.
fn history(name: &str) -> (EmbeddedStore, Vec<u8>) {
    let store = store(name);
    insert(&store, "a");
    write(&store, splice(&store, "a", 0, "hello"));
    let saved = snapshot(&store, "a", &[]);
    write(&store, splice(&store, "a", 5, " world"));
    (store, saved)
}

#[test]
fn a_snapshot_of_held_history_restores_its_value_in_any_later_epoch() {
    let (store, saved) = history("restore_held.db");
    let later = snapshot(&store, "a", &[]);
    restore(&store, "a", saved.clone()).unwrap();
    assert_eq!(body(&store, "a"), "hello");
    assert_eq!(epoch(&store, "a"), 1);
    restore(&store, "a", later).unwrap();
    assert_eq!(body(&store, "a"), "hello world");
    restore(&store, "a", saved).unwrap();
    assert_eq!(body(&store, "a"), "hello");
    assert_eq!(epoch(&store, "a"), 3);
}

#[test]
fn a_causally_closed_prefix_of_held_history_restores() {
    let (store, _) = history("restore_prefix.db");
    let held = frames(&snapshot(&store, "a", &[]));
    restore(&store, "a", joined(&held[..1])).unwrap();
    assert_eq!(body(&store, "a"), "hello");
}

#[test]
fn a_snapshot_holding_a_group_the_field_never_held_is_refused() {
    let (store, _) = history("restore_unheld.db");
    let forged = snapshot(&store, "a", &[splice(&store, "a", 0, "!")]);
    refused(&store, "a", forged, "unadmitted");
}

/// This replica's actor wrote both fields, so `b`'s first group is an identity `a` holds with
/// other bytes; a group whose identity `a` never held is `unadmitted`.
#[test]
fn another_fields_history_is_refused() {
    let (store, _) = history("restore_other_field.db");
    insert(&store, "b");
    write(&store, splice(&store, "b", 0, "theirs"));
    let theirs = frames(&snapshot(&store, "b", &[]));
    refused(&store, "a", joined(&theirs), "unadmitted");
    write(&store, splice(&store, "b", 6, "!"));
    write(&store, splice(&store, "b", 7, "!"));
    let later = frames(&snapshot(&store, "b", &[]));
    refused(&store, "a", joined(&later[2..]), "unadmitted");
}

#[test]
fn a_forged_context_under_a_held_identity_is_refused() {
    let (store, _) = history("restore_forged_context.db");
    let mut held = frames(&snapshot(&store, "a", &[]));
    let root = merge::Prelude::offset("contextRoot").unwrap();
    let last = held.last_mut().unwrap();
    last[root] ^= 0xff;
    refused(&store, "a", joined(&held), "duplicateIdentity");
}

#[test]
fn a_snapshot_missing_a_group_its_context_names_is_refused() {
    let (store, _) = history("restore_missing_predecessor.db");
    let held = frames(&snapshot(&store, "a", &[]));
    assert_eq!(held.len(), 2);
    refused(&store, "a", joined(&held[1..]), "unknownDependency");
}

#[test]
fn another_epochs_context_is_refused() {
    let (store, _) = history("restore_other_epoch.db");
    let held = frames(&snapshot(&store, "a", &[]));
    let elsewhere = rekeyed(&held, 3);
    refused(&store, "a", joined(&elsewhere), "unadmitted");
    let mixed = vec![held[0].clone(), elsewhere[1].clone()];
    refused(&store, "a", joined(&mixed), "foreignEpoch");
}

/// A restored epoch holds its groups in the checkpoint the restore wrote, empty or not, and a
/// snapshot taken there restores against it like any other held history.
#[test]
fn a_snapshot_of_a_restored_epoch_restores_against_its_checkpoint() {
    let (store, saved) = history("restore_restored_epoch.db");
    restore(&store, "a", saved).unwrap();
    write(&store, splice(&store, "a", 5, "!"));
    let restored = snapshot(&store, "a", &[]);
    restore(&store, "a", Vec::new()).unwrap();
    assert_eq!(body(&store, "a"), "");
    write(&store, splice(&store, "a", 0, "x"));
    let emptied = snapshot(&store, "a", &[]);
    restore(&store, "a", restored).unwrap();
    assert_eq!(body(&store, "a"), "hello!");
    restore(&store, "a", emptied).unwrap();
    assert_eq!(body(&store, "a"), "x");
}

/// A restore's engine work and allocation over a body of `groups` drawn splices, snapshotted then
/// written past twice.
fn restored(name: &str, runs: &[(u8, String)], groups: usize) -> (u64, ::testkit::Usage) {
    let store = store(name);
    insert(&store, "a");
    let mut length = 0i64;
    for (fraction, run) in runs.iter().cycle().take(groups) {
        let at = length * i64::from(*fraction) / 255;
        write(&store, splice(&store, "a", at, run));
        length += i64::try_from(run.chars().count()).unwrap();
    }
    let saved = snapshot(&store, "a", &[]);
    write(&store, splice(&store, "a", 0, "x"));
    write(&store, splice(&store, "a", 0, "y"));
    let before = store.work();
    let (usage, outcome) = crate::HEAP.measure(|| restore(&store, "a", saved));
    outcome.unwrap();
    (store.work() - before, usage)
}

/// A restore certifies its snapshot against the field's held groups and installs it: work and
/// allocation linear in the field's history, never its square, at 1x and 10x the groups.
#[test]
fn a_restore_costs_its_history_linearly_at_1x_and_10x() {
    use hegel::{generators as gs, tuples, Hegel, TestCase};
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
        let (one_work, one) = restored(&format!("restore_scale_{case}_1.db"), &runs, 100);
        let (ten_work, ten) = restored(&format!("restore_scale_{case}_10.db"), &runs, 1_000);
        eprintln!("RESTORE x1 work={one_work} {one:?} | x10 work={ten_work} {ten:?}");
        assert!(
            ten_work <= 12 * one_work + 256,
            "restore work grew faster than its history: {one_work}, then {ten_work}"
        );
        assert!(
            ten.allocated <= 12 * one.allocated + 65_536 && ten.blocks <= 12 * one.blocks + 256,
            "restore allocation grew faster than its history: {one:?}, then {ten:?}"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(3)
            .derandomize(true)
            .database(None),
    )
    .run();
}
