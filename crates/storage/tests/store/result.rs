//! Retained authored-result cache storage (Cut 7 §3/§6/§10): atomic pull-page write, zero-write
//! fast path, point delete, orphan and stale-runtime deletion, and the membership edge range descriptor.

use crate::support;
use storage::*;
use support::*;

fn entry(key: &str, skeleton_hash: &str) -> ResultEntry {
    ResultEntry {
        key: key.into(),
        skeleton: Value::String(format!("skeleton::{skeleton_hash}")),
        rows: vec![ResultRow {
            path: "/latest".into(),
            table: "stats".into(),
            row_id: "latest".into(),
        }],
        members: Vec::new(),
        skeleton_hash: skeleton_hash.into(),
    }
}

fn open(name: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path(name).to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    store
}

#[test]
fn result_write_reads_back_the_whole_entry() {
    let store = open("result_roundtrip.db");
    let written = entry("key-a", "hash-a");
    assert!(store.result().write(&written).unwrap());
    let read = store.result().read("key-a").unwrap().unwrap();
    assert_eq!(read, written);
    assert_eq!(store.result().read("absent").unwrap(), None);
}

#[test]
fn result_delete_removes_one_entry() {
    let store = open("result_delete.db");
    store.result().write(&entry("key-a", "hash-a")).unwrap();
    store.result().write(&entry("key-b", "hash-b")).unwrap();
    store.result().delete("key-a").unwrap();
    assert_eq!(store.result().read("key-a").unwrap(), None);
    assert!(store.result().read("key-b").unwrap().is_some());
    store.result().delete("absent").unwrap();
}

/// A result that discloses no rows carries no rows; it writes, reads back and deletes.
#[test]
fn a_result_with_no_rows_writes_reads_back_and_deletes() {
    let store = open("result_empty_paths.db");
    let written = ResultEntry {
        rows: Vec::new(),
        ..entry("key-empty", "hash-empty")
    };
    assert!(store.result().write(&written).unwrap());
    assert_eq!(store.result().read("key-empty").unwrap(), Some(written));
    store.result().delete("key-empty").unwrap();
    assert_eq!(store.result().read("key-empty").unwrap(), None);
}

/// Clearing the partition empties its retained results with the rest of its rows.
#[test]
fn clearing_the_partition_drops_its_retained_results() {
    let store = open("result_clear.db");
    store.result().write(&entry("kept", "hash-kept")).unwrap();
    assert!(store.result().read("kept").unwrap().is_some());
    store.identity().clear().unwrap();
    assert_eq!(store.result().read("kept").unwrap(), None);
}
