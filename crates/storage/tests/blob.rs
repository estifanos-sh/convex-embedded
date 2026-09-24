//! blob — migrated from the former inline `src/tests.rs`, reaching private internals only
//! through `storage::testkit`. Run with `--features testkit`.
#![allow(
    clippy::too_many_lines,
    clippy::unreadable_literal,
    clippy::similar_names
)]

mod support;
use storage::*;
use support::*;

#[test]
fn blobs_round_trip() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_blobs.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();

    assert!(store.blob().read("missing").unwrap().is_none());
    let bytes: Vec<u8> = (0..=255).collect();
    store.blob().write("frame", bytes.clone()).unwrap();
    assert_eq!(store.blob().read("frame").unwrap(), Some(bytes));

    store.blob().write("frame", vec![1, 2, 3]).unwrap();
    assert_eq!(store.blob().read("frame").unwrap(), Some(vec![1, 2, 3]));

    store.blob().delete("frame").unwrap();
    assert!(store.blob().read("frame").unwrap().is_none());
}
