use std::{future::Future, pin::Pin};

use storage::{
    EmbeddedStore, FieldAt, IdMapping, MergeFieldManifest, MergeMaterialization, PendingUpload,
    RemotePageWrite, RemotePageWriteResult, RemotePending, RemoteSettlementWrite,
    RemoteSettlementWriteResult, RowHead, StorageError, UploadLeaseWrite,
};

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

/// The port a host serves the driver's store traffic through. Every typed operation below
/// crosses it as one [`StoreJob`], so an adapter only decides where and when a job runs.
pub trait RemoteStore {
    fn jobs(&self) -> StoreJobs;

    /// Run the job and return once it has run.
    fn run(&self, job: StoreJob) -> Result<(), StorageError>;

    /// Queue the job; the future resolves once it has run.
    fn queue(&self, job: StoreJob) -> RemoteStoreFuture<()>;

    fn identity(&self) -> Identity<'_, Self>
    where
        Self: Sized,
    {
        Identity { store: self }
    }

    fn replica(&self) -> Replica<'_, Self>
    where
        Self: Sized,
    {
        Replica { store: self }
    }

    fn upload(&self) -> Upload<'_, Self>
    where
        Self: Sized,
    {
        Upload { store: self }
    }

    fn blob(&self) -> Blob<'_, Self>
    where
        Self: Sized,
    {
        Blob { store: self }
    }

    fn id(&self) -> Id<'_, Self>
    where
        Self: Sized,
    {
        Id { store: self }
    }

    fn doc(&self) -> Doc<'_, Self>
    where
        Self: Sized,
    {
        Doc { store: self }
    }

    fn merge(&self) -> Merge<'_, Self>
    where
        Self: Sized,
    {
        Merge { store: self }
    }

    fn remote(&self) -> Remote<'_, Self>
    where
        Self: Sized,
    {
        Remote { store: self }
    }
}

impl<S: RemoteStore + ?Sized> RemoteStore for Box<S> {
    fn jobs(&self) -> StoreJobs {
        self.as_ref().jobs()
    }
    fn run(&self, job: StoreJob) -> Result<(), StorageError> {
        self.as_ref().run(job)
    }
    fn queue(&self, job: StoreJob) -> RemoteStoreFuture<()> {
        self.as_ref().queue(job)
    }
}

fn terminated() -> StorageError {
    StorageError::Unsatisfiable("store job did not run".to_owned())
}

type JobResult<T> = std::sync::mpsc::Receiver<Result<T, StorageError>>;

fn job<T, F>(write: bool, work: F) -> (StoreJob, JobResult<T>)
where
    T: Send + 'static,
    F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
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

fn run<S, T, F>(store: &S, write: bool, work: F) -> Result<T, StorageError>
where
    S: RemoteStore,
    T: Send + 'static,
    F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
{
    let (job, rx) = job(write, work);
    store.run(job)?;
    rx.try_recv().map_err(|_| terminated())?
}

fn queue<S, T, F>(store: &S, write: bool, work: F) -> RemoteStoreFuture<T>
where
    S: RemoteStore,
    T: Send + 'static,
    F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
{
    let (job, rx) = job(write, work);
    let queued = store.queue(job);
    Box::pin(async move {
        queued.await?;
        rx.try_recv().map_err(|_| terminated())?
    })
}

pub struct Identity<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Identity<'_, S> {
    pub fn write(&self, key: &str, json: Option<&str>) -> Result<(), StorageError> {
        let key = key.to_owned();
        let json = json.map(str::to_owned);
        run(self.store, true, move |store| {
            store.identity().write(&key, json.as_deref())
        })
    }
}

pub struct Replica<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Replica<'_, S> {
    pub fn id(&self) -> Result<[u8; 16], StorageError> {
        run(self.store, false, |store| store.replica().id())
    }
}

pub struct Upload<'a, S> {
    store: &'a S,
}

impl<'a, S: RemoteStore> Upload<'a, S> {
    pub fn has_pending(&self) -> Result<bool, StorageError> {
        run(self.store, false, |store| store.upload().has_pending())
    }

    pub fn lease(&self) -> UploadLease<'a, S> {
        UploadLease { store: self.store }
    }

    pub fn complete(
        &self,
        local_storage_id: &str,
        owner: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        let local_storage_id = local_storage_id.to_owned();
        let owner = owner.to_owned();
        let convex_id = convex_id.to_owned();
        run(self.store, true, move |store| {
            store
                .upload()
                .complete(&local_storage_id, &owner, &convex_id, now_ms)
        })
    }
}

pub struct UploadLease<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> UploadLease<'_, S> {
    pub fn write(&self, args: UploadLeaseWrite) -> Result<Option<PendingUpload>, StorageError> {
        run(self.store, true, move |store| {
            store.upload().lease().write(args)
        })
    }
}

pub struct Blob<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Blob<'_, S> {
    pub fn read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let key = key.to_owned();
        run(self.store, false, move |store| store.blob().read(&key))
    }

    pub fn write(&self, key: &str, bytes: Vec<u8>) -> Result<(), StorageError> {
        let key = key.to_owned();
        run(self.store, true, move |store| {
            store.blob().write(&key, bytes)
        })
    }
}

pub struct Id<'a, S> {
    store: &'a S,
}

impl<'a, S: RemoteStore> Id<'a, S> {
    pub fn read(&self, table: &str, local_id: &str) -> Result<Option<IdMapping>, StorageError> {
        let table = table.to_owned();
        let local_id = local_id.to_owned();
        run(self.store, false, move |store| {
            store.id().read(&table, &local_id)
        })
    }

    pub fn local(&self) -> IdLocal<'a, S> {
        IdLocal { store: self.store }
    }
}

pub struct IdLocal<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> IdLocal<'_, S> {
    pub fn read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let table = table.to_owned();
        let server_document_id = server_document_id.to_owned();
        run(self.store, false, move |store| {
            store.id().local().read(&table, &server_document_id)
        })
    }
}

pub struct Doc<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Doc<'_, S> {
    pub fn read(&self, table: &str, local_id: &str) -> Result<Option<String>, StorageError> {
        let table = table.to_owned();
        let local_id = local_id.to_owned();
        run(self.store, false, move |store| {
            store.doc().read(&table, &local_id)
        })
    }
}

pub struct Merge<'a, S> {
    store: &'a S,
}

impl<'a, S: RemoteStore> Merge<'a, S> {
    pub fn manifest(&self) -> MergeManifest<'a, S> {
        MergeManifest { store: self.store }
    }

    pub fn materialization(&self) -> Materialization<'a, S> {
        Materialization { store: self.store }
    }
}

pub struct MergeManifest<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> MergeManifest<'_, S> {
    pub fn read(&self, at: &FieldAt<'_>) -> Result<Option<MergeFieldManifest>, StorageError> {
        let table = at.table.to_owned();
        let row_id = at.row_id.to_owned();
        let field = at.field.to_owned();
        run(self.store, false, move |store| {
            store
                .merge()
                .manifest()
                .read(&FieldAt::new(&table, &row_id, &field))
        })
    }
}

pub struct Materialization<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Materialization<'_, S> {
    pub fn read(&self, table: &str, id: &str) -> Result<Vec<MergeMaterialization>, StorageError> {
        let table = table.to_owned();
        let id = id.to_owned();
        run(self.store, false, move |store| {
            store.merge().materialization().read(&table, &id, &[])
        })
    }
}

pub struct Remote<'a, S> {
    store: &'a S,
}

impl<'a, S: RemoteStore> Remote<'a, S> {
    pub fn consumed_seq(&self) -> Result<i64, StorageError> {
        run(self.store, false, |store| store.remote().consumed_seq())
    }

    pub fn cursor(&self) -> Cursor<'a, S> {
        Cursor { store: self.store }
    }

    pub fn progress(&self) -> Progress<'a, S> {
        Progress { store: self.store }
    }

    pub fn subscription(&self) -> Subscription<'a, S> {
        Subscription { store: self.store }
    }

    pub fn pending(&self) -> Pending<'a, S> {
        Pending { store: self.store }
    }

    pub fn envelope(&self) -> Envelope<'a, S> {
        Envelope { store: self.store }
    }

    pub fn replay(&self) -> Replay<'a, S> {
        Replay { store: self.store }
    }

    pub fn settlement(&self) -> Settlement<'a, S> {
        Settlement { store: self.store }
    }

    pub fn doc(&self) -> RemoteDoc<'a, S> {
        RemoteDoc { store: self.store }
    }

    pub fn projection(&self) -> Projection<'a, S> {
        Projection { store: self.store }
    }

    pub fn page(&self) -> Page<'a, S> {
        Page { store: self.store }
    }
}

pub struct Cursor<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Cursor<'_, S> {
    pub fn read(&self, subscription: &str) -> Result<Option<String>, StorageError> {
        let subscription = subscription.to_owned();
        run(self.store, false, move |store| {
            store.remote().cursor().read(&subscription)
        })
    }
}

pub struct Progress<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Progress<'_, S> {
    pub fn has(&self) -> Result<bool, StorageError> {
        run(self.store, false, |store| store.remote().progress().has())
    }
}

pub struct Subscription<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Subscription<'_, S> {
    pub fn list(&self) -> Result<Vec<String>, StorageError> {
        run(self.store, false, |store| {
            store.remote().subscription().list()
        })
    }

    pub fn delete(
        &self,
        subscription: String,
        now_ms: i64,
    ) -> RemoteStoreFuture<RemotePageWriteResult> {
        queue(self.store, true, move |store| {
            store.remote().subscription().delete(&subscription, now_ms)
        })
    }
}

pub struct Pending<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Pending<'_, S> {
    pub fn read(&self) -> Result<RemotePending, StorageError> {
        run(self.store, false, |store| store.remote().pending().read())
    }
}

pub struct Envelope<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Envelope<'_, S> {
    pub fn list(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        run(self.store, false, move |store| {
            store.remote().envelope().list(num_items)
        })
    }
}

pub struct Replay<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Replay<'_, S> {
    pub fn write(
        &self,
        mutation_id: &str,
        expected_commit_seq: i64,
        expected_replay_id: &str,
        replay_id: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let mutation_id = mutation_id.to_owned();
        let expected_replay_id = expected_replay_id.to_owned();
        let replay_id = replay_id.to_owned();
        run(self.store, true, move |store| {
            store.remote().replay().write(
                &mutation_id,
                expected_commit_seq,
                &expected_replay_id,
                &replay_id,
                now_ms,
            )
        })
    }
}

pub struct Settlement<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Settlement<'_, S> {
    pub fn write(
        &self,
        settlement: RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        run(self.store, true, move |store| {
            store.remote().settlement().write(&settlement)
        })
    }
}

pub struct RemoteDoc<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> RemoteDoc<'_, S> {
    pub fn read(&self, table: &str, local_id: &str) -> Result<Option<RowHead>, StorageError> {
        let table = table.to_owned();
        let local_id = local_id.to_owned();
        run(self.store, false, move |store| {
            store.remote().doc().read(&table, &local_id)
        })
    }
}

pub struct Projection<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Projection<'_, S> {
    pub fn read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let table = table.to_owned();
        let server_document_id = server_document_id.to_owned();
        run(self.store, false, move |store| {
            store
                .remote()
                .projection()
                .read(&table, &server_document_id)
        })
    }
}

pub struct Page<'a, S> {
    store: &'a S,
}

impl<S: RemoteStore> Page<'_, S> {
    pub fn write(&self, pull: RemotePageWrite) -> RemoteStoreFuture<RemotePageWriteResult> {
        queue(self.store, true, move |store| {
            store.remote().page().write(&pull)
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
}

pub trait RemoteClock {
    fn monotonic_ms(&self) -> u64;
    fn now_ms(&self) -> RemoteResult<i64>;
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct SystemRemoteClock {
    start: std::time::Instant,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for SystemRemoteClock {
    fn default() -> Self {
        Self {
            start: std::time::Instant::now(),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl RemoteClock for SystemRemoteClock {
    fn monotonic_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn now_ms(&self) -> RemoteResult<i64> {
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
        let boxed: Box<dyn RemoteStore> = Box::new(RecordingStore {
            jobs: Arc::clone(&jobs),
        });

        assert!(boxed.remote().pending().read().is_err());
        assert!(boxed.identity().write("k", None).is_err());
        assert!(boxed
            .remote()
            .page()
            .write(RemotePageWrite {
                subscription: String::new(),
                members: Vec::new(),
                projections: Vec::new(),
                merge: Vec::new(),
                blobs: Vec::new(),
                cursor: None,
                received_time: 0,
                result: None,
            })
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
            EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"))
                .expect("test store should open"),
        );
        store
            .setup(&storage::testkit::schema())
            .expect("test schema should install");
        seed_text_field(&store);

        let manifest = NativeStore::new(Arc::clone(&store))
            .merge()
            .manifest()
            .read(&FieldAt::new("issues", "row-1", "body"))
            .expect("remote store should read merge manifests")
            .expect("the seeded field has a manifest");

        assert_eq!(manifest.kind, storage::MergeFieldKind::Text);
        drop(store);
        std::fs::remove_file(path).ok();
    }
}
