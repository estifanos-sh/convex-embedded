//! What the actor tells its host without waiting for it: the ticks it settles and the wake it
//! arms. Each has one slot, delivered as one host call at a time, so a host slower than the actor
//! is handed what accumulated since its last answer, never a queue of every post: a tick carrying
//! the same state as the one before it folds its events into it ([`RemoteTick::fold`]), so the
//! slot grows only with changes of state, and a wake replaces the one before it, which
//! `Session::wake_at` only ever arms earlier.

use std::collections::VecDeque;
use std::future::poll_fn;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};

use remote::{executor, RemoteTick};

use crate::{Host, HostPort, Tick};

#[derive(Default)]
struct State {
    ticks: VecDeque<RemoteTick>,
    wake: Option<u32>,
    closed: bool,
    /// The delivery waiting for something to deliver.
    waiting: Option<Waker>,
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

    /// A tick the actor settled, folded into the last one waiting when they carry the same state.
    pub fn tick(&self, tick: RemoteTick) {
        let mut state = self.lock();
        let later = match state.ticks.back_mut() {
            Some(last) => last.fold(tick),
            None => Some(tick),
        };
        if let Some(later) = later {
            state.ticks.push_back(later);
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
        Self::changed(state);
    }

    async fn next(&self) -> Option<(Vec<Tick>, Option<u32>)> {
        poll_fn(|cx| {
            let mut state = self.lock();
            if !state.ticks.is_empty() || state.wake.is_some() {
                let ticks = state.ticks.drain(..).map(Tick::from).collect();
                return Poll::Ready(Some((ticks, state.wake.take())));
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
            while let Some((ticks, wake)) = outbox.next().await {
                if !ticks.is_empty() {
                    host.notify(&ticks).await.ok();
                }
                if let Some(delay) = wake {
                    host.arm_wake(delay).await.ok();
                }
            }
        }));
    }
}
