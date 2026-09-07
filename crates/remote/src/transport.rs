use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use convex::Value as ProtocolValue;
use convex_sync_types::{ClientMessage, SessionId, Timestamp};
#[cfg(not(target_arch = "wasm32"))]
use futures_util::{
    future::{BoxFuture, FutureExt},
    stream::{SplitSink, SplitStream},
    SinkExt, StreamExt,
};
use std::future::Future;
use tokio::sync::mpsc;
#[cfg(not(target_arch = "wasm32"))]
use tokio::{net::TcpStream, task::JoinHandle, time};
#[cfg(not(target_arch = "wasm32"))]
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, protocol::Message, Error as WebSocketError},
    MaybeTlsStream, WebSocketStream,
};

use crate::chunk::TransitionChunkDecoder;
#[cfg(not(target_arch = "wasm32"))]
use crate::RemoteError;
use crate::{config::ClientId, RemoteResult};

pub type ServerMessage = convex_sync_types::ServerMessage<ProtocolValue>;

#[derive(Debug, Clone)]
pub struct ConnectRequest {
    pub sync_url: String,
    pub client_id: ClientId,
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
    type Connect<'a>: Future<Output = RemoteResult<()>> + 'a
    where
        Self: 'a;
    type SendMessage<'a>: Future<Output = RemoteResult<()>> + 'a
    where
        Self: 'a;
    type Receive<'a>: Future<Output = RemoteResult<TransportEvent>> + 'a
    where
        Self: 'a;
    type Close<'a>: Future<Output = RemoteResult<()>> + 'a
    where
        Self: 'a;

    fn connect(&mut self, request: ConnectRequest) -> Self::Connect<'_>;
    fn send(&mut self, message: ClientMessage) -> Self::SendMessage<'_>;
    fn receive(&mut self, timeout: Duration) -> Self::Receive<'_>;
    /// Wait for the next transport event without driving a periodic foreground pull.
    ///
    /// The actor races this against its other work, so an implementation must survive losing:
    /// dropping the returned future before it resolves must not consume an event the host has
    /// already produced. It must also stay valid while no socket is open, so a disconnected actor
    /// can wait here for the wake it armed.
    ///
    /// Native actors override this with an unbounded websocket read. The default
    /// preserves the existing host contract for transports that only expose a
    /// bounded receive operation.
    fn receive_wait(&mut self) -> Self::Receive<'_> {
        self.receive(Duration::MAX)
    }
    /// Ask the host to deliver a [`TransportEvent::Wake`] once `delay` has elapsed.
    ///
    /// Advisory and fire-and-forget. The actor re-derives its own state when it wakes, so a
    /// spurious, duplicate, or late wake costs nothing, and a host may drop an arm that a later
    /// one supersedes. The default does nothing, which is only safe for a caller that never has to
    /// make progress without host ingress.
    fn arm_wake(&mut self, _delay: Duration) {}
    fn close(&mut self) -> Self::Close<'_>;
}

pub trait SendRemoteTransport: RemoteTransport + Send + 'static
where
    for<'a> Self::Connect<'a>: Send,
    for<'a> Self::SendMessage<'a>: Send,
    for<'a> Self::Receive<'a>: Send,
    for<'a> Self::Close<'a>: Send,
{
}

impl<T> SendRemoteTransport for T
where
    T: RemoteTransport + Send + 'static,
    for<'a> T::Connect<'a>: Send,
    for<'a> T::SendMessage<'a>: Send,
    for<'a> T::Receive<'a>: Send,
    for<'a> T::Close<'a>: Send,
{
}

/// One item a host puts on a transport's Rust-owned ingress channel.
#[derive(Debug)]
pub enum HostSignal {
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
    signals: mpsc::Sender<HostSignal>,
}

impl HostIngress {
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
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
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

    pub fn wake(&self) {
        self.signals.try_send(HostSignal::Wake).ok();
    }
}

/// Actor end of a transport ingress channel, which owns the protocol decoder the frames feed.
#[derive(Debug)]
pub struct HostIngressReceiver {
    bytes: Arc<AtomicUsize>,
    decoder: TransitionChunkDecoder,
    signals: mpsc::Receiver<HostSignal>,
}

impl HostIngressReceiver {
    /// Wait for the next signal the host produced.
    ///
    /// Cancel-safe: [`mpsc::Receiver::recv`] is, and nothing is consumed before it resolves, so a
    /// dropped poll of this future provably still leaves every queued signal on the channel.
    pub async fn next_event(&mut self) -> RemoteResult<TransportEvent> {
        match self.signals.recv().await {
            None => Ok(TransportEvent::Closed("transport ingress ended".to_owned())),
            Some(signal) => self.decode(signal),
        }
    }

    /// The next signal already queued, or `None` when the host has produced nothing yet.
    pub fn try_next_event(&mut self) -> Option<RemoteResult<TransportEvent>> {
        self.signals
            .try_recv()
            .ok()
            .map(|signal| self.decode(signal))
    }

    /// Drop everything an earlier connection left behind, so its partial chunks cannot splice onto
    /// the sequence its successor starts.
    pub fn reset(&mut self) {
        while self.signals.try_recv().is_ok() {}
        self.bytes.store(0, Ordering::Release);
        self.decoder.reset();
    }

    fn decode(&mut self, signal: HostSignal) -> RemoteResult<TransportEvent> {
        match signal {
            HostSignal::Wake => Ok(TransportEvent::Wake),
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

/// Build an ingress channel admitting `frames` queued frames holding at most `limit_bytes`.
#[must_use]
pub fn host_ingress(frames: usize, limit_bytes: usize) -> (HostIngress, HostIngressReceiver) {
    let (tx, rx) = mpsc::channel(frames + INGRESS_RESERVE);
    let bytes = Arc::new(AtomicUsize::new(0));
    (
        HostIngress {
            bytes: Arc::clone(&bytes),
            limit_bytes,
            signals: tx,
        },
        HostIngressReceiver {
            bytes,
            decoder: TransitionChunkDecoder::new(),
            signals: rx,
        },
    )
}

#[cfg(not(target_arch = "wasm32"))]
type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;
#[cfg(not(target_arch = "wasm32"))]
type WsSink = SplitSink<WsStream, Message>;
#[cfg(not(target_arch = "wasm32"))]
type WsReader = SplitStream<WsStream>;

/// One inbound websocket frame, before the protocol decoder has seen it.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
enum RawEvent {
    Text(String),
    Ignored,
    Closed(String),
}

/// One item on the transport's socket-independent inbound channel.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
enum TransportInput {
    /// A frame, tagged with the connection whose reader produced it.
    Frame {
        epoch: u64,
        event: RemoteResult<RawEvent>,
    },
    Wake,
}

#[cfg(not(target_arch = "wasm32"))]
const INBOUND_CAPACITY: usize = 256;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct WebSocketTransport {
    decoder: TransitionChunkDecoder,
    /// Monotonic connection generation. Frames a superseded reader already queued carry an older
    /// epoch and are discarded unread, so a dropped connection's partial chunks can never splice
    /// onto the decoder its successor resets.
    epoch: u64,
    events: mpsc::Receiver<TransportInput>,
    events_tx: mpsc::Sender<TransportInput>,
    reader: Option<JoinHandle<()>>,
    sink: Option<WsSink>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for WebSocketTransport {
    fn default() -> Self {
        let (events_tx, events) = mpsc::channel(INBOUND_CAPACITY);
        Self {
            decoder: TransitionChunkDecoder::default(),
            epoch: 0,
            events,
            events_tx,
            reader: None,
            sink: None,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl WebSocketTransport {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn encode_message(message: ClientMessage) -> RemoteResult<Message> {
        let json = serde_json::Value::try_from(message)
            .map_err(|e| RemoteError::Protocol(e.to_string()))?;
        Ok(Message::Text(json.to_string().into()))
    }

    fn raw_event(message: Option<Result<Message, WebSocketError>>) -> RemoteResult<RawEvent> {
        match message {
            Some(Ok(Message::Text(text))) => Ok(RawEvent::Text(text.as_str().to_owned())),
            Some(Ok(Message::Close(frame))) => {
                let reason =
                    frame.map_or_else(|| "websocket closed".to_owned(), |f| f.reason.to_string());
                Ok(RawEvent::Closed(reason))
            }
            Some(Ok(
                Message::Ping(_) | Message::Pong(_) | Message::Binary(_) | Message::Frame(_),
            )) => Ok(RawEvent::Ignored),
            Some(Err(e)) => Err(RemoteError::Transport(e.to_string())),
            None => Ok(RawEvent::Closed("websocket ended".to_owned())),
        }
    }

    async fn read(mut reader: WsReader, events: mpsc::Sender<TransportInput>, epoch: u64) {
        loop {
            let event = Self::raw_event(reader.next().await);
            let terminal = matches!(&event, Err(_) | Ok(RawEvent::Closed(_)));
            if events
                .send(TransportInput::Frame { epoch, event })
                .await
                .is_err()
                || terminal
            {
                return;
            }
        }
    }

    /// Wait for the next inbound item, skipping anything a superseded connection left behind.
    ///
    /// Cancel-safe: the channel outlives every socket, so a dropped poll of this future has
    /// consumed nothing and the item is still there for the next caller.
    async fn next_event(&mut self) -> RemoteResult<TransportEvent> {
        loop {
            let Some(input) = self.events.recv().await else {
                return Ok(TransportEvent::Closed("websocket reader ended".to_owned()));
            };
            let event = match input {
                TransportInput::Wake => return Ok(TransportEvent::Wake),
                TransportInput::Frame { epoch, .. } if epoch != self.epoch => continue,
                TransportInput::Frame { event, .. } => event?,
            };
            return match event {
                RawEvent::Text(text) => Ok(self
                    .decoder
                    .accept(&text)?
                    .map_or(TransportEvent::Timeout, TransportEvent::ServerMessage)),
                RawEvent::Ignored => Ok(TransportEvent::Timeout),
                RawEvent::Closed(reason) => Ok(TransportEvent::Closed(reason)),
            };
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl RemoteTransport for WebSocketTransport {
    type Connect<'a> = BoxFuture<'a, RemoteResult<()>>;
    type SendMessage<'a> = BoxFuture<'a, RemoteResult<()>>;
    type Receive<'a> = BoxFuture<'a, RemoteResult<TransportEvent>>;
    type Close<'a> = BoxFuture<'a, RemoteResult<()>>;

    fn connect(&mut self, request: ConnectRequest) -> Self::Connect<'_> {
        async move {
            let mut ws_request = request
                .sync_url
                .as_str()
                .into_client_request()
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            ws_request.headers_mut().insert(
                "Convex-Client",
                request
                    .client_id
                    .as_str()
                    .try_into()
                    .map_err(|e| RemoteError::InvalidConfig(format!("bad client id: {e}")))?,
            );
            let (mut stream, _) = connect_async(ws_request)
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            let connect = ClientMessage::Connect {
                session_id: request.session_id,
                connection_count: request.connection_count,
                last_close_reason: request.last_close_reason,
                max_observed_timestamp: request.max_observed_timestamp,
                client_ts: request.client_ts,
            };
            stream
                .send(Self::encode_message(connect)?)
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            if let Some(reader) = self.reader.take() {
                reader.abort();
            }
            let (sink, reader) = stream.split();
            self.decoder.reset();
            self.epoch += 1;
            let events = self.events_tx.clone();
            self.reader = Some(tokio::spawn(Self::read(reader, events, self.epoch)));
            self.sink = Some(sink);
            Ok(())
        }
        .boxed()
    }

    fn send(&mut self, message: ClientMessage) -> Self::SendMessage<'_> {
        async move {
            let sink = self
                .sink
                .as_mut()
                .ok_or_else(|| RemoteError::Transport("websocket is not connected".to_owned()))?;
            sink.send(Self::encode_message(message)?)
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))
        }
        .boxed()
    }

    /// The bounded foreground read, which only means anything against a live socket and so keeps
    /// reporting a closed one as an error. [`Self::receive_wait`] is the ingress wait that stays
    /// valid across a reconnect.
    fn receive(&mut self, timeout: Duration) -> Self::Receive<'_> {
        async move {
            if self.sink.is_none() {
                return Err(RemoteError::Transport(
                    "websocket is not connected".to_owned(),
                ));
            }
            match time::timeout(timeout, self.next_event()).await {
                Ok(event) => event,
                Err(_) => Ok(TransportEvent::Timeout),
            }
        }
        .boxed()
    }

    fn receive_wait(&mut self) -> Self::Receive<'_> {
        async move { self.next_event().await }.boxed()
    }

    fn arm_wake(&mut self, delay: Duration) {
        let events = self.events_tx.clone();
        drop(tokio::spawn(async move {
            time::sleep(delay).await;
            events.send(TransportInput::Wake).await.ok();
        }));
    }

    fn close(&mut self) -> Self::Close<'_> {
        async move {
            self.decoder.reset();
            self.epoch += 1;
            if let Some(mut sink) = self.sink.take() {
                sink.close()
                    .await
                    .map_err(|e| RemoteError::Transport(e.to_string()))?;
            }
            if let Some(reader) = self.reader.take() {
                reader.abort();
            }
            Ok(())
        }
        .boxed()
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::time::Duration;

    use convex_sync_types::{SessionId, StateVersion, Timestamp};
    use futures_util::{SinkExt, StreamExt};
    use tokio::net::TcpListener;
    use tokio_tungstenite::{accept_async, tungstenite::protocol::Message};

    use super::{
        host_ingress, ConnectRequest, RemoteTransport, ServerMessage, TransportEvent,
        WebSocketTransport,
    };
    use crate::config::ClientId;

    const RECEIVE: Duration = Duration::from_secs(5);

    fn transition_frame() -> String {
        let message: ServerMessage = convex_sync_types::ServerMessage::Transition {
            start_version: StateVersion::initial(),
            end_version: StateVersion {
                query_set: 1,
                identity: 0,
                ts: Timestamp::MIN,
            },
            modifications: Vec::new(),
            client_clock_skew: Some(3),
            server_ts: None,
        };
        serde_json::Value::from(message).to_string()
    }

    fn chunk_frame(chunk: &str, part_number: u32, total_parts: u32) -> String {
        serde_json::json!({
            "type": "TransitionChunk",
            "chunk": chunk,
            "partNumber": part_number,
            "totalParts": total_parts,
            "transitionId": "t1",
        })
        .to_string()
    }

    /// A real websocket server whose replies each connection's script writes, closing the
    /// connection once its script runs out.
    async fn scripted_server(scripts: Vec<Vec<String>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for script in scripts {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                let Ok(mut socket) = accept_async(stream).await else {
                    return;
                };
                if socket.next().await.is_none() {
                    return;
                }
                for frame in script {
                    if socket.send(Message::Text(frame.into())).await.is_err() {
                        return;
                    }
                }
                if socket.close(None).await.is_err() {
                    return;
                }
            }
        });
        format!("ws://127.0.0.1:{port}")
    }

    fn connect_request(sync_url: String) -> ConnectRequest {
        ConnectRequest {
            sync_url,
            client_id: ClientId::default(),
            session_id: SessionId::new(uuid::Uuid::nil()),
            connection_count: 0,
            last_close_reason: "InitialConnect".to_owned(),
            max_observed_timestamp: None,
            client_ts: None,
        }
    }

    /// The wait a turn abandons is the whole reason ingress is a Rust channel: the frame the host
    /// already produced has to still be there for the turn that follows.
    #[tokio::test]
    async fn a_wait_abandoned_after_the_host_produced_leaves_the_frame_on_the_channel() {
        let (host, mut signals) = host_ingress(4, 1024);

        {
            let mut wait = std::pin::pin!(signals.next_event());
            assert!(futures_util::poll!(wait.as_mut()).is_pending());
            assert!(host.frame(r#"{"type":"Ping"}"#.to_owned()));
        }

        assert!(matches!(
            signals.next_event().await.unwrap(),
            TransportEvent::ServerMessage(convex_sync_types::ServerMessage::Ping)
        ));
    }

    #[tokio::test]
    async fn a_frame_over_the_byte_budget_is_refused_without_displacing_the_queue() {
        let (host, mut signals) = host_ingress(8, 32);

        assert!(host.frame(r#"{"type":"Ping"}"#.to_owned()));
        assert!(!host.frame("x".repeat(64)));

        assert!(matches!(
            signals.next_event().await.unwrap(),
            TransportEvent::ServerMessage(convex_sync_types::ServerMessage::Ping)
        ));
    }

    #[tokio::test]
    async fn consuming_a_frame_returns_its_bytes_to_the_budget() {
        let frame = r#"{"type":"Ping"}"#;
        let (host, mut signals) = host_ingress(8, frame.len());

        assert!(host.frame(frame.to_owned()));
        assert!(!host.frame(frame.to_owned()));
        signals.next_event().await.unwrap();

        assert!(host.frame(frame.to_owned()));
    }

    /// A host discovers its input limit exactly when the channel is full, and reports it by
    /// closing. A close the channel dropped would leave the actor waiting on a dead socket.
    #[tokio::test]
    async fn a_full_channel_still_admits_the_close_that_reports_it() {
        let (host, mut signals) = host_ingress(2, 1024);

        assert!(host.frame(r#"{"type":"Ping"}"#.to_owned()));
        assert!(host.frame(r#"{"type":"Ping"}"#.to_owned()));
        assert!(!host.frame(r#"{"type":"Ping"}"#.to_owned()));
        host.closed("websocket transport input limit exceeded".to_owned());

        signals.next_event().await.unwrap();
        signals.next_event().await.unwrap();
        assert!(matches!(
            signals.next_event().await.unwrap(),
            TransportEvent::Closed(reason) if reason == "websocket transport input limit exceeded"
        ));
    }

    /// A connection that drops mid-sequence leaves nothing for the connection that replaces it.
    #[tokio::test]
    async fn a_reset_drops_what_the_superseded_connection_queued() {
        let (host, mut signals) = host_ingress(4, 1024);

        assert!(host.frame(r#"{"type":"Ping"}"#.to_owned()));
        signals.reset();
        host.wake();

        assert!(matches!(
            signals.next_event().await.unwrap(),
            TransportEvent::Wake
        ));
    }

    /// The reset contract over a real socket: a connection that drops mid-sequence leaves nothing
    /// for the connection that replaces it, whose own sequence starts again at part zero.
    #[tokio::test]
    async fn a_reconnect_does_not_splice_the_dropped_connections_partial_chunks() {
        let frame = transition_frame();
        let (head, tail) = frame.split_at(frame.len() / 2);
        let url = scripted_server(vec![
            vec![chunk_frame(head, 0, 2)],
            vec![chunk_frame(head, 0, 2), chunk_frame(tail, 1, 2)],
        ])
        .await;
        let mut transport = WebSocketTransport::new();

        transport
            .connect(connect_request(url.clone()))
            .await
            .unwrap();
        assert!(matches!(
            transport.receive(RECEIVE).await.unwrap(),
            TransportEvent::Timeout
        ));
        assert!(matches!(
            transport.receive(RECEIVE).await.unwrap(),
            TransportEvent::Closed(_)
        ));

        transport.connect(connect_request(url)).await.unwrap();
        assert!(matches!(
            transport.receive(RECEIVE).await.unwrap(),
            TransportEvent::Timeout
        ));
        assert!(matches!(
            transport.receive(RECEIVE).await.unwrap(),
            TransportEvent::ServerMessage(convex_sync_types::ServerMessage::Transition { .. })
        ));
    }

    /// The ingress wait is socket-independent, which is what lets a disconnected actor block here
    /// for the wake it armed instead of sleeping.
    #[tokio::test]
    async fn an_armed_wake_reaches_a_transport_with_no_socket() {
        let mut transport = WebSocketTransport::new();

        transport.arm_wake(Duration::from_millis(1));

        assert!(matches!(
            transport.receive_wait().await.unwrap(),
            TransportEvent::Wake
        ));
    }

    #[tokio::test]
    async fn a_chunked_transition_reaches_the_actor_as_one_message() {
        let frame = transition_frame();
        let (head, tail) = frame.split_at(frame.len() / 2);
        let url =
            scripted_server(vec![vec![chunk_frame(head, 0, 2), chunk_frame(tail, 1, 2)]]).await;
        let mut transport = WebSocketTransport::new();

        transport.connect(connect_request(url)).await.unwrap();
        assert!(matches!(
            transport.receive(RECEIVE).await.unwrap(),
            TransportEvent::Timeout
        ));
        assert!(matches!(
            transport.receive(RECEIVE).await.unwrap(),
            TransportEvent::ServerMessage(convex_sync_types::ServerMessage::Transition { .. })
        ));
    }
}
