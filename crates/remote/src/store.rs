use std::{future::Future, pin::Pin};

use storage::{EmbeddedStore, StorageError};

use crate::RemoteResult;

pub type RemoteStoreFuture<T> =
    Pin<Box<dyn Future<Output = Result<T, StorageError>> + Send + 'static>>;

/// Storage work a host has observed since it opened: what a tick reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoreJobs {
    /// Jobs enqueued. A host that calls the store directly has none.
    pub count: usize,
    /// Durable mutators that completed successfully.
    pub writes: usize,
    /// Milliseconds the caller spent blocked waiting on jobs.
    pub wait_ms: u64,
}

/// One store operation, typed by this crate and run by the host wherever its store lives.
pub struct StoreJob {
    /// Whether a successful run is a durable mutator the host's write count reports.
    pub write: bool,
    /// Runs the operation; the return is whether it succeeded.
    pub run: Box<dyn FnOnce(&EmbeddedStore) -> bool + Send>,
}

/// The port a host serves the driver's store traffic through. Every typed operation crosses it
/// as one [`StoreJob`], so an adapter only decides where and when a job runs.
pub trait RemoteStore {
    fn jobs(&self) -> StoreJobs;

    /// Run the job and return once it has run.
    fn run(&self, job: StoreJob) -> Result<(), StorageError>;

    /// Queue the job; the future resolves once it has run.
    fn queue(&self, job: StoreJob) -> RemoteStoreFuture<()>;

    /// The in-process store behind the port, for tests that inspect it directly.
    #[cfg(test)]
    fn embedded(&self) -> Option<std::sync::Arc<EmbeddedStore>> {
        None
    }
}

fn terminated() -> StorageError {
    StorageError::Unsatisfiable("store job did not run".to_owned())
}

type JobResult<T, E> = std::sync::mpsc::Receiver<Result<T, E>>;

fn job<T, E, F>(write: bool, work: F) -> (StoreJob, JobResult<T, E>)
where
    T: Send + 'static,
    E: Send + 'static,
    F: FnOnce(&EmbeddedStore) -> Result<T, E> + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let run = Box::new(move |store: &EmbeddedStore| {
        let result = work(store);
        let ok = result.is_ok();
        tx.send(result).ok();
        ok
    });
    (StoreJob { write, run }, rx)
}

impl dyn RemoteStore + Send {
    /// Run one read on the store; the job may also refuse what it finds there.
    pub fn read<T, F>(&self, work: F) -> RemoteResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> RemoteResult<T> + Send + 'static,
    {
        let (job, rx) = job(false, work);
        self.run(job)?;
        rx.try_recv().map_err(|_| terminated())?
    }

    pub fn write<T, F>(&self, work: F) -> RemoteResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> RemoteResult<T> + Send + 'static,
    {
        let (job, rx) = job(true, work);
        self.run(job)?;
        rx.try_recv().map_err(|_| terminated())?
    }

    /// Queue a durable write; the future resolves to what it returned once it has run.
    pub fn queue_write<T, F>(&self, work: F) -> RemoteStoreFuture<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let (job, rx) = job(true, work);
        let queued = self.queue(job);
        Box::pin(async move {
            queued.await?;
            rx.try_recv().map_err(|_| terminated())?
        })
    }
}

/// The in-process adapter: a job runs on the caller's thread, a queued job on a blocking task.
#[cfg(not(target_arch = "wasm32"))]
pub struct NativeStore {
    pub(crate) embedded: std::sync::Arc<EmbeddedStore>,
}

#[cfg(not(target_arch = "wasm32"))]
impl NativeStore {
    #[must_use]
    pub fn new(embedded: std::sync::Arc<EmbeddedStore>) -> Self {
        Self { embedded }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl RemoteStore for NativeStore {
    fn jobs(&self) -> StoreJobs {
        StoreJobs::default()
    }

    fn run(&self, job: StoreJob) -> Result<(), StorageError> {
        (job.run)(&self.embedded);
        Ok(())
    }

    fn queue(&self, job: StoreJob) -> RemoteStoreFuture<()> {
        let store = std::sync::Arc::clone(&self.embedded);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || (job.run)(&store))
                .await
                .map_err(|error| {
                    StorageError::Unsatisfiable(format!(
                        "projection storage task terminated: {error}"
                    ))
                })?;
            Ok(())
        })
    }

    #[cfg(test)]
    fn embedded(&self) -> Option<std::sync::Arc<EmbeddedStore>> {
        Some(std::sync::Arc::clone(&self.embedded))
    }
}

pub trait RemoteClock {
    fn monotonic_ms(&self) -> u64;
    fn now_ms(&self) -> crate::RemoteResult<i64>;
}

/// The host's own clocks: monotonic milliseconds since it opened, and the wall clock.
pub struct SystemClock {
    start: std::time::Instant,
}

impl Default for SystemClock {
    fn default() -> Self {
        Self {
            start: std::time::Instant::now(),
        }
    }
}

impl RemoteClock for SystemClock {
    fn monotonic_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn now_ms(&self) -> crate::RemoteResult<i64> {
        let wall = storage::clock::wall_ms().map_err(crate::RemoteError::Storage)?;
        crate::codec::Number::decode(wall.floor())
            .filter(|millis| *millis >= 0)
            .ok_or_else(|| {
                crate::RemoteError::Protocol("current time is outside i64 milliseconds".to_owned())
            })
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::sync::{Arc, Mutex};

    use storage::{FieldAt, RemotePageWrite};

    use super::*;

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

    #[tokio::test]
    async fn a_job_the_host_never_ran_fails_instead_of_hanging() {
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
    }

    fn seed_text_field(store: &EmbeddedStore) {
        let _ = store
            .merge()
            .intent()
            .apply(&storage::MergeRepositoryIntent {
                effect_id: "seed".to_owned(),
                actor_id: storage::field::SEED_ACTOR_ID.to_owned(),
                table: "issues".to_owned(),
                row_id: "row-1".to_owned(),
                field: "body".to_owned(),
                kind: storage::MergeFieldKind::Text,
                intent: storage::MergeRepositoryIntentKind::Initializer {
                    value: serde_json::json!("hello"),
                },
                created_time: 1,
            })
            .expect("test field repository should initialize");
    }

    #[test]
    fn the_native_store_reads_a_real_merge_manifest() {
        let path = storage::testkit::tmp_path("remote_store_merge_manifest.db");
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
}
