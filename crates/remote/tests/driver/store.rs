use std::sync::{Arc, Mutex};

use storage::{FieldAt, RemotePageWrite};

use remote::{NativeStore, RemoteStore, RemoteStoreFuture, StoreJob, StoreJobs};
use storage::{EmbeddedStore, StorageError};

/// Records what crosses the port and runs nothing.
#[derive(Default)]
struct RecordingStore {
    jobs: Arc<Mutex<Vec<(&'static str, bool)>>>,
}

impl RemoteStore for RecordingStore {
    fn jobs(&self) -> StoreJobs {
        StoreJobs::default()
    }
    fn run(&self, job: StoreJob) -> Result<(), StorageError> {
        self.jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(("run", job.write));
        Ok(())
    }
    fn queue(&self, job: StoreJob) -> RemoteStoreFuture<()> {
        self.jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(("queue", job.write));
        Box::pin(async { Ok(()) })
    }
}

#[test]
fn a_job_the_host_never_ran_fails_instead_of_hanging() {
    crate::task::block_on(async move {
        let jobs = Arc::new(Mutex::new(Vec::new()));
        let boxed: Box<dyn RemoteStore + Send> = Box::new(RecordingStore {
            jobs: Arc::clone(&jobs),
        });

        assert!(boxed
            .read(|store| Ok(store.remote().pending().read()?))
            .is_err());
        assert!(boxed
            .write(|store| Ok(store.identity().write("k", None)?))
            .is_err());
        let page = RemotePageWrite {
            subscription: String::new(),
            members: Vec::new(),
            projections: Vec::new(),
            merge: Vec::new(),
            blobs: Vec::new(),
            cursor: None,
            received_time: 0,
            result: None,
        };
        assert!(boxed
            .queue_write(move |store| store.remote().page().write(&page))
            .await
            .is_err());

        let recorded = jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(
            recorded,
            vec![("run", false), ("run", true), ("queue", true)]
        );
    });
}

fn seed_text_field(store: &EmbeddedStore) {
    storage::testkit::manifest_write(
        store,
        &storage::MergeFieldManifest {
            table: "issues".to_owned(),
            row_id: "row-1".to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            epoch: 0,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
            held: true,
        },
    )
    .expect("test field repository should initialize");
}

#[test]
fn the_native_store_reads_a_real_merge_manifest() {
    let path = storage::testkit::Scratch::path("remote_store_merge_manifest.db");
    let store = Arc::new(
        EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "")
            .expect("test store should open"),
    );
    store
        .setup(&storage::testkit::schema())
        .expect("test schema should install");
    seed_text_field(&store);

    let native: Box<dyn RemoteStore + Send> = Box::new(NativeStore::new(Arc::clone(&store)));
    let manifest = native
        .read(|store| {
            Ok(store
                .merge()
                .manifest()
                .read(&FieldAt::new("issues", "row-1", "body"))?)
        })
        .expect("remote store should read merge manifests")
        .expect("the seeded field has a manifest");

    assert_eq!(manifest.kind, storage::MergeFieldKind::Text);
    drop(store);
    std::fs::remove_file(path).ok();
}
