#![cfg(target_arch = "wasm32")]
//! The browser transport the resident remote actor drives: a socket, an uploader, and a clock,
//! each a threadsafe call back into the worker.

use std::time::{Duration, Instant};

use futures_util::future::{BoxFuture, FutureExt};
use napi::bindgen_prelude::{Promise, Uint8Array};
use napi::threadsafe_function::{ErrorStrategy, ThreadsafeFunction, ThreadsafeFunctionCallMode};
use remote::{
    transport::{ConnectRequest, TransportEvent},
    upload::{RemoteUploadFuture, RemoteUploadReceipt, RemoteUploadRequest, RemoteUploader},
    HostIngressReceiver, RemoteClock, RemoteError, RemoteResult, RemoteTransport,
};

use crate::remote::{
    JsRemoteArmWake, JsRemoteConnect, JsRemoteSend, JsRemoteSleep, JsRemoteUpload,
    JsRemoteUploadReceipt,
};

#[cfg(target_arch = "wasm32")]
pub(crate) struct NapiBrowserTransport {
    arm_wake: ThreadsafeFunction<JsRemoteArmWake, ErrorStrategy::Fatal>,
    close: ThreadsafeFunction<(), ErrorStrategy::Fatal>,
    connect: ThreadsafeFunction<JsRemoteConnect, ErrorStrategy::Fatal>,
    send: ThreadsafeFunction<JsRemoteSend, ErrorStrategy::Fatal>,
    signals: HostIngressReceiver,
    sleep: ThreadsafeFunction<JsRemoteSleep, ErrorStrategy::Fatal>,
}

#[cfg(target_arch = "wasm32")]
impl NapiBrowserTransport {
    pub(crate) fn new(
        arm_wake: ThreadsafeFunction<JsRemoteArmWake, ErrorStrategy::Fatal>,
        close: ThreadsafeFunction<(), ErrorStrategy::Fatal>,
        connect: ThreadsafeFunction<JsRemoteConnect, ErrorStrategy::Fatal>,
        send: ThreadsafeFunction<JsRemoteSend, ErrorStrategy::Fatal>,
        signals: HostIngressReceiver,
        sleep: ThreadsafeFunction<JsRemoteSleep, ErrorStrategy::Fatal>,
    ) -> Self {
        Self {
            arm_wake,
            close,
            connect,
            send,
            signals,
            sleep,
        }
    }

    async fn host_sleep(
        sleep: ThreadsafeFunction<JsRemoteSleep, ErrorStrategy::Fatal>,
        timeout_ms: u32,
    ) -> RemoteResult<()> {
        let promise: Promise<()> = sleep
            .call_async(JsRemoteSleep { timeout_ms })
            .await
            .map_err(|e| RemoteError::Transport(e.to_string()))?;
        promise
            .await
            .map_err(|e| RemoteError::Transport(e.to_string()))
    }

    async fn send_message(&self, message: convex_sync_types::ClientMessage) -> RemoteResult<()> {
        let json = serde_json::Value::try_from(message)
            .map_err(|e| RemoteError::Protocol(e.to_string()))?;
        self.call_send(json.to_string()).await
    }

    async fn call_send(&self, message: String) -> RemoteResult<()> {
        let promise: Promise<()> = self
            .send
            .call_async(JsRemoteSend { message })
            .await
            .map_err(|e| RemoteError::Transport(e.to_string()))?;
        promise
            .await
            .map_err(|e| RemoteError::Transport(e.to_string()))
    }
}

#[cfg(target_arch = "wasm32")]
impl RemoteTransport for NapiBrowserTransport {
    type Connect<'a> = BoxFuture<'a, RemoteResult<()>>;
    type SendMessage<'a> = BoxFuture<'a, RemoteResult<()>>;
    type Receive<'a> = BoxFuture<'a, RemoteResult<TransportEvent>>;
    type Close<'a> = BoxFuture<'a, RemoteResult<()>>;

    fn connect(&mut self, request: ConnectRequest) -> Self::Connect<'_> {
        async move {
            let promise: Promise<()> = self
                .connect
                .call_async(JsRemoteConnect {
                    url: request.sync_url.to_string(),
                })
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            promise
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            self.signals.reset();
            let connect = convex_sync_types::ClientMessage::Connect {
                session_id: request.session_id,
                connection_count: request.connection_count,
                last_close_reason: request.last_close_reason,
                max_observed_timestamp: request.max_observed_timestamp,
                client_ts: request.client_ts,
            };
            self.send_message(connect).await
        }
        .boxed()
    }

    fn send(&mut self, message: convex_sync_types::ClientMessage) -> Self::SendMessage<'_> {
        async move { self.send_message(message).await }.boxed()
    }

    /// The bounded foreground read: the same ingress channel, given up on once the host reports
    /// that `timeout` has elapsed.
    fn receive(&mut self, timeout: Duration) -> Self::Receive<'_> {
        let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        let sleep = Self::host_sleep(self.sleep.clone(), timeout_ms);
        async move {
            if let Some(event) = self.signals.try_next_event() {
                return event;
            }
            let waited = std::pin::pin!(self.signals.next_event());
            match futures_util::future::select(waited, std::pin::pin!(sleep)).await {
                futures_util::future::Either::Left((event, _)) => event,
                futures_util::future::Either::Right((slept, _)) => {
                    slept.map(|()| TransportEvent::Timeout)
                }
            }
        }
        .boxed()
    }

    fn receive_wait(&mut self) -> Self::Receive<'_> {
        async move { self.signals.next_event().await }.boxed()
    }

    fn arm_wake(&mut self, delay: Duration) {
        let delay_ms = u32::try_from(delay.as_millis()).unwrap_or(u32::MAX);
        let _ = self.arm_wake.call(
            JsRemoteArmWake { delay_ms },
            ThreadsafeFunctionCallMode::NonBlocking,
        );
    }

    fn close(&mut self) -> Self::Close<'_> {
        async move {
            self.signals.reset();
            let promise: Promise<()> = self
                .close
                .call_async(())
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            promise
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))
        }
        .boxed()
    }
}

/// Browser remote uploader bridge. The WASM driver's `drain_uploads` claims a pending upload,
/// resolves an upload URL through the `embedded:upload` mutation, then routes the blob transfer
/// back to the worker host through this callback. The host POSTs the bytes (or, in tests, loops
/// them straight into the local upload path) and returns the hosted storage id.
#[cfg(target_arch = "wasm32")]
pub(crate) struct NapiBrowserUploader {
    upload: ThreadsafeFunction<JsRemoteUpload, ErrorStrategy::Fatal>,
}

#[cfg(target_arch = "wasm32")]
impl NapiBrowserUploader {
    pub(crate) fn new(upload: ThreadsafeFunction<JsRemoteUpload, ErrorStrategy::Fatal>) -> Self {
        Self { upload }
    }
}

#[cfg(target_arch = "wasm32")]
impl RemoteUploader for NapiBrowserUploader {
    fn upload(&mut self, request: RemoteUploadRequest) -> RemoteUploadFuture<'_> {
        async move {
            let args = JsRemoteUpload {
                bytes: Uint8Array::new(request.bytes),
                content_type: request.content_type,
                local_storage_id: request.local_storage_id,
                sha256: request.sha256,
                size: remote::Number::encode(request.size),
                upload_url: request.upload_url,
            };
            let promise: Promise<JsRemoteUploadReceipt> = self
                .upload
                .call_async(args)
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            let receipt = promise
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            Ok(RemoteUploadReceipt {
                storage_id: receipt.storage_id,
            })
        }
        .boxed()
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) struct NapiRemoteClock {
    origin: Instant,
}

#[cfg(target_arch = "wasm32")]
impl NapiRemoteClock {
    pub(crate) fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl RemoteClock for NapiRemoteClock {
    fn monotonic_ms(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn now_ms(&self) -> RemoteResult<i64> {
        let wall = storage::clock::wall_ms()
            .map_err(|e| RemoteError::Protocol(format!("host wall clock unavailable: {e}")))?;
        Ok(remote::Number::decode(wall.floor())
            .filter(|millis| *millis >= 0)
            .unwrap_or(0))
    }
}
