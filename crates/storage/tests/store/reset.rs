//! reset — physically unreadable bytes fail closed and remain untouched; only a readable empty
//! path may be initialized. Run with `--features testkit`.

use std::path::Path;

use crate::support;
use storage::{CommitOptions, EmbeddedStore};
use support::{doc_writes, issue, schema};

/// A 512-byte `SQLite` header with a valid magic string but a zero page-size field (bytes 16..18):
/// bytes the store cannot read as its own.
fn write_unreadable_store(path: &Path) {
    let mut header = vec![0u8; 512];
    header[0..16].copy_from_slice(b"SQLite format 3\0");
    std::fs::write(path, &header).unwrap();
}

#[test]
fn open_preserves_an_unreadable_store_for_explicit_recovery() {
    let path = storage::testkit::Scratch::path("reset-unreadable.db");
    write_unreadable_store(&path);
    let before = std::fs::read(&path).unwrap();
    assert!(EmbeddedStore::open(path.to_str().unwrap(), "", "").is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn open_preserves_a_readable_store_with_data() {
    let path = storage::testkit::Scratch::path("reset-preserve.db");
    let p = path.to_str().unwrap();
    {
        let store = EmbeddedStore::open(p, "", "").unwrap();
        store.setup(&schema()).unwrap();
        store
            .doc()
            .commit(
                doc_writes(vec![issue(&store, "keep", "kept", "open")]),
                &CommitOptions::default(),
            )
            .unwrap();
    }

    let store = EmbeddedStore::open(p, "", "").expect("a readable store reopens");
    store.setup(&schema()).unwrap();
    let page = store
        .doc()
        .page()
        .read(&storage::ReadSpec {
            table: "issues".into(),
            ..Default::default()
        })
        .unwrap();
    assert!(
        storage::testkit::text(&storage::Value::Array(page.documents().expect("rows")))
            .contains("kept"),
        "a readable store is never reset: its rows survive reopen",
    );
}

/// A store never opens over a SQL database at its path, and leaves it as it was.
#[test]
fn an_engine_store_refuses_a_path_holding_a_sql_database() {
    let path = storage::testkit::Scratch::path("reset-sql.db");
    write_unreadable_store(&path);
    let before = std::fs::read(&path).unwrap();
    let error = EmbeddedStore::open(path.to_str().unwrap(), "", "").err();
    assert!(matches!(error, Some(storage::StorageError::Layout(_))));
    assert_eq!(
        error.map(|error| error.code()),
        Some("EMBEDDED_STORE_INCOMPATIBLE")
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(!Path::new(&format!("{}.manifest", path.to_str().unwrap())).exists());
}

/// An empty file at the path holds no store of any layout: the store opens over it.
#[test]
fn an_empty_file_at_the_path_is_no_store_and_opens() {
    let path = storage::testkit::Scratch::path("reset-empty.db");
    std::fs::write(&path, []).unwrap();
    assert!(EmbeddedStore::open(path.to_str().unwrap(), "", "").is_ok());
}

/// A deleted store reopens empty and takes writes again; a SQL database an earlier layout left at
/// the path goes too, and a store still open refuses its own deletion.
#[test]
fn a_deleted_store_reopens_empty_and_usable() {
    let path = storage::testkit::Scratch::path("reset-delete.db");
    let p = path.to_str().unwrap();
    {
        let store = EmbeddedStore::open(p, "", "").unwrap();
        store.setup(&schema()).unwrap();
        store
            .doc()
            .commit(
                doc_writes(vec![issue(&store, "gone", "gone", "open")]),
                &CommitOptions::default(),
            )
            .unwrap();
        assert!(
            EmbeddedStore::delete(p).is_err(),
            "an open store refuses deletion"
        );
    }
    EmbeddedStore::delete(p).unwrap();

    let rows = |store: &EmbeddedStore| {
        let page = store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "issues".into(),
                ..Default::default()
            })
            .unwrap();
        storage::testkit::text(&storage::Value::Array(page.documents().expect("rows")))
    };
    {
        let store = EmbeddedStore::open(p, "", "").expect("a deleted store opens empty");
        store.setup(&schema()).unwrap();
        assert!(!rows(&store).contains("gone"));
        store
            .doc()
            .commit(
                doc_writes(vec![issue(&store, "fresh", "fresh", "open")]),
                &CommitOptions::default(),
            )
            .unwrap();
        assert!(rows(&store).contains("fresh"));
    }

    let sql = storage::testkit::Scratch::path("reset-delete-sql.db");
    write_unreadable_store(&sql);
    EmbeddedStore::delete(sql.to_str().unwrap()).unwrap();
    assert!(!sql.exists());
    assert!(EmbeddedStore::open(sql.to_str().unwrap(), "", "").is_ok());
}
