//! The push lane: what the durable replay queue sends, and how a hosted verdict settles the window.

use convex::{base_client::FunctionResult, Value};
use storage::{PushEnvelope, PushOutcome, PushResponse, WIRE_ENDPOINT_PUSH};
use tokio::sync::oneshot;
use uuid::Uuid;

use super::{
    session::function_result_error, InflightRemotePush, RemoteDocPush, RemoteDocPushState,
    RemoteDriver, ReplayLane, WriteAdmission, REPLAY_INFLIGHT_LIMIT,
};
use crate::codec;
use crate::{
    protocol,
    push::{PushEnvelopeWire as _, PushResponseWire as _},
    store::{RemoteClock, RemoteStore},
    transport::RemoteTransport,
    upload::RemoteUploader,
    RemoteError, RemoteResult, RemoteTick,
};

/// What the hosted push lane may start next, as decided by
/// [`Pushes::arbitrate_push_dispatch`].
enum PushDispatch {
    /// Nothing may be sent: the replay lane forbids extending the window, the window is full, or
    /// the durable queue holds nothing the window does not already cover.
    Hold,
    /// The durable prefix no longer matches the hosted window.
    Diverged,
    /// Send this suffix of the durable prefix, already bound to the current wire contract.
    Send(Vec<PushEnvelope>),
}

/// The push lane: queued envelopes to the hosted window, hosted verdicts to settlements, and the consumed-progress report.
pub(super) struct Pushes<'a, T: RemoteTransport, S, C, U> {
    pub(super) driver: &'a mut RemoteDriver<T, S, C, U>,
}

impl<T, S, C, U> Pushes<'_, T, S, C, U>
where
    T: RemoteTransport,
    S: RemoteStore,
    C: RemoteClock,
    U: RemoteUploader,
{
    pub(super) fn settle(&mut self) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        self.settle_progress()?;
        while let Some((inflight, result)) = self.remote_push_result_read()? {
            #[cfg(test)]
            self.driver
                .actor_trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push("settlement");
            if self.driver.replay_lane.is_discarding() {
                continue;
            }
            if inflight.direct && !matches!(result, FunctionResult::Value(_)) {
                self.driver.mutation_ts.remove(&inflight.request_id);
                self.settle_through_push(inflight)?;
                continue;
            }
            let settled_at = self.driver.clock.monotonic_ms();
            let hosted_ms = settled_at.saturating_sub(inflight.sent_at);
            tick.push_hosted_ms_max = tick.push_hosted_ms_max.max(hosted_ms);
            let committed_at = self.driver.mutation_ts.remove(&inflight.request_id);
            self.driver.last_push_settled_at = Some(settled_at);
            if matches!(result, FunctionResult::Value(_)) {
                self.driver.last_reported_consumed_seq = Some(
                    self.driver
                        .last_reported_consumed_seq
                        .map_or(inflight.consumed_seq, |seq| seq.max(inflight.consumed_seq)),
                );
            }
            if !self.remote_mutation_replay_write(&inflight.envelope, &result)? {
                self.remote_mutation_complete(
                    &inflight.envelope,
                    hosted_ms,
                    committed_at,
                    &result,
                    &mut tick,
                )?;
            }
        }
        if self.driver.inflight_remote_push.is_empty() {
            self.driver.replay_lane = self.driver.replay_lane.settle_window();
        }
        Ok(tick)
    }

    /// Re-send a failed direct replay through the push endpoint, which settles the failure. The
    /// re-sent request keeps its place at the window's front and its original dispatch time.
    fn settle_through_push(&mut self, inflight: InflightRemotePush) -> RemoteResult<()> {
        let args = inflight
            .envelope
            .args(&self.driver.replica()?, inflight.consumed_seq)?;
        let (request_id, result) = self
            .driver
            .base
            .mutation_with_request_id(protocol::push_function()?.into_udf_path(), args);
        self.driver
            .inflight_remote_push
            .push_front(InflightRemotePush {
                envelope: inflight.envelope,
                direct: false,
                request_id,
                result,
                sent_at: inflight.sent_at,
                consumed_seq: inflight.consumed_seq,
            });
        Ok(())
    }

    fn remote_push_result_read(
        &mut self,
    ) -> RemoteResult<Option<(InflightRemotePush, FunctionResult)>> {
        let Some(mut inflight) = self.driver.inflight_remote_push.pop_front() else {
            return Ok(None);
        };
        match inflight.result.try_recv() {
            Ok(result) => Ok(Some((inflight, result))),
            Err(oneshot::error::TryRecvError::Empty) => {
                self.driver.inflight_remote_push.push_front(inflight);
                Ok(None)
            }
            Err(oneshot::error::TryRecvError::Closed)
                if self.driver.replay_lane.is_discarding() =>
            {
                Ok(None)
            }
            Err(oneshot::error::TryRecvError::Closed) => Err(RemoteError::Protocol(
                "remote push response channel closed".to_owned(),
            )),
        }
    }

    fn remote_mutation_replay_write(
        &mut self,
        envelope: &PushEnvelope,
        result: &FunctionResult,
    ) -> RemoteResult<bool> {
        let Some(prior_outcome) = mutation_reuse_prior_outcome(result) else {
            return Ok(false);
        };
        if prior_outcome == PushOutcome::Applied || envelope.replay_id != envelope.mutation_id {
            return Err(function_result_error(WIRE_ENDPOINT_PUSH, result));
        }
        let replay_id = format!("replay:{}", Uuid::new_v4());
        self.driver.store.remote().replay().write(
            &envelope.mutation_id,
            envelope.commit_seq,
            &envelope.replay_id,
            &replay_id,
            self.driver.clock.now_ms()?,
        )?;
        // The prior attempt was terminal without applying app effects. Drain every request already
        // sent behind it, then prepare the unchanged durable mutation again under the persisted
        // replay id. Waiting for a changed pull result here can deadlock forever: a rejected
        // attempt has no hosted aftermath, so an unchanged live subscription emits no new
        // snapshot. A genuinely stale merge retry still receives the ordinary `rebase` outcome,
        // whose separate path waits for the authoritative page write.
        self.driver.replay_lane = self.driver.replay_lane.discard_window();
        Ok(true)
    }

    fn remote_mutation_complete(
        &mut self,
        envelope: &PushEnvelope,
        hosted_ms: u64,
        committed_at: Option<f64>,
        result: &FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let (settlement, outcome) = self.complete(
            envelope,
            result,
            RemoteTick::default(),
            hosted_ms,
            committed_at,
        )?;
        tick.merge(settlement);
        if self.driver.replay_lane.is_waiting_for_remote_write() {
            // A rebase leaves the current durable envelope at the queue front. Drain the
            // already-sent suffix before pulling and preparing it again; dropping those receivers
            // would let a late hosted result poison the next attempt.
            self.driver.replay_lane = self.driver.replay_lane.discard_window();
        } else if matches!(outcome, PushOutcome::Conflict | PushOutcome::Rejected) {
            self.driver.replay_lane = self.driver.replay_lane.invalidate_window();
        }
        Ok(())
    }

    /// Whether a replay is on the wire or still durable in the store, counted without hydrating any.
    pub(super) fn has_pending(&self) -> RemoteResult<bool> {
        Ok(!self.driver.inflight_remote_push.is_empty()
            || self.driver.store.remote().pending().read()?.mutations > 0)
    }

    /// Submit the dependency-ready durable replay prefix to Convex's ordered mutation queue.
    pub(crate) async fn doc_push(&mut self) -> RemoteResult<RemoteDocPush> {
        let mut tick = RemoteTick::default();
        // A browser pull may yield to this foreground request immediately after consuming the
        // rebase settlement, before it queues the changed subscription result. Reconcile that
        // deferred result here. Otherwise every later pull can observe only a transport timeout
        // while the rebase wait permanently rejects the retained envelope.
        if self.driver.replay_lane.is_waiting_for_remote_write() {
            tick.merge(
                self.driver
                    .subscriptions()
                    .queue_changed_results(WriteAdmission::Next)
                    .await?,
            );
            tick.merge(self.driver.drive_remote_write(WriteAdmission::Next).await?);
            self.release_unsatisfiable_rebase_wait();
        }
        if self.driver.replay_lane.is_waiting_for_remote_write() {
            self.driver.tick_release(&mut tick)?;
            return Ok(RemoteDocPush {
                state: RemoteDocPushState::Blocked,
                tick,
            });
        }
        tick.merge(
            self.driver
                .subscriptions()
                .finish_active_write_before_replay()
                .await?,
        );
        tick.merge(self.dispatch_ready().await?);
        self.driver.tick_release(&mut tick)?;
        Ok(RemoteDocPush {
            state: self.push_queue_state()?,
            tick,
        })
    }

    /// Decide what the hosted push lane may start next.
    ///
    /// The lane state, the durable queue, and the window already in flight all meet here and
    /// nowhere else, so the queue is read exactly once per decision and there is no remembered
    /// answer to invalidate. Reads only: every consequence is applied by
    /// [`Self::dispatch_ready_remote_pushes`].
    fn arbitrate_push_dispatch(&self) -> RemoteResult<PushDispatch> {
        match self.driver.replay_lane {
            ReplayLane::Ready => {}
            ReplayLane::Invalidated if self.driver.inflight_remote_push.is_empty() => {}
            ReplayLane::Invalidated
            | ReplayLane::Discarding
            | ReplayLane::RebaseWait
            | ReplayLane::RebaseWaitDiscarding => return Ok(PushDispatch::Hold),
        }
        let hosted = self
            .driver
            .inflight_remote_push
            .iter()
            .map(|inflight| {
                (
                    inflight.envelope.mutation_id.as_str(),
                    inflight.envelope.commit_seq,
                )
            })
            .collect::<Vec<_>>();
        if hosted.len() >= REPLAY_INFLIGHT_LIMIT {
            return Ok(PushDispatch::Hold);
        }
        let mut queued = self
            .driver
            .store
            .remote()
            .envelope()
            .list(REPLAY_INFLIGHT_LIMIT)?
            .into_iter()
            .map(|json| PushEnvelope::decode(&json))
            .collect::<RemoteResult<Vec<_>>>()?;
        for (queued, (mutation_id, commit_seq)) in queued.iter().zip(&hosted) {
            if queued.mutation_id != *mutation_id || queued.commit_seq != *commit_seq {
                return Ok(PushDispatch::Diverged);
            }
        }
        if queued.len() <= hosted.len() {
            return Ok(PushDispatch::Hold);
        }
        let mut ready = queued.split_off(hosted.len());
        ready.truncate(REPLAY_INFLIGHT_LIMIT - hosted.len());
        for envelope in &mut ready {
            self.prepare_transport_runtime(envelope)?;
        }
        Ok(PushDispatch::Send(ready))
    }

    pub(super) async fn dispatch_ready(&mut self) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let ready = match self.arbitrate_push_dispatch()? {
            PushDispatch::Hold => return Ok(tick),
            PushDispatch::Diverged => {
                // A local commit can make the durable prefix change while an older window is
                // already hosted (for example, a store whose commit-sequence cache was
                // seeded below a retained push envelope). Keep every durable envelope, drain the
                // original receivers without adopting their out-of-order results, then replay the
                // stable durable order. Their persisted replay IDs make any hosted success return
                // the same cached settlement rather than execute twice.
                self.driver.replay_lane = self.driver.replay_lane.discard_window();
                return Ok(tick);
            }
            PushDispatch::Send(ready) => ready,
        };
        let replica = self.driver.replica()?;
        let consumed_seq = self.driver.store.remote().consumed_seq()?;
        tick.sent += self.driver.session().ensure_connected().await?;
        for mut envelope in ready {
            if !self.prepare_pending_envelope(&mut envelope)? {
                break;
            }
            let (path, args) = envelope.direct_args(&replica, consumed_seq)?;
            let (request_id, result) = self.driver.base.mutation_with_request_id(path, args);
            self.driver
                .inflight_remote_push
                .push_back(InflightRemotePush {
                    envelope: Box::new(envelope),
                    direct: true,
                    request_id,
                    result,
                    sent_at: self.driver.clock.monotonic_ms(),
                    consumed_seq,
                });
            tick.push_attempted += 1;
        }
        tick.sent += self.driver.session().flush_outbound().await?;
        Ok(tick)
    }

    fn prepare_transport_runtime(&self, envelope: &mut PushEnvelope) -> RemoteResult<()> {
        let queued = &envelope.runtime;
        let current = &self.driver.config.runtime;
        if queued.contract_id != current.contract_id {
            return Err(RemoteError::DeploymentMismatch(format!(
                "queued mutation {} uses wire contract {} (this app uses {}); local data was preserved, so update the app before replaying it",
                envelope.mutation_id, queued.contract_id, current.contract_id
            )));
        }
        envelope.runtime.clone_from(current);
        Ok(())
    }

    fn prepare_pending_envelope(&self, envelope: &mut PushEnvelope) -> RemoteResult<bool> {
        if !self.map_id_paths_to_hosted(&mut envelope.args, &envelope.id_paths)? {
            return Ok(false);
        }
        for base in &mut envelope.read_set {
            match base {
                storage::BaseVersion::Point {
                    table,
                    id,
                    version,
                    content_hash,
                    merge,
                } => {
                    let local_id = self.local_id_of(table, id)?;
                    if let Some(projection) =
                        self.driver.store.remote().doc().read(table, &local_id)?
                    {
                        if projection.server_base.as_deref() == Some(content_hash.as_str())
                            && projection.logical_clock.is_finite()
                            && projection.logical_clock > *version
                        {
                            *version = projection.logical_clock;
                        }
                    }
                    self.refresh_merge_witnesses(table, &local_id, merge)?;
                    if let Some(hosted) = self.hosted_id_of(&local_id)? {
                        *id = hosted;
                    }
                }
                storage::BaseVersion::Range(range) => {
                    for member in &mut range.members {
                        if let Some(hosted) = self.hosted_id_of(member)? {
                            *member = hosted;
                        } else if is_unresolved_local_id(member) {
                            return Ok(false);
                        }
                    }
                    if range.members.len() != range.member_hashes.len() {
                        return Err(RemoteError::Protocol(
                            "range witness member hashes are incomplete".to_owned(),
                        ));
                    }
                    let digest = range
                        .members
                        .iter()
                        .zip(range.member_hashes.iter())
                        .map(|(id, hash)| serde_json::json!({ "id": id, "hash": hash }))
                        .collect::<Vec<_>>();
                    range.members_hash = codec::sha256_value(&serde_json::Value::Array(digest))?;
                }
            }
        }
        self.prepare_merge_effects(&mut envelope.merge)?;
        for checkpoint in &mut envelope.revision_checkpoints {
            let snapshots = self
                .driver
                .store
                .merge()
                .materialization()
                .read(&checkpoint.table, &checkpoint.row_id)?;
            if !snapshots.is_empty() {
                checkpoint.snapshots = snapshots;
            }
        }
        let mut after_images = Vec::with_capacity(envelope.after_images.len());
        for mut candidate in envelope.after_images.drain(..) {
            if let Some(hosted) = self.hosted_id_of(&candidate.row_id)? {
                candidate.row_id = hosted;
            } else if is_unresolved_local_id(&candidate.row_id) {
                continue;
            }
            after_images.push(candidate);
        }
        envelope.after_images = after_images;
        Ok(true)
    }

    /// Re-witness a point read's merge fields from the local manifest at dispatch.
    ///
    /// A witness states what this replica had integrated for the field when the group was
    /// authored; the hosted replay rebases when a foreign effect sits past it. The group itself
    /// never changes, but after a rebase the page write that released the wait has integrated that
    /// effect here, and the manifest's accepted cursor now names it. Sending the authored cursor
    /// again could only rebase again, so the witness follows the manifest. The manifest only ever
    /// advances through applied pulls and settlements, so this never regresses a witness.
    fn refresh_merge_witnesses(
        &self,
        table: &str,
        local_id: &str,
        witnesses: &mut [storage::MergeReadWitness],
    ) -> RemoteResult<()> {
        for witness in witnesses {
            let Some(manifest) = self
                .driver
                .store
                .merge()
                .manifest()
                .read(&storage::FieldAt::new(table, local_id, &witness.field))?
            else {
                continue;
            };
            if manifest.epoch < witness.epoch {
                continue;
            }
            if manifest.epoch == witness.epoch && manifest.accepted_cursor.is_none() {
                continue;
            }
            witness.epoch = manifest.epoch;
            witness.cursor = manifest.accepted_cursor;
        }
        Ok(())
    }

    fn prepare_merge_effects(&self, effects: &mut [storage::MergeEffect]) -> RemoteResult<()> {
        for effect in effects {
            let local_id = self.local_id_of(&effect.table, &effect.row_id)?;
            if codec::sha256_hex(&effect.payload) != effect.hash {
                return Err(RemoteError::Protocol(
                    "queued merge effect payload hash does not match its reference".to_owned(),
                ));
            }
            if let Some(hosted) = self.hosted_id_of(&local_id)? {
                effect.row_id = hosted;
            }
        }
        Ok(())
    }

    pub(super) fn queued_envelope(&self) -> RemoteResult<Option<PushEnvelope>> {
        self.driver
            .store
            .remote()
            .envelope()
            .list(1)?
            .into_iter()
            .next()
            .map(|json| PushEnvelope::decode(&json))
            .transpose()
    }

    fn map_id_paths_to_hosted(
        &self,
        args: &mut serde_json::Value,
        paths: &[String],
    ) -> RemoteResult<bool> {
        for path in paths {
            let value = args.pointer_mut(path).ok_or_else(|| {
                RemoteError::Protocol(format!(
                    "validator-derived argument path is missing: {path}"
                ))
            })?;
            let text = value.as_str().ok_or_else(|| {
                RemoteError::Protocol(format!("validator-derived ID path is not a string: {path}"))
            })?;
            if let Some(hosted) = self.hosted_id_of(text)? {
                *value = serde_json::Value::String(hosted);
            } else if is_unresolved_local_id(text) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The hosted id a local `table|suffix` id maps to, or `None` when the string
    /// is not an id-map entry (fresh insert, opaque scalar, non-id text).
    pub(super) fn hosted_id_of(&self, text: &str) -> RemoteResult<Option<String>> {
        let Some((table, suffix)) = text.split_once('|') else {
            return Ok(None);
        };
        if suffix.is_empty() || !is_local_id_table(table) {
            return Ok(None);
        }
        Ok(self
            .driver
            .store
            .id()
            .read(table, text)?
            .and_then(|mapping| mapping.convex_id().map(str::to_owned)))
    }

    fn local_id_of(&self, table: &str, text: &str) -> RemoteResult<String> {
        Ok(self
            .driver
            .store
            .id()
            .local()
            .read(table, text)?
            .unwrap_or_else(|| text.to_owned()))
    }

    fn push_queue_state(&self) -> RemoteResult<RemoteDocPushState> {
        Ok(
            if self.driver.store.remote().pending().read()?.mutations == 0 {
                RemoteDocPushState::Settled
            } else {
                RemoteDocPushState::Blocked
            },
        )
    }

    pub(super) async fn after_remote_write_interruptible<F>(
        &mut self,
        should_yield: &mut F,
    ) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        let mut tick = RemoteTick::default();
        // The wait only ever clears on a completed page write, and a page write is only queued for
        // a subscription result that differs from the one already observed. Waiting longer cannot
        // produce one, so a host that drives replication without `doc_push` (every browser host
        // does) must still be able to conclude the wait is unsatisfiable here.
        self.release_unsatisfiable_rebase_wait();
        if self.driver.replay_lane.is_waiting_for_remote_write() {
            return Ok(tick);
        }
        tick.merge(
            self.driver
                .subscriptions()
                .finish_active_write_before_replay()
                .await?,
        );
        tick.merge(self.settle()?);
        // Dispatch owns no state between the settlement write and itself: it re-derives the ready
        // prefix from the durable queue every call, so a turn that stops here leaves the same work
        // for the next one rather than half of it.
        if should_yield() {
            return Ok(tick);
        }
        tick.merge(self.dispatch_ready().await?);
        Ok(tick)
    }

    /// True while some ingress can still complete a page write and release the rebase wait.
    fn rebase_wait_has_ingress(&self) -> bool {
        if self.driver.remote_write_active.is_some() || !self.driver.remote_write_pending.is_empty()
        {
            return true;
        }
        self.driver.pull_subscriptions.iter().any(|subscription| {
            self.driver
                .base
                .latest_results()
                .get(&subscription.subscriber_id)
                .is_some_and(|result| {
                    self.driver.observed_result(&subscription.key) != Some(result)
                })
        })
    }

    /// The rebase wait is cleared by a completed page write, and a page write is only queued for a
    /// subscription result that differs from the one already observed. Hosted state that stops
    /// moving therefore leaves nothing that can ever clear it, and the push lane stays blocked with
    /// the durable envelope pinned. Release the wait once no ingress is outstanding: waiting longer
    /// cannot produce the page write, and a bounded retry is strictly better than a stuck lane.
    pub(super) fn release_unsatisfiable_rebase_wait(&mut self) {
        if self.driver.replay_lane.is_waiting_for_remote_write() && !self.rebase_wait_has_ingress()
        {
            self.driver.replay_lane = self.driver.replay_lane.release_remote_write_wait();
        }
    }
}

/// Whether `table` is a plausible local-id table prefix, matching the store's
/// identifier rule so a non-id string that merely contains `|` is never read as
/// an id-map key.
fn is_local_id_table(table: &str) -> bool {
    let bytes = table.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && !bytes[0].is_ascii_digit()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

/// A `table|suffix` local id that has no hosted mapping yet — a doc whose create has not acked. A
/// pure-merge (`fn:""`) push carrying such an id is buffered until the create maps it (§8 seam 3).
fn is_unresolved_local_id(text: &str) -> bool {
    match text.split_once('|') {
        Some((table, suffix)) => !suffix.is_empty() && is_local_id_table(table),
        None => false,
    }
}

fn mutation_reuse_prior_outcome(result: &FunctionResult) -> Option<PushOutcome> {
    let FunctionResult::ConvexError(error) = result else {
        return None;
    };
    let Value::Object(fields) = &error.data else {
        return None;
    };
    if fields.get("code") != Some(&Value::String("EMBEDDED_MUTATION_ID_REUSE".to_owned())) {
        return None;
    }
    let Value::String(outcome) = fields.get("priorOutcome")? else {
        return None;
    };
    PushOutcome::parse(outcome)
}

pub(super) fn mutation_push_response(
    envelope: &PushEnvelope,
    result: &FunctionResult,
) -> RemoteResult<PushResponse> {
    match result {
        FunctionResult::Value(value) => PushResponse::decode(value),
        FunctionResult::ConvexError(_) | FunctionResult::ErrorMessage(_) => {
            Err(function_result_error(&envelope.function, result))
        }
    }
}
