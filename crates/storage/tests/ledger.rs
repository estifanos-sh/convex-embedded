//! ledger — migrated from the former inline `src/tests.rs`, reaching private internals only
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
fn ledger_delete_keeps_local_dirty_commit_sequence() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_prune.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    for i in 0..3 {
        commit(
            &store,
            doc_writes(vec![issue(&store, &format!("i{i}"), "t", "open")]),
        );
    }

    let deleted = store.ledger().delete(i64::MAX).unwrap();
    assert_eq!(deleted.commits_deleted, 0);

    let next = commit(&store, doc_writes(vec![issue(&store, "i3", "t", "open")]));
    assert_eq!(next.commit_seq, 4);

    assert_eq!(store.ledger().delete(0).unwrap().commits_deleted, 0);
}

#[test]
fn ledger_delete_uses_the_public_consumer_watermark() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_prune_watermark.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    for i in 0..3 {
        commit(
            &store,
            doc_writes(vec![issue(&store, &format!("i{i}"), "t", "open")]),
        );
    }

    let deleted = store.ledger().delete(1).unwrap();
    assert_eq!(deleted.commits_deleted, 0);
}

// The durable commit-sequence mark. `EmbeddedStore` persists its high-water mark instead of
// recovering it with the four-way `MAX(commit_seq)` union, because the `embedded_mutations` term
// takes the aggregate of a payload column — that table's key is `(identity_key, mutation_id)`, so
// no index leads with `commit_seq` (see `tests/explain.rs`) and the aggregate walked every mutation
// in the partition on every open. These pin the properties that make the persisted value safe.
//
// The direction matters and is not symmetric with the creation-time floor's: an understated mark
// would let a later commit claim a sequence an earlier one already holds, so every assertion below
// is written as a floor, never as an equality the mark is free to exceed.

fn opened_ledger(path: &std::path::Path) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
}

#[test]
fn a_reopened_store_never_reissues_a_commit_sequence() {
    let path = storage::testkit::Scratch::path("seq_no_reuse.db");
    let mut issued = Vec::new();
    for round in 0..4 {
        let store = opened_ledger(&path);
        for index in 0..3 {
            issued.push(
                commit(
                    &store,
                    doc_writes(vec![issue(
                        &store,
                        &format!("i{round}_{index}"),
                        "t",
                        "open",
                    )]),
                )
                .commit_seq,
            );
        }
    }
    let mut sorted = issued.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        issued.len(),
        "a sequence was reissued: {issued:?}"
    );
    assert!(issued.windows(2).all(|pair| pair[0] < pair[1]));
}
