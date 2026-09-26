//! What the driver tests run on: the product's own executor, threads for spawned work, and timers
//! a thread sleeps out. No runtime, so a test drives the actor the way its hosts do.

use std::future::{poll_fn, Future};
use std::sync::{Mutex, PoisonError};
use std::task::{Poll, Waker};
use std::time::Duration;

use futures_channel::oneshot;
use futures_util::future::{select, Either};

pub(crate) use remote::executor::block_on;

/// Runs `future` on a thread of its own; the handle resolves to its output, or `Canceled` if it
/// panicked.
pub(crate) fn spawn<T: Send + 'static>(
    future: impl Future<Output = T> + Send + 'static,
) -> oneshot::Receiver<T> {
    let (done, output) = oneshot::channel();
    std::thread::spawn(move || {
        done.send(block_on(future)).ok();
    });
    output
}

/// Runs `work` on a thread of its own.
pub(crate) fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> oneshot::Receiver<T> {
    let (done, output) = oneshot::channel();
    std::thread::spawn(move || {
        done.send(work()).ok();
    });
    output
}

pub(crate) async fn sleep(duration: Duration) {
    blocking(move || std::thread::sleep(duration)).await.ok();
}

/// The time a [`timeout`] waited out.
#[derive(Debug)]
pub(crate) struct Elapsed;

pub(crate) async fn timeout<T>(
    duration: Duration,
    future: impl Future<Output = T>,
) -> Result<T, Elapsed> {
    match select(std::pin::pin!(future), std::pin::pin!(sleep(duration))).await {
        Either::Left((output, _)) => Ok(output),
        Either::Right(_) => Err(Elapsed),
    }
}

/// Lets every other ready future run before this one continues.
pub(crate) async fn yield_now() {
    let mut yielded = false;
    poll_fn(|cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// One stored permit: `notify_one` releases the next `notified`, or the one waiting.
#[derive(Default)]
pub(crate) struct Notify {
    state: Mutex<(bool, Vec<Waker>)>,
}

impl Notify {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn notify_one(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.0 = true;
        let waiting = std::mem::take(&mut state.1);
        drop(state);
        for waker in waiting {
            waker.wake();
        }
    }

    pub(crate) async fn notified(&self) {
        poll_fn(|cx| {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if std::mem::take(&mut state.0) {
                return Poll::Ready(());
            }
            state.1.push(cx.waker().clone());
            Poll::Pending
        })
        .await;
    }
}
