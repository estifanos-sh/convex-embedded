//! The push lane (docs/spec/sync/push.yaml, Serial): the replica's queued mutations, each with its
//! record, sent as one `embedded:push` batch call while nothing it sent awaits the feed, and each
//! answer settled in counter order.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use sequence::{Record, Writer};
use storage::{EmbeddedStore, Epoch, Filing, WIRE_ENDPOINT_PUSH};
use value::Limits;

use super::{
    feeds::Feeds,
    ops::{Retry, Waiter},
    session::{function_result_error, Session},
    settle::Settlement,
};
use crate::{
    json::Json,
    protocol,
    pull::Capability,
    push::{
        Batch, Outcome, Pin, Pinned, PushEnvelope, RecordAnswer, RejectionCode, ReplicaId,
        RuntimeWireIdentity,
    },
    sync::{FunctionResult, Timestamp},
    tick::ChangedRow,
    RemoteError, RemoteMutationCause, RemoteResult, RemoteTick,
};

/// One record a call carries, beside the mutation it is the record of, by the counter the device
/// keeps it under.
struct Sent {
    envelope: Arc<PushEnvelope>,
    counter: u64,
    /// The fields the record writes, by `fieldRef`.
    fields: Vec<String>,
}

impl Sent {
    /// The fields the record writes and the ones its run read: each held a floor until it settled.
    fn held(&self) -> impl Iterator<Item = String> + '_ {
        let bases = self.envelope.bases.iter().map(|(base, ..)| base);
        self.fields.iter().chain(bases).cloned()
    }
}

/// The one batch call on the wire, the replica it went under and the counter its writer's first
/// record took (`base`), the pins it carries, and the answers read from it that have yet to settle.
struct Call {
    sent: VecDeque<Sent>,
    carried: usize,
    replica: ReplicaId,
    base: u64,
    pins: Vec<Pin>,
    /// The deployment's answer to the call, and the commit timestamp it named, once it came.
    result: Option<(FunctionResult, Option<Timestamp>)>,
    sent_at: u64,
    answers: Option<VecDeque<RecordAnswer>>,
}

/// One queued mutation the next call carries: the counter the device keeps its record under, the
/// fields its record writes, and its entry of the call, written once as JSON.
struct Ready {
    envelope: Arc<PushEnvelope>,
    counter: u64,
    fields: Vec<String>,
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
    /// A merged record awaits its entries through the feed: the next batch is authored once
    /// they are back, on the view they make. Or the queue's front waits for its upload.
    Hold,
    /// No mutation is queued.
    Drained,
    /// The queued mutations the next call carries, oldest first, the replica's merged records
    /// still pending before them, on the wire, the counter its writer's first record took, and
    /// whether Convex's bounds on one call (its arguments' bytes, an array's items) held back
    /// records that could go now.
    Send {
        ready: Vec<Ready>,
        pending: Vec<u64>,
        base: u64,
        cut: bool,
    },
}

/// What the deployment failing a call untyped (Convex rolled it back with no typed answer: its
/// time or memory limit, a conflict past its retries, a failure outside every record's run) leaves
/// the calls after it to carry. Convex's client rejects a mutation its deployment failed rather
/// than send it again; the device first finds the record the failure is the run of, so the records
/// beside it are not refused with it. Each record the failed call carried goes in a call of its
/// own until the last of them is answered: a failure that is no record's run (the call's fold) then
/// fails once, the record whose run it is fails once more, alone, and every other record settles by
/// its own call, so no call that failed is sent again as it was.
#[derive(Clone, Default)]
enum Failed {
    #[default]
    None,
    /// A call carrying records through the counter `through` failed: each goes alone.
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

    /// Whether the lane looks at its pins: not while a failed call's records go alone.
    const fn pins(&self) -> bool {
        matches!(self, Self::None)
    }

    /// The entry of `record`, the record at `counter`: its stub once a call of it alone failed.
    fn entry<'a>(&'a self, envelope: &'a PushEnvelope, record: &Record, counter: u64) -> Json<'a> {
        match self {
            Self::Refuse {
                counter: refused,
                reason,
                ..
            } if *refused == counter => envelope.failed(record, reason),
            Self::None | Self::Alone { .. } | Self::Refuse { .. } => envelope.pushed(record),
        }
    }

    /// docs/spec/sync/push.yaml, Untyped
    fn spent(&self, sent: &VecDeque<Sent>) -> bool {
        let Some(front) = sent.front() else {
            return true;
        };
        matches!(self, Self::Refuse { counter, .. } if *counter == front.counter)
    }

    /// What a call carrying `sent` that failed untyped with `reason` leaves: the records it carried
    /// go alone, or its one record as its stub. A call of pins alone blames no record.
    fn failed(&self, sent: &VecDeque<Sent>, reason: String) -> Self {
        let (Some(front), Some(back)) = (sent.front(), sent.back()) else {
            return self.clone();
        };
        let through = match self {
            Self::None => back.counter,
            Self::Alone { through } | Self::Refuse { through, .. } => back.counter.max(*through),
        };
        if sent.len() == 1 {
            Self::Refuse {
                counter: front.counter,
                reason,
                through,
            }
        } else {
            Self::Alone { through }
        }
    }

    /// The record at `counter` settled: past the refused one, the rest go alone; past the last a
    /// failed call carried, calls carry batches and pins again.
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

/// Where a replica a push of which was answered reclaimed stands.
enum Reclaim {
    /// A record at or below the counter the deployment settled through is unanswered: it goes
    /// under the writer it was authored by, to be answered.
    Behind,
    /// A record its push answered awaits its entries, which only its writer takes as its own.
    Held,
    /// The store took a fresh replica, and its records go again under its writer; the shown
    /// values it dropped (docs/spec/fields/disclosure.yaml, Shown).
    Rotated(Vec<storage::Shown>),
}

#[derive(Default)]
pub(crate) struct PushLane {
    call: Option<Call>,
    /// docs/spec/sync/push.yaml, Durable
    acked: Option<u64>,
    answers: Answers,
    /// The counter, as the device keeps it, through which the deployment settled a replica a push
    /// of which it answered reclaimed or acked: a copy of this store pushed under this replica
    /// (a store restored from an older copy of itself, docs/spec/sync/reclaim.yaml, Rotate). Once
    /// every record through it is answered, the store takes a fresh replica and the rest go under
    /// it.
    reclaimed: Option<u64>,
    /// The records past what the last call answered go at once, ahead of the feed: a split at a
    /// record boundary, a resend from `readyThrough + 1`, or a record authored again past a clock.
    remainder: bool,
    /// The deployment time the feeds must reach before the next batch is authored: a record its
    /// answer refused or sequenced under the deployment's writer, or a snapshot installed, leaves
    /// the device's view behind what its next records would stand on until then.
    wait: Option<Timestamp>,
    /// The deployment failed the last call without a typed answer: the next waits for the
    /// reconnect clock.
    retry: Retry,
    /// What that failure leaves the next call to carry.
    failure: Failed,
    /// How many records the last call answered (docs/spec/sync/push.yaml, Carried).
    answered: Option<usize>,
    /// How many pins the last call of pins answered (docs/spec/fields/pins.yaml, Carried).
    took: usize,
    /// The pins held back while mutations are queued or past what the last pin call took, by
    /// field, for the next call of pins (docs/spec/fields/pins.yaml, Carried): each computed once,
    /// again only when its field is looked at again.
    deferred: BTreeMap<String, Pin>,
    /// What a settle that failed had settled, durably, for the host to see before the driver
    /// ends.
    carried: RemoteTick,
    /// The commit timestamp the call's answer named, kept for its settlements.
    committed_at: Option<Timestamp>,
    /// The replica whose pins `pins` holds: a cleared store or a partition move takes on another,
    /// which holds none of them.
    replica: Option<ReplicaId>,
    /// Each field's pin as the deployment took it from the replica's calls, kept in the store, so a
    /// reopened replica raises or releases what it pinned before.
    pins: BTreeMap<String, u64>,
    /// Whether `pins` was read from the store, once the feeds stand restored.
    loaded: bool,
    /// The fields whose pin the next call looks at, and those whose pin waits for the device's
    /// records of the field to resolve before it can rise.
    unpinned: BTreeSet<String>,
    blocked: BTreeSet<String>,
    /// docs/spec/fields/pins.yaml, Opened
    orphaned: BTreeSet<String>,
    /// The fields whose first pin the deployment refused, with the capability it refused, for the
    /// feeds to disclose again.
    refused: BTreeMap<String, Capability>,
    /// docs/spec/mutations/admission.yaml, Unbound
    unbound: bool,
    /// Each field a merged or Head'ed record of the replica writes, with the capability its answer
    /// handed and the record's counter, for the feeds to follow until the record resolves.
    owned: Vec<(String, Capability, u64)>,
    /// docs/spec/fields/disclosure.yaml, Follow
    unfollowed: Vec<(String, u64)>,
    /// docs/spec/fields/disclosure.yaml, Follow
    headed: Vec<(String, u64)>,
    /// The fields of each record the settles since the last call answered, and those a Head'ed
    /// one's run queued beyond them, which the feeds wake for and release on.
    settled: BTreeSet<String>,
}

impl PushLane {
    /// The fields the records settled since the last call write, each with the capability its
    /// answer handed.
    pub(crate) fn owned(&mut self) -> Vec<(String, Capability, u64)> {
        std::mem::take(&mut self.owned)
    }

    pub(crate) fn unfollowed(&mut self) -> Vec<(String, u64)> {
        std::mem::take(&mut self.unfollowed)
    }

    pub(crate) fn headed(&mut self) -> Vec<(String, u64)> {
        std::mem::take(&mut self.headed)
    }

    fn unfollowed_by<'a>(
        answer: &'a RecordAnswer,
        sent: &'a Sent,
    ) -> impl Iterator<Item = (String, u64)> + 'a {
        sent.fields
            .iter()
            .filter(|_| matches!(answer.outcome, Outcome::Merge | Outcome::Head))
            .filter(|field| !answer.follow.iter().any(|(followed, _)| followed == *field))
            .map(|field| (field.clone(), sent.counter))
    }

    /// The fields the records settled since the last call write.
    pub(crate) fn settled(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.settled)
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

    /// The replica whose pins the lane holds: the one its calls go under.
    pub(crate) const fn replica(&self) -> Option<&ReplicaId> {
        self.replica.as_ref()
    }

    /// The records the call on the wire carries.
    pub(crate) fn inflight(&self) -> usize {
        self.call.as_ref().map_or(0, |call| call.sent.len())
    }

    /// The pins the call on the wire carries and those the next call looks at.
    pub(crate) fn pinning(&self) -> usize {
        self.call.as_ref().map_or(0, |call| call.pins.len())
            + self.unpinned.len()
            + self.deferred.len()
    }

    /// The next batch waits until the feeds reach the deployment's state at `at`.
    pub(crate) fn wait_for(&mut self, at: Option<Timestamp>) {
        if let Some(at) = at {
            self.wait = Some(self.wait.map_or(at, |wait| wait.max(at)));
        }
    }

    /// Settle what the call on the wire answered, in counter order. A settlement the store could
    /// not write leaves its answer at the front for the next turn, so a record the deployment
    /// answered is never sent again for want of a local write. A pin is kept only as the
    /// deployment took it: a refused first pin is not held, and its field is disclosed again.
    pub(crate) fn settle(
        &mut self,
        session: &mut Session,
        feeds: &mut Feeds,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if !self.receive(session, feeds, &mut tick)? {
            return Ok(tick);
        }
        let Some(call) = self.call.as_mut() else {
            return Ok(tick);
        };
        let hosted_ms = session.clock.monotonic_ms().saturating_sub(call.sent_at);
        tick.push_hosted_ms_max = tick.push_hosted_ms_max.max(hosted_ms);
        let committed_at = self.committed_at;
        let base = call.base;
        let fences = session.store.read(|store| Ok(store.wal().fences()?))?;
        let mut reclaimed = None;
        let mut stopped = false;
        let mut first = true;
        while let Some(answer) = call.answers.as_mut().and_then(VecDeque::pop_front) {
            let Some(sent) = call.sent.front() else {
                break;
            };
            let wire = sent.counter.saturating_sub(base);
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
                    stopped = true;
                    break;
                }
                Outcome::Clock => {
                    let record = answer.record(sent.counter);
                    session
                        .store
                        .write(move |store| Ok(store.fields().settle(&record)?))
                        .map(|()| (RemoteTick::default(), Vec::new()))
                }
                Outcome::Merge
                | Outcome::Head
                | Outcome::None
                | Outcome::Rejected(_)
                | Outcome::Acked => Settlement {
                    envelope: &sent.envelope,
                    counter: sent.counter,
                    answer: &answer,
                    hosted_ms,
                    committed_at,
                    feeds,
                }
                .write(session),
            };
            match written {
                Ok((written, moved)) => {
                    feeds.rekey(moved);
                    tick.merge(written);
                    self.owned.extend(answer.owned(sent.counter));
                    self.unfollowed.extend(Self::unfollowed_by(&answer, sent));
                    self.headed.extend(feeds.unfollowed(&answer, sent.counter));
                    if answer.outcome != Outcome::Clock {
                        self.settled.extend(sent.held());
                        self.settled
                            .extend(answer.heads.iter().map(|(reference, _)| reference.clone()));
                    }
                }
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
            reclaimed = reclaimed.max(Self::through(&answer, base));
            first = false;
            self.failure.settled(sent.counter);
            self.answers.settled(fences, wire);
            if answer.outcome != Outcome::Merge {
                if let Some(at) = committed_at {
                    self.wait = Some(self.wait.map_or(at, |wait| wait.max(at)));
                }
            }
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

    fn named(record: &Record) -> Vec<String> {
        record
            .fields
            .iter()
            .map(|write| String::from_utf8_lossy(&write.field).into_owned())
            .collect()
    }

    fn through(answer: &RecordAnswer, base: u64) -> Option<u64> {
        matches!(
            answer.outcome,
            Outcome::Acked | Outcome::Rejected(RejectionCode::Reclaimed)
        )
        .then(|| u64::try_from(answer.ready_through).unwrap_or(0) + base)
    }

    /// The call's answers are settled: the records it carried that they did not admit go again,
    /// and a reclaimed or acked answer marks the replica.
    fn ended(&mut self, session: &Session, reclaimed: Option<u64>) -> RemoteResult<()> {
        let (carried, sent) = self
            .call
            .take()
            .map_or_else(|| (0, VecDeque::new()), |call| (call.carried, call.sent));
        if carried > 0 {
            self.answered = Some(carried - sent.len());
        }
        self.unpinned.append(&mut self.blocked);
        reclaimed.map_or(Ok(()), |through| self.reclaimed(session, through))?;
        Self::again(session, &sent)
    }

    /// The records `sent` a call carried that its answer did not admit go again: none committed,
    /// so no snapshot waits for them (docs/spec/fields/feeds.yaml, Snapshot).
    fn again(session: &Session, sent: &VecDeque<Sent>) -> RemoteResult<()> {
        if sent.is_empty() {
            return Ok(());
        }
        let counters = sent.iter().map(|sent| sent.counter).collect::<Vec<_>>();
        session
            .store
            .write(move |store| Ok(store.fields().again(&counters)?))
    }

    /// A reclaimed or acked answer named counter `through`: the store marks its replica so.
    fn reclaimed(&mut self, session: &Session, through: u64) -> RemoteResult<()> {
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

    fn rolled(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        failed: FunctionResult,
    ) -> RemoteResult<bool> {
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
        self.unpinned
            .extend(call.pins.drain(..).map(|pin| pin.field));
        let again = Self::again(session, &call.sent);
        self.call = None;
        self.retry = Retry::Waiting;
        match again {
            Err(error) if !error.is_transient() => Err(error),
            _ => Ok(false),
        }
    }

    /// Takes up the call's result once it arrives: whether the call holds answers to settle.
    fn receive(
        &mut self,
        session: &mut Session,
        feeds: &Feeds,
        tick: &mut RemoteTick,
    ) -> RemoteResult<bool> {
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
            failed => return self.rolled(session, tick, failed),
        };
        self.committed_at = committed_at;
        self.retry = Retry::Clear;
        let (answers, pinned) = RecordAnswer::decode_batch(value)?;
        if pinned.len() > call.pins.len() {
            return Err(RemoteError::protocol(
                "embedded:push answered more pins than its batch carried",
            ));
        }
        // A call that went under another replica than the one the lane holds pins for answers
        // pins the lane does not hold: `load` looks at every field again for the store's replica.
        if !call.pins.is_empty() {
            self.took = pinned.len();
        }
        let current = self.replica.as_ref() == Some(&call.replica);
        let mut taken = Vec::with_capacity(pinned.len());
        let mut parked = Vec::new();
        let mut carried = std::mem::take(&mut call.pins).into_iter();
        for (pin, answer) in carried.by_ref().zip(pinned) {
            if !current {
                continue;
            }
            match answer {
                Pinned::Taken => {
                    match pin.seq {
                        Some(seq) => self.pins.insert(pin.field.clone(), seq),
                        None => self.pins.remove(&pin.field),
                    };
                    // docs/spec/fields/feeds.yaml, Parked
                    if feeds.parked(&pin.field) {
                        parked.push((pin.field.clone(), true));
                    }
                    taken.push((pin.field, pin.seq));
                }
                Pinned::Refused(refusal) => {
                    tick.notice(RemoteMutationCause::new(
                        Some("EMBEDDED_INVALID_ARGUMENT"),
                        &format!(
                            "field {}: its pin was refused ({refusal}); disclosing it again",
                            pin.field
                        ),
                    ));
                    if let Some(capability) = pin.capability {
                        self.refused.insert(pin.field, capability);
                    }
                }
            }
        }
        if current {
            self.unpinned.extend(carried.map(|pin| pin.field));
            Self::follow(
                &mut self.pins,
                &mut self.unpinned,
                session,
                &answers,
                &mut taken,
            )?;
        }
        if !taken.is_empty() {
            let replica = call.replica.clone();
            session.store.write(move |store| {
                if ReplicaId::decode(store.replica().id()?).as_ref() == Some(&replica) {
                    store.fields().pinned(&taken)?;
                    store.fields().park(&parked)?;
                }
                Ok(())
            })?;
        }
        if answers.len() > call.sent.len() {
            return Err(RemoteError::protocol(
                "embedded:push answered more records than its batch carried",
            ));
        }
        call.answers = Some(answers.into());
        Ok(true)
    }

    /// docs/spec/fields/disclosure.yaml, Follow
    fn follow(
        pins: &mut BTreeMap<String, u64>,
        unpinned: &mut BTreeSet<String>,
        session: &Session,
        answers: &[RecordAnswer],
        taken: &mut Vec<(String, Option<u64>)>,
    ) -> RemoteResult<()> {
        let released: BTreeSet<String> = taken
            .iter()
            .filter(|(_, seq)| seq.is_none())
            .map(|(field, _)| field.clone())
            .collect();
        for (field, seq) in answers.iter().flat_map(RecordAnswer::pins) {
            if !released.contains(field) && Self::pinned(pins, session, field)?.is_none() {
                pins.insert(field.to_owned(), seq);
                taken.push((field.to_owned(), Some(seq)));
            }
        }
        unpinned.extend(
            answers
                .iter()
                .flat_map(|answer| answer.heads.iter().map(|(field, _)| field.clone())),
        );
        Ok(())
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

    /// Whether the next batch waits: a call is on the wire, a snapshot is being installed, a call
    /// the deployment failed untyped waits for the clock, or the feeds have not reached what the
    /// last refusal or install waits for.
    fn held(&self, session: &Session, feeds: &Feeds) -> bool {
        if self.busy() || feeds.installing() {
            return true;
        }
        self.wait
            .is_some_and(|wait| session.results_ts.is_none_or(|at| at < wait))
    }

    /// A push of the replica was answered reclaimed or acked: a copy of this store pushed under it.
    /// Its records through the counter the deployment settled go under it until each is answered
    /// (a receipt for one the copy pushed as this store holds it, `reclaimed` or `acked` for any
    /// other, which settles rejected and is archived). Then, once every record its push answered
    /// has its entries, the store takes a fresh replica in one transaction: the replica it left
    /// is retired, so the deployment releases its pages and pins, every record the store holds
    /// unresolved goes again under the fresh writer from counter 0, and the lane holds no pin, so
    /// it pins every field it holds again.
    fn reclaim(&mut self, session: &Session) -> RemoteResult<Reclaim> {
        let Some(through) = self.reclaimed else {
            return Ok(Reclaim::Behind);
        };
        let reclaim = session.store.write(move |store| {
            if store.fields().behind(through)? {
                return Ok(Reclaim::Behind);
            }
            if store.fields().answered()? || store.fields().heading()? {
                return Ok(Reclaim::Held);
            }
            let shown = store.fields().shown()?;
            store.replica().rotate()?;
            Ok(Reclaim::Rotated(shown))
        })?;
        if matches!(reclaim, Reclaim::Rotated(_)) {
            self.failure = Failed::None;
            self.reclaimed = None;
            self.acked = None;
            self.answers = Answers::default();
            self.remainder = false;
        }
        Ok(reclaim)
    }

    /// Take the fields whose pin the feeds marked, and, once the feeds stand restored, the pins the
    /// replica's earlier sessions left with the deployment, as the store keeps them: each field
    /// the device no longer holds is looked at, so its pin is released. A field it holds is looked
    /// at by the feeds' restore, which marks it. A replica the store took on since (a clear, or a
    /// partition move) holds none of the pins the lane held: it reads its own and looks at every
    /// field the feeds hold. Each field whose first pin was refused goes to the feeds to disclose
    /// again.
    fn load(&mut self, session: &Session, feeds: &mut Feeds) -> RemoteResult<()> {
        let replica = session.replica()?;
        if self.replica.as_ref() != Some(&replica) {
            if self.replica.is_some() {
                feeds.repin(session)?;
            }
            self.failure = Failed::None;
            self.pins.clear();
            self.unpinned.clear();
            self.deferred.clear();
            self.blocked.clear();
            self.orphaned.clear();
            self.refused.clear();
            self.loaded = false;
            let (reclaimed, answered, fences) = session.store.read(|store| {
                Ok((
                    store.fields().replica()?.reclaimed,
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
        }
        feeds.refused(session, std::mem::take(&mut self.refused))?;
        self.unpinned.append(&mut feeds.pinning());
        if self.loaded || !feeds.restored() {
            return Ok(());
        }
        self.orphaned = session
            .store
            .read(|store| Ok(store.fields().unpinned()?))?
            .into_iter()
            .collect();
        self.unpinned.extend(self.orphaned.iter().cloned());
        self.loaded = true;
        Ok(())
    }

    fn pinned(
        pins: &mut BTreeMap<String, u64>,
        session: &Session,
        field: &str,
    ) -> RemoteResult<Option<u64>> {
        if let Some(seq) = pins.get(field) {
            return Ok(Some(*seq));
        }
        let name = field.to_owned();
        let seq = session
            .store
            .read(move |store| Ok(store.fields().pin_of(&name)?))?;
        if let Some(seq) = seq {
            pins.insert(field.to_owned(), seq);
        }
        Ok(seq)
    }

    /// Whether no call may go: one is on the wire, or one the deployment failed untyped waits for
    /// the clock.
    fn busy(&self) -> bool {
        self.call.is_some() || self.retry.waiting()
    }

    /// The pins the next call carries, each field the lane looks at whose pin the deployment holds
    /// otherwise and may move: one a page newly disclosed, one that left the device (released),
    /// and one standing below the oldest seq the field keeps but for pins, raised to the lowest
    /// floor of the device's unresolved records of it (`Authored::floors`, and the store's pending
    /// records', `Feeds::ceiling`) and the lowest floor a queued mutation's read of it folds (its
    /// envelope's `bases`), or the seq the store holds it at when it has none, never the feed's: no
    /// record the device may still push, or author on what it holds, reads below that. A rise the
    /// field's records hold back waits until a settlement, a feed answer of the replica's own
    /// records or a snapshot lets it go again (docs/spec/fields/pins.yaml, Up).
    fn carry(&mut self, session: &Session, feeds: &Feeds) -> RemoteResult<Vec<Pin>> {
        let mut pins = Vec::new();
        let mut rising = Vec::new();
        for field in std::mem::take(&mut self.unpinned) {
            self.deferred.remove(&field);
            if feeds.ridden(&field) {
                continue;
            }
            let held = Self::pinned(&mut self.pins, session, &field)?;
            let orphaned = self.orphaned.remove(&field);
            let Some((seq, kept, capability)) = feeds.pin(&field) else {
                if held.is_some() || orphaned {
                    pins.push(Pin {
                        field,
                        seq: None,
                        capability: None,
                    });
                }
                continue;
            };
            // docs/spec/fields/pins.yaml, Disclosed, Up
            if held.map_or(seq == 0, |held| held >= kept || (held == 0 && kept <= 1)) {
                continue;
            }
            rising.push((field, held, seq, capability.clone()));
        }
        if rising.is_empty() {
            return Ok(pins);
        }
        let names: Vec<String> = rising.iter().map(|(field, ..)| field.clone()).collect();
        let lowest = session
            .store
            .read(move |store| Ok(store.fields().floors(&names)?))?;
        for ((field, held, seq, capability), floor) in rising.into_iter().zip(lowest) {
            let ceiling = feeds.ceiling(session, &field)?;
            let want = floor.into_iter().chain(ceiling).min().unwrap_or(seq);
            match held {
                Some(held) if want <= held.max(1) => {
                    self.blocked.insert(field);
                }
                _ => pins.push(Pin {
                    field,
                    seq: Some(want),
                    capability: Some(capability),
                }),
            }
        }
        Ok(pins)
    }

    /// The pins a call carries: those held back, but a field a feed's page carries the pin of
    /// since, under `fresh`, which the fields looked at again computed.
    fn joined(&mut self, fresh: Vec<Pin>, feeds: &Feeds) -> Vec<Pin> {
        let mut pins = std::mem::take(&mut self.deferred);
        pins.retain(|field, _| !feeds.ridden(field));
        pins.extend(fresh.into_iter().map(|pin| (pin.field.clone(), pin)));
        pins.into_values().collect()
    }

    /// Whether the socket is up for a call. One that is down leaves the mutations queued and
    /// `pins` looked at again: the dispatch after the session connects sends them.
    fn connect(&mut self, session: &mut Session, pins: &[Pin]) -> RemoteResult<bool> {
        session.need()?;
        if session.open() {
            return Ok(true);
        }
        self.unpinned
            .extend(pins.iter().map(|pin| pin.field.clone()));
        Ok(false)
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

    /// Send the pins alone, once no mutation is `queued`, as many as the last call took and one
    /// sequencer batch more (docs/spec/fields/pins.yaml, Carried).
    fn pin(
        &mut self,
        session: &mut Session,
        feeds: &Feeds,
        pins: Vec<Pin>,
        epoch: &Epoch,
        queued: bool,
    ) -> RemoteResult<()> {
        if queued {
            self.deferred
                .extend(pins.into_iter().map(|pin| (pin.field.clone(), pin)));
            return Ok(());
        }
        let mut pins = self.joined(pins, feeds);
        let carries = self.took.saturating_add(Limits::SEQUENCER_BATCH);
        let rest = pins.split_off(carries.min(pins.len()));
        self.deferred
            .extend(rest.into_iter().map(|pin| (pin.field.clone(), pin)));
        if pins.is_empty() || !self.connect(session, &pins)? {
            return Ok(());
        }
        self.name(session)?;
        let replica = session.replica()?;
        let root = session.root()?;
        let partition = self.partition(session)?;
        let args = Batch {
            deployment: session.config.deployment_url.origin(),
            epoch,
            partition: partition.as_deref(),
            replica: &replica,
            root: &root,
            runtime: &session.config.runtime,
            acked: self.acked,
            pending: &[],
            pins: &pins,
            records: Vec::new(),
        }
        .args();
        session.mutation_args(Waiter::Push, protocol::push_function()?, args)?;
        self.call = Some(Call {
            sent: VecDeque::new(),
            carried: 0,
            replica,
            base: 0,
            pins,
            result: None,
            sent_at: session.clock.monotonic_ms(),
            answers: None,
        });
        Ok(())
    }

    /// Send the next batch: every queued mutation with its record, once no call is on the wire,
    /// no snapshot is being installed, the feeds have reached what the last refusal or install
    /// waits for, and nothing sent awaits its entries through the feed,
    /// unless the last call left a remainder.
    pub(crate) fn dispatch(
        &mut self,
        session: &mut Session,
        feeds: &mut Feeds,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        // A field being installed is held at the seq it had before its snapshot, which a pin must
        // not stand on: its pin waits for the close, which marks it again.
        if self.busy() || feeds.installing() || self.unbound || session.refused() {
            return Ok(tick);
        }
        // A push names the epoch its store replicated, which the session's first identity read
        // names: none goes before it answers (docs/spec/sync/reset.md, Pushed).
        let Some(epoch) = session.epoch()? else {
            return Ok(tick);
        };
        self.load(session, feeds)?;
        // A reclaimed replica sends nothing until it takes a fresh one, unless a record the
        // deployment settled through is still to be answered under it.
        if self.reclaimed.is_some() {
            if self.held(session, feeds) {
                return Ok(tick);
            }
            match self.reclaim(session)? {
                Reclaim::Behind => {}
                Reclaim::Held => return Ok(tick),
                Reclaim::Rotated(shown) => {
                    for left in shown {
                        tick.row(ChangedRow {
                            table: left.table,
                            id: left.row,
                            fields: vec![left.field],
                        });
                    }
                    self.load(session, feeds)?;
                }
            }
        }
        let pins = if self.failure.pins() {
            self.carry(session, feeds)?
        } else {
            Vec::new()
        };
        let queued = session
            .store
            .read(|store| Ok(store.remote().pending().read()?))?
            .mutations
            > 0;
        if self.held(session, feeds) || (!self.remainder && !queued) {
            self.pin(session, feeds, pins, &epoch, queued)?;
            return Ok(tick);
        }
        if !self.connect(session, &pins)? {
            return Ok(tick);
        }
        self.name(session)?;
        let replica = session.replica()?;
        let root = session.root()?;
        let partition = self.partition(session)?;
        let writer = Writer::replica(replica.as_str());
        let remainder = self.remainder || feeds.waiting();
        let current = session.config.runtime.clone();
        let failed = self.failure.clone();
        let carries = failed.carries();
        let carries = self.answered.map_or(carries, |answered| {
            carries.min(answered.saturating_add(Limits::SEQUENCER_BATCH))
        });
        let frame = Batch {
            deployment: session.config.deployment_url.origin(),
            epoch: &epoch,
            partition: partition.as_deref(),
            replica: &replica,
            root: &root,
            runtime: &session.config.runtime,
            acked: self.acked,
            pending: &[],
            pins: &[],
            records: Vec::new(),
        }
        .measure();
        let limit = Limit {
            records: carries,
            through: self.reclaimed,
        };
        let (ready, pending, base, cut) = match session.store.write(move |store| {
            Self::next(store, writer, remainder, &current, frame, &failed, limit)
        })? {
            Next::Hold => {
                self.pin(session, feeds, pins, &epoch, queued)?;
                return Ok(tick);
            }
            Next::Drained => {
                self.remainder = false;
                self.failure = Failed::None;
                self.pin(session, feeds, pins, &epoch, false)?;
                return Ok(tick);
            }
            Next::Send {
                ready,
                pending,
                base,
                cut,
            } => (ready, pending, base, cut),
        };
        self.wait = None;
        self.remainder = cut;
        self.deferred
            .extend(pins.into_iter().map(|pin| (pin.field.clone(), pin)));
        self.send(session, replica, ready, &pending, base)
    }

    /// Put the call carrying `ready` on the wire, under `replica` and its writer's `base`.
    fn send(
        &mut self,
        session: &mut Session,
        replica: ReplicaId,
        mut ready: Vec<Ready>,
        pending: &[u64],
        base: u64,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let sent = ready
            .iter_mut()
            .map(|ready| Sent {
                envelope: Arc::clone(&ready.envelope),
                counter: ready.counter,
                fields: std::mem::take(&mut ready.fields),
            })
            .collect::<VecDeque<_>>();
        tick.push_attempted += sent.len();
        let root = session.root()?;
        let epoch = session.read_epoch()?;
        let partition = self.partition(session)?;
        let args = Batch {
            deployment: session.config.deployment_url.origin(),
            epoch: &epoch,
            partition: partition.as_deref(),
            replica: &replica,
            root: &root,
            runtime: &session.config.runtime,
            acked: self.acked,
            pending,
            pins: &[],
            records: ready.iter().map(|ready| Json::Raw(&ready.entry)).collect(),
        }
        .args();
        session.mutation_args(Waiter::Push, protocol::push_function()?, args)?;
        self.call = Some(Call {
            carried: sent.len(),
            sent,
            replica,
            base,
            pins: Vec::new(),
            result: None,
            sent_at: session.clock.monotonic_ms(),
            answers: None,
        });
        Ok(tick)
    }

    /// The record of `mutation`, the next the replica holds unanswered from counter `from`; the
    /// records its push answered before it go to `pending`, as the wire counts them.
    fn authored(
        store: &EmbeddedStore,
        from: u64,
        mutation: &str,
        base: u64,
        pending: &mut Vec<u64>,
    ) -> RemoteResult<Record> {
        let mut found = None;
        for authored in store.fields().batch(from, 1)? {
            if authored.answered {
                pending.push(authored.record.counter.saturating_sub(base));
            } else if authored.mutation == mutation {
                found = Some(authored.record);
            }
        }
        found.ok_or_else(|| {
            RemoteError::Protocol(format!(
                "queued mutation {mutation} has no record: every replicated mutation authors one \
                 in the transaction that queues it"
            ))
        })
    }

    /// The batch the store holds: each queued mutation, oldest first, bound to the hosted ids
    /// the store knows and paired with its record by the mutation id the record was authored
    /// under, each at the seq it was authored on. A record naming a file whose upload the store
    /// holds ends the batch before it: it goes once the upload maps it. A batch holds as many
    /// records as one Convex array and as many as the call's arguments hold within Convex's bound,
    /// `frame` being the call's without them; a record that alone crosses it goes as its
    /// `oversize` entry. While the records of a call the deployment failed untyped go alone
    /// (`failed`), the batch is its front record alone, as the stub the deployment refuses once a
    /// call of it alone failed. Only the records the call carries are marked sent.
    fn next(
        store: &EmbeddedStore,
        writer: Writer,
        remainder: bool,
        runtime: &RuntimeWireIdentity,
        frame: usize,
        failed: &Failed,
        limit: Limit,
    ) -> RemoteResult<Next> {
        let fields = store.fields();
        if !remainder && fields.answered()? {
            return Ok(Next::Hold);
        }
        let queue = store.remote().envelope();
        let Some(front) = queue.after(None)? else {
            return Ok(Next::Drained);
        };
        match fields.replica()?.writer {
            None => fields.bind(writer)?,
            Some(bound) if bound == writer => {}
            Some(_) => {
                return Err(RemoteError::foreign(
                    "the store's records are another deployment's or replica's".to_owned(),
                ))
            }
        }
        let base = fields.replica()?.base;
        let room = Limits::FUNCTION_ARGUMENT_BYTES.saturating_sub(frame);
        let mut used = 0;
        let mut pending = Vec::new();
        let mut ready: Vec<Ready> = Vec::new();
        let mut records: Vec<Record> = Vec::new();
        let mut cut = false;
        let mut from = 0;
        let mut queued = Some(front);
        while let Some(item) = queued.take() {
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
            let answered = pending.len();
            let mut record =
                Self::authored(store, from, &envelope.mutation_id, base, &mut pending)?;
            used += pending[answered..]
                .iter()
                .map(|counter| listed(&[*counter]))
                .sum::<usize>();
            let counter = record.counter;
            if limit.through.is_some_and(|through| counter > through) {
                break;
            }
            from = counter + 1;
            record.counter = counter.saturating_sub(base);
            record.since = record.since.saturating_sub(base);
            let entry = failed.entry(&envelope, &record, counter);
            let mut bytes = entry.measure();
            let entry = if used + bytes > room {
                if !ready.is_empty() {
                    cut = true;
                    break;
                }
                let oversize = envelope.oversize(&record, frame + used + bytes);
                bytes = oversize.measure();
                oversize
            } else {
                entry
            };
            let mut text = String::with_capacity(entry.size());
            entry.write(&mut text);
            used += bytes;
            ready.push(Ready {
                fields: Self::named(&record),
                counter,
                entry: text,
                envelope: Arc::new(envelope),
            });
            records.push(record);
            if let Some(last) = ready.last() {
                let last = (last.envelope.commit_seq, last.envelope.mutation_id.as_str());
                if ready.len() == limit.records {
                    cut = queue.follows(last)?;
                    break;
                }
                queued = queue.after(Some(last))?;
            }
        }
        if ready.is_empty() {
            return Ok(Next::Hold);
        }
        for (ready, record) in ready.iter().zip(&mut records) {
            record.counter = ready.counter;
        }
        fields.send(&records.iter().collect::<Vec<_>>())?;
        Ok(Next::Send {
            ready,
            pending,
            base,
            cut,
        })
    }
}

/// What `pending` adds to a call's arguments: the counters ride once, on the call, whose frame
/// measured them as `[]`.
fn listed(pending: &[u64]) -> usize {
    Json::List(
        pending
            .iter()
            .map(|counter| Json::Owned(crate::push::count(*counter)))
            .collect(),
    )
    .measure()
    .saturating_sub(2)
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
    for (table, row_id) in &mut envelope.reads {
        if let Some(hosted) = hosted_id_of(store, table, row_id)? {
            *row_id = hosted;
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

/// The id the row hosted id `text` of `table` is filed under while its mapping is live, else
/// `text`.
pub(super) fn local_id_of(
    store: &EmbeddedStore,
    table: &str,
    text: &str,
) -> Result<String, storage::StorageError> {
    let Some(id) = value::RowId::decode(text) else {
        return Ok(text.to_owned());
    };
    Ok(store
        .id()
        .local()
        .read(table, id)?
        .unwrap_or_else(|| text.to_owned()))
}
