use storage::EmbeddedStore;

#[test]
fn in_memory_store_refuses_a_durability_fence() {
    let store = EmbeddedStore::open(":memory:", "selector", "identity").unwrap();
    let error = store.wal().fence_write().unwrap_err();
    assert!(error
        .to_string()
        .contains("cannot provide a durability fence"));
}
