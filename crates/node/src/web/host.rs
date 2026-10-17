//! The host queue: everything the browser module asks of the worker that owns it, in order. A
//! thread pushes a message and rings the host (`binding_notify`, a worker import that posts to
//! the owner, or schedules a drain there); the owner drains the queue with `host_next` and
//! answers a host call with `host_reply`. A message is its kind, a token, and its bytes: a host
//! call awaiting a reply, a store job to run with `job_run`, the settled reply of a call the
//! worker made, or the maintenance step a commit's wake handed out, its budget the token.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use binding::{Failure, Message, Writer};
use futures_channel::oneshot;
use storage::EmbeddedStore;

use crate::web::memory;

const CALL: u8 = 0;
const JOB: u8 = 2;
const SETTLED: u8 = 3;
const DUE: u8 = 4;

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// Tells the worker that owns the module the queue has a message.
    fn binding_notify();
}

/// What the owner has yet to take, and what it owes an answer to.
#[derive(Default)]
struct State {
    messages: VecDeque<(Vec<u8>, Message)>,
    replies: HashMap<u32, oneshot::Sender<Vec<u8>>>,
    jobs: HashMap<u32, Box<dyn FnOnce() + Send>>,
}

pub(crate) struct Queue {
    state: Mutex<State>,
    tokens: AtomicU32,
}

impl Queue {
    fn global() -> &'static Self {
        static QUEUE: OnceLock<Queue> = OnceLock::new();
        QUEUE.get_or_init(|| Self {
            state: Mutex::new(State::default()),
            tokens: AtomicU32::new(1),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A token no pending call, job or reply holds.
    pub(crate) fn token() -> u32 {
        Self::global().tokens.fetch_add(1, Ordering::Relaxed)
    }

    fn push(kind: u8, token: u32, message: Message, state: impl FnOnce(&mut State)) {
        let mut head = Writer::with_capacity(1 + 5 + 10);
        head.byte(kind);
        head.u32(token);
        head.count(message.len());
        {
            let mut locked = Self::global().lock();
            state(&mut locked);
            locked.messages.push_back((head.finish(), message));
        }
        // SAFETY: the import takes nothing and only posts a message or schedules a drain.
        unsafe { binding_notify() };
    }

    /// A store job for the owner to run, since only it can reach the store's files.
    pub(crate) fn job(job: Box<dyn FnOnce() + Send>) {
        let token = Self::token();
        Self::push(JOB, token, Message::default(), |state| {
            state.jobs.insert(token, job);
        });
    }

    /// Hands the owner the step `store`'s commits owe, if any, its budget in frames under the
    /// token: the owner queues it behind the work that committed, whatever that work was.
    pub(crate) fn owed(store: &EmbeddedStore) {
        let frames = store.maintenance().due();
        if frames > 0 {
            Self::push(
                DUE,
                u32::try_from(frames).unwrap_or(u32::MAX),
                Message::default(),
                |_| {},
            );
        }
    }

    /// The reply to the worker's call `token`, once it settled off the owner.
    pub(crate) fn settled(token: u32, reply: Message) {
        Self::push(SETTLED, token, reply, |_| {});
    }
}

/// The owner's port to its host: the calls the actor makes, carried by the queue.
#[derive(Clone, Copy)]
pub(crate) struct Port;

impl binding::HostPort for Port {
    fn call(&self, request: Vec<u8>) -> impl Future<Output = Result<Vec<u8>, Failure>> + Send {
        let (sender, receiver) = oneshot::channel();
        let token = Queue::token();
        Queue::push(CALL, token, request.into(), |state| {
            state.replies.insert(token, sender);
        });
        async move {
            receiver
                .await
                .map_err(|_| Failure("the host dropped a call".to_owned()))
        }
    }
}

/// The next message for the owner, or null when the queue is empty.
#[unsafe(no_mangle)]
pub extern "C" fn host_next() -> *mut u8 {
    let next = Queue::global().lock().messages.pop_front();
    match next {
        Some((head, message)) => memory::hand(&head, message),
        None => std::ptr::null_mut(),
    }
}

/// The host's reply to its call `token`.
///
/// # Safety
///
/// `reply` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn host_reply(token: u32, reply: *mut u8, len: usize) {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let reply = unsafe { memory::request(reply, len) };
    let sender = Queue::global().lock().replies.remove(&token);
    if let Some(sender) = sender {
        sender.send(reply.into_vec()).ok();
    }
}

/// Runs the store job `token` on the owner.
#[unsafe(no_mangle)]
pub extern "C" fn job_run(token: u32) {
    let job = Queue::global().lock().jobs.remove(&token);
    if let Some(job) = job {
        job();
    }
}
