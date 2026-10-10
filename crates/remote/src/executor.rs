//! Where a host's futures run: the calling thread, parked between polls, or one executor thread
//! fed every future a host hands it, polled together so one waiting on the actor never holds back
//! another. The host's own event loop drives the I/O they wait on, so this is all the runtime there
//! is.

use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;

use futures_util::future::{select, BoxFuture, Either};
use futures_util::stream::{FuturesUnordered, StreamExt};

use crate::channel::{unbounded, Sender};

/// Wakes a parked thread.
struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

/// Runs `future` to completion on this thread, parking it between polls.
pub fn block_on<T>(future: impl Future<Output = T>) -> T {
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        std::thread::park();
    }
}

/// The executor thread's feed, open while any lease holds it or a future was handed over with
/// none held.
struct Feed {
    sender: Option<Sender<BoxFuture<'static, ()>>>,
    leases: usize,
}

static FEED: Mutex<Feed> = Mutex::new(Feed {
    sender: None,
    leases: 0,
});

fn feed() -> MutexGuard<'static, Feed> {
    FEED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A host's claim on the executor thread for as long as it may hand it futures (an open store):
/// the thread ends once the last lease drops and every future it holds has finished, and the next
/// future starts it again.
pub struct Lease(());

impl Lease {
    #[must_use]
    pub fn new() -> Self {
        feed().leases += 1;
        Self(())
    }
}

impl Default for Lease {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut feed = feed();
        feed.leases -= 1;
        if feed.leases == 0 {
            feed.sender = None;
        }
    }
}

/// Runs `future` on the executor thread, started with the first one after it last ended.
pub fn spawn(future: BoxFuture<'static, ()>) {
    let mut feed = feed();
    let sender = feed.sender.get_or_insert_with(start);
    sender.try_send(future).ok();
    if feed.leases == 0 {
        feed.sender = None;
    }
}

/// The executor thread, polling every future it is fed until its feed closes and they all finish.
fn start() -> Sender<BoxFuture<'static, ()>> {
    let (sender, mut receiver) = unbounded::<BoxFuture<'static, ()>>();
    let thread = std::thread::Builder::new().name("convex-embedded-executor".to_owned());
    // A wasm thread's stack is linear memory held for its whole life; a native one is reserved
    // address space, so only the browser module sizes it.
    #[cfg(target_arch = "wasm32")]
    let thread = thread.stack_size(crate::stack::STACK_BYTES);
    thread
        .spawn(move || {
            block_on(async move {
                let mut running = FuturesUnordered::new();
                let mut open = true;
                while open || !running.is_empty() {
                    if !open {
                        running.next().await;
                        continue;
                    }
                    let next = pin!(receiver.recv());
                    let incoming = if running.is_empty() {
                        Some(next.await)
                    } else {
                        match select(next, running.next()).await {
                            Either::Left((incoming, _)) => Some(incoming),
                            Either::Right(_) => None,
                        }
                    };
                    match incoming {
                        Some(Some(future)) => running.push(future),
                        Some(None) => open = false,
                        None => {}
                    }
                }
            });
        })
        .ok();
    sender
}
