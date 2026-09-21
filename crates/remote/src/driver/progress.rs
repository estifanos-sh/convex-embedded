//! The standalone consumed-progress report a push otherwise carries.

use convex::{base_client::FunctionResult, Value};
use storage::WIRE_ENDPOINT_PUSH;
use tokio::sync::oneshot;

use super::{dispatch::Pushes, session::function_result_error, InflightProgress, PROGRESS_IDLE_MS};
use crate::{
    protocol,
    store::{RemoteClock, RemoteStore},
    transport::RemoteTransport,
    upload::RemoteUploader,
    RemoteError, RemoteResult,
};

impl<T, S, C, U> Pushes<'_, T, S, C, U>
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
    pub(super) fn dispatch_progress(&mut self, idle_only: bool) -> RemoteResult<()> {
        if self.driver.inflight_progress.is_some() {
            return Ok(());
        }
        let consumed_seq = self.driver.store.remote().consumed_seq()?;
        if self
            .driver
            .last_reported_consumed_seq
            .is_some_and(|reported| reported >= consumed_seq)
        {
            return Ok(());
        }
        if idle_only
            && self.driver.last_push_settled_at.is_some_and(|settled_at| {
                self.driver.clock.monotonic_ms().saturating_sub(settled_at) < PROGRESS_IDLE_MS
            })
        {
            return Ok(());
        }
        let args = self
            .driver
            .replica()?
            .progress(consumed_seq, &self.driver.config.runtime)?;
        let (request_id, result) = self
            .driver
            .base
            .mutation_with_request_id(protocol::push_function()?.into_udf_path(), args);
        self.driver.inflight_progress = Some(InflightProgress {
            consumed_seq,
            request_id,
            result,
        });
        Ok(())
    }

    pub(super) fn settle_progress(&mut self) -> RemoteResult<()> {
        let Some(mut inflight) = self.driver.inflight_progress.take() else {
            return Ok(());
        };
        let result = match inflight.result.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => {
                self.driver.inflight_progress = Some(inflight);
                return Ok(());
            }
            Err(oneshot::error::TryRecvError::Closed) => {
                if self.driver.replay_lane.is_discarding() {
                    return Ok(());
                }
                return Err(RemoteError::Protocol(
                    "progress response channel closed".to_owned(),
                ));
            }
        };
        self.driver.mutation_ts.remove(&inflight.request_id);
        if !matches!(result, FunctionResult::Value(Value::Null)) {
            return Err(function_result_error(WIRE_ENDPOINT_PUSH, &result));
        }
        self.driver.last_reported_consumed_seq = Some(inflight.consumed_seq);
        Ok(())
    }

    /// Report the consumed sequence and wait for the deployment to take it. Only `close` affords
    /// this wait; a resident actor turn dispatches and moves on.
    pub(super) async fn await_progress(&mut self) -> RemoteResult<()> {
        self.driver.session().ensure_connected().await?;
        self.dispatch_progress(false)?;
        self.driver.session().flush_outbound().await?;
        let deadline = self
            .driver
            .deadline_after(self.driver.config.timing.operation_timeout);
        while self.driver.inflight_progress.is_some() {
            self.driver.ensure_before(deadline, "progress")?;
            let received = self
                .driver
                .session()
                .receive_once_before(deadline, "progress")
                .await?;
            self.driver.carry_tick(received);
            self.settle_progress()?;
        }
        Ok(())
    }
}
