//! The standalone consumed-progress report a push otherwise carries.

use convex::{base_client::FunctionResult, Value};
use storage::WIRE_ENDPOINT_PUSH;
use tokio::sync::oneshot;

use super::{session::function_result_error, InflightProgress, RemoteDriver, PROGRESS_IDLE_MS};
use crate::{
    protocol, push,
    store::{RemoteClock, RemoteStore},
    transport::RemoteTransport,
    upload::RemoteUploader,
    RemoteError, RemoteResult,
};

impl<T, S, C, U> RemoteDriver<T, S, C, U>
where
    T: RemoteTransport,
    S: RemoteStore,
    C: RemoteClock,
    U: RemoteUploader,
{
    /// Queue a consumed-progress report when the sequence moved since the last one landed.
    ///
    /// Pushes carry the sequence themselves, so this is only needed once the push lane is idle,
    /// and it goes out the way a push does: written to the socket here and settled by whichever
    /// later receive brings its response. An actor turn never waits on the deployment for it.
    pub(super) fn dispatch_consumed_progress(&mut self, idle_only: bool) -> RemoteResult<()> {
        if self.inflight_progress.is_some() {
            return Ok(());
        }
        let consumed_seq = self.store.remote_consumed_seq()?;
        if self
            .last_reported_consumed_seq
            .is_some_and(|reported| reported >= consumed_seq)
        {
            return Ok(());
        }
        if idle_only
            && self.last_push_settled_at.is_some_and(|settled_at| {
                self.clock.monotonic_ms().saturating_sub(settled_at) < PROGRESS_IDLE_MS
            })
        {
            return Ok(());
        }
        let replica_id = push::replica_id_hex(self.store.replica_id()?);
        let args = push::progress_args(&replica_id, consumed_seq, &self.config.runtime)?;
        let (request_id, result) = self
            .base
            .mutation_with_request_id(protocol::push_function()?.into_udf_path(), args);
        self.inflight_progress = Some(InflightProgress {
            consumed_seq,
            request_id,
            result,
        });
        Ok(())
    }

    pub(super) fn progress_settlement_write(&mut self) -> RemoteResult<()> {
        let Some(inflight) = self.inflight_progress.as_mut() else {
            return Ok(());
        };
        let result = match inflight.result.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => return Ok(()),
            Err(oneshot::error::TryRecvError::Closed) => {
                self.inflight_progress = None;
                if self.replay_lane.is_discarding() {
                    return Ok(());
                }
                return Err(RemoteError::Protocol(
                    "progress response channel closed".to_owned(),
                ));
            }
        };
        let inflight = self
            .inflight_progress
            .take()
            .expect("the settled progress report was just borrowed");
        self.mutation_ts.remove(&inflight.request_id);
        if !matches!(result, FunctionResult::Value(Value::Null)) {
            return Err(function_result_error(WIRE_ENDPOINT_PUSH, &result));
        }
        self.last_reported_consumed_seq = Some(inflight.consumed_seq);
        Ok(())
    }

    /// Report the consumed sequence and wait for the deployment to take it. Only `close` affords
    /// this wait; a resident actor turn dispatches and moves on.
    pub(super) async fn settle_consumed_progress(&mut self) -> RemoteResult<()> {
        self.ensure_connected().await?;
        self.dispatch_consumed_progress(false)?;
        self.flush_outbound().await?;
        let deadline = self.deadline_after(self.config.timing.operation_timeout);
        while self.inflight_progress.is_some() {
            self.ensure_before(deadline, "progress")?;
            let received = self.receive_once_before(deadline, "progress").await?;
            self.carry_tick(received);
            self.progress_settlement_write()?;
        }
        Ok(())
    }
}
