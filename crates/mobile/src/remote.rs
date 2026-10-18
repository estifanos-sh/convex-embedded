use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
};

use binding::{Failure, HostRequest, RemoteOptions, Resident, Tick};
use futures_channel::oneshot;
use remote::executor::block_on;
use remote::AuthenticationToken;
use remote::{RemoteAuth, RemoteConfig, RemoteError, RemoteScope, RemoteTick};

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

    /// The tick that reports a failing driver exit, the one `Resident::open` hands its exit: a
    /// background driver failure has no other route to the device, since command errors travel
    /// back on their own response channel, so an actor that dies between commands is silent
    /// otherwise.
    fn actor_exit(error: String) -> RemoteTick {
        let mut tick = RemoteTick::default();
        tick.diagnostic(error);
        tick
    }

    /// Queue a call for the device. The actor calls this from inside its runtime, so it never
    /// waits. The queue holds only calls whose answers someone awaits, the outbox's among them one
    /// at a time, so it is bounded by what the actor has in flight.
    fn push(&self, call: Vec<u8>, answer: oneshot::Sender<Vec<u8>>) -> bool {
        let mut state = lock(&self.inner.state);
        if state.closed {
            return false;
        }
        let id = self.inner.next_call.fetch_add(1, Ordering::Relaxed);
        state.pending.insert(id, answer);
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
        let queued = self.push(request, tx);
        async move {
            if !queued {
                return Err(Failure("mobile remote is closed".to_owned()));
            }
            rx.await
                .map_err(|_| Failure("the host call was cancelled".to_owned()))
        }
    }
}

#[derive(Clone)]
pub(crate) struct RemoteHost {
    resident: Resident,
    events: RemoteEvents,
}

impl RemoteHost {
    pub(crate) fn start(options: RemoteOptions, jobs: storage::Jobs) -> Result<Self, Failure> {
        let mut config = RemoteConfig::try_from(options)?;
        let events = RemoteEvents::new();
        config.auth = events.auth();
        let resident = Resident::open(
            config,
            binding::LaneStore::from(jobs),
            events.clone(),
            |error| Some(RemoteEvents::actor_exit(error.to_string())),
        )?;
        Ok(Self { resident, events })
    }

    pub(crate) fn events(&self) -> &RemoteEvents {
        &self.events
    }

    pub(crate) fn pull(&self) -> Result<Tick, Failure> {
        Ok(block_on(self.resident.pull())?.into())
    }

    pub(crate) fn identity(&self) -> Result<binding::RemoteIdentity, Failure> {
        Ok(block_on(self.resident.identity())?.into())
    }

    pub(crate) fn scope_write(&self, scope: binding::Scope) -> Result<(), Failure> {
        let scope = RemoteScope::from(scope);
        Ok(block_on(self.resident.scope_write(scope))?)
    }

    /// Hands the actor one frame and waits until it has taken it, answering whether it still
    /// reads. The module's own socket thread calls this and reads its next frame only after, so
    /// a slow actor leaves frames in the TCP connection; a thread that runs store jobs must never
    /// call it, since the actor may be waiting on one.
    #[must_use]
    pub(crate) fn frame(&self, message: String) -> bool {
        self.resident.frame_blocking(message)
    }

    pub(crate) fn closed(&self, reason: String) {
        self.resident.closed(reason);
    }

    pub(crate) fn wake(&self) {
        self.resident.wake();
    }

    pub(crate) fn online(&self) {
        self.resident.online();
    }

    pub(crate) fn close(self) -> Result<(), Failure> {
        let closed = block_on(self.resident.close());
        self.events.cancel();
        Ok(closed?)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
