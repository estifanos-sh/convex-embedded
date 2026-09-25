use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
    time::Duration,
};

use convex::AuthenticationToken;
use remote::{
    ConvexClientHeader, DeploymentUrl, RemoteAuth, RemoteClient, RemoteConfig, RemoteScope,
    RemoteStore, RemoteTick, RemoteTiming, StoreJob, StoreJobs,
};
use serde::Deserialize;
use storage::StorageError;
use tokio::sync::oneshot;

use crate::{host::Job, BridgeError, BridgeResult};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartOptions {
    url: String,
    convex_client_header: Option<String>,
    module_graph_hash: String,
    operation_timeout_ms: Option<u64>,
    contract_id: String,
    receive_timeout_ms: Option<u64>,
    schema_hash: String,
}

#[derive(Clone)]
pub(crate) struct RemoteEvents {
    inner: Arc<EventInner>,
}

struct EventInner {
    next_auth: AtomicU64,
    changed: Condvar,
    state: Mutex<EventState>,
}

struct EventState {
    auth: HashMap<u64, oneshot::Sender<anyhow::Result<AuthenticationToken>>>,
    closed: bool,
    events: VecDeque<serde_json::Value>,
}

impl RemoteEvents {
    fn new() -> Self {
        Self {
            inner: Arc::new(EventInner {
                next_auth: AtomicU64::new(1),
                changed: Condvar::new(),
                state: Mutex::new(EventState {
                    auth: HashMap::new(),
                    closed: false,
                    events: VecDeque::new(),
                }),
            }),
        }
    }

    fn auth(&self) -> RemoteAuth {
        let events = self.clone();
        RemoteAuth::Fetcher(Arc::new(Box::new(move |force_refresh| {
            let events = events.clone();
            Box::pin(async move {
                let id = events.inner.next_auth.fetch_add(1, Ordering::Relaxed);
                let (tx, rx) = oneshot::channel();
                {
                    let mut state = lock(&events.inner.state);
                    if state.closed {
                        return Err(anyhow::anyhow!("mobile remote is closed"));
                    }
                    state.auth.insert(id, tx);
                    state.events.push_back(serde_json::json!({
                        "kind": "auth",
                        "id": id,
                        "forceRefreshToken": force_refresh,
                    }));
                    events.inner.changed.notify_one();
                }
                rx.await
                    .map_err(|_| anyhow::anyhow!("mobile auth request was cancelled"))?
            })
        })))
    }

    fn notify(&self, tick: &RemoteTick) {
        self.push(serde_json::json!({ "kind": "tick", "tick": tick }));
    }

    /// Report a driver exit, but only a failing one.
    ///
    /// A background driver failure has no other route to the device: command errors travel back on
    /// their own response channel, so an actor that dies between commands is silent otherwise.
    /// A clean exit must stay silent here, because `pull_diagnostics` means a pull result was
    /// permanently unapplicable and the device latches that as a blocked pull lane.
    fn actor_exit(&self, error: Option<String>) {
        let Some(error) = error else {
            return;
        };
        self.notify(&RemoteTick {
            pull_diagnostics: 1,
            pull_error: Some(error),
            ..RemoteTick::default()
        });
    }

    /// Queue an event for the device. The actor calls this from inside its runtime, so it never
    /// waits: a full queue would park the actor thread and stall its sockets. The queue is
    /// unbounded like Node's non-blocking callback queue, and the device drains it in batches.
    fn push(&self, event: serde_json::Value) {
        let mut state = lock(&self.inner.state);
        if state.closed {
            return;
        }
        state.events.push_back(event);
        self.inner.changed.notify_one();
    }

    pub(crate) fn next(&self) -> Vec<serde_json::Value> {
        let mut state = lock(&self.inner.state);
        while state.events.is_empty() && !state.closed {
            state = self
                .inner
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.events.drain(..).collect()
    }

    pub(crate) fn auth_write(
        &self,
        id: u64,
        token: Option<String>,
        error: Option<String>,
    ) -> BridgeResult<()> {
        let sender = lock(&self.inner.state)
            .auth
            .remove(&id)
            .ok_or_else(|| BridgeError::Protocol(format!("unknown mobile auth request {id}")))?;
        let value = match error {
            Some(error) => Err(anyhow::anyhow!(error)),
            None => Ok(token.map_or(AuthenticationToken::None, AuthenticationToken::User)),
        };
        sender
            .send(value)
            .map_err(|_| BridgeError::Closed("mobile auth request was cancelled".to_owned()))
    }

    fn cancel(&self) {
        let mut state = lock(&self.inner.state);
        state.closed = true;
        state.auth.clear();
        state.events.clear();
        self.inner.changed.notify_all();
    }
}

#[derive(Clone)]
pub(crate) struct RemoteHost {
    client: RemoteClient,
    events: RemoteEvents,
}

impl RemoteHost {
    pub(crate) fn start(options: StartOptions, jobs: mpsc::Sender<Job>) -> BridgeResult<Self> {
        let deployment_url = DeploymentUrl::parse(&options.url).map_err(remote_error)?;
        let mut config = RemoteConfig::new(deployment_url);
        if let Some(header) = options.convex_client_header {
            config.convex_client_header = ConvexClientHeader::new(header).map_err(remote_error)?;
        }
        let events = RemoteEvents::new();
        config.auth = events.auth();
        config.runtime = remote::RuntimeWireIdentity {
            schema_hash: options.schema_hash,
            module_graph_hash: options.module_graph_hash,
            contract_id: options.contract_id,
        };
        config.timing = RemoteTiming {
            receive_timeout: options.receive_timeout_ms.map_or_else(
                || RemoteTiming::default().receive_timeout,
                Duration::from_millis,
            ),
            operation_timeout: options.operation_timeout_ms.map_or_else(
                || RemoteTiming::default().operation_timeout,
                Duration::from_millis,
            ),
        };
        let observer = events.clone();
        let exit = events.clone();
        let client = RemoteClient::open(
            config,
            MobileRemoteStore {
                jobs,
                job_count: Arc::new(AtomicUsize::new(0)),
            },
            move |tick| observer.notify(&tick),
            move |error| exit.actor_exit(error),
        )
        .map_err(remote_error)?;
        Ok(Self { client, events })
    }

    pub(crate) fn events(&self) -> &RemoteEvents {
        &self.events
    }

    pub(crate) fn pull(&self) -> BridgeResult<serde_json::Value> {
        self.client
            .block_on(self.client.pull())
            .map(|tick| serde_json::json!(tick))
            .map_err(remote_error)
    }

    pub(crate) fn identity(&self) -> BridgeResult<String> {
        self.client
            .block_on(self.client.identity())
            .map_err(remote_error)
    }

    pub(crate) fn scope_write(&self, json: &str) -> BridgeResult<()> {
        let scope = RemoteScope::decode(json).map_err(remote_error)?;
        self.client
            .block_on(self.client.scope_write(scope))
            .map_err(remote_error)
    }

    pub(crate) fn close(self) -> BridgeResult<()> {
        self.events.cancel();
        self.client
            .block_on(self.client.close())
            .map_err(remote_error)
    }
}

fn remote_error(error: remote::RemoteError) -> BridgeError {
    BridgeError::RegisteredRemote(error)
}

struct MobileRemoteStore {
    jobs: mpsc::Sender<Job>,
    job_count: Arc<AtomicUsize>,
}

impl RemoteStore for MobileRemoteStore {
    fn jobs(&self) -> StoreJobs {
        StoreJobs {
            count: self.job_count.load(Ordering::Relaxed),
            ..StoreJobs::default()
        }
    }

    fn run(&self, job: StoreJob) -> Result<(), StorageError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.post(Box::new(move |store| {
            (job.run)(store);
            tx.send(()).ok();
        }))?;
        rx.recv().map_err(|_| storage_thread_terminated())
    }

    fn queue(&self, job: StoreJob) -> remote::RemoteStoreFuture<()> {
        let (tx, rx) = oneshot::channel();
        if let Err(error) = self.post(Box::new(move |store| {
            (job.run)(store);
            tx.send(()).ok();
        })) {
            return Box::pin(std::future::ready(Err(error)));
        }
        Box::pin(async move { rx.await.map_err(|_| storage_thread_terminated()) })
    }
}

impl MobileRemoteStore {
    fn post(&self, job: Job) -> Result<(), StorageError> {
        self.jobs
            .send(job)
            .map_err(|_| storage_thread_terminated())?;
        self.job_count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

fn storage_thread_terminated() -> StorageError {
    StorageError::Unsatisfiable("storage thread terminated".to_owned())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::{atomic::AtomicUsize, mpsc, Arc, Barrier};

    use convex::AuthenticationToken;
    use remote::{RemoteAuth, RemoteError, RemoteStore, StoreJob};
    use storage::StorageError;

    use super::{remote_error, MobileRemoteStore, RemoteEvents};
    use crate::host::Job;

    #[test]
    fn remote_storage_commit_indeterminate_keeps_registered_code() {
        let error = RemoteError::Storage(StorageError::CommitIndeterminate(Box::new(
            StorageError::Unsatisfiable("commit result unavailable".to_owned()),
        )));
        assert!(remote_error(error)
            .marker()
            .starts_with("[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] "));
    }

    #[test]
    fn local_storage_commit_indeterminate_keeps_registered_code() {
        let error = StorageError::CommitIndeterminate(Box::new(StorageError::Unsatisfiable(
            "commit result unavailable".to_owned(),
        )));
        assert!(crate::BridgeError::from(error)
            .marker()
            .starts_with("[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] "));
    }

    #[test]
    fn remote_protocol_error_uses_registered_replication_code() {
        assert!(remote_error(RemoteError::Protocol("bad page".to_owned()))
            .marker()
            .starts_with("[convex-embedded:EMBEDDED_REPLICATION] "));
    }

    #[test]
    fn remote_store_forwards_replay_id_rotation_to_storage() {
        let path = storage::testkit::Scratch::path("mobile_remote_replay_rotation.db");
        let thread_path = path.clone();
        let (jobs, work) = mpsc::channel::<Job>();
        let thread = std::thread::spawn(move || {
            let store = storage::EmbeddedStore::open(thread_path.to_str().unwrap(), "", "")
                .expect("test store should open");
            while let Ok(job) = work.recv() {
                job(&store);
            }
        });
        let remote = MobileRemoteStore {
            jobs,
            job_count: Arc::new(AtomicUsize::new(0)),
        };
        remote
            .run(StoreJob {
                write: true,
                run: Box::new(|store| {
                    store
                        .setup(&storage::testkit::schema())
                        .and_then(|()| {
                            storage::testkit::envelope_write(
                                store,
                                "edit",
                                7,
                                r#"{"mutationId":"edit","replayId":"attempt-1"}"#,
                                1,
                            )
                        })
                        .is_ok()
                }),
            })
            .expect("test replay envelope should be queued");

        let remote: Box<dyn RemoteStore + Send> = Box::new(remote);
        remote
            .write(|store| {
                Ok(store
                    .remote()
                    .replay()
                    .write("edit", 7, "attempt-1", "attempt-2", 2)?)
            })
            .expect("mobile remote store should forward replay rotation");

        let envelope = remote
            .read(|store| Ok(store.remote().envelope().list(1)?))
            .expect("rotated replay envelope should be readable");
        assert_eq!(envelope.len(), 1);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&envelope[0]).unwrap()["replayId"],
            "attempt-2"
        );

        drop(remote);
        thread.join().expect("storage thread should stop");
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn remote_store_reads_a_merge_manifest_from_storage() {
        let path = storage::testkit::Scratch::path("mobile_remote_merge_manifest.db");
        let thread_path = path.clone();
        let (jobs, work) = mpsc::channel::<Job>();
        let thread = std::thread::spawn(move || {
            let store = storage::EmbeddedStore::open(thread_path.to_str().unwrap(), "", "")
                .expect("test store should open");
            while let Ok(job) = work.recv() {
                job(&store);
            }
        });
        let remote = MobileRemoteStore {
            jobs,
            job_count: Arc::new(AtomicUsize::new(0)),
        };
        remote
            .run(StoreJob {
                write: true,
                run: Box::new(|store| {
                    store
                        .setup(&storage::testkit::schema())
                        .expect("test schema should install");
                    storage::testkit::intent_apply(
                        store,
                        &storage::MergeRepositoryIntent {
                            effect_id: "seed".to_owned(),
                            actor_id: storage::SEED_ACTOR_ID.to_owned(),
                            table: "issues".to_owned(),
                            row_id: "row-1".to_owned(),
                            field: "body".to_owned(),
                            kind: storage::MergeFieldKind::Text,
                            intent: storage::MergeRepositoryIntentKind::Initializer {
                                value: serde_json::json!("hello"),
                            },
                            created_time: 1,
                        },
                    )
                    .is_ok()
                }),
            })
            .expect("test field repository should initialize");

        let remote: Box<dyn RemoteStore + Send> = Box::new(remote);
        let manifest = remote
            .read(|store| {
                Ok(store
                    .merge()
                    .manifest()
                    .read(&storage::FieldAt::new("issues", "row-1", "body"))?)
            })
            .expect("mobile remote store should read merge manifests")
            .expect("the seeded field has a manifest");

        assert_eq!(manifest.kind, storage::MergeFieldKind::Text);

        drop(remote);
        thread.join().expect("storage thread should stop");
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn close_unblocks_an_idle_event_waiter() {
        let events = RemoteEvents::new();
        let waiter = events.clone();
        let ready = Arc::new(Barrier::new(2));
        let waiter_ready = Arc::clone(&ready);
        let thread = std::thread::spawn(move || {
            waiter_ready.wait();
            waiter.next()
        });

        ready.wait();
        events.cancel();

        assert!(thread
            .join()
            .expect("event waiter should not panic")
            .is_empty());
    }

    #[test]
    fn auth_requests_round_trip_through_the_event_queue() {
        let events = RemoteEvents::new();
        let RemoteAuth::Fetcher(fetcher) = events.auth() else {
            panic!("mobile auth must use the event fetcher");
        };
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime should build")
            .block_on(async {
                let task = tokio::spawn((fetcher.as_ref())(true));
                tokio::task::yield_now().await;
                let queued = events.next();
                assert_eq!(queued.len(), 1);
                assert_eq!(queued[0]["kind"], "auth");
                assert_eq!(queued[0]["forceRefreshToken"], true);
                let id = queued[0]["id"].as_u64().expect("auth id should be u64");

                events
                    .auth_write(id, Some("token".to_owned()), None)
                    .expect("auth response should resolve");

                let token = task
                    .await
                    .expect("auth task should not panic")
                    .expect("auth should resolve");
                assert!(matches!(token, AuthenticationToken::User(value) if value == "token"));
            });
    }

    #[test]
    fn auth_started_after_close_is_rejected_without_an_orphaned_waiter() {
        let events = RemoteEvents::new();
        let RemoteAuth::Fetcher(fetcher) = events.auth() else {
            panic!("mobile auth must use the event fetcher");
        };
        events.cancel();

        let error = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime should build")
            .block_on((fetcher.as_ref())(false))
            .expect_err("auth after close must fail");

        assert!(error.to_string().contains("closed"));
        assert!(events.next().is_empty());
    }

    #[test]
    fn an_undrained_event_queue_never_blocks_the_actor() {
        let events = super::RemoteEvents::new();
        let producer = events.clone();
        let (done, finished) = mpsc::channel();
        std::thread::spawn(move || {
            for sent in 0..1_000 {
                producer.notify(&remote::RemoteTick {
                    sent,
                    ..remote::RemoteTick::default()
                });
            }
            done.send(()).ok();
        });

        finished
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("pushing events nobody drains must not block the actor");
        assert_eq!(events.next().len(), 1_000);
    }

    #[test]
    fn a_clean_actor_exit_reports_no_permanently_blocked_pull() {
        let events = super::RemoteEvents::new();

        events.actor_exit(None);
        events.notify(&remote::RemoteTick {
            sent: 1,
            ..remote::RemoteTick::default()
        });

        let drained = events.next();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0]["tick"]["sent"], 1);
    }

    #[test]
    fn a_failed_actor_exit_still_reports_its_error() {
        let events = super::RemoteEvents::new();

        events.actor_exit(Some("remote transport died".to_owned()));

        let drained = events.next();
        assert_eq!(drained[0]["tick"]["pullDiagnostics"], 1);
        assert_eq!(drained[0]["tick"]["pullError"], "remote transport died");
    }
}
