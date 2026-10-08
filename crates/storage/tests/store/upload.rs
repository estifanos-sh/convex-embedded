//! upload — migrated from the former inline `src/tests.rs`, reaching private internals only
//! through `storage::testkit`. Run with `--features testkit`.

use crate::support;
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
        .write(UploadLeaseWrite::Claimed { now_ms: 50 })
        .unwrap()
        .unwrap();
    assert!(store
        .upload()
        .complete("_storage|local", "_storage|server", 70)
        .unwrap());
    assert_eq!(store.upload().page(None, usize::MAX).unwrap(), []);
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

/// An upload a store instance claimed and never settled is neither completed nor claimed again by
/// that instance's claim of its own, and the next instance claims it.
#[test]
fn an_upload_an_ended_instance_claimed_is_claimed_by_the_next() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("embedded_upload_ended_owner.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let ended = [9; 16];
    store
        .upload()
        .write(&PendingUpload {
            local_storage_id: "_storage|local".into(),
            sha256: "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81".into(),
            size: 3,
            content_type: Some("text/plain".into()),
            lease: UploadLease::Claimed { owner: ended },
            created_time: 40,
            updated_time: 40,
        })
        .unwrap();
    assert!(!store
        .upload()
        .complete("_storage|local", "_storage|server", 45)
        .unwrap());
    assert_eq!(store.upload().lease().held("_storage|local").unwrap(), None);
    let claimed = store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Claimed { now_ms: 50 })
        .unwrap()
        .expect("an upload an ended instance claimed is claimed again");
    assert_eq!(claimed.local_storage_id, "_storage|local");
    assert!(claimed.lease.owner().is_some_and(|owner| owner != ended));
    assert_eq!(claimed.updated_time, 50);
    assert_eq!(
        store.upload().lease().held("_storage|local").unwrap(),
        Some(claimed)
    );

    // Released, it is pending again: this instance holds it no longer, and claims it again.
    store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Pending {
            local_storage_id: "_storage|local".into(),
            now_ms: 60,
        })
        .unwrap();
    assert_eq!(store.upload().lease().held("_storage|local").unwrap(), None);
    assert_eq!(
        store.upload().page(None, usize::MAX).unwrap()[0].lease,
        UploadLease::Pending
    );
    let again = store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Claimed { now_ms: 70 })
        .unwrap()
        .expect("a released upload is claimed again");
    assert_eq!(again.local_storage_id, "_storage|local");
}

static CASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Law: a store instance claims each upload at most once, however long the upload takes between
/// its claims, and an upload an instance claimed and never settled is claimed once by the next
/// instance: time decides no claim.
#[test]
fn a_slow_upload_is_never_claimed_twice_by_one_instance() {
    use hegel::generators as gs;
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let uploads = tc.draw(gs::integers::<usize>().min_value(1).max_value(4));
        // Each step claims at that many milliseconds after the uploads were stored, or, when
        // negative, closes the store and opens it again, so a new instance holds it.
        let steps = tc.draw(
            gs::vecs(
                gs::integers::<i64>()
                    .min_value(-1)
                    .max_value(7 * 24 * 3_600_000),
            )
            .max_size(16),
        );
        let case = CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = storage::testkit::Scratch::path(&format!("upload_claim_law_{case}.db"));
        let open = || {
            let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
            store.setup(&schema()).unwrap();
            store
        };
        let mut store = open();
        for at in 0..uploads {
            store
                .upload()
                .write(&PendingUpload {
                    local_storage_id: format!("_storage|{at}"),
                    sha256: "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81"
                        .into(),
                    size: 3,
                    content_type: None,
                    lease: UploadLease::Pending,
                    created_time: 40,
                    updated_time: 40,
                })
                .unwrap();
        }
        let mut claimed = std::collections::BTreeSet::new();
        for step in steps {
            if step >= 0 {
                match store
                    .upload()
                    .lease()
                    .write(UploadLeaseWrite::Claimed { now_ms: 40 + step })
                    .unwrap()
                {
                    Some(upload) => assert!(
                        claimed.insert(upload.local_storage_id.clone()),
                        "{} claimed twice by one instance",
                        upload.local_storage_id
                    ),
                    None => assert_eq!(claimed.len(), uploads, "a pending upload was not claimed"),
                }
            } else {
                drop(store);
                store = open();
                claimed.clear();
            }
        }
    })
    .settings(support::settings(40))
    .run();
}

/// One file of the model: its bytes, whether a delete took it, and its upload's state.
struct Held {
    id: String,
    bytes: Vec<u8>,
    live: bool,
    upload: Upload,
}

#[derive(Clone, PartialEq)]
enum Upload {
    Pending,
    Claimed,
    Mapped(String),
}

impl Held {
    /// Stores a file of drawn bytes as step `step` and models it.
    fn store(store: &EmbeddedStore, tc: &hegel::TestCase, step: usize, now: i64) -> Self {
        use hegel::generators as gs;
        let size = tc.draw(gs::integers::<usize>().max_value(4096));
        let seed = tc.draw(gs::integers::<u8>());
        let bytes: Vec<u8> = (0..size)
            .map(|i| u8::try_from(i % 251).unwrap() ^ seed)
            .collect();
        let id = format!("_storage|{step:032x}");
        store
            .file()
            .write(FileStore {
                bytes: bytes.clone(),
                metadata: FileMetadata {
                    storage_id: id.clone(),
                    sha256: format!("{size:064x}"),
                    size: i64::try_from(size).unwrap(),
                    content_type: Some("application/octet-stream".into()),
                    source: None,
                    created_time: now,
                    updated_time: now,
                },
            })
            .unwrap();
        Self {
            id,
            bytes,
            live: true,
            upload: Upload::Pending,
        }
    }

    fn mapped(&self) -> Option<String> {
        match &self.upload {
            Upload::Mapped(hosted) => Some(hosted.clone()),
            Upload::Pending | Upload::Claimed => None,
        }
    }

    /// The store holds this file as the model does: metadata while it lives, bytes and its upload
    /// until the upload maps it, and the mapping its lifecycle names.
    fn check(&self, store: &EmbeddedStore) {
        let metadata = store.file().read(&self.id).unwrap();
        assert_eq!(metadata.is_some(), self.live, "metadata of {}", self.id);
        if let Some(metadata) = metadata {
            assert_eq!(metadata.size, i64::try_from(self.bytes.len()).unwrap());
        }
        let hosted = self.mapped();
        let held = self.live || hosted.is_none();
        assert_eq!(
            store.blob().read(&self.id).unwrap(),
            held.then(|| self.bytes.clone()),
            "bytes of {}",
            self.id
        );
        assert_eq!(
            store.upload().read(&self.id).unwrap().is_some(),
            hosted.is_none(),
            "upload of {}",
            self.id
        );
        let mapping = store
            .id()
            .read("_storage", &self.id)
            .unwrap()
            .unwrap()
            .mapping;
        let expected = match (self.live, hosted) {
            (true, None) => IdMappingContent::Local,
            (true, Some(convex_id)) => IdMappingContent::Mapped { convex_id },
            (false, convex_id) => IdMappingContent::Deleted { convex_id },
        };
        assert_eq!(mapping, expected, "mapping of {}", self.id);
    }
}

/// Claims the next pending upload; the claim takes the oldest one, deleted or not.
fn claim(store: &EmbeddedStore, files: &mut [Held], now: i64) {
    let claimed = store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Claimed { now_ms: now })
        .unwrap();
    let expected = files.iter().position(|file| file.upload == Upload::Pending);
    assert_eq!(
        claimed
            .as_ref()
            .map(|upload| upload.local_storage_id.as_str()),
        expected.map(|at| files[at].id.as_str()),
        "a claim takes the oldest pending upload, deleted or not"
    );
    if let Some(at) = expected {
        files[at].upload = Upload::Claimed;
    }
}

/// Law (Store, Delete, One id): over a drawn history of files stored, deleted, claimed for
/// upload, uploaded and reopened, a file reads back its metadata and bytes exactly while it
/// lives; a deleted file reads as absent at once but keeps its bytes and its upload until the
/// upload maps it, so replays queued before the delete still reach it; and the id map names the
/// hosted id once the upload completes, live (`Mapped`) or deleted (`Deleted` with the id).
#[test]
fn a_file_keeps_its_bytes_until_its_upload_maps_it_whatever_deletes_and_reopens_interleave() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        use hegel::generators as gs;
        let path = storage::testkit::Scratch::path("embedded_upload_law.db");
        let path = path.to_str().unwrap().to_owned();
        let open = || {
            let store = EmbeddedStore::open(&path, "", "").unwrap();
            store.setup(&schema()).unwrap();
            store
        };
        let mut store = open();
        let mut files: Vec<Held> = Vec::new();
        let steps = tc.draw(gs::integers::<usize>().min_value(1).max_value(16));
        for step in 0..steps {
            let now = i64::try_from(step).unwrap() + 1;
            match tc.draw(gs::integers::<u8>().max_value(4)) {
                0 => files.push(Held::store(&store, &tc, step, now)),
                1 => {
                    let live: Vec<usize> = (0..files.len()).filter(|&i| files[i].live).collect();
                    if live.is_empty() {
                        continue;
                    }
                    let at = live[tc.draw(gs::integers::<usize>().max_value(live.len() - 1))];
                    store.file().delete(&files[at].id).unwrap();
                    files[at].live = false;
                }
                2 => claim(&store, &mut files, now),
                3 => {
                    let Some(at) = files.iter().position(|file| file.upload == Upload::Claimed)
                    else {
                        continue;
                    };
                    let hosted = format!("kg{step:030}");
                    assert!(store
                        .upload()
                        .complete(&files[at].id, &hosted, now)
                        .unwrap());
                    files[at].upload = Upload::Mapped(hosted);
                }
                _ => {
                    drop(store);
                    store = open();
                    // A claim the ended instance held is the next instance's to take again.
                    for file in &mut files {
                        if file.upload == Upload::Claimed {
                            file.upload = Upload::Pending;
                        }
                    }
                }
            }
            for file in &files {
                file.check(&store);
            }
            let listed: Vec<String> = store
                .upload()
                .page(None, usize::MAX)
                .unwrap()
                .into_iter()
                .map(|upload| upload.local_storage_id)
                .collect();
            let held: Vec<String> = files
                .iter()
                .filter(|file| file.mapped().is_none())
                .map(|file| file.id.clone())
                .collect();
            assert_eq!(
                store.upload().has_pending().unwrap(),
                !held.is_empty(),
                "a held upload is pending"
            );
            assert_eq!(listed, held, "uploads in creation order");
        }
    })
    .settings(support::settings(100))
    .run();
}
