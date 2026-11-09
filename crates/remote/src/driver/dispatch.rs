//! The push lane (docs/spec/sync/push.yaml, Serial): the replica's queued mutations, each with the
//! rows it logged, sent as one `embedded:push` batch call, and each answer settled in counter order.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use sequence::Writer;
use storage::{EmbeddedStore, Filing, WIRE_ENDPOINT_PUSH};
use value::Limits;

use super::{
    ops::{Retry, Waiter},
    session::{function_result_error, Session},
    settle::Settlement,
};
use crate::{
    json::Json,
    protocol,
    push::{
        Batch, Outcome, PushEnvelope, RecordAnswer, RejectionCode, ReplicaId, RuntimeWireIdentity,
    },
    sync::{FunctionResult, SessionRequestSeqNumber, Timestamp},
    RemoteError, RemoteResult, RemoteTick,
};

/// The one batch call on the wire, the replica it went under, and the answers read from it that
/// have yet to settle.
struct Call {
    request: SessionRequestSeqNumber,
    sent: VecDeque<Arc<PushEnvelope>>,
    carried: usize,
    room: usize,
    /// The deployment's answer to the call, and the commit timestamp it named, once it came.
    result: Option<(FunctionResult, Option<Timestamp>)>,
    sent_at: u64,
    answers: Option<VecDeque<RecordAnswer>>,
    /// docs/spec/sync/pages.yaml, Echo
    born: Option<Born>,
}

impl Call {
    /// docs/spec/sync/pages.yaml, Echo
    fn bearing(&self) -> Option<&Born> {
        self.born.as_ref().filter(|born| {
            self.sent
                .front()
                .is_some_and(|front| front.counter <= born.counter)
        })
    }
}

/// docs/spec/sync/pages.yaml, Echo
#[derive(Default)]
struct Born {
    counter: u64,
    schedules: bool,
    minted: BTreeSet<(String, String)>,
}

impl Born {
    fn of(sent: &VecDeque<Arc<PushEnvelope>>) -> Option<Self> {
        let mut born: Option<Self> = None;
        for envelope in sent {
            if envelope.inserts.is_empty() && !envelope.schedules() {
                continue;
            }
            let held = born.get_or_insert_with(Self::default);
            held.counter = envelope.counter;
            held.schedules |= envelope.schedules();
            held.minted.extend(
                envelope
                    .inserts
                    .iter()
                    .map(|insert| (insert.table.clone(), insert.local_id.clone())),
            );
        }
        born
    }

    fn join(&mut self, other: &Self) {
        self.counter = self.counter.max(other.counter);
        self.schedules |= other.schedules;
        self.minted.extend(other.minted.iter().cloned());
    }
}

/// docs/spec/sync/pages.yaml, Echo
#[derive(Clone, Copy)]
pub(crate) struct Echo<'a> {
    call: Option<&'a Born>,
    crossed: Option<&'a Born>,
    waits: bool,
    fenced: bool,
}

impl Echo<'_> {
    pub(crate) fn holds(&self, table: &str) -> bool {
        table == storage::SCHEDULED_FUNCTIONS
            && (self.call.is_some_and(|born| born.schedules)
                || (self.waits && self.crossed.is_some_and(|born| born.schedules)))
    }

    pub(crate) fn minted(&self) -> impl Iterator<Item = &(String, String)> {
        [self.call, self.crossed]
            .into_iter()
            .flatten()
            .flat_map(|born| born.minted.iter())
    }

    pub(crate) const fn fenced(&self) -> bool {
        self.fenced
    }
}

/// One queued mutation the next call carries, and its entry of the call, written once as JSON.
struct Ready {
    envelope: Arc<PushEnvelope>,
    entry: String,
}

/// docs/spec/sync/reclaim.yaml, Settled
#[derive(Clone, Copy)]
struct Limit {
    records: usize,
    through: Option<u64>,
}

/// What the store holds to send now.
enum Next {
    /// The queue's front waits for its upload.
    Hold,
    /// No mutation is queued.
    Drained,
    /// The queued mutations the next call carries, oldest first, and whether Convex's bounds on
    /// one call (its arguments' bytes, an array's items) held back records that could go now.
    Send { ready: Vec<Ready>, cut: bool },
}

/// What the deployment failing a call untyped (Convex rolled it back with no typed answer: its
/// time or memory limit, a failure outside every record's run; a conflict past its retries closes
/// the socket instead, docs/spec/sync/push.yaml, Closed) leaves the calls after it to carry.
/// Convex's client rejects a mutation its deployment failed rather than send it again; the device
/// first finds the record the failure is the run of, so the records beside it are not refused
/// with it. Each record the failed call carried goes in a call of its
/// own until the last of them is answered: the record whose run it is fails once more, alone, and
/// every other record settles by its own call, so no call that failed is sent again as it was.
#[derive(Clone, Default)]
enum Failed {
    #[default]
    None,
    /// A call carrying records through the counter `through` failed, or its socket closed under
    /// it: each goes alone.
    Alone { through: u64 },
    /// A call of the record at `counter` alone failed, with `reason`: the next carries it as its
    /// `failed` stub, which the deployment refuses `EMBEDDED_REJECTED` without running it, and the
    /// records after it through `through` go alone.
    Refuse {
        counter: u64,
        reason: String,
        through: u64,
    },
}

impl Failed {
    /// As many records as one call carries: as many as one Convex array holds, or one while a
    /// failed call's records go alone.
    const fn carries(&self) -> usize {
        match self {
            Self::None => Limits::ARRAY_ITEMS,
            Self::Alone { .. } | Self::Refuse { .. } => 1,
        }
    }

    /// The entry of `envelope`: its stub once a call of it alone failed.
    fn entry<'a>(&'a self, envelope: &'a PushEnvelope) -> Json<'a> {
        match self {
            Self::Refuse {
                counter: refused,
                reason,
                ..
            } if *refused == envelope.counter => envelope.failed(reason),
            Self::None | Self::Alone { .. } | Self::Refuse { .. } => envelope.pushed(),
        }
    }

    /// docs/spec/sync/push.yaml, Untyped
    fn spent(&self, sent: &VecDeque<Arc<PushEnvelope>>) -> bool {
        let Some(front) = sent.front() else {
            return true;
        };
        matches!(self, Self::Refuse { counter, .. } if *counter == front.counter)
    }

    /// What a call carrying `sent` that failed untyped with `reason` leaves: the records it carried
    /// go alone, or its one record as its stub.
    fn failed(&self, sent: &VecDeque<Arc<PushEnvelope>>, reason: String) -> Self {
        match (sent.front(), self.alone(sent)) {
            (Some(front), Self::Alone { through }) if sent.len() == 1 => Self::Refuse {
                counter: front.counter,
                reason,
                through,
            },
            (_, alone) => alone,
        }
    }

    /// docs/spec/sync/push.yaml, Closed
    fn alone(&self, sent: &VecDeque<Arc<PushEnvelope>>) -> Self {
        let Some(back) = sent.back() else {
            return self.clone();
        };
        Self::Alone {
            through: match self {
                Self::None => back.counter,
                Self::Alone { through } | Self::Refuse { through, .. } => {
                    back.counter.max(*through)
                }
            },
        }
    }

    /// The record at `counter` settled: past the refused one, the rest go alone; past the last a
    /// failed call carried, calls carry batches again.
    fn settled(&mut self, counter: u64) {
        match self {
            Self::Alone { through } | Self::Refuse { through, .. } if counter >= *through => {
                *self = Self::None;
            }
            Self::Refuse {
                counter: refused,
                through,
                ..
            } if *refused == counter => {
                let through = *through;
                *self = Self::Alone { through };
            }
            Self::None | Self::Alone { .. } | Self::Refuse { .. } => {}
        }
    }
}

/// docs/spec/sync/push.yaml, Durable
#[derive(Default)]
struct Answers {
    fenced: Option<u64>,
    unfenced: Option<(u64, u64)>,
}

impl Answers {
    fn settled(&mut self, fences: u64, wire: u64) {
        self.fence(fences);
        let (_, newest) = self.unfenced.get_or_insert((fences, wire));
        *newest = (*newest).max(wire);
    }

    fn fence(&mut self, fences: u64) {
        if let Some((_, wire)) = self.unfenced.filter(|(at, _)| *at < fences) {
            self.fenced = Some(self.fenced.map_or(wire, |held| held.max(wire)));
            self.unfenced = None;
        }
    }

    fn unnamed(&self, named: Option<u64>) -> u64 {
        self.unfenced.map_or(0, |(_, wire)| {
            wire.saturating_add(1)
                .saturating_sub(named.map_or(0, |named| named.saturating_add(1)))
        })
    }
}

#[derive(Default)]
pub(crate) struct PushLane {
    call: Option<Call>,
    /// docs/spec/sync/pages.yaml, Echo
    crossed: Option<Born>,
    /// docs/spec/sync/push.yaml, Durable
    acked: Option<u64>,
    answers: Answers,
    /// The counter through which the deployment settled a replica a push of which it answered
    /// reclaimed or acked: a copy of this store pushed under this replica (a store restored from
    /// an older copy of itself, docs/spec/sync/reclaim.yaml, Rotate). Once every record through it
    /// is answered, the store takes a fresh replica and the rest go under it.
    reclaimed: Option<u64>,
    /// The records past what the last call answered go at once: a split at a record boundary or a
    /// resend from `readyThrough + 1`.
    remainder: bool,
    /// The deployment failed the last call without a typed answer: the next waits for the
    /// reconnect clock.
    retry: Retry,
    /// What that failure leaves the next call to carry.
    failure: Failed,
    /// docs/spec/sync/push.yaml, Carried
    window: Option<usize>,
    /// What a settle that failed had settled, durably, for the host to see before the driver
    /// ends.
    carried: RemoteTick,
    /// The commit timestamp the call's answer named, kept for its settlements.
    committed_at: Option<Timestamp>,
    /// The replica the lane's counters and acknowledgements are of.
    replica: Option<ReplicaId>,
    /// docs/spec/mutations/admission.yaml, Unbound
    unbound: bool,
}

impl PushLane {
    #[cfg(feature = "bench")]
    pub(crate) fn stall(&self) -> String {
        let call = self.call.as_ref().map_or_else(
            || "none".to_owned(),
            |call| {
                format!(
                    "sent={} answered={} answers={}",
                    call.sent.len(),
                    call.result.is_some(),
                    call.answers.as_ref().map_or(0, VecDeque::len)
                )
            },
        );
        format!(
            "call[{call}] remainder={} retrying={} reclaimed={} unbound={}",
            self.remainder,
            self.retry.waiting(),
            self.reclaimed.is_some(),
            self.unbound
        )
    }

    /// Whether a call the deployment failed untyped waits for the reconnect clock.
    pub(crate) fn retrying(&self) -> bool {
        self.retry.waiting()
    }

    /// The reconnect clock fired, or the network came up: a failed call may go again.
    pub(crate) fn retry(&mut self) {
        self.retry.fired();
    }

    /// docs/spec/mutations/admission.yaml, Unbound
    pub(crate) fn rebind(&mut self) {
        self.unbound = false;
    }

    /// The deployment answered the call on the wire, committed at `at`.
    pub(crate) fn answered(&mut self, result: FunctionResult, at: Option<Timestamp>) {
        if let Some(call) = self.call.as_mut() {
            call.result = Some((result, at));
        }
    }

    /// What a failed settle settled before it failed.
    pub(crate) fn carried(&mut self) -> RemoteTick {
        std::mem::take(&mut self.carried)
    }

    /// Whether a call the deployment failed untyped has not been answered with a value since.
    pub(crate) fn failing(&self) -> bool {
        self.retry.failing()
    }

    /// The replica the lane's calls go under.
    pub(crate) const fn replica(&self) -> Option<&ReplicaId> {
        self.replica.as_ref()
    }

    /// docs/spec/sync/push.yaml, Closed
    pub(crate) fn reopened(&mut self, session: &mut Session) {
        if let Some(born) = self
            .call
            .as_ref()
            .filter(|call| {
                call.result.is_none() && call.answers.is_none() && session.base.handed(call.request)
            })
            .and_then(Call::bearing)
        {
            self.crossed.get_or_insert_with(Born::default).join(born);
        }
        let Some(call) = self.call.take_if(|call| {
            call.sent.len() > 1
                && call.result.is_none()
                && call.answers.is_none()
                && session.base.handed(call.request)
        }) else {
            return;
        };
        session.base.forget(call.request);
        session.ops.answered(call.request);
        self.failure = self.failure.alone(&call.sent);
    }

    /// The records the call on the wire carries.
    pub(crate) fn inflight(&self) -> usize {
        self.call.as_ref().map_or(0, |call| call.sent.len())
    }

    /// docs/spec/sync/pages.yaml, Echo
    pub(crate) fn echo(&self, session: &Session, fenced: bool) -> Echo<'_> {
        Echo {
            call: self.call.as_ref().and_then(Call::bearing),
            crossed: self.crossed.as_ref(),
            waits: !fenced && !session.refused(),
            fenced,
        }
    }

    /// Settle what the call on the wire answered, in counter order. A settlement the store could
    /// not write leaves its answer at the front for the next turn, so a record the deployment
    /// answered is never sent again for want of a local write.
    pub(crate) fn settle(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if !self.receive(&mut tick)? {
            return Ok(tick);
        }
        let Some(call) = self.call.as_mut() else {
            return Ok(tick);
        };
        let hosted_ms = session.clock.monotonic_ms().saturating_sub(call.sent_at);
        tick.push_hosted_ms_max = tick.push_hosted_ms_max.max(hosted_ms);
        let committed_at = self.committed_at;
        let fences = session.store.read(|store| Ok(store.wal().fences()?))?;
        let mut reclaimed = None;
        let mut stopped = false;
        let mut first = true;
        while let Some(answer) = call.answers.as_mut().and_then(VecDeque::pop_front) {
            let Some(sent) = call.sent.front() else {
                break;
            };
            let wire = sent.counter;
            let written = match answer.outcome {
                // A counter past the next the deployment admits, at the front of a call: the
                // device holds a record for every counter and sends the first it holds unsettled,
                // so the deployment holds no admission of records it answered, and its state is
                // not the one the store replicated (docs/spec/sync/reset.md, Forgotten).
                Outcome::OutOfOrder
                    if first
                        && i64::try_from(wire)
                            .is_ok_and(|counter| counter > answer.ready_through + 1) =>
                {
                    return Err(RemoteError::Epoch);
                }
                // The deployment admits nothing past a counter it did not admit: every later
                // answer of the call is the same, and the device sends them all again.
                Outcome::OutOfOrder | Outcome::Unbound => {
                    self.unbound |= answer.outcome == Outcome::Unbound;
                    self.crossed = None;
                    stopped = true;
                    break;
                }
                Outcome::Clock => {
                    let clock = answer.clock.unwrap_or(0);
                    session
                        .store
                        .write(move |store| Ok(store.fields().reclock(wire, clock)?))
                        .map(|()| RemoteTick::default())
                }
                Outcome::Merge
                | Outcome::Head
                | Outcome::None
                | Outcome::Rejected(_)
                | Outcome::Acked => Settlement {
                    envelope: sent,
                    answer: &answer,
                    hosted_ms,
                    committed_at,
                }
                .write(session),
            };
            match written {
                Ok(written) => tick.merge(written),
                Err(error) => {
                    call.answers
                        .get_or_insert_with(VecDeque::new)
                        .push_front(answer);
                    return self.failed(tick, error);
                }
            }
            if answer.outcome == Outcome::Clock {
                stopped = true;
                break;
            }
            reclaimed = reclaimed.max(Self::through(&answer));
            first = false;
            self.failure.settled(wire);
            self.crossed.take_if(|crossed| wire >= crossed.counter);
            self.answers.settled(fences, wire);
            call.sent.pop_front();
        }
        // A call that answered fewer records than it carried ran those its transaction held: a
        // split at a record boundary.
        stopped |= !call.sent.is_empty();
        self.remainder |= stopped;
        match self.ended(session, reclaimed) {
            Ok(()) => Ok(tick),
            Err(error) => self.failed(tick, error),
        }
    }

    fn through(answer: &RecordAnswer) -> Option<u64> {
        matches!(
            answer.outcome,
            Outcome::Acked | Outcome::Rejected(RejectionCode::Reclaimed)
        )
        .then(|| u64::try_from(answer.ready_through).unwrap_or(0))
    }

    /// The call's answers are settled, and a reclaimed or acked answer marks the replica.
    fn ended(&mut self, session: &Session, reclaimed: Option<u64>) -> RemoteResult<()> {
        let (carried, sent, room) = self
            .call
            .take()
            .map_or((0, 0, 0), |call| (call.carried, call.sent.len(), call.room));
        if carried > 0 {
            self.window = Some((carried - sent).saturating_add(room));
        }
        let Some(through) = reclaimed else {
            return Ok(());
        };
        self.reclaimed = Some(self.reclaimed.map_or(through, |held| held.max(through)));
        session
            .store
            .write(move |store| Ok(store.fields().reclaimed(through)?))
    }

    /// docs/spec/sync/push.yaml, Untyped
    fn stated(thrown: &FunctionResult, error: &RemoteError) -> String {
        let FunctionResult::ConvexError(thrown) = thrown else {
            return error.to_string();
        };
        let named = |field: &str| thrown.data.get(field).and_then(value::Value::as_str);
        match (named("code"), named("message")) {
            (Some(code), Some(message)) => format!("{code}: {message}"),
            (Some(text), None) | (None, Some(text)) => text.to_owned(),
            (None, None) => thrown.message.clone(),
        }
    }

    fn rolled(&mut self, tick: &mut RemoteTick, failed: FunctionResult) -> RemoteResult<bool> {
        let Some(call) = self.call.as_mut() else {
            return Ok(false);
        };
        let message = match failed {
            FunctionResult::ErrorMessage(message) => message,
            thrown => {
                let error = function_result_error(WIRE_ENDPOINT_PUSH, &thrown);
                if !matches!(error, RemoteError::Protocol(_)) || self.failure.spent(&call.sent) {
                    return Err(error);
                }
                Self::stated(&thrown, &error)
            }
        };
        let reason = crate::tick::bounded_cause(&message);
        tick.push_error(format!("{WIRE_ENDPOINT_PUSH} failed: {reason}"));
        self.failure = self.failure.failed(&call.sent, reason);
        self.call = None;
        self.retry = Retry::Waiting;
        Ok(false)
    }

    /// Takes up the call's result once it arrives: whether the call holds answers to settle.
    fn receive(&mut self, tick: &mut RemoteTick) -> RemoteResult<bool> {
        let Some(call) = self.call.as_mut() else {
            return Ok(false);
        };
        if call.answers.is_some() {
            return Ok(true);
        }
        let Some((result, committed_at)) = call.result.take() else {
            return Ok(false);
        };
        let value = match result {
            FunctionResult::Value(value) => value,
            // Convex rolled the call back, writing nothing: once the clock fires, each record it
            // carried goes alone, and a record whose call alone failed goes as the stub the
            // deployment refuses, so every failure ends in a typed answer (`Failed`).
            failed => return self.rolled(tick, failed),
        };
        self.committed_at = committed_at;
        self.retry = Retry::Clear;
        let (answers, room) = RecordAnswer::decode_batch(value)?;
        call.room = room;
        if answers.len() > call.sent.len() {
            return Err(RemoteError::protocol(
                "embedded:push answered more records than its batch carried",
            ));
        }
        call.answers = Some(answers.into());
        Ok(true)
    }

    /// A transient failure leaves the turn to go on; any other ends the driver, and what settled
    /// before it is carried to the tick its host observes.
    fn failed(&mut self, tick: RemoteTick, error: RemoteError) -> RemoteResult<RemoteTick> {
        if error.is_transient() {
            return Ok(tick);
        }
        self.carried.merge(tick);
        Err(error)
    }

    /// A push of the replica was answered reclaimed or acked: a copy of this store pushed under it.
    /// Its records through the counter the deployment settled go under it until each is answered
    /// (a receipt for one the copy pushed as this store holds it, `reclaimed` or `acked` for any
    /// other, which settles rejected and is archived). Then the store takes a fresh replica in one
    /// transaction: every record the store holds unresolved goes again under the fresh writer from
    /// counter 0 (docs/spec/sync/reclaim.yaml, Rotate). Whether it rotated.
    fn reclaim(&mut self, session: &Session) -> RemoteResult<bool> {
        self.reclaimed = session.store.read(|store| Ok(store.fields().reclaim()?))?;
        let Some(through) = self.reclaimed else {
            return Ok(false);
        };
        let rotated = session.store.write(move |store| {
            let queue = store.remote().envelope();
            if let Some(front) = queue.after(None)? {
                if u64::try_from(front.push.counter).is_ok_and(|counter| counter <= through) {
                    return Ok(false);
                }
            }
            store.replica().rotate()?;
            Ok(true)
        })?;
        if rotated {
            self.failure = Failed::None;
            self.crossed = None;
            self.window = None;
            self.reclaimed = None;
            self.acked = None;
            self.answers = Answers::default();
            self.remainder = false;
        }
        Ok(rotated)
    }

    /// The store's replica, taken up afresh when a cleared store or a partition move stands on
    /// another.
    fn load(&mut self, session: &Session) -> RemoteResult<()> {
        let replica = session.replica()?;
        if self.replica.as_ref() == Some(&replica) {
            return Ok(());
        }
        self.failure = Failed::None;
        self.crossed = None;
        self.window = None;
        let (reclaimed, answered, fences) = session.store.read(|store| {
            Ok((
                store.fields().reclaim()?,
                store.fields().acked()?,
                store.wal().fences()?,
            ))
        })?;
        self.reclaimed = reclaimed;
        self.acked = None;
        self.answers = Answers {
            fenced: None,
            unfenced: answered.map(|wire| (fences, wire)),
        };
        self.replica = Some(replica);
        Ok(())
    }

    /// Whether no call may go: one is on the wire, or one the deployment failed untyped waits for
    /// the clock.
    fn busy(&self) -> bool {
        self.call.is_some() || self.retry.waiting()
    }

    fn name(&mut self, session: &Session) -> RemoteResult<()> {
        let unnamed = self.answers.unnamed(self.acked);
        let fences = session.store.read(|store| {
            if unnamed >= Limits::SEQUENCER_BATCH as u64 {
                store.wal().fence_write()?;
            }
            Ok(store.wal().fences()?)
        })?;
        self.answers.fence(fences);
        self.acked = self.answers.fenced;
        Ok(())
    }

    /// docs/spec/mutations/admission.yaml, Partitioned
    fn partition(&self, session: &Session) -> RemoteResult<Option<String>> {
        if self.acked.is_some() {
            return Ok(None);
        }
        session.store.partition().map(Some)
    }

    /// Send the next batch: every queued mutation, once no call is on the wire.
    pub(crate) fn dispatch(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if self.busy() || self.unbound || session.refused() {
            return Ok(tick);
        }
        // A push names the epoch its store replicated, which the session's first identity read
        // names: none goes before it answers (docs/spec/sync/reset.md, Pushed).
        let Some(epoch) = session.epoch()? else {
            return Ok(tick);
        };
        self.load(session)?;
        if self.reclaim(session)? {
            self.load(session)?;
        }
        let queued = session
            .store
            .read(|store| Ok(store.remote().pending().read()?))?
            .mutations
            > 0;
        if !self.remainder && !queued {
            return Ok(tick);
        }
        session.need()?;
        if !session.open() {
            return Ok(tick);
        }
        self.name(session)?;
        let replica = session.replica()?;
        let root = session.root()?;
        let partition = self.partition(session)?;
        let writer = Writer::replica(replica.as_str());
        let current = session.config.runtime.clone();
        let failed = self.failure.clone();
        let carries = failed.carries();
        let carries = self.window.map_or(carries, |window| carries.min(window));
        let frame = Batch {
            deployment: session.config.deployment_url.origin(),
            epoch: &epoch,
            partition: partition.as_deref(),
            replica: &replica,
            root: &root,
            runtime: &session.config.runtime,
            acked: self.acked,
            records: Vec::new(),
        }
        .measure();
        let limit = Limit {
            records: carries,
            through: self.reclaimed,
        };
        let (ready, cut) = match session
            .store
            .write(move |store| Self::next(store, writer, &current, frame, &failed, limit))?
        {
            Next::Hold => return Ok(tick),
            Next::Drained => {
                self.remainder = false;
                self.failure = Failed::None;
                self.crossed = None;
                return Ok(tick);
            }
            Next::Send { ready, cut } => (ready, cut),
        };
        self.remainder = cut;
        tick.push_attempted += ready.len();
        let args = Batch {
            deployment: session.config.deployment_url.origin(),
            epoch: &epoch,
            partition: partition.as_deref(),
            replica: &replica,
            root: &root,
            runtime: &session.config.runtime,
            acked: self.acked,
            records: ready.iter().map(|ready| Json::Raw(&ready.entry)).collect(),
        }
        .args();
        let request = session.mutation_args(Waiter::Push, protocol::push_function()?, args)?;
        let sent = ready
            .into_iter()
            .map(|ready| ready.envelope)
            .collect::<VecDeque<_>>();
        self.call = Some(Call {
            born: Born::of(&sent),
            request,
            carried: sent.len(),
            room: 0,
            sent,
            result: None,
            sent_at: session.clock.monotonic_ms(),
            answers: None,
        });
        Ok(tick)
    }

    /// The batch the store holds: each queued mutation, oldest first, bound to the hosted ids the
    /// store knows. A record naming a file whose upload the store holds ends the batch before it:
    /// it goes once the upload maps it. A batch holds as many records as one Convex array and as
    /// many as the call's arguments hold within Convex's bound, `frame` being the call's without
    /// them; a record that alone crosses it goes as its `oversize` entry. While the records of a
    /// call the deployment failed untyped go alone (`failed`), the batch is its front record alone,
    /// as the stub the deployment refuses once a call of it alone failed.
    fn next(
        store: &EmbeddedStore,
        writer: Writer,
        runtime: &RuntimeWireIdentity,
        frame: usize,
        failed: &Failed,
        limit: Limit,
    ) -> RemoteResult<Next> {
        let fields = store.fields();
        let queue = store.remote().envelope();
        let Some(front) = queue.after(None)? else {
            return Ok(Next::Drained);
        };
        if fields.writer()?.is_some_and(|bound| bound != writer) {
            return Err(RemoteError::foreign(
                "the store's records are another deployment's or replica's".to_owned(),
            ));
        }
        let room = Limits::FUNCTION_ARGUMENT_BYTES.saturating_sub(frame);
        let mut used = 0;
        let mut ready: Vec<Ready> = Vec::new();
        let mut cut = false;
        let mut queued = Some(front);
        while let Some(item) = queued.take() {
            if fields.landing(&item.push)? {
                break;
            }
            let mut envelope = PushEnvelope::decode(&fields, item)?;
            if envelope.runtime.contract_id != runtime.contract_id {
                return Err(RemoteError::foreign(format!(
                    "queued mutation {} uses wire contract {} (this app uses {}); local data was preserved, so update the app before replaying it",
                    envelope.mutation_id, envelope.runtime.contract_id, runtime.contract_id
                )));
            }
            envelope.runtime.clone_from(runtime);
            if !bind(store, &mut envelope)? {
                break;
            }
            if limit
                .through
                .is_some_and(|through| envelope.counter > through)
            {
                break;
            }
            let entry = failed.entry(&envelope);
            let mut bytes = entry.measure();
            let entry = if used + bytes > room {
                if !ready.is_empty() {
                    cut = true;
                    break;
                }
                let oversize = envelope.oversize(frame + used + bytes);
                bytes = oversize.measure();
                oversize
            } else {
                entry
            };
            let mut text = String::with_capacity(entry.size());
            entry.write(&mut text);
            used += bytes;
            ready.push(Ready {
                entry: text,
                envelope: Arc::new(envelope),
            });
            if let Some(last) = ready.last() {
                let last = (last.envelope.commit_seq, last.envelope.mutation_id.as_str());
                if ready.len() >= limit.records {
                    cut = queue.follows(last)?;
                    break;
                }
                queued = queue.after(Some(last))?;
            }
        }
        if ready.is_empty() {
            return Ok(Next::Hold);
        }
        Ok(Next::Send { ready, cut })
    }
}

/// Binds a queued mutation to the hosted ids the store holds (docs/spec/storage/ids.md, Behind);
/// `false` while it names a file whose upload the store holds.
fn bind(store: &EmbeddedStore, envelope: &mut PushEnvelope) -> RemoteResult<bool> {
    envelope.local_images = envelope
        .written
        .iter()
        .map(|(table, row_id)| Ok((table.clone(), filed(store, table, row_id)?)))
        .collect::<RemoteResult<_>>()?;
    if names_upload(store, envelope)? {
        return Ok(false);
    }
    bind_ids(store, &mut envelope.args)?;
    for row in &mut envelope.fields {
        if let Some(hosted) = hosted_id_of(store, &row.table, &row.row_id)? {
            row.row_id = hosted;
        }
    }
    for file in &mut envelope.files {
        if let Some(hosted) = named(store, file)?.and_then(Filing::hosted) {
            *file = hosted;
        }
    }
    for checkpoint in &mut envelope.revision_checkpoints {
        if let Some(revision) = &mut checkpoint.revision {
            bind_ids(store, revision)?;
        }
        if let Some(hosted) = hosted_id_of(store, &checkpoint.table, &checkpoint.row_id)? {
            checkpoint.row_id = hosted;
        } else if checkpoint.revision.is_none() {
            checkpoint.insert = envelope
                .inserts
                .iter()
                .filter(|insert| insert.table == checkpoint.table)
                .position(|insert| insert.local_id == checkpoint.row_id);
        }
    }
    let mut written = Vec::with_capacity(envelope.written.len());
    for (table, mut row_id) in envelope.written.drain(..) {
        match named(store, &row_id)? {
            Some(Filing::Minted { hosted: None, .. }) => continue,
            Some(filing) => {
                if let Some(hosted) = filing.hosted() {
                    row_id = hosted;
                }
            }
            None => {}
        }
        written.push((table, row_id));
    }
    envelope.written = written;
    Ok(true)
}

/// Binds every id at any position in `value`, a string or a record's key, that this device minted
/// for a row whose settlement answered its hosted id, to that hosted id.
fn bind_ids(store: &EmbeddedStore, value: &mut value::Value) -> RemoteResult<()> {
    match value {
        value::Value::String(text) => {
            if let Some(hosted) = named(store, text)?.and_then(Filing::hosted) {
                *text = hosted;
            }
        }
        value::Value::Array(items) => {
            for item in items {
                bind_ids(store, item)?;
            }
        }
        value::Value::Object(fields) => {
            let mut renamed = Vec::new();
            for (key, field) in fields.iter_mut() {
                bind_ids(store, field)?;
                if let Some(hosted) = named(store, key)?.and_then(Filing::hosted) {
                    renamed.push((key.to_owned(), hosted));
                }
            }
            for (from, to) in renamed {
                if let Some(held) = fields.remove(&from) {
                    fields.insert(to, held);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Whether a file the record names, in its arguments, the files its run stored or a revision it
/// carries, is one whose upload this store still holds: the record waits for the upload to map it
/// rather than go naming a file no replay will map.
fn names_upload(store: &EmbeddedStore, envelope: &PushEnvelope) -> RemoteResult<bool> {
    if uploading(store, &envelope.args)? {
        return Ok(true);
    }
    for file in &envelope.files {
        if store.upload().read(file)?.is_some() {
            return Ok(true);
        }
    }
    for checkpoint in &envelope.revision_checkpoints {
        if let Some(revision) = &checkpoint.revision {
            if uploading(store, revision)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether `value` names, at any position, a file whose upload this store still holds. The
/// device's own uploads decide it, never a validator: a minted `_storage` id sits wherever the
/// application put it, in a field typed `v.string()` or `v.any()` as in one typed
/// `v.id("_storage")`, and a string no upload of this store holds is not a file it waits for.
fn uploading(store: &EmbeddedStore, value: &value::Value) -> RemoteResult<bool> {
    let mut files = Vec::new();
    value.held_minted(&mut |id| {
        if id.starts_with("_storage|") {
            files.push(id);
        }
    });
    for id in files {
        if store.upload().read(id)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `text` as an id this device minted, which a push binds to the hosted id its settlement
/// answered; a hosted id goes as it is, so it is never looked up.
fn minted(text: &str) -> Option<value::RowId<'_>> {
    value::RowId::decode(text).filter(|id| id.table().is_some())
}

/// The row an id this device minted names, at any position in a push, in the table it names.
fn named<'a>(store: &EmbeddedStore, text: &'a str) -> RemoteResult<Option<Filing<'a>>> {
    let Some(id) = minted(text) else {
        return Ok(None);
    };
    Ok(Some(
        store.id().resolve(id.table().unwrap_or_default(), id)?,
    ))
}

/// The id the row a push wrote, `row_id` of `table`, is filed under.
fn filed(store: &EmbeddedStore, table: &str, row_id: &str) -> RemoteResult<String> {
    Ok(match minted(row_id) {
        Some(id) => store.id().resolve(table, id)?.into_id(),
        None => row_id.to_owned(),
    })
}

/// The hosted id a push names `table`'s row `text` by, when this device minted it for a row whose
/// settlement answered one.
pub(super) fn hosted_id_of(
    store: &EmbeddedStore,
    table: &str,
    text: &str,
) -> RemoteResult<Option<String>> {
    Ok(match minted(text) {
        Some(id) => store.id().resolve(table, id)?.hosted(),
        None => None,
    })
}
