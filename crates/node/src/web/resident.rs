//! The browser's replication client: the driver's performer on a thread of the module's own,
//! answering the call table's remote operations by the pending tokens the host queue settles.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use binding::{Delivery, Failure, Message, RemoteOptions, Reply, Settle, Tick};
use remote::{RemoteConfig, RemoteExit, RemoteScope};
use storage::EmbeddedStore;

use crate::web::host::{Port, Queue};

/// The lane of a store the owner worker alone can reach: each job is queued for it.
fn lane(store: Arc<EmbeddedStore>) -> binding::LaneStore {
    binding::LaneStore::new(move |job| {
        let store = Arc::clone(&store);
        Queue::job(Box::new(move || {
            job(&store);
            Queue::owed(&store);
        }));
        Ok(())
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tokens of the calls the driver has yet to answer, and the panic that trapped its thread,
/// if one did. A wasm panic aborts the thread where it is raised, so the driver's own answers
/// never come: the panic hook settles every waiting token with the panic in their place.
#[derive(Default)]
struct Calls {
    waiting: BTreeSet<u32>,
    trapped: Option<RemoteExit>,
}

/// The resident driver: its performer's end, and the calls a trap settles.
#[derive(Clone)]
pub(crate) struct Resident {
    remote: binding::Resident,
    calls: Arc<Mutex<Calls>>,
}

impl Resident {
    fn open(store: &Arc<EmbeddedStore>, options: RemoteOptions) -> Result<Self, Failure> {
        let config = RemoteConfig::try_from(options)?;
        let delivery = Delivery::Push(Box::new(Port::push));
        let (remote, performer) =
            binding::Resident::open(config, lane(Arc::clone(store)), delivery);
        let calls = Arc::new(Mutex::new(Calls::default()));
        let trapped = Arc::clone(&calls);
        std::thread::Builder::new()
            .name("convex-embedded-remote".to_owned())
            .stack_size(remote::stack::STACK_BYTES)
            .spawn(move || {
                Self::watch(&trapped);
                performer.serve();
            })
            .map_err(|error| Failure(error.to_string()))?;
        Ok(Self { remote, calls })
    }

    /// Publishes a panic on the calling thread as the driver's end: the hook runs before the trap,
    /// so it is the one place that can answer the trapped driver's callers. The hook is
    /// process-wide, so it chains to the previous one and acts only on this thread, and the weak
    /// registry lets an ended driver's layer do nothing.
    fn watch(calls: &Arc<Mutex<Calls>>) {
        let thread = std::thread::current().id();
        let calls = Arc::downgrade(calls);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().id() == thread {
                if let Some(calls) = calls.upgrade() {
                    let location = info
                        .location()
                        .map(|location| format!("{}:{}", location.file(), location.line()));
                    let exit = RemoteExit::panic(info.payload(), location);
                    let waiting = {
                        let mut calls = lock(&calls);
                        calls.trapped = Some(exit.clone());
                        std::mem::take(&mut calls.waiting)
                    };
                    for token in waiting {
                        Queue::settled(token, Self::trap(&exit));
                    }
                }
            }
            previous(info);
        }));
    }

    fn trap(exit: &RemoteExit) -> Message {
        Reply::failed(Failure(format!(
            "[convex-embedded:{}] remote actor exited: {}",
            exit.code, exit.message
        )))
        .into()
    }

    /// A pending reply's token, and the settle that answers it, unless a trap already did.
    pub(crate) fn pending(&self) -> (u32, Box<dyn FnOnce(Message) + Send>) {
        let token = Queue::token();
        let trapped = {
            let mut calls = lock(&self.calls);
            calls.waiting.insert(token);
            calls.trapped.clone()
        };
        let calls = Arc::clone(&self.calls);
        let settle: Box<dyn FnOnce(Message) + Send> = Box::new(move |reply| {
            if lock(&calls).waiting.remove(&token) {
                Queue::settled(token, reply);
            }
        });
        if let Some(exit) = trapped {
            settle(Self::trap(&exit));
            return (token, Box::new(|_| {}));
        }
        (token, settle)
    }

    /// Answers once the driver ended, with the error it ended with.
    pub(crate) fn run(&self, settle: Box<dyn FnOnce(Message) + Send>) {
        self.remote.ended(Box::new(move |ended| {
            settle(
                Reply::done(ended.map_err(|exit| {
                    Failure(format!(
                        "[convex-embedded:{}] remote actor exited: {}",
                        exit.code, exit.message
                    ))
                }))
                .into(),
            );
        }));
    }

    pub(crate) fn close(&self, settle: Settle<()>) {
        self.remote.close(settle);
    }

    pub(crate) fn frame(&self, socket: u32, text: String, taken: Box<dyn FnOnce(bool) + Send>) {
        self.remote.frame(socket, text, taken);
    }

    pub(crate) fn closed(&self, socket: u32, reason: String) {
        self.remote.closed(socket, reason);
    }

    pub(crate) fn retry(&self) {
        self.remote.retry();
    }
}

/// One open store in the browser: the store and the replication client it runs.
pub(crate) struct Web {
    pub(crate) store: Arc<EmbeddedStore>,
    pub(crate) remote: Mutex<Option<Resident>>,
}

impl Web {
    pub(crate) fn resident(&self) -> Result<Resident, Failure> {
        lock(&self.remote)
            .clone()
            .ok_or_else(|| Failure("remote client is not started".to_owned()))
    }

    pub(crate) fn take(&self) -> Option<Resident> {
        lock(&self.remote).take()
    }

    fn start(&self, options: RemoteOptions) -> Result<(), Failure> {
        let mut remote = lock(&self.remote);
        if remote.is_some() {
            return Err(Failure("remote client is already started".to_owned()));
        }
        *remote = Some(Resident::open(&self.store, options)?);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn pushed() -> Failure {
        Failure("the browser module pushes its host's calls; nothing polls for them".into())
    }
}

impl binding::Remote for Web {
    fn remote_start(&self, options: RemoteOptions, settle: Settle<()>) {
        settle(self.start(options));
    }

    /// The client stays reachable while it closes: its last effects go through it.
    fn remote_close(&self, settle: Settle<()>) {
        match self.resident() {
            Ok(remote) => remote.close(settle),
            Err(_) => settle(Ok(())),
        }
    }

    fn remote_pull(&self, local_progress: bool, settle: Settle<Tick>) {
        match self.resident() {
            Ok(remote) => remote.remote.pull(local_progress, settle),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_identity(&self, settle: Settle<binding::RemoteIdentity>) {
        match self.resident() {
            Ok(remote) => remote.remote.identity(settle),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_scope_write(&self, scope: binding::Scope, settle: Settle<()>) {
        match self.resident() {
            Ok(remote) => remote.remote.scope_write(RemoteScope::from(scope), settle),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_next(&self, settle: Settle<Vec<binding::HostRequest>>) {
        settle(Err(Web::pushed()));
    }

    fn remote_answer(&self, _id: u32, _reply: Vec<u8>, settle: Settle<()>) {
        settle(Err(Web::pushed()));
    }

    fn remote_frame(&self, socket: u32, message: String, settle: Settle<bool>) {
        match self.resident() {
            Ok(remote) => remote.frame(socket, message, Box::new(move |taken| settle(Ok(taken)))),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_closed(&self, socket: u32, reason: String, settle: Settle<()>) {
        settle(self.resident().map(|remote| remote.closed(socket, reason)));
    }

    fn remote_retry(&self, settle: Settle<()>) {
        settle(self.resident().map(|remote| remote.retry()));
    }

    fn remote_network(&self, online: bool, settle: Settle<()>) {
        settle(self.resident().map(|remote| remote.remote.network(online)));
    }
}
