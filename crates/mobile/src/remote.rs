use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    sync::{
        atomic::{AtomicU32, AtomicUsize, Ordering},
        mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
};

use binding::{Failure, HostRequest, RemoteOptions, Resident, Tick};
use futures_channel::oneshot;
use remote::executor::block_on;
use remote::AuthenticationToken;
use remote::{
    RemoteAuth, RemoteConfig, RemoteError, RemoteScope, RemoteStore, RemoteTick, StoreJob,
    StoreJobs,
};
use storage::StorageError;

use crate::host::Job;

/// The host's calls the actor makes, queued for the device to poll: the bridge cannot call its
/// host, so each waits here until `next` hands it over and, for one awaiting an answer, until
/// `answer` settles it.
#[derive(Clone)]
pub(crate) struct RemoteEvents {
    inner: Arc<EventInner>,
}

struct EventInner {
    next_call: AtomicU32,
    changed: Condvar,
    state: Mutex<EventState>,
}

struct EventState {
    pending: HashMap<u32, oneshot::Sender<Vec<u8>>>,
    closed: bool,
    calls: VecDeque<HostRequest>,
}

impl RemoteEvents {
    fn new() -> Self {
        Self {
            inner: Arc::new(EventInner {
                next_call: AtomicU32::new(1),
                changed: Condvar::new(),
                state: Mutex::new(EventState {
                    pending: HashMap::new(),
                    closed: false,
                    calls: VecDeque::new(),
                }),
            }),
        }
    }

    fn host(&self) -> binding::Host<Self> {
        binding::Host { port: self.clone() }
    }

    fn auth(&self) -> RemoteAuth {
        let events = self.clone();
        RemoteAuth::Fetcher(Arc::new(Box::new(move |force_refresh| {
            let host = events.host();
            Box::pin(async move {
                let token = host
                    .auth(force_refresh)
                    .await
                    .map_err(|Failure(message)| RemoteError::Auth(message))?;
                Ok(token.map_or(AuthenticationToken::None, AuthenticationToken::User))
            })
        })))
    }

    fn notify(&self, tick: RemoteTick) {
        self.host().notify(&Tick::from(tick));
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
        self.notify(RemoteTick {
            pull_diagnostics: 1,
            pull_error: Some(error),
            ..RemoteTick::default()
        });
    }

    /// Queue a call for the device. The actor calls this from inside its runtime, so it never
    /// waits: a full queue would park the actor thread and stall its sockets. The queue is
    /// unbounded like Node's non-blocking callback queue, and the device drains it in batches.
    fn push(&self, call: Vec<u8>, answer: Option<oneshot::Sender<Vec<u8>>>) -> bool {
        let mut state = lock(&self.inner.state);
        if state.closed {
            return false;
        }
        let id = answer.map(|answer| {
            let id = self.inner.next_call.fetch_add(1, Ordering::Relaxed);
            state.pending.insert(id, answer);
            id
        });
        state.calls.push_back(HostRequest { id, call });
        self.inner.changed.notify_one();
        true
    }

    pub(crate) fn next(&self) -> Vec<HostRequest> {
        let mut state = lock(&self.inner.state);
        while state.calls.is_empty() && !state.closed {
            state = self
                .inner
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.calls.drain(..).collect()
    }

    pub(crate) fn answer(&self, id: u32, reply: Vec<u8>) -> Result<(), Failure> {
        let sender = lock(&self.inner.state)
            .pending
            .remove(&id)
            .ok_or_else(|| Failure(format!("no host call {id} awaits an answer")))?;
        // A caller that stopped waiting (a dropped future) has no use for the reply; the host
        // answered as asked, so that is not a failure of the bridge.
        sender.send(reply).ok();
        Ok(())
    }

    fn cancel(&self) {
        let mut state = lock(&self.inner.state);
        state.closed = true;
        state.pending.clear();
        state.calls.clear();
        self.inner.changed.notify_all();
    }
}

impl binding::HostPort for RemoteEvents {
    fn call(&self, request: Vec<u8>) -> impl Future<Output = Result<Vec<u8>, Failure>> + Send {
        let (tx, rx) = oneshot::channel();
        let queued = self.push(request, Some(tx));
        async move {
            if !queued {
                return Err(Failure("mobile remote is closed".to_owned()));
            }
            rx.await
                .map_err(|_| Failure("the host call was cancelled".to_owned()))
        }
    }

    fn post(&self, request: Vec<u8>) {
        self.push(request, None);
    }
}

#[derive(Clone)]
pub(crate) struct RemoteHost {
    resident: Resident,
    events: RemoteEvents,
}

impl RemoteHost {
    pub(crate) fn start(options: RemoteOptions, jobs: mpsc::Sender<Job>) -> Result<Self, Failure> {
        let mut config = RemoteConfig::try_from(options)?;
        let events = RemoteEvents::new();
        config.auth = events.auth();
        let exit = events.clone();
        let resident = Resident::open(
            config,
            MobileRemoteStore {
                jobs,
                job_count: Arc::new(AtomicUsize::new(0)),
            },
            events.clone(),
            move |error| exit.actor_exit(Some(error.to_string())),
        )?;
        Ok(Self { resident, events })
    }

    pub(crate) fn events(&self) -> &RemoteEvents {
        &self.events
    }

    pub(crate) fn pull(&self) -> Result<Tick, Failure> {
        Ok(block_on(self.resident.pull())?.into())
    }

    pub(crate) fn identity(&self) -> Result<String, Failure> {
        Ok(block_on(self.resident.identity())?)
    }

    pub(crate) fn scope_write(&self, json: &str) -> Result<(), Failure> {
        let scope = RemoteScope::decode(json)?;
        Ok(block_on(self.resident.scope_write(scope))?)
    }

    #[must_use]
    pub(crate) fn frame(&self, message: String) -> bool {
        self.resident.frame(message)
    }

    pub(crate) fn closed(&self, reason: String) {
        self.resident.closed(reason);
    }

    pub(crate) fn wake(&self) {
        self.resident.wake();
    }

    pub(crate) fn close(self) -> Result<(), Failure> {
        let closed = block_on(self.resident.close());
        self.events.cancel();
        Ok(closed?)
    }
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

    use binding::{Failure, HostCall, Reader, Reply};
    use remote::AuthenticationToken;
    use remote::{RemoteAuth, RemoteError, RemoteStore, StoreJob};
    use storage::StorageError;

    use remote::executor::block_on;

    use super::{MobileRemoteStore, RemoteEvents};
    use crate::host::Job;

    /// The host call a queued request encodes.
    fn call(bytes: &[u8]) -> HostCall {
        let mut input = Reader::new(bytes);
        let op = input.u64().expect("a host call names its operation");
        HostCall::read(op, &mut input)
            .expect("a host call decodes")
            .expect("a declared host operation")
    }

    fn tick(bytes: &[u8]) -> binding::Tick {
        match call(bytes) {
            HostCall::Notify { tick } => tick,
            other => panic!("expected a posted tick, got {other:?}"),
        }
    }

    #[test]
    fn remote_storage_commit_indeterminate_keeps_registered_code() {
        let error = RemoteError::Storage(StorageError::CommitIndeterminate(Box::new(
            StorageError::Unsatisfiable("commit result unavailable".to_owned()),
        )));
        assert!(Failure::from(error)
            .0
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
        assert!(Failure::from(RemoteError::Protocol("bad page".to_owned()))
            .0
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

        assert_eq!(thread.join().expect("event waiter should not panic"), []);
    }

    #[test]
    fn auth_requests_round_trip_through_the_call_queue() {
        let events = RemoteEvents::new();
        let RemoteAuth::Fetcher(fetcher) = events.auth() else {
            panic!("mobile auth must use the event fetcher");
        };
        {
            {
                let fetch = Arc::clone(&fetcher);
                let task = std::thread::spawn(move || block_on((fetch.as_ref())(true)));
                let queued = events.next();
                assert_eq!(queued.len(), 1);
                assert_eq!(
                    call(&queued[0].call),
                    HostCall::Auth {
                        force_refresh_token: true
                    }
                );
                let mut reply = Reply::ok();
                reply.option(Some(&"token".to_owned()), &mut |out, token| out.str(token));

                events
                    .answer(
                        queued[0].id.expect("an auth call awaits an answer"),
                        reply.finish(),
                    )
                    .expect("auth response should resolve");

                let token = task
                    .join()
                    .expect("auth task should not panic")
                    .expect("auth should resolve");
                assert!(matches!(token, AuthenticationToken::User(value) if value == "token"));
            }
        }
    }

    #[test]
    fn auth_started_after_close_is_rejected_without_an_orphaned_waiter() {
        let events = RemoteEvents::new();
        let RemoteAuth::Fetcher(fetcher) = events.auth() else {
            panic!("mobile auth must use the event fetcher");
        };
        events.cancel();

        let error = block_on((fetcher.as_ref())(false)).expect_err("auth after close must fail");

        assert!(error.to_string().contains("closed"));
        assert_eq!(events.next(), []);
    }

    #[test]
    fn an_undrained_event_queue_never_blocks_the_actor() {
        let events = super::RemoteEvents::new();
        let producer = events.clone();
        let (done, finished) = mpsc::channel();
        std::thread::spawn(move || {
            for sent in 0..1_000 {
                producer.notify(remote::RemoteTick {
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
    fn a_posted_tick_names_no_answer_and_leaves_call_ids_dense() {
        let events = super::RemoteEvents::new();
        let RemoteAuth::Fetcher(fetcher) = events.auth() else {
            panic!("mobile auth must use the event fetcher");
        };
        events.notify(remote::RemoteTick::default());
        let fetch = Arc::clone(&fetcher);
        let task = std::thread::spawn(move || block_on((fetch.as_ref())(false)));

        let mut queued = events.next();
        while queued.len() < 2 {
            queued.extend(events.next());
        }
        assert_eq!(queued[0].id, None);
        assert_eq!(queued[1].id, Some(1));
        let id = 1;
        let mut reply = Reply::ok();
        reply.option(None::<&String>, &mut |out, token| out.str(token));
        events
            .answer(id, reply.finish())
            .expect("the call's answer settles it");
        assert!(events.answer(id, Reply::ok().finish()).is_err());
        task.join()
            .expect("auth task should not panic")
            .expect("auth should resolve");
    }

    #[test]
    fn an_answer_to_a_call_its_caller_abandoned_is_accepted() {
        use binding::HostPort as _;

        let events = super::RemoteEvents::new();
        drop(events.call(Vec::new()));
        let queued = events.next();
        let id = queued[0].id.expect("a call awaits an answer");

        events
            .answer(id, Reply::ok().finish())
            .expect("an abandoned call's answer is not a bridge failure");
        assert!(events.answer(id, Reply::ok().finish()).is_err());
    }

    #[test]
    fn a_clean_actor_exit_reports_no_permanently_blocked_pull() {
        let events = super::RemoteEvents::new();

        events.actor_exit(None);
        events.notify(remote::RemoteTick {
            sent: 1,
            ..remote::RemoteTick::default()
        });

        let drained = events.next();
        assert_eq!(drained.len(), 1);
        assert_eq!(tick(&drained[0].call).sent, 1);
    }

    #[test]
    fn a_failed_actor_exit_still_reports_its_error() {
        let events = super::RemoteEvents::new();

        events.actor_exit(Some("remote transport died".to_owned()));

        let drained = events.next();
        let exit = tick(&drained[0].call);
        assert_eq!(exit.pull_diagnostics, 1);
        assert_eq!(exit.pull_error.as_deref(), Some("remote transport died"));
    }
}
