//! Seams `tests/driver` drives the actor through: its bounds, and the lane steps a turn composes.

use std::{sync::Arc, time::Duration};

use crate::channel::Receiver;
use storage::EmbeddedStore;

use super::{RemoteCommand, RemoteDriver, RemoteScope, RemoteSubscription, WriteAdmission};
use crate::{
    sync::{FunctionResult, SyncClient},
    RemotePending, RemoteResult, RemoteTick,
};

pub const MAX_CHECKPOINT_BYTES: usize = super::MAX_CHECKPOINT_BYTES;
pub const MAX_CHECKPOINT_CHUNK_BYTES: usize = super::MAX_CHECKPOINT_CHUNK_BYTES;
pub const MAX_CHECKPOINT_CHUNKS: usize = super::MAX_CHECKPOINT_CHUNKS;
pub const MAX_CONCURRENT_HISTORY_REQUESTS: usize = super::MAX_CONCURRENT_HISTORY_REQUESTS;
pub const PROGRESS_IDLE_MS: u64 = super::PROGRESS_IDLE_MS;
pub const REPLAY_INFLIGHT_LIMIT: usize = super::REPLAY_INFLIGHT_LIMIT;
pub const STALE_RESTARTS: usize = super::rows::STALE_RESTARTS;

pub fn remote_subscription_key(subscription: &RemoteSubscription) -> RemoteResult<String> {
    super::remote_subscription_key(subscription)
}

impl RemoteDriver {
    #[must_use]
    pub fn db(&self) -> Arc<EmbeddedStore> {
        self.session
            .store
            .embedded()
            .expect("driver tests run over the in-process store")
    }

    pub fn settle(&mut self) -> RemoteResult<RemoteTick> {
        self.pushes.settle(&mut self.session)
    }

    pub async fn dispatch(&mut self) -> RemoteResult<RemoteTick> {
        self.pushes.dispatch(&mut self.session).await
    }

    pub async fn receive_once(&mut self, timeout: Duration) -> RemoteResult<RemoteTick> {
        self.session.receive_once(&mut self.pushes, timeout).await
    }

    pub fn base(&mut self) -> &mut SyncClient {
        &mut self.session.base
    }

    pub async fn enqueue_result(
        &mut self,
        result: FunctionResult,
        subscription: &str,
    ) -> RemoteResult<RemoteTick> {
        self.subscriptions
            .enqueue_result(&mut self.session, &mut self.pushes, result, subscription)
            .await
    }

    pub fn resolve_attempts(&mut self) -> RemoteResult<()> {
        self.require_attempts_resolved()
    }

    pub fn read_pending(&self) -> RemoteResult<RemotePending> {
        self.pending_read()
    }

    pub fn release_tick(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        self.tick_release(tick)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn push_after_write<F>(&mut self, should_yield: &mut F) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        self.push_after_remote_write(should_yield).await
    }

    pub fn release_rebase_wait(&mut self) {
        self.release_unsatisfiable_rebase_wait();
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn finish_write(&mut self) -> RemoteResult<RemoteTick> {
        self.finish_active_write_before_replay().await
    }

    pub async fn command(
        &mut self,
        command: RemoteCommand,
        receiver: &Receiver<RemoteCommand>,
    ) -> RemoteResult<bool> {
        self.run_command(command, receiver).await
    }

    pub async fn drive_write(&mut self, admission: WriteAdmission) -> RemoteResult<RemoteTick> {
        self.drive_remote_write(admission).await
    }

    pub async fn ready<F>(
        &mut self,
        local_progress: bool,
        should_yield: F,
    ) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        self.pull_ready_interruptible(local_progress, should_yield)
            .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn pull<F>(&mut self, should_yield: F) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        self.pull_interruptible(should_yield).await
    }

    pub fn scope(&mut self, scope: RemoteScope) -> RemoteResult<()> {
        self.scope_write(scope)
    }

    pub async fn complete(
        &mut self,
        applied: Result<storage::RemotePageWriteResult, storage::StorageError>,
    ) -> RemoteResult<RemoteTick> {
        self.complete_write(applied).await
    }
}

/// Whether a tick carries anything an observer would be shown.
#[must_use]
pub fn observable(tick: &RemoteTick) -> bool {
    tick.has_observable_progress()
}
