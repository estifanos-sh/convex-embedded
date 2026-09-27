//! A read that returns a bounded prefix of an ordered backlog costs what it returns: draining
//! queued push envelopes in fixed batches, and claiming the next pending upload, spend the same
//! engine work beside 10x the backlog, and so does reading how much is pending, which the remote
//! driver does every turn.

use storage::{EmbeddedStore, PendingUpload, UploadLease, UploadLeaseWrite};

const BATCH: usize = 16;

struct Work {
    envelopes: Vec<u64>,
    claim: u64,
    pending: u64,
}

fn backlog(size: usize) -> Work {
    let path = storage::testkit::Scratch::path(&format!("backlog_{size}.db"));
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&storage::testkit::schema()).expect("setup");
    for at in 0..size {
        let ordinal = i64::try_from(at + 1).expect("ordinal");
        storage::testkit::envelope_write(&store, &format!("op-{at:06}"), ordinal, "{}", 10)
            .expect("envelope");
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
    assert_eq!((pending.mutations, pending.uploads), (size, size));
    let mut envelopes = Vec::new();
    for batch in 1..=4 {
        let before = store.work();
        let listed = store
            .remote()
            .envelope()
            .list(BATCH * batch)
            .expect("envelopes");
        assert_eq!(listed.len(), BATCH * batch);
        envelopes.push(store.work() - before);
    }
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
    Work {
        envelopes,
        claim: store.work() - before,
        pending: pending_work,
    }
}

#[test]
fn draining_a_backlog_costs_the_same_at_1x_and_10x() {
    let small = backlog(200);
    let large = backlog(2_000);
    println!(
        "backlog: envelopes per batch 1x={:?} 10x={:?}; next upload claim 1x={} 10x={}; pending \
         1x={} 10x={}",
        small.envelopes, large.envelopes, small.claim, large.claim, small.pending, large.pending
    );
    assert!(
        large.pending <= small.pending + 8,
        "reading what is pending grows with the backlog: 1x={} 10x={}",
        small.pending,
        large.pending
    );
    for (small, large) in small.envelopes.iter().zip(&large.envelopes) {
        assert!(
            *large <= small + 8,
            "an envelope batch grows with the backlog: 1x={small} 10x={large}"
        );
    }
    assert!(
        large.claim <= small.claim + 8,
        "the next upload claim grows with the backlog: 1x={} 10x={}",
        small.claim,
        large.claim
    );
}
