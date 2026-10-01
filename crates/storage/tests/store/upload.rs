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
    assert_eq!(store.upload().list().unwrap(), []);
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
        .write(UploadLeaseWrite::Claimed {
            local_storage_id: None,
            owner: "worker".into(),
            now_ms: now,
            lease_until: i64::MAX,
        })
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
                        .complete(&files[at].id, "worker", &hosted, now)
                        .unwrap());
                    files[at].upload = Upload::Mapped(hosted);
                }
                _ => {
                    drop(store);
                    store = open();
                }
            }
            for file in &files {
                file.check(&store);
            }
            let listed: Vec<String> = store
                .upload()
                .list()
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
