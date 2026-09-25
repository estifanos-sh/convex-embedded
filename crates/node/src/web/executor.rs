//! Where the browser module's futures run: one executor thread, fed every remote call the worker
//! makes, polling them together so one waiting on the actor never holds back another.

use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;

use futures_util::future::{select, BoxFuture, Either};
use futures_util::stream::{FuturesUnordered, StreamExt};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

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
pub(crate) fn block_on<T>(future: impl Future<Output = T>) -> T {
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

static EXECUTOR: OnceLock<UnboundedSender<BoxFuture<'static, ()>>> = OnceLock::new();

/// Runs `future` on the executor thread, started with the first one.
pub(crate) fn spawn(future: BoxFuture<'static, ()>) {
    let sender = EXECUTOR.get_or_init(|| {
        let (sender, mut receiver) = unbounded_channel::<BoxFuture<'static, ()>>();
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
    sender.send(future).ok();
}
