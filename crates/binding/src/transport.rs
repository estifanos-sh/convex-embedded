//! The replication client's socket, uploader and downloader, each a call to its host: the browser worker's,
//! the Node and Bun addon's JavaScript, or the mobile bridge's. What the host's socket receives
//! returns through the actor's [`HostIngress`](remote::HostIngress).

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::{select, BoxFuture, Either, FutureExt};
use remote::{
    download::{RemoteDownloadFuture, RemoteDownloader},
    sync::ClientMessage,
    transport::{ConnectRequest, TransportEvent},
    upload::{RemoteUploadFuture, RemoteUploadReply, RemoteUploadRequest, RemoteUploader},
    HostIngressReceiver, RemoteError, RemoteResult, RemoteTransport,
};

use crate::{Failure, Host, HostPort, Outbox, Upload};

#[cold]
#[inline(never)]
fn transport(Failure(message): Failure) -> RemoteError {
    RemoteError::Transport(message)
}

fn millis(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

pub struct Transport<P> {
    host: Host<P>,
    signals: HostIngressReceiver,
    outbox: Arc<Outbox>,
}

impl<P> Transport<P> {
    /// The actor's socket over `port`, its frames arriving on `signals` and the wakes it arms
    /// leaving through `outbox`.
    pub const fn new(port: P, signals: HostIngressReceiver, outbox: Arc<Outbox>) -> Self {
        Self {
            host: Host { port },
            signals,
            outbox,
        }
    }
}

impl<P: HostPort + Send + Sync> RemoteTransport for Transport<P> {
    fn connect(&mut self, request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        let url = request.sync_url.clone();
        let header = request.convex_client_header.clone();
        let connect = ClientMessage::Connect {
            session_id: request.session_id,
            connection_count: request.connection_count,
            last_close_reason: request.last_close_reason,
            max_observed_timestamp: request.max_observed_timestamp,
            client_ts: request.client_ts,
        }
        .encode();
        async move {
            self.host
                .connect(&url, header.as_ref())
                .await
                .map_err(transport)?;
            self.signals.reset();
            self.host.send(&connect).await.map_err(transport)
        }
        .boxed()
    }

    fn send(&mut self, message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        let message = message.encode();
        async move { self.host.send(&message).await.map_err(transport) }.boxed()
    }

    /// The bounded foreground read: the same ingress channel, given up on once the host reports
    /// that `timeout` has elapsed. Like every read of it, it waits for the outbox to be quiet
    /// first ([`Outbox::quiet`]); a frame left waiting meanwhile keeps the deadline from reading
    /// as silence ([`Self::pending`]).
    fn receive(&mut self, timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        async move {
            let Self {
                host,
                signals,
                outbox,
            } = self;
            if outbox.quiet().now_or_never().is_some() {
                if let Some(event) = signals.try_next_event() {
                    return event;
                }
            }
            let waited = std::pin::pin!(async {
                outbox.quiet().await;
                signals.next_event().await
            });
            let slept = std::pin::pin!(host.sleep(millis(timeout)));
            match select(waited, slept).await {
                Either::Left((event, _)) => event,
                Either::Right((slept, _)) => {
                    slept.map(|()| TransportEvent::Timeout).map_err(transport)
                }
            }
        }
        .boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        async move {
            self.outbox.quiet().await;
            self.signals.next_event().await
        }
        .boxed()
    }

    fn arm_wake(&mut self, delay: Duration) {
        self.outbox.arm(millis(delay));
    }

    fn pending(&self) -> bool {
        self.signals.pending()
    }

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        async move {
            self.signals.reset();
            self.host.close().await.map_err(transport)
        }
        .boxed()
    }
}

/// The driver's upload lane claims a pending upload and reserves it through the push endpoint,
/// which answers its upload URL; the host POSTs the content's bytes, read a chunk at a time (or,
/// in the browser's tests, loops them into the local upload path), and answers the response's
/// status and body, which the lane decodes.
pub struct Uploader<P> {
    host: Host<P>,
}

impl<P> Uploader<P> {
    pub const fn new(port: P) -> Self {
        Self {
            host: Host { port },
        }
    }
}

impl<P: HostPort + Clone + Send + Sync + 'static> RemoteUploader for Uploader<P> {
    fn upload(&mut self, request: RemoteUploadRequest) -> RemoteUploadFuture<'static> {
        let upload = Upload {
            content: i64::try_from(request.content).unwrap_or(i64::MAX),
            size: request.size,
            content_type: request.content_type,
            upload_url: request.upload_url,
        };
        let host = Host {
            port: self.host.port.clone(),
        };
        async move {
            let reply = host.upload(&upload).await.map_err(transport)?;
            Ok(RemoteUploadReply {
                status: reply.status,
                body: reply.body,
            })
        }
        .boxed()
    }
}

/// The driver's download lane hands the host the URL the deployment answered for a file a held
/// page names and a stage; the host appends the body to the stage and answers the status, and
/// the lane checks what the stage holds before the store installs it.
pub struct Downloader<P> {
    host: Host<P>,
}

impl<P> Downloader<P> {
    pub const fn new(port: P) -> Self {
        Self {
            host: Host { port },
        }
    }
}

impl<P: HostPort + Clone + Send + Sync + 'static> RemoteDownloader for Downloader<P> {
    fn download(&mut self, url: String, stage: u64, chunk: u32) -> RemoteDownloadFuture<'static> {
        let stage = i64::try_from(stage).unwrap_or(i64::MAX);
        let host = Host {
            port: self.host.port.clone(),
        };
        async move { host.download(&url, stage, chunk).await.map_err(transport) }.boxed()
    }
}
