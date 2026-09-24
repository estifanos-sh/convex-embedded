//! upload — migrated from the former inline `src/tests.rs`, reaching private internals only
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
fn upload_complete_sets_storage_mapping_and_removes_upload() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("embedded_upload_complete.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    store
        .upload()
        .write(&PendingUpload {
            local_storage_id: "_storage|local".into(),
            sha256: "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81".into(),
            size: 3,
            content_type: Some("text/plain".into()),
            lease: UploadLease::Pending,
            created_time: 40,
            updated_time: 40,
        })
        .unwrap();
    assert_eq!(store.remote().pending().read().unwrap().uploads, 1);
    store
        .id()
        .write(&IdMapping {
            table: "_storage".into(),
            local_id: "_storage|local".into(),
            mapping: IdMappingContent::Local,
            created_time: 40,
            updated_time: 40,
        })
        .unwrap();
    store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Claimed {
            local_storage_id: None,
            owner: "worker".into(),
            now_ms: 50,
            lease_until: 150,
        })
        .unwrap()
        .unwrap();
    assert!(!store
        .upload()
        .complete("_storage|local", "other", "_storage|server", 60)
        .unwrap());
    assert_eq!(
        store
            .id()
            .read("_storage", "_storage|local")
            .unwrap()
            .unwrap()
            .mapping,
        IdMappingContent::Local
    );
    assert!(store
        .upload()
        .complete("_storage|local", "worker", "_storage|server", 70)
        .unwrap());
    assert!(store.upload().list().unwrap().is_empty());
    assert_eq!(store.remote().pending().read().unwrap().uploads, 0);
    let uploaded = store
        .id()
        .read("_storage", "_storage|local")
        .unwrap()
        .unwrap();
    assert_eq!(uploaded.convex_id(), Some("_storage|server"));
    assert_eq!(uploaded.created_time, 40);
    assert_eq!(uploaded.updated_time, 70);
}

#[test]
fn upload_lease_write_reclaims_expired_claimed_upload() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("embedded_upload_missing_lease.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    store
        .upload()
        .write(&PendingUpload {
            local_storage_id: "_storage|local".into(),
            sha256: "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81".into(),
            size: 3,
            content_type: Some("text/plain".into()),
            lease: UploadLease::Claimed {
                owner: "dead-worker".into(),
                lease_until: 49,
            },
            created_time: 40,
            updated_time: 40,
        })
        .unwrap();

    let claimed = store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Claimed {
            local_storage_id: None,
            owner: "worker".into(),
            now_ms: 50,
            lease_until: 150,
        })
        .unwrap()
        .expect("expired claimed upload must be recoverable");

    assert_eq!(claimed.local_storage_id, "_storage|local");
    assert_eq!(
        claimed.lease,
        UploadLease::Claimed {
            owner: "worker".into(),
            lease_until: 150,
        }
    );
    assert_eq!(claimed.updated_time, 50);
}
