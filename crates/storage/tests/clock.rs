//! clock — migrated from the former inline `src/tests.rs`, reaching private internals only
//! through `storage::testkit`. Run with `--features testkit`.
#![allow(
    clippy::too_many_lines,
    clippy::unreadable_literal,
    clippy::similar_names
)]

// The durable creation-time watermark. `EmbeddedStore` persists its high-water mark instead of
// recovering it with `MAX(creation_time_ms)` per doc table, because no doc index leads with that
// column (see `tests/explain.rs`) so the aggregate walked the whole `identity_key` partition on
// every open. These pin the properties that make the persisted value safe to trust.

mod support;
use storage::{DocWrite, EmbeddedStore};
use support::remote_options;
use support::{doc_writes, issue, schema};

fn opened(path: &std::path::Path) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
}

#[test]
fn watermark_takes_a_creation_time_this_store_did_not_mint() {
    let path = storage::testkit::Scratch::path("watermark-remote.db");
    let remote_time = 3.0e14;
    {
        let store = opened(&path);
        let write = DocWrite {
            creation_time: remote_time,
            ..issue(&store, "i1", "hello", "open")
        };
        store
            .doc()
            .commit(doc_writes(vec![write]), &remote_options())
            .unwrap();
    }

    let store = opened(&path);
    assert!(
        store.clock().read().unwrap() > remote_time,
        "a replicated row's creation time is part of the high-water mark the clock must clear"
    );
}
