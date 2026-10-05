//! A read that returns a bounded prefix of an ordered backlog costs what it returns: draining
//! queued push envelopes in batches costs the batch, and claiming the next pending upload and
//! reading how much is pending, which the remote driver does every turn, cost the same whatever
//! the backlog of envelopes and uploads.

use storage::{EmbeddedStore, PendingUpload, UploadLease, UploadLeaseWrite};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support;

fn backlog(shape: &Shape) -> Work {
    let (envelopes, uploads) = (shape.count("envelopes"), shape.count("uploads"));
    let batch = shape.count("batch");
    let path = storage::testkit::Scratch::path("backlog.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&storage::testkit::schema()).expect("setup");
    for at in 0..envelopes {
        let ordinal = i64::try_from(at + 1).expect("ordinal");
        storage::testkit::envelope_write(&store, &format!("op-{at:06}"), ordinal, "{}", 10)
            .expect("envelope");
    }
    for at in 0..uploads {
        let ordinal = i64::try_from(at + 1).expect("ordinal");
        store
            .upload()
            .write(&PendingUpload {
                local_storage_id: format!("upload-{at:06}"),
                sha256: "0".repeat(64),
                size: 1,
                content_type: None,
                lease: UploadLease::Pending,
                created_time: ordinal,
                updated_time: ordinal,
            })
            .expect("upload");
    }
    let before = store.work();
    let pending = store.remote().pending().read().expect("pending");
    let pending_work = store.work() - before;
    assert_eq!((pending.mutations, pending.uploads), (envelopes, uploads));
    let before = store.work();
    let listed = store.remote().envelope().list(batch).expect("envelopes");
    assert_eq!(listed.len(), batch.min(envelopes));
    let list = store.work() - before;
    let before = store.work();
    let claimed = store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Claimed {
            local_storage_id: None,
            owner: "worker".to_owned(),
            now_ms: 100,
            lease_until: 200,
        })
        .expect("claim")
        .expect("a pending upload");
    assert_eq!(claimed.local_storage_id, "upload-000000");
    Work::new()
        .with("pending", pending_work)
        .with("list", list)
        .with("claim", store.work() - before)
}

#[test]
fn draining_a_backlog_costs_what_it_returns_as_it_scales() {
    Scaling::new(&[
        Dimension::constant("envelopes", 1, 200),
        Dimension::constant("uploads", 1, 200),
        Dimension::linear("batch", 1, 16),
    ])
    .slack("pending", 8)
    .slack("list", 8)
    .slack("claim", 8)
    .run(support::settings(6), backlog);
}
