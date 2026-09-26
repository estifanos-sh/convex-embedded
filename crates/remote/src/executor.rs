//! Where a host's futures run: the calling thread, parked between polls, or one executor thread
//! fed every future a host hands it, polled together so one waiting on the actor never holds back
//! another. The host's own event loop drives the I/O they wait on, so this is all the runtime there
//! is.

use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, OnceLock};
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

static EXECUTOR: OnceLock<Sender<BoxFuture<'static, ()>>> = OnceLock::new();

/// Runs `future` on the executor thread, started with the first one.
pub fn spawn(future: BoxFuture<'static, ()>) {
    let sender = EXECUTOR.get_or_init(|| {
        let (sender, mut receiver) = unbounded::<BoxFuture<'static, ()>>();
        std::thread::Builder::new()
            .name("convex-embedded-executor".to_owned())
            .spawn(move || {
                block_on(async move {
                    let mut running = FuturesUnordered::new();
                    loop {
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
                            Some(None) => return,
                            None => {}
                        }
                    }
                });
            })
            .ok();
        sender
    });
    sender.try_send(future).ok();
}
