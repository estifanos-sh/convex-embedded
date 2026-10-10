use std::sync::atomic::{AtomicBool, Ordering};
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
    /// spurious, duplicate, or late wake costs nothing. It arms again only for a deadline earlier
    /// than the one outstanding, and once more after each wake, so a host may drop an arm that a
    /// later one supersedes.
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

/// Host end of a transport ingress channel.
///
/// Every method here is synchronous and never waits on the actor. A host thread that also runs the
/// actor's store jobs would deadlock the instant ingress blocked, so the direction rule is
/// absolute: host to actor is a non-blocking offer into this channel, actor to host is a call the
/// actor makes itself, never the reverse.
#[derive(Debug)]
pub struct HostIngress {
    signals: Sender<HostSignal>,
    woken: Arc<AtomicBool>,
}

impl HostIngress {
    /// An ingress channel holding every frame the host offers until the actor reads it, as a
    /// socket holds what its peer sent: the deployment sends only what the actor subscribed to.
    /// It has no bound because no host can hold its socket back (the WHATWG `WebSocket` of the
    /// browser, Node, Bun and React Native has no way to pause reading), and a bound would drop
    /// frames; each frame waits here as the one string the host handed over, never copied again.
    #[must_use]
    pub fn new() -> (Self, HostIngressReceiver) {
        let (tx, rx) = channel::unbounded();
        let woken = Arc::new(AtomicBool::new(false));
        (
            Self {
                signals: tx,
                woken: Arc::clone(&woken),
            },
            HostIngressReceiver {
                decoder: TransitionChunkDecoder::new(),
                signals: rx,
                woken,
            },
        )
    }

    /// Offers one frame; `false` means the actor has ended and reads nothing more.
    #[must_use]
    pub fn frame(&self, message: String) -> bool {
        self.signals.try_send(HostSignal::Frame(message)).is_ok()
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
}

/// Actor end of a transport ingress channel, which owns the protocol decoder the frames feed.
#[derive(Debug)]
pub struct HostIngressReceiver {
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
        self.decoder.reset();
    }

    fn decode(&mut self, signal: HostSignal) -> RemoteResult<TransportEvent> {
        match signal {
            HostSignal::Wake => {
                self.woken.store(false, Ordering::Release);
                Ok(TransportEvent::Wake)
            }
            HostSignal::Closed(reason) => Ok(TransportEvent::Closed(reason)),
            HostSignal::Frame(message) => Ok(self
                .decoder
                .accept(&message)?
                .map_or(TransportEvent::Timeout, TransportEvent::ServerMessage)),
        }
    }
}
