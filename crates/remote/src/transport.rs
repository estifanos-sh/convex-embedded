use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::Poll;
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
    /// spurious, duplicate, or late wake costs nothing, and a host may drop an arm that a later
    /// one supersedes.
    fn arm_wake(&mut self, delay: Duration);
    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>>;
}

/// One item a host puts on a transport's Rust-owned ingress channel.
#[derive(Debug)]
pub(crate) enum HostSignal {
    Frame(String),
    Closed(String),
    Wake,
}

/// Slots held back from the frame budget so a terminal [`HostSignal::Closed`] always fits.
///
/// A host that discovers its own input limit is exceeded reports the refusal by closing, which is
/// exactly the moment the channel is full; without the reservation that close would be the signal
/// the channel dropped, and the actor would wait forever on a socket nobody will feed again.
const INGRESS_RESERVE: usize = 1;

/// Host end of a transport ingress channel.
///
/// Every method here is synchronous and never waits on the actor. A host thread that also runs the
/// actor's store jobs would deadlock the instant ingress blocked, so the direction rule is
/// absolute: host to actor is a non-blocking offer into this channel, actor to host is a call the
/// actor makes itself, never the reverse.
#[derive(Debug)]
pub struct HostIngress {
    bytes: Arc<AtomicUsize>,
    limit_bytes: usize,
    signals: Sender<HostSignal>,
    woken: Arc<AtomicBool>,
}

impl HostIngress {
    /// An ingress channel admitting `frames` queued frames holding at most `limit_bytes`.
    #[must_use]
    pub fn new(frames: usize, limit_bytes: usize) -> (Self, HostIngressReceiver) {
        let (tx, rx) = channel::channel(frames + INGRESS_RESERVE);
        let bytes = Arc::new(AtomicUsize::new(0));
        let woken = Arc::new(AtomicBool::new(false));
        (
            Self {
                bytes: Arc::clone(&bytes),
                limit_bytes,
                signals: tx,
                woken: Arc::clone(&woken),
            },
            HostIngressReceiver {
                bytes,
                decoder: TransitionChunkDecoder::new(),
                signals: rx,
                woken,
            },
        )
    }

    /// Offers one frame, reporting whether the channel took it.
    ///
    /// `false` means the frame exceeded the count or byte budget and was not queued. The host owns
    /// what happens next; nothing about the refusal is retried here.
    #[must_use]
    pub fn frame(&self, message: String) -> bool {
        let bytes = message.len();
        if self.signals.capacity() <= INGRESS_RESERVE {
            return false;
        }
        if self
            .bytes
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(bytes)
                    .filter(|held| *held <= self.limit_bytes)
            })
            .is_err()
        {
            return false;
        }
        if self.signals.try_send(HostSignal::Frame(message)).is_err() {
            self.bytes.fetch_sub(bytes, Ordering::AcqRel);
            return false;
        }
        true
    }

    pub fn closed(&self, reason: String) {
        self.signals.try_send(HostSignal::Closed(reason)).ok();
    }

    /// A wake is never lost: the queued signal only rouses the receiver, and the flag it sets
    /// outlives a full channel and a [`HostIngressReceiver::reset`]. A disconnected actor arms
    /// one wake at a time and waits for it, so a wake dropped there would leave it waiting for
    /// good.
    pub fn wake(&self) {
        self.woken.store(true, Ordering::Release);
        self.signals.try_send(HostSignal::Wake).ok();
    }
}

/// Actor end of a transport ingress channel, which owns the protocol decoder the frames feed.
#[derive(Debug)]
pub struct HostIngressReceiver {
    bytes: Arc<AtomicUsize>,
    decoder: TransitionChunkDecoder,
    signals: Receiver<HostSignal>,
    woken: Arc<AtomicBool>,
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
        while self.signals.try_recv().is_some() {}
        self.bytes.store(0, Ordering::Release);
        self.decoder.reset();
    }

    fn decode(&mut self, signal: HostSignal) -> RemoteResult<TransportEvent> {
        match signal {
            HostSignal::Wake => {
                self.woken.store(false, Ordering::Release);
                Ok(TransportEvent::Wake)
            }
            HostSignal::Closed(reason) => Ok(TransportEvent::Closed(reason)),
            HostSignal::Frame(message) => {
                self.bytes.fetch_sub(message.len(), Ordering::AcqRel);
                Ok(self
                    .decoder
                    .accept(&message)?
                    .map_or(TransportEvent::Timeout, TransportEvent::ServerMessage))
            }
        }
    }
}
