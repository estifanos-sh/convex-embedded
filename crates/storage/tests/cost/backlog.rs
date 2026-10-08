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
        .write(UploadLeaseWrite::Claimed { now_ms: 100 })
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

static CASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// What storing a file, claiming its upload and completing it spend, beside `rows` rows of which
/// every other one names a file of its own.
fn uploaded(shape: &Shape) -> Work {
    let rows = shape.count("rows");
    let case = CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = storage::testkit::Scratch::path(&format!("upload_{case}.db"));
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&storage::testkit::schema()).expect("setup");
    for from in (0..rows).step_by(100) {
        store
            .doc()
            .commit(
                storage::WriteBatch {
                    doc_writes: (from..rows.min(from + 100))
                        .map(|row| storage::DocWrite {
                            table: "issues".to_owned(),
                            id: format!("row{row}"),
                            data: storage::testkit::data(&format!(
                                r#"{{"status":"open","file":"_storage|held{}"}}"#,
                                row / 2
                            )),
                            cols: Vec::new(),
                            creation_time: 1.0,
                        })
                        .collect(),
                    ..storage::WriteBatch::default()
                },
                &support::inserting(format!("rows{from}")),
            )
            .expect("rows");
    }
    let file = storage::FileStore {
        bytes: vec![7; 64],
        metadata: storage::FileMetadata {
            storage_id: "_storage|new".to_owned(),
            sha256: "0".repeat(64),
            size: 64,
            content_type: None,
            source: None,
            created_time: 1,
            updated_time: 1,
        },
    };
    let before = store.work();
    store.file().write(file).expect("store");
    let stored = store.work() - before;
    let before = store.work();
    store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Claimed { now_ms: 100 })
        .expect("claim")
        .expect("a pending upload");
    let claimed = store.work() - before;
    let before = store.work();
    assert!(store
        .upload()
        .complete("_storage|new", "hosted-file", 200)
        .expect("complete"));
    Work::new()
        .with("store", stored)
        .with("claim", claimed)
        .with("complete", store.work() - before)
}

/// An upload is stored, claimed and completed at a cost flat in the rows the store holds and the
/// files they name: completing maps the file's id and rewrites no row that names it.
#[test]
fn an_upload_costs_the_same_however_many_rows_the_store_holds_as_it_scales() {
    Scaling::new(&[Dimension::constant("rows", 100, 300)])
        .slack("store", 8)
        .slack("claim", 8)
        .slack("complete", 8)
        .run(support::settings(3), uploaded);
}
