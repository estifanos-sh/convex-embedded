#![cfg(feature = "testkit")]

use storage::testkit::{
    fail_next_commit, merge_read_metadata, replica_id_read, replica_raw_delete, replica_raw_read,
    replica_raw_write, tmp_path,
};
use storage::{EmbeddedStore, StoreSchema, TableDef, TablePlacement};

fn schema(hash: char) -> StoreSchema {
    StoreSchema {
        hash: hash.to_string().repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            local_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
        }],
    }
}

fn commit_candidate(
    store: &EmbeddedStore,
    schema: &StoreSchema,
    generation: i64,
) -> Result<(), storage::StorageError> {
    let mut policy = String::new();
    r#"{"collectComplete":true,"thresholds":[]}"#.clone_into(&mut policy);
    while !store.migration().policy().write(generation, &policy)? {
        r#"{"collectComplete":true,"thresholds":[]}"#.clone_into(&mut policy);
    }
    storage::testkit::cutover_migration(store, schema, generation)
}

#[test]
fn replica_exists_eagerly_reopens_and_partitions_by_identity() {
    let path = tmp_path("replica-eager-reopen.db");
    let store =
        EmbeddedStore::open_with_identity_key(path.to_str().unwrap(), "identity:a").unwrap();
    store.setup(&schema('0')).unwrap();
    let a = replica_raw_read(&store).unwrap().unwrap();
    assert_eq!(a.len(), 16);
    assert_ne!(a, vec![0; 16]);

    store.identity().write("identity:b", None).unwrap();
    let b = replica_raw_read(&store).unwrap().unwrap();
    assert_eq!(b.len(), 16);
    assert_ne!(a, b);

    store.identity().write("identity:a", None).unwrap();
    assert_eq!(replica_raw_read(&store).unwrap(), Some(a.clone()));
    drop(store);

    let reopened =
        EmbeddedStore::open_with_identity_key(path.to_str().unwrap(), "identity:a").unwrap();
    reopened.setup(&schema('0')).unwrap();
    assert_eq!(replica_raw_read(&reopened).unwrap(), Some(a));
    assert_eq!(
        replica_id_read(&reopened).unwrap().to_vec(),
        replica_raw_read(&reopened).unwrap().unwrap()
    );
}

#[test]
fn old_width_replica_fails_closed_without_rewrite() {
    let path = tmp_path("replica-old-width.db");
    let store = EmbeddedStore::open(path.to_str().unwrap()).unwrap();
    store.setup(&schema('0')).unwrap();
    let old_width = 42_u64.to_be_bytes();
    replica_raw_write(&store, &old_width).unwrap();

    assert!(replica_id_read(&store).is_err());
    assert_eq!(replica_raw_read(&store).unwrap(), Some(old_width.to_vec()));
}

#[test]
fn malformed_or_zero_replica_fails_closed_without_rewrite() {
    let path = tmp_path("replica-corrupt.db");
    let store = EmbeddedStore::open(path.to_str().unwrap()).unwrap();
    store.setup(&schema('0')).unwrap();

    for bytes in [vec![7; 15], vec![0; 16]] {
        replica_raw_write(&store, &bytes).unwrap();
        assert!(replica_id_read(&store).is_err());
        assert_eq!(replica_raw_read(&store).unwrap(), Some(bytes));
    }
}

#[test]
fn missing_replica_fails_closed_without_speculative_allocation() {
    let path = tmp_path("replica-missing.db");
    let store = EmbeddedStore::open(path.to_str().unwrap()).unwrap();
    store.setup(&schema('0')).unwrap();
    replica_raw_delete(&store).unwrap();

    assert!(merge_read_metadata(&store).is_err());
    assert_eq!(replica_raw_read(&store).unwrap(), None);
}

#[test]
fn candidate_copy_preserves_every_identity_replica() {
    let path = tmp_path("replica-candidate-copy.db");
    let store =
        EmbeddedStore::open_with_identity_key(path.to_str().unwrap(), "identity:a").unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    let a = replica_raw_read(&store).unwrap().unwrap();
    store.identity().write("identity:b", None).unwrap();
    let b = replica_raw_read(&store).unwrap().unwrap();
    store.identity().write("identity:a", None).unwrap();

    let target = schema('1');
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    commit_candidate(&store, &target, candidate.candidate_generation).unwrap();
    assert_eq!(replica_raw_read(&store).unwrap(), Some(a.clone()));
    store.identity().write("identity:b", None).unwrap();
    assert_eq!(replica_raw_read(&store).unwrap(), Some(b));
    store.identity().write("identity:a", None).unwrap();
    assert_eq!(replica_raw_read(&store).unwrap(), Some(a));
}

#[test]
fn failed_candidate_replica_copy_leaves_the_active_replica_intact() {
    let path = tmp_path("replica-candidate-rollback.db");
    let store = EmbeddedStore::open(path.to_str().unwrap()).unwrap();
    let active = schema('0');
    store.setup(&active).unwrap();
    let replica = replica_raw_read(&store).unwrap().unwrap();
    let target = schema('1');
    let candidate = store.migration().prepare(&target).unwrap();

    for _ in 0..3 {
        store
            .migration()
            .copy()
            .step(candidate.candidate_generation)
            .unwrap();
    }
    fail_next_commit();
    assert!(store
        .migration()
        .copy()
        .step(candidate.candidate_generation)
        .is_err());
    assert_eq!(replica_raw_read(&store).unwrap(), Some(replica.clone()));

    let resumed = store.migration().prepare(&target).unwrap();
    assert!(resumed.resumed);
    assert_eq!(resumed.candidate_generation, candidate.candidate_generation);
    assert_eq!(replica_raw_read(&store).unwrap(), Some(replica));
}

#[test]
fn clear_rotates_the_replica_and_rollback_preserves_it() {
    let path = tmp_path("replica-clear.db");
    let store = EmbeddedStore::open(path.to_str().unwrap()).unwrap();
    store.setup(&schema('0')).unwrap();
    let before = replica_raw_read(&store).unwrap().unwrap();

    fail_next_commit();
    assert!(store.clear().is_err());
    assert_eq!(replica_raw_read(&store).unwrap(), Some(before.clone()));

    store.clear().unwrap();
    let after = replica_raw_read(&store).unwrap().unwrap();
    assert_eq!(after.len(), 16);
    assert_ne!(after, before);
}
