//! Retained authored-result cache storage (Cut 7 §3/§6/§10): atomic pull-page write, zero-write
//! fast path, point delete, orphan and stale-runtime deletion, and the membership edge range descriptor.

use crate::support;
use storage::*;
use support::*;

fn entry(key: &str, skeleton_hash: &str, clock: f64) -> ResultEntry {
    ResultEntry {
        key: key.into(),
        function: "stats:list".into(),
        args: r#"{"owner":"a"}"#.to_owned(),
        schema_hash: "schema-current".into(),
        module_hash: "module-current".into(),
        skeleton: format!("skeleton::{skeleton_hash}").into_bytes(),
        paths: br#"[{"path":"/latest"}]"#.to_vec(),
        skeleton_hash: skeleton_hash.into(),
        clock,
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
    let written = entry("key-a", "hash-a", 12.0);
    assert!(store.result().write(&written).unwrap());
    let read = store.result().read("key-a").unwrap().unwrap();
    assert_eq!(read, written);
    assert_eq!(store.result().read("absent").unwrap(), None);
}

#[test]
fn result_delete_removes_one_entry() {
    let store = open("result_delete.db");
    store
        .result()
        .write(&entry("key-a", "hash-a", 1.0))
        .unwrap();
    store
        .result()
        .write(&entry("key-b", "hash-b", 1.0))
        .unwrap();
    store.result().delete("key-a").unwrap();
    assert_eq!(store.result().read("key-a").unwrap(), None);
    assert!(store.result().read("key-b").unwrap().is_some());
    store.result().delete("absent").unwrap();
}

/// A result that discloses no rows carries empty paths; it writes, reads back and deletes.
#[test]
fn a_result_with_empty_paths_writes_reads_back_and_deletes() {
    let store = open("result_empty_paths.db");
    let written = ResultEntry {
        paths: Vec::new(),
        ..entry("key-empty", "hash-empty", 1.0)
    };
    assert!(store.result().write(&written).unwrap());
    assert_eq!(store.result().read("key-empty").unwrap(), Some(written));
    store.result().delete("key-empty").unwrap();
    assert_eq!(store.result().read("key-empty").unwrap(), None);
}
