use storage::EmbeddedStore;

#[test]
fn in_memory_store_refuses_a_durability_fence() {
    let store = EmbeddedStore::open(":memory:", "selector", "identity").unwrap();
    let error = store.wal().fence_write().unwrap_err();
    assert!(error
        .to_string()
        .contains("cannot provide a durability fence"));
}

/// Law (Fence): a FULL commit is durable once it returns, so a power cut that keeps only synced
/// bytes still holds the leader fence it wrote.
#[cfg(feature = "testkit")]
#[test]
fn a_leader_fence_write_survives_a_power_cut_once_it_returns() {
    use std::sync::Arc;

    let path = storage::testkit::Scratch::path("full-fence.db");
    let path = path.to_str().unwrap();
    let io = Arc::new(lsm::MemoryIo::new());
    let store = storage::testkit::open_on(Arc::clone(&io) as _, path).unwrap();
    store.setup(&storage::testkit::schema()).unwrap();
    let written = store.fence().write().unwrap();
    let image = Arc::new(io.image(io.operations(), |_, _| lsm::Cut::None));
    drop(store);
    let reopened = storage::testkit::open_on(image, path).unwrap();
    reopened.setup(&storage::testkit::schema()).unwrap();
    let next: i64 = reopened.fence().write().unwrap().parse().unwrap();
    assert_eq!(
        next,
        written.parse::<i64>().unwrap() + 1,
        "the FULL commit of fence {written} did not survive a power cut"
    );
}
