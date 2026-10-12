//! The push lane: what the durable replay queue sends, how a hosted verdict settles the window,
//! and the standalone consumed-progress report a push otherwise carries.

use std::collections::VecDeque;
use std::sync::Arc;

use futures_channel::oneshot;
use storage::{EmbeddedStore, WIRE_ENDPOINT_PUSH};
use uuid::Uuid;

use super::{
    session::{function_result_error, Session},
    PROGRESS_IDLE_MS, REPLAY_INFLIGHT_LIMIT,
};
use crate::{
    config::RemoteFunction,
    protocol,
    push::{PushEnvelope, PushOutcome, PushResponse, RejectionCode},
    sync::{FunctionResult, SessionRequestSeqNumber, SyncClient, Value},
    RemoteError, RemoteMutationCause, RemoteResult, RemoteTick,
};

/// What the replay lane is holding: how the hosted push window must be treated, and whether a
/// rebase verdict has closed the lane until an authoritative page write commits.
///
/// Both facts live in one closed enum because their combinations are not a free product. A rebase
/// wait is only ever armed together with a discard of the window it retained, so a wait with a live
/// window means the window already drained; and a window is never invalidated under a wait, because
/// a wait forbids strictly more than an invalidation does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ReplayLane {
    /// Nothing retained. Hosted results settle normally and dispatch may extend the window.
    #[default]
    Ready,
    /// Every request in the window was prepared against the speculative effects of a rejected
    /// prefix. Their original receivers stay alive — same-field suffixes return `rebase`, while
    /// independent suffixes may still settle normally — but no new request joins the window.
    Invalidated,
    /// The window's results are no longer adoptable at all. Drop them, tolerate their receivers
    /// closing, and replay the stable durable order once the window drains. The persisted replay
    /// IDs make any hosted success return its cached settlement rather than execute twice.
    Discarding,
    /// A rebase verdict retained the durable front. The push lane stays closed until an
    /// authoritative page write commits, or until the wait is proven unsatisfiable.
    RebaseWait,
    /// A rebase wait whose already-sent window is still draining.
    RebaseWaitDiscarding,
}

impl ReplayLane {
    #[must_use]
    pub(crate) fn is_discarding(self) -> bool {
        matches!(self, Self::Discarding | Self::RebaseWaitDiscarding)
    }

    #[must_use]
    pub(crate) fn is_waiting_for_remote_write(self) -> bool {
        matches!(self, Self::RebaseWait | Self::RebaseWaitDiscarding)
    }

    #[must_use]
    pub(crate) fn discard_window(self) -> Self {
        match self {
            Self::Ready | Self::Invalidated | Self::Discarding => Self::Discarding,
            Self::RebaseWait | Self::RebaseWaitDiscarding => Self::RebaseWaitDiscarding,
        }
    }

    /// A retained or discarded window already forbids everything an invalidation would, so those
    /// states absorb it unchanged rather than growing a variant that no read could distinguish.
    #[must_use]
    pub(crate) fn invalidate_window(self) -> Self {
        match self {
            Self::Ready | Self::Invalidated => Self::Invalidated,
            Self::Discarding => Self::Discarding,
            Self::RebaseWait => Self::RebaseWait,
            Self::RebaseWaitDiscarding => Self::RebaseWaitDiscarding,
        }
    }

    #[must_use]
    pub(crate) fn wait_for_remote_write(self) -> Self {
        match self {
            Self::Ready | Self::Invalidated | Self::RebaseWait => Self::RebaseWait,
            Self::Discarding | Self::RebaseWaitDiscarding => Self::RebaseWaitDiscarding,
        }
    }

    #[must_use]
    pub(crate) fn release_remote_write_wait(self) -> Self {
        match self {
            Self::Ready | Self::RebaseWait => Self::Ready,
            Self::Invalidated => Self::Invalidated,
            Self::Discarding | Self::RebaseWaitDiscarding => Self::Discarding,
        }
    }

    /// The hosted window drained. Only the rebase wait outlives it: nothing is left to discard or
    /// invalidate, but no page write has committed yet.
    fn settle_window(self) -> Self {
        match self {
            Self::Ready | Self::Invalidated | Self::Discarding => Self::Ready,
            Self::RebaseWait | Self::RebaseWaitDiscarding => Self::RebaseWait,
        }
    }
}

pub(crate) struct InflightPush {
    pub envelope: Arc<PushEnvelope>,
    pub request_id: SessionRequestSeqNumber,
    pub result: oneshot::Receiver<FunctionResult>,
    /// The deployment's answer, held when writing its settlement failed: the next turn writes it
    /// again rather than asking the deployment again.
    pub answered: Option<Answer>,
    /// Monotonic milliseconds at dispatch, so a settlement can report its hosted round trip.
    pub sent_at: u64,
    /// The consumed sequence the request carried; a settled push has reported it.
    pub consumed_seq: i64,
    /// Sent straight to its function, which applies it or leaves nothing; else to the settle
    /// path, `embedded:push`, which settles it whatever its outcome.
    pub direct: bool,
}

/// A consumed-progress report on the wire, settled by a later receive like a push is.
pub(crate) struct InflightProgress {
    consumed_seq: i64,
    request_id: SessionRequestSeqNumber,
    result: oneshot::Receiver<FunctionResult>,
}

/// What the hosted push lane may start next, as decided by [`PushLane::arbitrate`].
enum PushDispatch {
    /// Nothing may be sent: the replay lane forbids extending the window, the window is full, or
    /// the durable queue holds nothing the window does not already cover.
    Hold,
    /// The durable prefix no longer matches the hosted window.
    Diverged,
    /// Send this suffix of the durable prefix, already bound to the current wire contract.
    Send(Vec<PushEnvelope>),
}

#[derive(Default)]
pub(crate) struct PushLane {
    pub inflight: VecDeque<InflightPush>,
    pub replay: ReplayLane,
    /// The rows a rebase verdict witnessed merge fields of, while a watching replica has yet to
    /// re-read the pages holding them. A watch learns of the effect that moved the field only from
    /// a later transition, and a page write prepared before the verdict carries nothing the replay
    /// lacked, so the wait is released only once a re-read issued after the verdict has landed.
    pub rebased: Option<Vec<(String, String)>>,
    pub progress: Option<InflightProgress>,
    /// The latest consumed sequence acknowledged by this driver session. A new driver reports
    /// its persisted sequence again, while failed reports remain retryable.
    pub last_reported_consumed_seq: Option<i64>,
    /// The replay whose direct call the deployment did not apply: once the window it was sent in
    /// drains, it goes again through the settle path, and the replays behind it directly again.
    settle: Option<String>,
    /// Monotonic milliseconds when the push lane last settled a push. A standalone progress
    /// report shares the session's sequential mutation lane with the next push, so it waits for
    /// the lane to have been idle for [`PROGRESS_IDLE_MS`] instead of following every push.
    last_settled_at: Option<u64>,
}

impl PushLane {
    pub(crate) fn settle(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        self.settle_progress(session)?;
        while let Some((mut inflight, mut answer)) = self.result_read()? {
            if self.replay.is_discarding() {
                continue;
            }
            if let Err(error) = self.settle_one(session, &mut tick, &inflight, &mut answer) {
                // The deployment's answer stays at the window's front, so the next turn writes it
                // again rather than asking the deployment again: a replay it settled is sent once.
                // A transient failure leaves the turn to go on; any other ends the actor, and what
                // settled before it is carried to the tick its host observes.
                inflight.answered = Some(answer);
                self.inflight.push_front(inflight);
                if error.is_transient() {
                    return Ok(tick);
                }
                session.carry_tick(tick);
                return Err(error);
            }
            session.mutation_ts.remove(&inflight.request_id);
        }
        if self.inflight.is_empty() {
            self.replay = self.replay.settle_window();
        }
        Ok(tick)
    }

    /// Takes up one hosted answer: a failed direct call goes again through the push endpoint, and
    /// any other answer settles the envelope. An error leaves the store as it found it.
    fn settle_one(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        inflight: &InflightPush,
        answer: &mut Answer,
    ) -> RemoteResult<()> {
        if inflight.direct
            && matches!(
                answer,
                Answer::Result(FunctionResult::ErrorMessage(_) | FunctionResult::ConvexError(_))
            )
        {
            // The deployment left a direct call that did not apply with nothing written, and every
            // direct call sent behind it leaves nothing too: the window drains, and this replay
            // settles through the settle path before the ones behind it go again.
            self.settle = Some(inflight.envelope.mutation_id.clone());
            self.replay = self.replay.discard_window();
            return Ok(());
        }
        if self.settle.as_deref() == Some(inflight.envelope.mutation_id.as_str()) {
            self.settle = None;
        }
        let settled_at = session.clock.monotonic_ms();
        let hosted_ms = settled_at.saturating_sub(inflight.sent_at);
        tick.push_hosted_ms_max = tick.push_hosted_ms_max.max(hosted_ms);
        let committed_at = session.mutation_ts.get(&inflight.request_id).copied();
        self.last_settled_at = Some(settled_at);
        if answer.value() {
            self.last_reported_consumed_seq = Some(
                self.last_reported_consumed_seq
                    .map_or(inflight.consumed_seq, |seq| seq.max(inflight.consumed_seq)),
            );
        }
        if let Some(result) = answer.result() {
            if self.replay_write(session, &inflight.envelope, result)? {
                return Ok(());
            }
        }
        if let Some(consumed_seq) = answer.result().and_then(replay_reclaimed) {
            tick.merge(Self::reclaim(session, consumed_seq, hosted_ms)?);
            self.last_reported_consumed_seq = None;
            self.replay = self.replay.discard_window();
            return Ok(());
        }
        let (settlement, outcome) = self.complete(
            session,
            Arc::clone(&inflight.envelope),
            answer,
            RemoteTick::default(),
            hosted_ms,
            committed_at,
        )?;
        tick.merge(settlement);
        if self.replay.is_waiting_for_remote_write() {
            // A rebase leaves the current durable envelope at the queue front. Drain the
            // already-sent suffix before pulling and preparing it again; dropping those
            // receivers would let a late hosted result poison the next attempt.
            self.replay = self.replay.discard_window();
        } else if outcome == PushOutcome::Rejected {
            self.replay = self.replay.invalidate_window();
        }
        Ok(())
    }

    fn result_read(&mut self) -> RemoteResult<Option<(InflightPush, Answer)>> {
        let Some(mut inflight) = self.inflight.pop_front() else {
            return Ok(None);
        };
        if let Some(answer) = inflight.answered.take() {
            return Ok(Some((inflight, answer)));
        }
        match inflight.result.try_recv() {
            Ok(Some(result)) => Ok(Some((inflight, Answer::Result(result)))),
            Ok(None) => {
                self.inflight.push_front(inflight);
                Ok(None)
            }
            Err(oneshot::Canceled) if self.replay.is_discarding() => Ok(None),
            Err(oneshot::Canceled) => {
                Err(RemoteError::protocol("remote push response channel closed"))
            }
        }
    }

    fn replay_write(
        &mut self,
        session: &Session,
        envelope: &PushEnvelope,
        result: &FunctionResult,
    ) -> RemoteResult<bool> {
        let Some(prior_outcome) = mutation_reuse_prior_outcome(result) else {
            return Ok(false);
        };
        if prior_outcome == PushOutcome::Applied || envelope.replay_id != envelope.mutation_id {
            return Err(function_result_error(WIRE_ENDPOINT_PUSH, result));
        }
        let mutation_id = envelope.mutation_id.clone();
        let commit_seq = envelope.commit_seq;
        let expected_replay_id = envelope.replay_id.clone();
        let replay_id = format!("replay:{}", Uuid::new_v4());
        let now_ms = session.clock.now_ms()?;
        session.store.write(move |store| {
            Ok(store.remote().replay().write(
                &mutation_id,
                commit_seq,
                &expected_replay_id,
                &replay_id,
                now_ms,
            )?)
        })?;
        // The prior attempt was terminal without applying app effects. Drain every request already
        // sent behind it, then prepare the unchanged durable mutation again under the persisted
        // replay id. Waiting for a changed pull result here can deadlock forever: a rejected
        // attempt has no hosted aftermath, so an unchanged live subscription emits no new
        // snapshot. A genuinely stale merge retry still receives the ordinary `rebase` outcome,
        // whose separate path waits for the authoritative page write.
        self.replay = self.replay.discard_window();
        Ok(true)
    }

    /// Whether a replay is on the wire or still durable in the store, counted without hydrating any.
    pub(crate) fn has_pending(&self, session: &Session) -> RemoteResult<bool> {
        Ok(!self.inflight.is_empty() || Self::queued_mutations(session)? > 0)
    }

    pub(crate) fn queued_mutations(session: &Session) -> RemoteResult<usize> {
        Ok(session
            .store
            .read(|store| Ok(store.remote().pending().read()?))?
            .mutations)
    }

    /// Decide what the hosted push lane may start next.
    ///
    /// The lane state, the durable queue, and the window already in flight all meet here and
    /// nowhere else, so the queue is read exactly once per decision and there is no remembered
    /// answer to invalidate. Reads only: every consequence is applied by [`Self::dispatch`].
    fn arbitrate(&self, session: &Session) -> RemoteResult<PushDispatch> {
        match self.replay {
            ReplayLane::Ready => {}
            ReplayLane::Invalidated if self.inflight.is_empty() => {}
            ReplayLane::Invalidated
            | ReplayLane::Discarding
            | ReplayLane::RebaseWait
            | ReplayLane::RebaseWaitDiscarding => return Ok(PushDispatch::Hold),
        }
        let hosted = self
            .inflight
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
        let mut queued = session.store.read(|store| {
            store
                .remote()
                .envelope()
                .list(REPLAY_INFLIGHT_LIMIT)?
                .into_iter()
                .map(PushEnvelope::decode)
                .collect::<RemoteResult<Vec<_>>>()
        })?;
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
            let queued = &envelope.runtime;
            let current = &session.config.runtime;
            if queued.contract_id != current.contract_id {
                return Err(RemoteError::DeploymentMismatch(format!(
                    "queued mutation {} uses wire contract {} (this app uses {}); local data was preserved, so update the app before replaying it",
                    envelope.mutation_id, queued.contract_id, current.contract_id
                )));
            }
            envelope.runtime.clone_from(current);
        }
        Ok(PushDispatch::Send(ready))
    }

    pub(crate) async fn dispatch(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let ready = match self.arbitrate(session)? {
            PushDispatch::Hold => return Ok(tick),
            PushDispatch::Diverged => {
                // A local commit can make the durable prefix change while an older window is
                // already hosted (for example, a store whose commit-sequence cache was
                // seeded below a retained push envelope). Keep every durable envelope, drain the
                // original receivers without adopting their out-of-order results, then replay the
                // stable durable order. Their persisted replay IDs make any hosted success return
                // the same cached settlement rather than execute twice.
                self.replay = self.replay.discard_window();
                return Ok(tick);
            }
            PushDispatch::Send(ready) => ready,
        };
        let consumed_seq = session
            .store
            .read(|store| Ok(store.remote().consumed_seq()?))?;
        // A connect the transport refuses is the socket being down, not the actor failing: the
        // envelopes stay queued, and the dispatch after the reconnect wake sends them.
        match session.ensure_connected().await {
            Ok(sent) => tick.sent += sent,
            Err(error) if error.is_transient() => return Ok(tick),
            Err(error) => return Err(error),
        }
        for envelope in ready {
            let (envelope, code, reason) = match session
                .store
                .read(move |store| prepare_envelope(store, envelope))?
            {
                Prepared::Ready(envelope) => {
                    let direct = self.settle.as_deref() != Some(envelope.mutation_id.as_str());
                    // A direct call names the replay it is sent behind while that one is
                    // unanswered: the deployment applies it only once that one has landed.
                    let after = self
                        .inflight
                        .back()
                        .map(|behind| behind.envelope.mutation_id.clone());
                    let sent = send(
                        session,
                        Arc::new(envelope),
                        consumed_seq,
                        direct.then_some(after).flatten().as_deref(),
                        direct,
                    )?;
                    self.inflight.push_back(sent);
                    tick.push_attempted += 1;
                    continue;
                }
                Prepared::Unresolved(envelope) => (envelope, RejectionCode::Rejected, UNRESOLVED),
                // The deployment refuses such a group at admission: its context names a group it
                // never placed.
                Prepared::Refused(envelope) => (
                    envelope,
                    RejectionCode::Inadmissible(storage::Refusal::ContextMismatch),
                    REFUSED,
                ),
                Prepared::Uploading => break,
            };
            // At the queue front every earlier replay has settled, so a row the envelope names
            // that none of them mapped is one no replay will ever map (its insert was rejected,
            // or never replicated), and a group standing on a refused group stays unplaceable.
            // The replay cannot run on the deployment, and holding it would hold every write
            // queued behind it.
            if self.inflight.is_empty() {
                let cause = RemoteMutationCause::new(None, reason);
                tick.merge(Self::reject(
                    session,
                    &envelope,
                    code,
                    Some(&cause),
                    RemoteTick::default(),
                    0,
                )?);
            }
            break;
        }
        tick.sent += session.flush_outbound().await?;
        Ok(tick)
    }

    /// Queue a consumed-progress report when the sequence moved since the last one landed.
    ///
    /// Pushes carry the sequence themselves, so this is only needed once the push lane is idle,
    /// and it goes out the way a push does: written to the socket here and settled by whichever
    /// later receive brings its response. An actor turn never waits on the deployment for it.
    pub(crate) fn dispatch_progress(
        &mut self,
        session: &mut Session,
        idle_only: bool,
    ) -> RemoteResult<()> {
        if self.progress.is_some() {
            return Ok(());
        }
        let consumed_seq = session
            .store
            .read(|store| Ok(store.remote().consumed_seq()?))?;
        if self
            .last_reported_consumed_seq
            .is_some_and(|reported| reported >= consumed_seq)
        {
            return Ok(());
        }
        if idle_only
            && self.last_settled_at.is_some_and(|settled_at| {
                session.clock.monotonic_ms().saturating_sub(settled_at) < PROGRESS_IDLE_MS
            })
        {
            return Ok(());
        }
        let args = session
            .replica()?
            .progress(consumed_seq, &session.config.runtime)?;
        let (request_id, result) = session.base.mutation_with_request_id(
            protocol::push_function()?.into_udf_path(),
            SyncClient::serialize(args),
        );
        self.progress = Some(InflightProgress {
            consumed_seq,
            request_id,
            result,
        });
        Ok(())
    }

    fn settle_progress(&mut self, session: &mut Session) -> RemoteResult<()> {
        let Some(mut inflight) = self.progress.take() else {
            return Ok(());
        };
        let result = match inflight.result.try_recv() {
            Ok(Some(result)) => result,
            Ok(None) => {
                self.progress = Some(inflight);
                return Ok(());
            }
            Err(oneshot::Canceled) => {
                if self.replay.is_discarding() {
                    return Ok(());
                }
                return Err(RemoteError::protocol("progress response channel closed"));
            }
        };
        session.mutation_ts.remove(&inflight.request_id);
        if !matches!(result, FunctionResult::Value(Value::Null)) {
            return Err(function_result_error(WIRE_ENDPOINT_PUSH, &result));
        }
        self.last_reported_consumed_seq = Some(inflight.consumed_seq);
        Ok(())
    }

    /// Report the consumed sequence and wait for the deployment to take it. Only `close` affords
    /// this wait; a resident actor turn dispatches and moves on.
    pub(crate) async fn await_progress(&mut self, session: &mut Session) -> RemoteResult<()> {
        session.ensure_connected().await?;
        self.dispatch_progress(session, false)?;
        session.flush_outbound().await?;
        let deadline = session.operation_deadline();
        while self.progress.is_some() {
            if !session.connected {
                return Err(RemoteError::Transport(
                    "the connection closed before the progress report was answered".to_owned(),
                ));
            }
            session.ensure_before(deadline, "progress")?;
            let received = session
                .receive_once_before(self, deadline, "progress")
                .await?;
            session.carry_tick(received);
        }
        Ok(())
    }
}

const UNRESOLVED: &str =
    "The mutation names a row no earlier replay inserted on the deployment, so it cannot run there.";
const REFUSED: &str =
    "The mutation's merge group stands on a group the deployment refused, so it can never be placed there.";

/// A queued envelope bound to the hosted ids the store holds, or left as it was while a local id
/// it names has no hosted mapping, or waiting for the upload of a file it names.
enum Prepared {
    Ready(PushEnvelope),
    Unresolved(PushEnvelope),
    /// It carries a group the replica holds rejected: one standing on a group the deployment
    /// refused, which no deployment will ever place, so no replay of it can land.
    Refused(PushEnvelope),
    Uploading,
}

/// Bind a queued envelope to the hosted ids the store has learned since it was authored; one
/// naming a file whose upload the store still holds waits for that upload to map it.
fn prepare_envelope(store: &EmbeddedStore, envelope: PushEnvelope) -> RemoteResult<Prepared> {
    match bind_envelope(store, envelope)? {
        Prepared::Unresolved(envelope) if uploading(store, &envelope.args, &envelope.id_paths)? => {
            Ok(Prepared::Uploading)
        }
        prepared => Ok(prepared),
    }
}

fn bind_envelope(store: &EmbeddedStore, mut envelope: PushEnvelope) -> RemoteResult<Prepared> {
    if !map_id_paths_to_hosted(store, &mut envelope.args, &envelope.id_paths)? {
        return Ok(Prepared::Unresolved(envelope));
    }
    for read in &mut envelope.read_set {
        let local_id = local_id_of(store, &read.table, &read.id)?;
        refresh_merge_witnesses(store, &read.table, &local_id, &mut read.merge)?;
        if let Some(hosted) = hosted_id_of(store, &local_id)? {
            read.id = hosted;
        }
    }
    let mut refused = false;
    for effect in &mut envelope.merge {
        let local_id = local_id_of(store, &effect.table, &effect.row_id)?;
        if value::Domain::PAYLOAD.hash(&effect.payload) != effect.hash {
            return Err(RemoteError::protocol(
                "queued merge effect payload hash does not match its reference",
            ));
        }
        refused |= store
            .merge()
            .effect()
            .read(
                &storage::FieldAt::new(&effect.table, &local_id, &effect.field),
                &effect.effect_id,
            )?
            .is_some_and(|held| held.status == storage::MergeEffectStatus::Rejected);
        if let Some(hosted) = hosted_id_of(store, &local_id)? {
            effect.row_id = hosted;
        }
    }
    let mut unresolved = false;
    for checkpoint in &mut envelope.revision_checkpoints {
        if let Some(revision) = &mut checkpoint.revision {
            if !map_id_paths_to_hosted(store, revision, &checkpoint.id_paths)? {
                unresolved = true;
                continue;
            }
        }
        let local_id = local_id_of(store, &checkpoint.table, &checkpoint.row_id)?;
        if let Some(hosted) = hosted_id_of(store, &local_id)? {
            checkpoint.row_id = hosted;
        }
    }
    if refused {
        return Ok(Prepared::Refused(envelope));
    }
    if unresolved {
        return Ok(Prepared::Unresolved(envelope));
    }
    bind_after_images(store, &mut envelope)?;
    Ok(Prepared::Ready(envelope))
}

/// Each after-image as the deployment keeps it: its row and every reference its value names
/// bound to hosted ids, dropping one whose row has no hosted twin yet.
fn bind_after_images(store: &EmbeddedStore, envelope: &mut PushEnvelope) -> RemoteResult<()> {
    let mut after_images = Vec::with_capacity(envelope.after_images.len());
    for mut candidate in envelope.after_images.drain(..) {
        if let crate::push::RevisionContent::Value(value) = &mut candidate.content {
            store.id().hosted().bind(&candidate.table, value)?;
        }
        if let Some(hosted) = hosted_id_of(store, &candidate.row_id)? {
            candidate.row_id = hosted;
        } else if is_unresolved_local_id(&candidate.row_id) {
            continue;
        }
        after_images.push(candidate);
    }
    envelope.after_images = after_images;
    Ok(())
}

/// Re-witness a read's merge fields from the local manifest at dispatch.
///
/// A witness states what this replica had integrated for the field when the group was
/// authored; the hosted replay rebases when a foreign effect sits past it. The group itself
/// never changes, but after a rebase the page write that released the wait has integrated that
/// effect here, and the manifest's accepted cursor now names it. Sending the authored cursor
/// again could only rebase again, so the witness follows the manifest. The manifest only ever
/// advances through applied pulls and settlements, so this never regresses a witness.
fn refresh_merge_witnesses(
    store: &EmbeddedStore,
    table: &str,
    local_id: &str,
    witnesses: &mut [crate::push::MergeReadWitness],
) -> RemoteResult<()> {
    for witness in witnesses {
        let Some(manifest) = store.merge().manifest().read(&storage::FieldAt::new(
            table,
            local_id,
            &witness.field,
        ))?
        else {
            continue;
        };
        if manifest.accepted_cursor.is_none() {
            continue;
        }
        witness.cursor = manifest.accepted_cursor;
    }
    Ok(())
}

pub(super) fn queued_envelope(store: &EmbeddedStore) -> RemoteResult<Option<PushEnvelope>> {
    store
        .remote()
        .envelope()
        .list(1)?
        .into_iter()
        .next()
        .map(PushEnvelope::decode)
        .transpose()
}

fn map_id_paths_to_hosted(
    store: &EmbeddedStore,
    args: &mut Value,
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
        if let Some(hosted) = hosted_id_of(store, text)? {
            *value = Value::String(hosted);
        } else if is_unresolved_local_id(text) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether an id path of `args` names a file whose upload this store still holds: the replay
/// waits for the upload to map it rather than settle as a row no replay will map.
fn uploading(store: &EmbeddedStore, args: &Value, paths: &[String]) -> RemoteResult<bool> {
    for path in paths {
        let Some(id) = args.pointer(path).and_then(Value::as_str) else {
            continue;
        };
        if id.starts_with("_storage|") && store.upload().read(id)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The hosted id a local `table|suffix` id maps to, or `None` when the string
/// is not an id-map entry (fresh insert, opaque scalar, non-id text).
pub(super) fn hosted_id_of(store: &EmbeddedStore, text: &str) -> RemoteResult<Option<String>> {
    let Some((table, suffix)) = text.split_once('|') else {
        return Ok(None);
    };
    if suffix.is_empty() || !is_local_id_table(table) {
        return Ok(None);
    }
    Ok(store
        .id()
        .read(table, text)?
        .and_then(|mapping| mapping.convex_id().map(str::to_owned)))
}

fn local_id_of(store: &EmbeddedStore, table: &str, text: &str) -> RemoteResult<String> {
    Ok(store
        .id()
        .local()
        .read(table, text)?
        .unwrap_or_else(|| text.to_owned()))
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

/// The consumed sequence a deployment named when it refused a replay it had already reclaimed.
fn replay_reclaimed(result: &FunctionResult) -> Option<i64> {
    let FunctionResult::ConvexError(error) = result else {
        return None;
    };
    let Value::Object(fields) = &error.data else {
        return None;
    };
    if fields.get("code") != Some(&Value::String("EMBEDDED_REPLAY_RECLAIMED".to_owned())) {
        return None;
    }
    match fields.get("consumedSeq")? {
        Value::Int64(consumed_seq) if *consumed_seq >= 0 => Some(*consumed_seq),
        _ => None,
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
    PushOutcome::decode(outcome)
}

/// A push's answer as the deployment gave it, or, once a settlement was read from it, that
/// settlement: what a retry writes again holds the answer once, never beside a copy of it.
pub(crate) enum Answer {
    Result(FunctionResult),
    Settlement(Arc<PushResponse>),
}

impl Answer {
    /// The answer's function result, while it is still one.
    fn result(&self) -> Option<&FunctionResult> {
        match self {
            Self::Result(result) => Some(result),
            Self::Settlement(_) => None,
        }
    }

    /// Whether the deployment answered with a value.
    fn value(&self) -> bool {
        matches!(
            self,
            Self::Result(FunctionResult::Value(_)) | Self::Settlement(_)
        )
    }

    /// The settlement the answer carries, read from its value the first time: the value is
    /// moved into it, and the answer keeps the settlement.
    pub(super) fn settlement(
        &mut self,
        envelope: &PushEnvelope,
    ) -> RemoteResult<Arc<PushResponse>> {
        let result = match self {
            Self::Settlement(response) => return Ok(Arc::clone(response)),
            Self::Result(FunctionResult::Value(_)) => {
                std::mem::replace(self, Self::Result(FunctionResult::Value(Value::Null)))
            }
            Self::Result(result) => return Err(function_result_error(&envelope.function, result)),
        };
        let Self::Result(FunctionResult::Value(value)) = result else {
            return Err(RemoteError::protocol("a push answer is not a value"));
        };
        let response = Arc::new(PushResponse::decode(value)?);
        *self = Self::Settlement(Arc::clone(&response));
        Ok(response)
    }
}

/// Put one envelope on the wire, through the push endpoint: it replays the mutation and settles
/// it in one hosted call, its failure included, which rolls the replay back and settles there.
fn send(
    session: &mut Session,
    envelope: Arc<PushEnvelope>,
    consumed_seq: i64,
    after: Option<&str>,
    direct: bool,
) -> RemoteResult<InflightPush> {
    let replica = session.replica()?;
    let root = session.replica_root()?;
    let (path, args) = if direct {
        (
            RemoteFunction::parse(&envelope.function)?.into_udf_path(),
            envelope.direct_args(&replica, &root, consumed_seq, after)?,
        )
    } else {
        (
            protocol::push_function()?.into_udf_path(),
            envelope.args(&replica, &root, consumed_seq)?,
        )
    };
    let (request_id, result) = session.base.mutation_with_request_id(path, args);
    Ok(InflightPush {
        envelope,
        request_id,
        result,
        answered: None,
        sent_at: session.clock.monotonic_ms(),
        consumed_seq,
        direct,
    })
}
