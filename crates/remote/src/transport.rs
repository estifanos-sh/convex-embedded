use std::future::{poll_fn, Future};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};
use std::time::Duration;

use futures_util::future::BoxFuture;

use crate::channel::{self, Receiver, Sender};
use crate::chunk::TransitionChunkDecoder;
use crate::{
    config::ConvexClientHeader,
    sync::{ClientMessage, ServerMessage, SessionId, Timestamp},
    RemoteResult,
};

#[derive(Debug, Clone)]
pub struct ConnectRequest {
    pub sync_url: String,
    pub convex_client_header: ConvexClientHeader,
    pub session_id: SessionId,
    pub connection_count: u32,
    pub last_close_reason: String,
    pub max_observed_timestamp: Option<Timestamp>,
    pub client_ts: Option<u64>,
}

#[derive(Debug)]
pub enum TransportEvent {
    ServerMessage(ServerMessage),
    Timeout,
    Closed(String),
    /// A wake the host delivered for an earlier [`RemoteTransport::arm_wake`], carrying no
    /// protocol meaning of its own.
    Wake,
    /// The host's network came up ([`HostIngress::online`]): a connect waiting out its backoff is
    /// attempted at once, as Convex's client does on the browser's `online` event.
    Online,
}

pub trait RemoteTransport {
    fn connect(&mut self, request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>>;
    fn send(&mut self, message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>>;
    fn receive(&mut self, timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>>;
    /// Wait for the next transport event without driving a periodic foreground pull.
    ///
    /// The actor races this against its other work, so an implementation must survive losing:
    /// dropping the returned future before it resolves must not consume an event the host has
    /// already produced. It must also stay valid while no socket is open, so a disconnected actor
    /// can wait here for the wake it armed.
    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>>;
    /// Ask the host to deliver a [`TransportEvent::Wake`] once `delay` has elapsed.
    ///
    /// Advisory and fire-and-forget. The actor re-derives its own state when it wakes, so a
    /// spurious, duplicate, or late wake costs nothing. It arms again only for a deadline earlier
    /// than the one outstanding, and once more after each wake, so a host may drop an arm that a
    /// later one supersedes.
    fn arm_wake(&mut self, delay: Duration);
    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>>;
    /// Frames the host's socket received that wait for the actor to take them
    /// ([`HostIngressReceiver::queued`]).
    fn queued(&self) -> u64;
}

/// One item a host puts on a transport's Rust-owned ingress channel.
#[derive(Debug)]
pub(crate) enum HostSignal {
    Frame(String),
    Closed(String),
    Wake,
}

/// How many frames the host offered and how many the actor has taken, so an offer can wait for
/// its own frame to be taken.
#[derive(Debug, Default)]
struct Credit {
    offered: u64,
    taken: u64,
    /// The actor has ended: no frame waiting will be taken.
    ended: bool,
    waiting: Vec<Waker>,
}

#[derive(Debug, Default)]
struct Ledger {
    credit: Mutex<Credit>,
    changed: Condvar,
}

impl Ledger {
    fn lock(&self) -> MutexGuard<'_, Credit> {
        self.credit.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The actor took `count` frames, or dropped them with the connection they came on.
    fn take(&self, count: u64) {
        if count == 0 {
            return;
        }
        let mut credit = self.lock();
        credit.taken += count;
        self.release(credit);
    }

    fn end(&self) {
        let mut credit = self.lock();
        credit.ended = true;
        self.release(credit);
    }

    fn release(&self, mut credit: MutexGuard<'_, Credit>) {
        let waiting = std::mem::take(&mut credit.waiting);
        drop(credit);
        self.changed.notify_all();
        for waker in waiting {
            waker.wake();
        }
    }

    /// Whether frame `ticket` was taken, `None` while it waits.
    fn settled(credit: &Credit, ticket: u64) -> Option<bool> {
        if credit.taken >= ticket {
            Some(true)
        } else if credit.ended {
            Some(false)
        } else {
            None
        }
    }
}

/// Host end of a transport ingress channel.
///
/// A frame is offered with [`Self::frame`] (awaited) or [`Self::frame_blocking`], each answering
/// once the actor has taken it off the channel: a host that reads its socket's next frame only
/// then holds the channel to one frame, and leaves the rest in its socket, whose peer TCP slows.
/// The order of everything the host offers is the order the actor reads it.
///
/// An awaited offer never blocks a thread, so a host whose thread also runs the actor's store jobs
/// awaits it there. The blocking form is for a socket thread of its own that runs nothing else: a
/// thread that also runs store jobs would deadlock the instant it waited.
#[derive(Debug)]
pub struct HostIngress {
    signals: Sender<HostSignal>,
    woken: Arc<AtomicBool>,
    online: Arc<AtomicBool>,
    ledger: Arc<Ledger>,
}

impl HostIngress {
    #[must_use]
    pub fn new() -> (Self, HostIngressReceiver) {
        let (tx, rx) = channel::unbounded();
        let woken = Arc::new(AtomicBool::new(false));
        let online = Arc::new(AtomicBool::new(false));
        let ledger = Arc::new(Ledger::default());
        (
            Self {
                signals: tx,
                woken: Arc::clone(&woken),
                online: Arc::clone(&online),
                ledger: Arc::clone(&ledger),
            },
            HostIngressReceiver {
                decoder: TransitionChunkDecoder::new(),
                signals: rx,
                woken,
                online,
                ledger,
            },
        )
    }

    /// Queues a frame behind everything offered before it, answering its ticket, or `None` once
    /// the actor has ended.
    fn offer(&self, message: String) -> Option<u64> {
        let mut credit = self.ledger.lock();
        self.signals.try_send(HostSignal::Frame(message)).ok()?;
        credit.offered += 1;
        Some(credit.offered)
    }

    /// Queues one frame now, behind everything offered before it, and answers once the actor
    /// has taken it; `false` means the actor has ended and reads nothing more.
    pub fn frame(&self, message: String) -> impl Future<Output = bool> + Send + 'static {
        let ticket = self.offer(message);
        let ledger = Arc::clone(&self.ledger);
        async move {
            let Some(ticket) = ticket else {
                return false;
            };
            poll_fn(|cx| {
                let mut credit = ledger.lock();
                if let Some(taken) = Ledger::settled(&credit, ticket) {
                    return Poll::Ready(taken);
                }
                credit.waiting.push(cx.waker().clone());
                Poll::Pending
            })
            .await
        }
    }

    /// [`Self::frame`], waiting on this thread.
    #[must_use]
    pub fn frame_blocking(&self, message: String) -> bool {
        let Some(ticket) = self.offer(message) else {
            return false;
        };
        let mut credit = self.ledger.lock();
        loop {
            if let Some(taken) = Ledger::settled(&credit, ticket) {
                return taken;
            }
            credit = self
                .ledger
                .changed
                .wait(credit)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub fn closed(&self, reason: String) {
        self.signals.try_send(HostSignal::Closed(reason)).ok();
    }

    /// A wake is never lost: the queued signal only rouses the receiver, and the flag it sets
    /// outlives a full channel and a [`HostIngressReceiver::reset`]. A disconnected actor arms
    /// one wake at a time and waits for it, so a wake dropped there would leave it waiting for
    /// good. Only a wake that raises the flag queues a signal: wakes the receiver has yet to take
    /// are one, so they never pile up behind the frames.
    pub fn wake(&self) {
        if !self.woken.swap(true, Ordering::AcqRel) {
            self.signals.try_send(HostSignal::Wake).ok();
        }
    }

    /// The host's network came up. It rides the wake, so it is never lost either: the wake that
    /// carries the flag is read as [`TransportEvent::Online`].
    pub fn online(&self) {
        self.online.store(true, Ordering::Release);
        self.wake();
    }
}

/// Actor end of a transport ingress channel, which owns the protocol decoder the frames feed.
#[derive(Debug)]
pub struct HostIngressReceiver {
    decoder: TransitionChunkDecoder,
    signals: Receiver<HostSignal>,
    woken: Arc<AtomicBool>,
    online: Arc<AtomicBool>,
    ledger: Arc<Ledger>,
}

impl HostIngressReceiver {
    /// Wait for the next signal the host produced.
    ///
    /// Cancel-safe: [`Receiver::recv`] consumes nothing before it resolves, so a dropped poll of
    /// this future still leaves every queued signal on the channel.
    pub async fn next_event(&mut self) -> RemoteResult<TransportEvent> {
        let signal = std::future::poll_fn(|cx| match self.signals.poll_recv(cx) {
            Poll::Pending if self.woken.load(Ordering::Acquire) => {
                Poll::Ready(Some(HostSignal::Wake))
            }
            polled => polled,
        })
        .await;
        match signal {
            None => Ok(TransportEvent::Closed("transport ingress ended".to_owned())),
            Some(signal) => self.decode(signal),
        }
    }

    /// The next signal already queued, or `None` when the host has produced nothing yet.
    pub fn try_next_event(&mut self) -> Option<RemoteResult<TransportEvent>> {
        let signal = self.signals.try_recv().or_else(|| {
            self.woken
                .load(Ordering::Acquire)
                .then_some(HostSignal::Wake)
        })?;
        Some(self.decode(signal))
    }

    /// Drop everything an earlier connection left behind, so its partial chunks cannot splice onto
    /// the sequence its successor starts. A wake belongs to no connection and stays pending.
    pub fn reset(&mut self) {
        let mut dropped = 0;
        while let Some(signal) = self.signals.try_recv() {
            dropped += u64::from(matches!(signal, HostSignal::Frame(_)));
        }
        self.ledger.take(dropped);
        self.decoder.reset();
    }

    /// Frames the host's socket received that wait for the actor to take them: a deadline that
    /// passes while one waits has not passed in silence.
    #[must_use]
    pub fn queued(&self) -> u64 {
        let credit = self.ledger.lock();
        credit.offered.saturating_sub(credit.taken)
    }

    fn decode(&mut self, signal: HostSignal) -> RemoteResult<TransportEvent> {
        match signal {
            HostSignal::Wake => {
                self.woken.store(false, Ordering::Release);
                if self.online.swap(false, Ordering::AcqRel) {
                    Ok(TransportEvent::Online)
                } else {
                    Ok(TransportEvent::Wake)
                }
            }
            HostSignal::Closed(reason) => Ok(TransportEvent::Closed(reason)),
            HostSignal::Frame(message) => {
                self.ledger.take(1);
                Ok(self
                    .decoder
                    .accept(&message)?
                    .map_or(TransportEvent::Timeout, TransportEvent::ServerMessage))
            }
        }
    }
}

impl Drop for HostIngressReceiver {
    fn drop(&mut self) {
        self.ledger.end();
    }
}
