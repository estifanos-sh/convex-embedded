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
#[cfg(not(target_arch = "wasm32"))]
use tokio::{net::TcpStream, sync::mpsc, task::JoinHandle, time};
#[cfg(not(target_arch = "wasm32"))]
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, protocol::Message, Error as WebSocketError},
    MaybeTlsStream, WebSocketStream,
};
use url::Url;

#[cfg(not(target_arch = "wasm32"))]
use crate::{chunk::TransitionChunkDecoder, RemoteError};
use crate::{config::ClientId, RemoteResult};

pub type ServerMessage = convex_sync_types::ServerMessage<ProtocolValue>;

#[derive(Debug, Clone)]
pub struct ConnectRequest {
    pub sync_url: Url,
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
            let mut ws_request = (&request.sync_url)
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
    use url::Url;

    use super::{
        ConnectRequest, RemoteTransport, ServerMessage, TransportEvent, WebSocketTransport,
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
    async fn scripted_server(scripts: Vec<Vec<String>>) -> Url {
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
        Url::parse(&format!("ws://127.0.0.1:{port}")).unwrap()
    }

    fn connect_request(sync_url: Url) -> ConnectRequest {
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
