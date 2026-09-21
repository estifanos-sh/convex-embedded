#![cfg(target_arch = "wasm32")]
//! The browser transport the resident remote actor drives: a socket and an uploader, each a
//! threadsafe call back into the worker.

use std::time::Duration;

use futures_util::future::{BoxFuture, FutureExt};
use napi::bindgen_prelude::{Promise, Uint8Array};
use napi::threadsafe_function::{ErrorStrategy, ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi::{JsFunction, JsObject};
use remote::{
    transport::{ConnectRequest, TransportEvent},
    upload::{RemoteUploadFuture, RemoteUploadReceipt, RemoteUploadRequest, RemoteUploader},
    HostIngressReceiver, RemoteError, RemoteResult, RemoteTransport,
};

use crate::remote::{
    JsRemoteArmWake, JsRemoteConnect, JsRemoteSend, JsRemoteSleep, JsRemoteUpload,
    JsRemoteUploadReceipt,
};

fn threadsafe<T: 'static>(
    transport: &JsObject,
    name: &str,
) -> napi::Result<ThreadsafeFunction<T, ErrorStrategy::Fatal>>
where
    T: napi::bindgen_prelude::ToNapiValue,
{
    let function: JsFunction = transport.get_named_property(name)?;
    function.create_threadsafe_function(0, |ctx| Ok(vec![ctx.value]))
}

async fn call<T: 'static>(
    function: &ThreadsafeFunction<T, ErrorStrategy::Fatal>,
    value: T,
) -> RemoteResult<()> {
    let promise: Promise<()> = function
        .call_async(value)
        .await
        .map_err(|e| RemoteError::Transport(e.to_string()))?;
    promise
        .await
        .map_err(|e| RemoteError::Transport(e.to_string()))
}

pub(crate) struct NapiBrowserTransport {
    arm_wake: ThreadsafeFunction<JsRemoteArmWake, ErrorStrategy::Fatal>,
    close: ThreadsafeFunction<(), ErrorStrategy::Fatal>,
    connect: ThreadsafeFunction<JsRemoteConnect, ErrorStrategy::Fatal>,
    send: ThreadsafeFunction<JsRemoteSend, ErrorStrategy::Fatal>,
    signals: HostIngressReceiver,
    sleep: ThreadsafeFunction<JsRemoteSleep, ErrorStrategy::Fatal>,
}

impl NapiBrowserTransport {
    /// The transport over the host object's `armWake`, `close`, `connect`, `send`, and `sleep`.
    pub(crate) fn new(transport: &JsObject, signals: HostIngressReceiver) -> napi::Result<Self> {
        let close: JsFunction = transport.get_named_property("close")?;
        Ok(Self {
            arm_wake: threadsafe(transport, "armWake")?,
            close: close.create_threadsafe_function(0, |_| Ok(Vec::<()>::new()))?,
            connect: threadsafe(transport, "connect")?,
            send: threadsafe(transport, "send")?,
            signals,
            sleep: threadsafe(transport, "sleep")?,
        })
    }

    async fn send_message(&self, message: convex_sync_types::ClientMessage) -> RemoteResult<()> {
        let json = serde_json::Value::try_from(message)
            .map_err(|e| RemoteError::Protocol(e.to_string()))?;
        call(
            &self.send,
            JsRemoteSend {
                message: json.to_string(),
            },
        )
        .await
    }
}

impl RemoteTransport for NapiBrowserTransport {
    fn connect(&mut self, request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        async move {
            call(
                &self.connect,
                JsRemoteConnect {
                    url: request.sync_url.to_string(),
                },
            )
            .await?;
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

    fn send(
        &mut self,
        message: convex_sync_types::ClientMessage,
    ) -> BoxFuture<'_, RemoteResult<()>> {
        async move { self.send_message(message).await }.boxed()
    }

    /// The bounded foreground read: the same ingress channel, given up on once the host reports
    /// that `timeout` has elapsed.
    fn receive(&mut self, timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        let sleep = self.sleep.clone();
        async move {
            if let Some(event) = self.signals.try_next_event() {
                return event;
            }
            let waited = std::pin::pin!(self.signals.next_event());
            let slept = std::pin::pin!(call(&sleep, JsRemoteSleep { timeout_ms }));
            match futures_util::future::select(waited, slept).await {
                futures_util::future::Either::Left((event, _)) => event,
                futures_util::future::Either::Right((slept, _)) => {
                    slept.map(|()| TransportEvent::Timeout)
                }
            }
        }
        .boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        async move { self.signals.next_event().await }.boxed()
    }

    fn arm_wake(&mut self, delay: Duration) {
        let delay_ms = u32::try_from(delay.as_millis()).unwrap_or(u32::MAX);
        let _ = self.arm_wake.call(
            JsRemoteArmWake { delay_ms },
            ThreadsafeFunctionCallMode::NonBlocking,
        );
    }

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        async move {
            self.signals.reset();
            call(&self.close, ()).await
        }
        .boxed()
    }
}

/// Browser remote uploader bridge. The driver's upload lane claims a pending upload, resolves an
/// upload URL through the `embedded:upload` mutation, then routes the blob transfer back to the
/// worker host through this callback. The host POSTs the bytes (or, in tests, loops them straight
/// into the local upload path) and returns the hosted storage id.
pub(crate) struct NapiBrowserUploader {
    upload: ThreadsafeFunction<JsRemoteUpload, ErrorStrategy::Fatal>,
}

impl NapiBrowserUploader {
    pub(crate) fn new(transport: &JsObject) -> napi::Result<Self> {
        Ok(Self {
            upload: threadsafe(transport, "upload")?,
        })
    }
}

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
