//! What the actor tells its host without waiting for it: what its turns did and the wake it arms.
//! Each has one slot, delivered as one host call at a time, so a host slower than the actor is
//! handed what accumulated since its last answer: one tick holding every turn's events in order,
//! their counters added and the state they carry the latest ([`RemoteTick::then`]); and a wake
//! replacing the one before it, which `Session::wake_at` only ever arms earlier.
//!
//! The tick slot is bounded by backpressure, an event and never a count: the actor takes its next
//! ingress frame only once the host has answered every tick delivered and the slot is empty
//! ([`Outbox::quiet`]), so while a delivery is pending the slot holds the events of the one frame
//! being processed and of the wakes and local commits beside it, never of the frames behind it,
//! which wait in the host's socket. The host answers a notify without waiting on a frame (each
//! host's `notify` hands the tick to its runtime and returns), so the wait always ends.

use std::future::poll_fn;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};

use remote::{executor, RemoteTick};

use crate::{Host, HostPort, Tick};

#[derive(Default)]
struct State {
    tick: Option<RemoteTick>,
    wake: Option<u32>,
    closed: bool,
    /// Whether a tick was handed to the host and its answer has not come.
    delivering: bool,
    /// The delivery waiting for something to deliver.
    waiting: Option<Waker>,
    /// The actor's reads waiting for the outbox to be quiet.
    quiet: Vec<Waker>,
}

#[derive(Default)]
pub struct Outbox {
    state: Mutex<State>,
}

impl Outbox {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn changed(mut state: MutexGuard<'_, State>) {
        let waiting = state.waiting.take();
        drop(state);
        if let Some(waiting) = waiting {
            waiting.wake();
        }
    }

    /// A turn's tick, after everything waiting.
    pub fn tick(&self, tick: RemoteTick) {
        let mut state = self.lock();
        match &mut state.tick {
            Some(waiting) => waiting.then(tick),
            None => state.tick = Some(tick),
        }
        Self::changed(state);
    }

    /// A wake the actor armed `delay_ms` from now, in place of one not yet delivered.
    pub fn arm(&self, delay_ms: u32) {
        let mut state = self.lock();
        state.wake = Some(delay_ms);
        Self::changed(state);
    }

    /// The actor has ended: what is waiting is still delivered, and nothing after it.
    pub fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        let quiet = std::mem::take(&mut state.quiet);
        Self::changed(state);
        for waker in quiet {
            waker.wake();
        }
    }

    /// Answers once no tick waits to be delivered or answered, or the actor has ended.
    pub async fn quiet(&self) {
        poll_fn(|cx| {
            let mut state = self.lock();
            if state.closed || (state.tick.is_none() && !state.delivering) {
                return Poll::Ready(());
            }
            state.quiet.push(cx.waker().clone());
            Poll::Pending
        })
        .await;
    }

    /// The host answered the tick delivered last.
    fn answered(&self) {
        let mut state = self.lock();
        state.delivering = false;
        let quiet = std::mem::take(&mut state.quiet);
        drop(state);
        for waker in quiet {
            waker.wake();
        }
    }

    async fn next(&self) -> Option<(Option<Tick>, Option<u32>)> {
        poll_fn(|cx| {
            let mut state = self.lock();
            if state.tick.is_some() || state.wake.is_some() {
                let tick = state.tick.take().map(Tick::from);
                state.delivering = tick.is_some();
                return Poll::Ready(Some((tick, state.wake.take())));
            }
            if state.closed {
                return Poll::Ready(None);
            }
            state.waiting = Some(cx.waker().clone());
            Poll::Pending
        })
        .await
    }

    /// Delivers to `host` on the executor thread until the actor ends, each call awaited before
    /// the next, so what the actor settles meanwhile waits in the slots. A host that fails a
    /// delivery has gone; what follows is still offered, and lost with it.
    pub fn deliver<P: HostPort + Send + Sync + 'static>(self: &Arc<Self>, host: Host<P>) {
        let outbox = Arc::clone(self);
        executor::spawn(Box::pin(async move {
            while let Some((tick, wake)) = outbox.next().await {
                if let Some(tick) = tick {
                    host.notify(&tick).await.ok();
                    outbox.answered();
                }
                if let Some(delay) = wake {
                    host.arm_wake(delay).await.ok();
                }
            }
        }));
    }
}
