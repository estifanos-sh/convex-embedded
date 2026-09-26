use storage::EmbeddedStore;

#[test]
fn in_memory_store_refuses_a_durability_fence() {
    let store = EmbeddedStore::open(":memory:", "selector", "identity").unwrap();
    let error = store.wal().fence_write().unwrap_err();
    assert!(error
        .to_string()
        .contains("cannot provide a durability fence"));
}

/// Law (leader fence): only the origin's in-browser peers read a leader fence, and a power cut
/// ends every one of them, so a fence is visible to the next leader once written and need not
/// survive a power cut: its write syncs nothing.
#[cfg(feature = "testkit")]
#[test]
fn a_leader_fence_is_visible_once_written_and_syncs_nothing() {
    use std::sync::Arc;

    let path = storage::testkit::Scratch::path("leader-fence.db");
    let path = path.to_str().unwrap();
    let io = Arc::new(lsm::MemoryIo::new());
    let store = storage::testkit::open_on(Arc::clone(&io) as _, path).unwrap();
    store.setup(&storage::testkit::schema()).unwrap();
    let before = io.operations();
    let written: i64 = store.fence().write().unwrap().parse().unwrap();
    let after = io.operations();
    assert_eq!(
        io.syncs(after),
        io.syncs(before),
        "the leader fence write synced storage"
    );
    let killed = Arc::new(io.image(after, |_, _| lsm::Cut::All));
    drop(store);
    let reopened = storage::testkit::open_on(killed, path).unwrap();
    reopened.setup(&storage::testkit::schema()).unwrap();
    let next: i64 = reopened.fence().write().unwrap().parse().unwrap();
    assert_eq!(
        next,
        written + 1,
        "the next leader did not see fence {written}"
    );
    drop(reopened);

    let cut = Arc::new(io.image(after, |_, _| lsm::Cut::None));
    let recovered = storage::testkit::open_on(cut, path).unwrap();
    recovered.setup(&storage::testkit::schema()).unwrap();
    let fence: i64 = recovered.fence().write().unwrap().parse().unwrap();
    assert!(fence >= 1 && fence <= written + 1);
}
