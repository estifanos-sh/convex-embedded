//! The replication client of a host that runs its own socket (the Node and Bun addon, the mobile
//! bridge): the actor alone on a thread of its own, its I/O a call to the host, and what the
//! host's socket and timers produce handed back through its ingress.

use std::future::Future;
use std::sync::Arc;

use remote::{
    executor, HostIngress, RemoteConfig, RemoteDriver, RemoteEnd, RemoteError, RemoteHandle,
    RemoteResult, RemoteScope, RemoteStore, RemoteTick, SystemClock,
};

use crate::transport::{Downloader, Transport, Uploader};
use crate::{Failure, Host, HostPort, Outbox};

#[derive(Clone)]
pub struct Resident {
    ingress: Arc<HostIngress>,
    handle: RemoteHandle,
    end: RemoteEnd,
}

impl Resident {
    /// Starts the actor. It hands every tick it settles to the host through its outbox; `exit`
    /// sees the error it ended with, if any, and answers a tick the host must see of it.
    pub fn open<P>(
        config: RemoteConfig,
        store: impl RemoteStore + Send + 'static,
        port: P,
        exit: impl FnOnce(&RemoteError) -> Option<RemoteTick> + Send + 'static,
    ) -> Result<Self, Failure>
    where
        P: HostPort + Clone + Send + Sync + 'static,
    {
        let (ingress, signals) = HostIngress::new();
        let outbox = Outbox::new();
        let driver = RemoteDriver::open(
            config,
            store,
            Transport::new(port.clone(), signals, Arc::clone(&outbox)),
            SystemClock::default(),
            Uploader::new(port.clone()),
            Downloader::new(port.clone()),
        );
        let resident = Self {
            ingress: Arc::new(ingress),
            handle: driver.handle(),
            end: driver.end(),
        };
        outbox.deliver(Host { port });
        std::thread::Builder::new()
            .name("convex-embedded-remote".to_owned())
            .spawn(move || {
                let observe = |tick: RemoteTick| outbox.tick(tick);
                if let Err(error) = executor::block_on(driver.run(observe)) {
                    if let Some(tick) = exit(&error) {
                        outbox.tick(tick);
                    }
                }
                outbox.close();
            })
            .map_err(|error| {
                Failure(format!(
                    "[convex-embedded:EMBEDDED_RUNTIME] failed to spawn the remote thread: {error}"
                ))
            })?;
        Ok(resident)
    }

    /// Offers the actor one frame its host's socket received, answering once the actor has taken
    /// it ([`HostIngress::frame`]); `false` means the host must fail its own input.
    pub fn frame(&self, message: String) -> impl Future<Output = bool> + Send + 'static {
        self.ingress.frame(message)
    }

    /// [`Self::frame`] for a socket thread of the host's own, waiting on it.
    #[must_use]
    pub fn frame_blocking(&self, message: String) -> bool {
        self.ingress.frame_blocking(message)
    }

    pub fn closed(&self, reason: String) {
        self.ingress.closed(reason);
    }

    pub fn wake(&self) {
        self.ingress.wake();
    }

    pub fn online(&self) {
        self.ingress.online();
    }

    /// One convergence pull: waits on the deployment for what the scope owes.
    pub async fn pull(&self) -> RemoteResult<RemoteTick> {
        self.handle.pull_once().await
    }

    pub async fn identity(&self) -> RemoteResult<remote::AcceptedIdentity> {
        self.handle.identity().await
    }

    pub async fn scope_write(&self, scope: RemoteScope) -> RemoteResult<()> {
        self.handle.scope_write(scope).await
    }

    /// Closes the actor and answers once it has ended, with the error it ended with.
    pub async fn close(&self) -> RemoteResult<()> {
        let closed = match self.handle.close().await {
            Err(RemoteError::Closed | RemoteError::Exited(_)) => Ok(()),
            result => result,
        };
        self.end.finished().await?;
        closed
    }
}
