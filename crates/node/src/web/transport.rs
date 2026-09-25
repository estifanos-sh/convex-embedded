//! The browser transport the resident remote actor drives: a socket and an uploader, each a call
//! to the worker's host.

use std::time::Duration;

use binding::Failure;
use futures_util::future::{BoxFuture, FutureExt};
use remote::{
    transport::{ConnectRequest, TransportEvent},
    upload::{RemoteUploadFuture, RemoteUploadReceipt, RemoteUploadRequest, RemoteUploader},
    HostIngressReceiver, RemoteError, RemoteResult, RemoteTransport,
};

use crate::web::host::Port;

#[cold]
#[inline(never)]
#[expect(
    clippy::needless_pass_by_value,
    reason = "passed as a fn item to Result::map_err, which hands over the error by value"
)]
fn transport(Failure(message): Failure) -> RemoteError {
    RemoteError::Transport(message)
}

pub(crate) struct Transport {
    host: binding::Host<Port>,
    signals: HostIngressReceiver,
}

impl Transport {
    pub(crate) fn new(signals: HostIngressReceiver) -> Self {
        Self {
            host: binding::Host { port: Port },
            signals,
        }
    }

    fn message(message: convex_sync_types::ClientMessage) -> RemoteResult<String> {
        serde_json::Value::try_from(message)
            .map(|json| json.to_string())
            .map_err(|e| RemoteError::Protocol(e.to_string()))
    }
}

impl RemoteTransport for Transport {
    fn connect(&mut self, request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        let url = request.sync_url.to_string();
        let connect = Self::message(convex_sync_types::ClientMessage::Connect {
            session_id: request.session_id,
            connection_count: request.connection_count,
            last_close_reason: request.last_close_reason,
            max_observed_timestamp: request.max_observed_timestamp,
            client_ts: request.client_ts,
        });
        async move {
            self.host.connect(&url).await.map_err(transport)?;
            self.signals.reset();
            self.host.send(&connect?).await.map_err(transport)
        }
        .boxed()
    }

    fn send(
        &mut self,
        message: convex_sync_types::ClientMessage,
    ) -> BoxFuture<'_, RemoteResult<()>> {
        let message = Self::message(message);
        async move { self.host.send(&message?).await.map_err(transport) }.boxed()
    }

    /// The bounded foreground read: the same ingress channel, given up on once the host reports
    /// that `timeout` has elapsed.
    fn receive(&mut self, timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        async move {
            if let Some(event) = self.signals.try_next_event() {
                return event;
            }
            let waited = std::pin::pin!(self.signals.next_event());
            let slept = std::pin::pin!(self.host.sleep(timeout_ms));
            match futures_util::future::select(waited, slept).await {
                futures_util::future::Either::Left((event, _)) => event,
                futures_util::future::Either::Right((slept, _)) => {
                    slept.map(|()| TransportEvent::Timeout).map_err(transport)
                }
            }
        }
        .boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        async move { self.signals.next_event().await }.boxed()
    }

    fn arm_wake(&mut self, delay: Duration) {
        self.host
            .arm_wake(u32::try_from(delay.as_millis()).unwrap_or(u32::MAX));
    }

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        async move {
            self.signals.reset();
            self.host.close().await.map_err(transport)
        }
        .boxed()
    }
}

/// Browser remote uploader bridge. The driver's upload lane claims a pending upload, resolves an
/// upload URL through the `embedded:upload` mutation, then routes the blob transfer back to the
/// worker host. The host POSTs the bytes (or, in tests, loops them straight into the local upload
/// path) and returns the hosted storage id.
pub(crate) struct Uploader {
    host: binding::Host<Port>,
}

impl Uploader {
    pub(crate) fn new() -> Self {
        Self {
            host: binding::Host { port: Port },
        }
    }
}

impl RemoteUploader for Uploader {
    fn upload(&mut self, request: RemoteUploadRequest) -> RemoteUploadFuture<'_> {
        let upload = binding::Upload {
            bytes: request.bytes,
            content_type: request.content_type,
            local_storage_id: request.local_storage_id,
            sha256: request.sha256,
            size: i64::try_from(request.size).unwrap_or(i64::MAX),
            upload_url: request.upload_url,
        };
        async move {
            let storage_id = self.host.upload(&upload).await.map_err(transport)?;
            Ok(RemoteUploadReceipt { storage_id })
        }
        .boxed()
    }
}
