use std::sync::{Arc, Mutex};
use std::time::Duration;

use binding::{Failure, HostCall, HostPort, Reader, Reply, Resident, Transport, Uploader};
use futures_util::future::{self, Either};
use remote::executor::block_on;
use remote::sync::{ServerMessage, SessionId};
use remote::transport::{ConnectRequest, TransportEvent};
use remote::upload::{RemoteUploadRequest, RemoteUploader};
use remote::{HostIngress, RemoteConfig, RemoteError, RemoteTransport};

/// A host that records every call it is asked to make and answers at once: `sleep` elapses when
/// `sleeps` says so, an upload answers `storage_id`, and `refuse` fails every call.
#[derive(Clone, Default)]
struct Double {
    calls: Arc<Mutex<Vec<HostCall>>>,
    sleeps: bool,
    refuse: bool,
}

impl Double {
    fn calls(&self) -> Vec<HostCall> {
        self.calls.lock().unwrap().clone()
    }

    fn answer(&self, call: &HostCall) -> Option<Result<Vec<u8>, Failure>> {
        if self.refuse {
            return Some(Err(Failure("the host refused".to_owned())));
        }
        Some(Ok(match call {
            HostCall::Sleep { .. } if !self.sleeps => return None,
            HostCall::Upload { upload } => {
                let mut reply = Reply::ok();
                reply.str(&format!("hosted:{}", upload.local_storage_id));
                reply.finish()
            }
            _ => Reply::done(Ok(())),
        }))
    }
}

fn decode(request: &[u8]) -> HostCall {
    let mut input = Reader::new(request);
    let op = input.u64().unwrap();
    HostCall::read(op, &mut input).unwrap().unwrap()
}

impl HostPort for Double {
    fn call(
        &self,
        request: Vec<u8>,
    ) -> impl std::future::Future<Output = Result<Vec<u8>, Failure>> + Send {
        let call = decode(&request);
        let answer = self.answer(&call);
        self.calls.lock().unwrap().push(call);
        async move {
            match answer {
                Some(answer) => answer,
                None => future::pending().await,
            }
        }
    }

    fn post(&self, request: Vec<u8>) {
        self.calls.lock().unwrap().push(decode(&request));
    }
}

fn request() -> ConnectRequest {
    ConnectRequest {
        sync_url: "wss://example.convex.cloud/api/sync".to_owned(),
        convex_client_header: remote::ConvexClientHeader::default(),
        session_id: SessionId::new(uuid::Uuid::nil()),
        connection_count: 0,
        last_close_reason: "InitialConnect".to_owned(),
        max_observed_timestamp: None,
        client_ts: None,
    }
}

#[test]
fn a_connect_opens_the_hosts_socket_then_sends_connect_on_it() {
    let host = Double::default();
    let (ingress, signals) = HostIngress::new(4, 1024);
    let mut transport = Transport::new(host.clone(), signals);
    assert!(ingress.frame(r#"{"type":"Ping"}"#.to_owned()));

    block_on(transport.connect(request())).unwrap();

    let calls = host.calls();
    assert_eq!(
        calls[0],
        HostCall::Connect {
            url: "wss://example.convex.cloud/api/sync".to_owned(),
            convex_client_header: "convex-embedded-rust".to_owned(),
        }
    );
    assert!(
        matches!(&calls[1], HostCall::Send { message } if message.contains(r#""type":"Connect""#))
    );
    // What the host queued before the socket opened belongs to no connection of this one.
    assert!(ingress.frame(r#"{"type":"Ping"}"#.to_owned()));
    let event = block_on(transport.receive_wait()).unwrap();
    assert!(matches!(
        event,
        TransportEvent::ServerMessage(ServerMessage::Ping)
    ));
    let pending = block_on(future::select(transport.receive_wait(), future::ready(())));
    assert!(matches!(pending, Either::Right(_)));
}

#[test]
fn frames_the_host_hands_over_arrive_in_order_and_a_close_ends_them() {
    let host = Double::default();
    let (ingress, signals) = HostIngress::new(4, 1024);
    let mut transport = Transport::new(host, signals);
    block_on(transport.connect(request())).unwrap();

    assert!(ingress.frame(r#"{"type":"Ping"}"#.to_owned()));
    ingress.wake();
    ingress.closed("socket went away".to_owned());

    assert!(matches!(
        block_on(transport.receive_wait()).unwrap(),
        TransportEvent::ServerMessage(ServerMessage::Ping)
    ));
    assert!(matches!(
        block_on(transport.receive_wait()).unwrap(),
        TransportEvent::Wake
    ));
    assert!(matches!(
        block_on(transport.receive_wait()).unwrap(),
        TransportEvent::Closed(reason) if reason == "socket went away"
    ));
}

#[test]
fn a_bounded_read_ends_when_the_hosts_timer_does() {
    let host = Double {
        sleeps: true,
        ..Double::default()
    };
    let (_ingress, signals) = HostIngress::new(4, 1024);
    let mut transport = Transport::new(host.clone(), signals);

    let event = block_on(transport.receive(Duration::from_millis(250))).unwrap();

    assert!(matches!(event, TransportEvent::Timeout));
    assert_eq!(host.calls(), vec![HostCall::Sleep { timeout_ms: 250 }]);
}

#[test]
fn a_bounded_read_takes_a_queued_frame_without_waiting() {
    let host = Double::default();
    let (ingress, signals) = HostIngress::new(4, 1024);
    let mut transport = Transport::new(host.clone(), signals);
    assert!(ingress.frame(r#"{"type":"Ping"}"#.to_owned()));

    let event = block_on(transport.receive(Duration::from_secs(60))).unwrap();

    assert!(matches!(
        event,
        TransportEvent::ServerMessage(ServerMessage::Ping)
    ));
    assert!(host.calls().is_empty());
}

#[test]
fn a_wake_is_the_hosts_timer() {
    let host = Double::default();
    let (_ingress, signals) = HostIngress::new(4, 1024);
    let mut transport = Transport::new(host.clone(), signals);

    transport.arm_wake(Duration::from_secs(2));

    assert_eq!(host.calls(), vec![HostCall::ArmWake { delay_ms: 2000 }]);
}

#[test]
fn a_host_that_refuses_fails_the_call_as_a_transport_error() {
    let host = Double {
        refuse: true,
        ..Double::default()
    };
    let (_ingress, signals) = HostIngress::new(4, 1024);
    let mut transport = Transport::new(host.clone(), signals);
    let mut uploader = Uploader::new(host);

    assert!(matches!(
        block_on(transport.connect(request())),
        Err(RemoteError::Transport(message)) if message == "the host refused"
    ));
    assert!(matches!(
        block_on(uploader.upload(upload())),
        Err(RemoteError::Transport(message)) if message == "the host refused"
    ));
}

fn upload() -> RemoteUploadRequest {
    RemoteUploadRequest {
        bytes: vec![1, 2, 3],
        content_type: Some("text/plain".to_owned()),
        local_storage_id: "_storage|local".to_owned(),
        sha256: "sha256-of-three-bytes".to_owned(),
        size: 3,
        upload_url: "https://example.convex.cloud/upload".to_owned(),
    }
}

#[test]
fn an_upload_is_the_hosts_post_and_answers_its_storage_id() {
    let host = Double::default();
    let mut uploader = Uploader::new(host.clone());

    let receipt = block_on(uploader.upload(upload())).unwrap();

    assert_eq!(receipt.storage_id, "hosted:_storage|local");
    let calls = host.calls();
    let [HostCall::Upload { upload }] = calls.as_slice() else {
        panic!("expected one upload call");
    };
    assert_eq!(upload.bytes, vec![1, 2, 3]);
    assert_eq!(upload.content_type.as_deref(), Some("text/plain"));
    assert_eq!(upload.upload_url, "https://example.convex.cloud/upload");
}

#[test]
fn a_resident_runs_its_actor_on_its_own_thread_and_closes() {
    let path = storage::testkit::Scratch::path("binding-resident-close.db");
    let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    store.setup(&storage::testkit::schema()).unwrap();
    let mut config = RemoteConfig::new("https://example.convex.cloud".parse().unwrap());
    config.timing.operation_timeout = Duration::from_millis(200);
    let host = Double {
        sleeps: true,
        ..Double::default()
    };

    let resident = Resident::open(config, remote::NativeStore::new(store), host, |_| {}).unwrap();

    block_on(resident.close()).unwrap();
    assert!(matches!(
        block_on(resident.identity()),
        Err(RemoteError::Closed | RemoteError::Exited(_))
    ));
}
