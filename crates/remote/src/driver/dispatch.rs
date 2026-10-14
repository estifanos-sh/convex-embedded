//! The push lane (protocol §4.4, D43): the replica's queued mutations, each with its record, sent
//! as one `embedded:push` batch call while nothing it sent awaits the feed, and each answer
//! settled in counter order.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use futures_channel::oneshot;
use sequence::{Record, Writer};
use storage::{EmbeddedStore, WIRE_ENDPOINT_PUSH};
use value::Limits;

use super::{
    feeds::Feeds,
    retry::Retry,
    session::{function_result_error, Session},
    settle::Settlement,
};
use crate::{
    protocol,
    pull::Capability,
    push::{
        Batch, Outcome, Pin, Pinned, PushEnvelope, RecordAnswer, ReplicaId, RuntimeWireIdentity,
    },
    sync::{FunctionResult, SessionRequestSeqNumber},
    RemoteError, RemoteResult, RemoteTick,
};

/// One record a call carries, beside the mutation it is the record of.
struct Sent {
    envelope: Arc<PushEnvelope>,
    counter: u64,
}

/// The one batch call on the wire, the replica it went under, the pins it carries, and the answers
/// read from it that have yet to settle.
struct Call {
    sent: VecDeque<Sent>,
    replica: ReplicaId,
    pins: Vec<Pin>,
    request_id: SessionRequestSeqNumber,
    result: oneshot::Receiver<FunctionResult>,
    sent_at: u64,
    answers: Option<VecDeque<RecordAnswer>>,
}

/// One queued mutation the next call carries: its record and, for a record no call can carry,
/// what a call carrying it alone measures.
struct Ready {
    envelope: PushEnvelope,
    record: Record,
    oversize: Option<usize>,
}

/// What the store holds to send now.
enum Next {
    /// A merged record awaits its entries through the feed: the next batch is authored once
    /// they are back, on the view they make. Or the queue's front waits for its upload.
    Hold,
    /// No mutation is queued.
    Drained,
    /// The queued mutations the next call carries, oldest first, the replica's merged records
    /// still pending before them, and whether Convex's bounds on one call (its arguments' bytes,
    /// an array's items) held back records that could go now.
    Send {
        ready: Vec<Ready>,
        pending: Vec<u64>,
        cut: bool,
    },
}

#[derive(Default)]
pub(crate) struct PushLane {
    call: Option<Call>,
    /// The newest counter whose answer the device holds durably, which the next call names so
    /// the deployment retires its receipts through it.
    acked: Option<u64>,
    /// The records past what the last call answered go at once, ahead of the feed: a split at a
    /// record boundary, a resend from `readyThrough + 1`, or a record authored again past a clock.
    remainder: bool,
    /// The deployment time the feeds must reach before the next batch is authored: a record its
    /// answer refused or sequenced under the deployment's writer, or a snapshot installed, leaves
    /// the device's view behind what its next records would stand on until then.
    wait: Option<f64>,
    /// Calls the deployment failed in a row without a typed answer, and when the next may go.
    retry: Retry,
    due: Option<u64>,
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
    /// The fields whose first pin the deployment refused, with the capability it refused, for the
    /// feeds to disclose again.
    refused: BTreeMap<String, Capability>,
}

impl PushLane {
    /// When a call the deployment failed untyped may go again.
    pub(crate) const fn due(&self) -> Option<u64> {
        self.due
    }

    /// The records the call on the wire carries.
    pub(crate) fn inflight(&self) -> usize {
        self.call.as_ref().map_or(0, |call| call.sent.len())
    }

    /// The pins the call on the wire carries and those the next call looks at.
    pub(crate) fn pinning(&self) -> usize {
        self.call.as_ref().map_or(0, |call| call.pins.len()) + self.unpinned.len()
    }

    /// The next batch waits until the feeds reach the deployment's state at `at`.
    pub(crate) fn wait_for(&mut self, at: Option<f64>) {
        if let Some(at) = at {
            self.wait = Some(self.wait.map_or(at, |wait| wait.max(at)));
        }
    }

    /// Settle what the call on the wire answered, in counter order. A settlement the store could
    /// not write leaves its answer at the front for the next turn, so a record the deployment
    /// answered is never sent again for want of a local write. A pin is kept only as the
    /// deployment took it: a refused first pin is not held, and its field is disclosed again.
    pub(crate) fn settle(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if !self.receive(session, &mut tick)? {
            return Ok(tick);
        }
        let Some(call) = self.call.as_mut() else {
            return Ok(tick);
        };
        let hosted_ms = session.clock.monotonic_ms().saturating_sub(call.sent_at);
        tick.push_hosted_ms_max = tick.push_hosted_ms_max.max(hosted_ms);
        let committed_at = session.mutation_ts.get(&call.request_id).copied();
        let mut stopped = false;
        let mut first = true;
        while let Some(answer) = call.answers.as_mut().and_then(VecDeque::pop_front) {
            let Some(sent) = call.sent.front() else {
                break;
            };
            let written = match answer.outcome {
                // A counter past the next the deployment admits, at the front of a call, is one
                // the device never sent: it holds a record for every counter, so none can fill
                // the gap.
                Outcome::OutOfOrder
                    if first
                        && i64::try_from(sent.counter)
                            .is_ok_and(|counter| counter > answer.ready_through + 1) =>
                {
                    return Err(RemoteError::Protocol(format!(
                        "embedded:push admits counters through {} and the replica's next is {}",
                        answer.ready_through, sent.counter
                    )));
                }
                // The deployment admits nothing past a counter it did not admit: every later
                // answer of the call is the same, and the device sends them all again.
                Outcome::OutOfOrder => {
                    stopped = true;
                    break;
                }
                Outcome::Clock => {
                    let record = answer.record(sent.counter);
                    session
                        .store
                        .write(move |store| Ok(store.fields().settle(&record)?))
                        .map(|_| RemoteTick::default())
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
                }
                .write(session),
            };
            match written {
                Ok(written) => tick.merge(written),
                Err(error) => {
                    call.answers
                        .get_or_insert_with(VecDeque::new)
                        .push_front(answer);
                    return Self::failed(session, tick, error);
                }
            }
            if answer.outcome == Outcome::Clock {
                stopped = true;
                break;
            }
            first = false;
            self.acked = Some(
                self.acked
                    .map_or(sent.counter, |acked| acked.max(sent.counter)),
            );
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
        session.mutation_ts.remove(&call.request_id);
        self.remainder |= stopped;
        self.call = None;
        Ok(tick)
    }

    /// Takes up the call's result once it arrives: whether the call holds answers to settle.
    fn receive(&mut self, session: &mut Session, tick: &mut RemoteTick) -> RemoteResult<bool> {
        let Some(call) = self.call.as_mut() else {
            return Ok(false);
        };
        if call.answers.is_some() {
            return Ok(true);
        }
        let result = match call.result.try_recv() {
            Ok(Some(result)) => result,
            Ok(None) => return Ok(false),
            Err(oneshot::Canceled) => {
                return Err(RemoteError::protocol("push response channel closed"))
            }
        };
        let value = match result {
            FunctionResult::Value(value) => value,
            // Convex rolled the call back (an OCC conflict it could not retry past, a crash),
            // writing nothing: its records go again as they stand once the wait passes, and the
            // deployment answers any it settled meanwhile with its receipt. Only a typed answer
            // settles a record.
            FunctionResult::ErrorMessage(_) => {
                session.mutation_ts.remove(&call.request_id);
                self.unpinned
                    .extend(call.pins.drain(..).map(|pin| pin.field));
                self.call = None;
                self.due = Some(
                    session
                        .clock
                        .monotonic_ms()
                        .saturating_add(self.retry.fail()),
                );
                return Ok(false);
            }
            result @ FunctionResult::ConvexError(_) => {
                return Err(function_result_error(WIRE_ENDPOINT_PUSH, &result))
            }
        };
        self.retry.reset();
        let (answers, pinned) = RecordAnswer::decode_batch(value)?;
        if pinned.len() > call.pins.len() {
            return Err(RemoteError::protocol(
                "embedded:push answered more pins than its batch carried",
            ));
        }
        // A call that went under another replica than the one the lane holds pins for answers
        // pins the lane does not hold: `load` looks at every field again for the store's replica.
        let current = self.replica.as_ref() == Some(&call.replica);
        let mut taken = Vec::with_capacity(pinned.len());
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
                    taken.push((pin.field, pin.seq));
                }
                Pinned::Refused(refusal) => {
                    tick.diagnostic(format!(
                        "field {}: its pin was refused ({refusal}); disclosing it again",
                        pin.field
                    ));
                    if let Some(capability) = pin.capability {
                        self.refused.insert(pin.field, capability);
                    }
                }
            }
        }
        if current {
            self.unpinned.extend(carried.map(|pin| pin.field));
        }
        if !taken.is_empty() {
            let replica = call.replica.clone();
            session.store.write(move |store| {
                if ReplicaId::decode(store.replica().id()?).as_ref() == Some(&replica) {
                    store.fields().pinned(&taken)?;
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

    /// A transient failure leaves the turn to go on; any other ends the actor, and what settled
    /// before it is carried to the tick its host observes.
    fn failed(
        session: &mut Session,
        tick: RemoteTick,
        error: RemoteError,
    ) -> RemoteResult<RemoteTick> {
        if error.is_transient() {
            return Ok(tick);
        }
        session.carry_tick(tick);
        Err(error)
    }

    /// Whether the next batch waits: a call is on the wire, a snapshot is being installed, a call
    /// the deployment failed untyped waits out its backoff, or the feeds have not reached what the
    /// last refusal or install waits for.
    fn held(&mut self, session: &Session, feeds: &Feeds) -> bool {
        if self.busy(session) || feeds.installing() {
            return true;
        }
        self.wait
            .is_some_and(|wait| session.results_ts.is_none_or(|at| at < wait))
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
                feeds.repin();
            }
            self.pins.clear();
            self.unpinned.clear();
            self.blocked.clear();
            self.refused.clear();
            self.loaded = false;
            self.replica = Some(replica);
        }
        feeds.refused(std::mem::take(&mut self.refused));
        self.unpinned.append(&mut feeds.pinning());
        if self.loaded || !feeds.restored() {
            return Ok(());
        }
        for pinned in session.store.read(|store| Ok(store.fields().pins()?))? {
            if feeds.pin(&pinned.field).is_none() {
                self.unpinned.insert(pinned.field.clone());
            }
            self.pins.insert(pinned.field, pinned.seq);
        }
        self.loaded = true;
        Ok(())
    }

    /// Whether no call may go: one is on the wire, or one the deployment failed untyped waits out
    /// its backoff.
    fn busy(&mut self, session: &Session) -> bool {
        if self.call.is_some() {
            return true;
        }
        if self
            .due
            .is_some_and(|due| session.clock.monotonic_ms() < due)
        {
            return true;
        }
        self.due = None;
        false
    }

    /// The pins the next call carries, each field the lane looks at whose pin the deployment holds
    /// otherwise and may move: one a page newly disclosed, one that left the device (released),
    /// and one standing below the oldest seq the field keeps but for pins, raised to the lowest
    /// base of the device's unresolved records of it, or the seq the device holds it at when it
    /// has none: no record the device may still push stands below that. A rise the field's records
    /// hold back waits until they resolve.
    fn carry(&mut self, session: &Session, feeds: &Feeds) -> RemoteResult<Vec<Pin>> {
        self.unpinned.append(&mut self.blocked);
        if self.unpinned.is_empty() {
            return Ok(Vec::new());
        }
        let mut lowest = BTreeMap::<String, u64>::new();
        for authored in session.store.read(|store| Ok(store.fields().records()?))? {
            for write in authored.record.fields {
                let base = lowest
                    .entry(String::from_utf8_lossy(&write.field).into_owned())
                    .or_insert(write.base);
                *base = (*base).min(write.base);
            }
        }
        let mut pins = Vec::new();
        for field in std::mem::take(&mut self.unpinned) {
            let held = self.pins.get(&field).copied();
            let Some((seq, kept, capability)) = feeds.pin(&field) else {
                if held.is_some() {
                    pins.push(Pin {
                        field,
                        seq: None,
                        capability: None,
                    });
                }
                continue;
            };
            let want = lowest.get(&field).copied().unwrap_or(seq);
            match held {
                Some(held) if held >= kept => {}
                Some(held) if want <= held => {
                    self.blocked.insert(field);
                }
                _ => pins.push(Pin {
                    field,
                    seq: Some(want),
                    capability: Some(capability.clone()),
                }),
            }
        }
        Ok(pins)
    }

    /// Whether the socket is up for a call. A connect the transport refuses is the socket being
    /// down, not the actor failing: the mutations stay queued, `pins` are looked at again, and the
    /// dispatch after the reconnect wake sends them.
    async fn connect(
        &mut self,
        session: &mut Session,
        pins: &[Pin],
        tick: &mut RemoteTick,
    ) -> RemoteResult<bool> {
        match session.ensure_connected().await {
            Ok(sent) => {
                tick.sent += sent;
                Ok(true)
            }
            Err(error) => {
                self.unpinned
                    .extend(pins.iter().map(|pin| pin.field.clone()));
                if error.is_transient() {
                    Ok(false)
                } else {
                    Err(error)
                }
            }
        }
    }

    /// Send the pins alone: the device holds no record that can go now.
    async fn pin(
        &mut self,
        session: &mut Session,
        pins: Vec<Pin>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        if pins.is_empty() || !self.connect(session, &pins, tick).await? {
            return Ok(());
        }
        let replica = session.replica()?;
        let args = Batch {
            deployment: session.config.deployment_url.origin(),
            replica: &replica,
            runtime: &session.config.runtime,
            acked: self.acked,
            pending: &[],
            pins: &pins,
            records: Vec::new(),
        }
        .args();
        let (request_id, result) = session
            .base
            .mutation_with_request_id(protocol::push_function()?.into_udf_path(), args);
        self.call = Some(Call {
            sent: VecDeque::new(),
            replica,
            pins,
            request_id,
            result,
            sent_at: session.clock.monotonic_ms(),
            answers: None,
        });
        tick.sent += session.flush_outbound().await?;
        Ok(())
    }

    /// Send the next batch: every queued mutation with its record, once no call is on the wire,
    /// no snapshot is being installed, the feeds have reached what the last refusal or install
    /// waits for, and nothing sent awaits its entries through the feed (author on send, §4.4),
    /// unless the last call left a remainder.
    pub(crate) async fn dispatch(
        &mut self,
        session: &mut Session,
        feeds: &mut Feeds,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if self.busy(session) {
            return Ok(tick);
        }
        self.load(session, feeds)?;
        let pins = self.carry(session, feeds)?;
        if self.held(session, feeds)
            || (!self.remainder
                && session
                    .store
                    .read(|store| Ok(store.remote().pending().read()?))?
                    .mutations
                    == 0)
        {
            self.pin(session, pins, &mut tick).await?;
            return Ok(tick);
        }
        if !self.connect(session, &pins, &mut tick).await? {
            return Ok(tick);
        }
        let replica = session.replica()?;
        let writer = Writer::replica(replica.as_str());
        let remainder = self.remainder;
        let current = session.config.runtime.clone();
        let frame = Batch {
            deployment: session.config.deployment_url.origin(),
            replica: &replica,
            runtime: &session.config.runtime,
            acked: self.acked,
            pending: &[],
            pins: &pins,
            records: Vec::new(),
        }
        .measure();
        let (ready, pending, cut) = match session
            .store
            .write(move |store| Self::next(store, writer, remainder, &current, frame))?
        {
            Next::Hold => {
                self.pin(session, pins, &mut tick).await?;
                return Ok(tick);
            }
            Next::Drained => {
                self.remainder = false;
                self.pin(session, pins, &mut tick).await?;
                return Ok(tick);
            }
            Next::Send {
                ready,
                pending,
                cut,
            } => (ready, pending, cut),
        };
        self.wait = None;
        self.remainder = cut;
        let ready = ready
            .into_iter()
            .map(|ready| (Arc::new(ready.envelope), ready.record, ready.oversize))
            .collect::<Vec<_>>();
        let sent = ready
            .iter()
            .map(|(envelope, record, _)| Sent {
                envelope: Arc::clone(envelope),
                counter: record.counter,
            })
            .collect::<VecDeque<_>>();
        tick.push_attempted += sent.len();
        let args = Batch {
            deployment: session.config.deployment_url.origin(),
            replica: &replica,
            runtime: &session.config.runtime,
            acked: self.acked,
            pending: &pending,
            pins: &pins,
            records: ready
                .iter()
                .map(|(envelope, record, oversize)| match oversize {
                    Some(bytes) => envelope.oversize(record, *bytes),
                    None => envelope.pushed(record),
                })
                .collect(),
        }
        .args();
        let (request_id, result) = session
            .base
            .mutation_with_request_id(protocol::push_function()?.into_udf_path(), args);
        self.call = Some(Call {
            sent,
            replica,
            pins,
            request_id,
            result,
            sent_at: session.clock.monotonic_ms(),
            answers: None,
        });
        tick.sent += session.flush_outbound().await?;
        Ok(tick)
    }

    /// The batch the store holds: each queued mutation, oldest first, bound to the hosted ids
    /// the store knows and paired with its record by the mutation id the record was authored
    /// under, each at the seq it was authored on. A record naming a row an earlier record of the
    /// batch inserts, or a file whose upload the store holds, ends the batch before it: it goes
    /// once those are mapped. A batch holds as many records as one Convex array and as many as
    /// the call's arguments hold within Convex's bound, `frame` being the call's without them; a
    /// record that alone crosses it goes as its `oversize` entry. Only the records the call carries
    /// are marked sent.
    fn next(
        store: &EmbeddedStore,
        writer: Writer,
        remainder: bool,
        runtime: &RuntimeWireIdentity,
        frame: usize,
    ) -> RemoteResult<Next> {
        let fields = store.fields();
        if !remainder && fields.records()?.iter().any(|authored| authored.answered) {
            return Ok(Next::Hold);
        }
        let envelopes = store
            .remote()
            .envelope()
            .list(Limits::ARRAY_ITEMS.saturating_add(1))?;
        if envelopes.is_empty() {
            return Ok(Next::Drained);
        }
        match fields.replica()?.writer {
            None => fields.bind(writer)?,
            Some(bound) if bound == writer => {}
            Some(_) => {
                return Err(RemoteError::DeploymentMismatch(
                    "the store's records are another deployment's or replica's".to_owned(),
                ))
            }
        }
        let mut cut = false;
        let mut bound = Vec::with_capacity(envelopes.len());
        for (at, queued) in envelopes.into_iter().enumerate() {
            if at == Limits::ARRAY_ITEMS {
                cut = true;
                break;
            }
            let mut envelope = PushEnvelope::decode(queued)?;
            if envelope.runtime.contract_id != runtime.contract_id {
                return Err(RemoteError::DeploymentMismatch(format!(
                    "queued mutation {} uses wire contract {} (this app uses {}); local data was preserved, so update the app before replaying it",
                    envelope.mutation_id, envelope.runtime.contract_id, runtime.contract_id
                )));
            }
            envelope.runtime.clone_from(runtime);
            match bind(store, &mut envelope)? {
                Bound::Ready => {}
                Bound::Unresolved if bound.is_empty() => {}
                Bound::Unresolved | Bound::Uploading => break,
            }
            bound.push(envelope);
        }
        if bound.is_empty() {
            return Ok(Next::Hold);
        }
        fields.batch()?;
        let mut pending = Vec::new();
        let mut unanswered = BTreeMap::new();
        for authored in fields.records()? {
            if authored.answered {
                pending.push(authored.record.counter);
            } else {
                unanswered.insert(authored.mutation, authored.record);
            }
        }
        let listed = listed(&pending);
        let room = Limits::FUNCTION_ARGUMENT_BYTES.saturating_sub(frame + listed);
        let mut used = 0;
        let mut ready: Vec<Ready> = Vec::with_capacity(bound.len());
        for envelope in bound {
            let record = unanswered.remove(&envelope.mutation_id).ok_or_else(|| {
                RemoteError::Protocol(format!(
                    "queued mutation {} has no record: every replicated mutation authors one in \
                     the transaction that queues it",
                    envelope.mutation_id
                ))
            })?;
            if ready
                .last()
                .is_some_and(|last| last.record.counter >= record.counter)
            {
                return Err(RemoteError::protocol(
                    "queued mutations' records are not in counter order",
                ));
            }
            let mut bytes = envelope.pushed(&record).measure();
            let mut oversize = None;
            if used + bytes > room {
                if !ready.is_empty() {
                    cut = true;
                    break;
                }
                oversize = Some(frame + listed + bytes);
                bytes = envelope.oversize(&record, frame + listed + bytes).measure();
            }
            used += bytes;
            ready.push(Ready {
                envelope,
                record,
                oversize,
            });
        }
        if let Some(last) = ready.last() {
            fields.send(last.record.counter)?;
        }
        Ok(Next::Send {
            ready,
            pending,
            cut,
        })
    }
}

/// What `pending` adds to a call's arguments: the counters ride once, on the call, whose frame
/// measured them as `[]`.
fn listed(pending: &[u64]) -> usize {
    crate::json::Json::List(
        pending
            .iter()
            .map(|counter| crate::json::Json::Owned(crate::push::count(*counter)))
            .collect(),
    )
    .measure()
    .saturating_sub(2)
}

/// A queued mutation bound to the hosted ids the store holds, or one naming a file whose upload
/// the store still holds, or a row no hosted id maps yet.
enum Bound {
    Ready,
    /// At the batch's front no earlier record will map it: the deployment's run refuses it.
    Unresolved,
    Uploading,
}

fn bind(store: &EmbeddedStore, envelope: &mut PushEnvelope) -> RemoteResult<Bound> {
    if names_upload(store, envelope)? {
        return Ok(Bound::Uploading);
    }
    if !map_id_paths_to_hosted(store, &mut envelope.args, &envelope.id_paths)? {
        return Ok(Bound::Unresolved);
    }
    for (table, row_id) in &mut envelope.reads {
        let local_id = local_id_of(store, table, row_id)?;
        if let Some(hosted) = hosted_id_of(store, &local_id)? {
            *row_id = hosted;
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
    if unresolved {
        return Ok(Bound::Unresolved);
    }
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
    Ok(Bound::Ready)
}

fn map_id_paths_to_hosted(
    store: &EmbeddedStore,
    args: &mut value::Value,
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
            *value = value::Value::String(hosted);
        } else if is_unresolved_local_id(text) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a file the record names, in its arguments or a revision it carries, is one whose
/// upload this store still holds: the record waits for the upload to map it rather than go naming
/// a file no replay will map.
fn names_upload(store: &EmbeddedStore, envelope: &PushEnvelope) -> RemoteResult<bool> {
    if uploading(store, &envelope.args, &envelope.id_paths)? {
        return Ok(true);
    }
    for checkpoint in &envelope.revision_checkpoints {
        if let Some(revision) = &checkpoint.revision {
            if uploading(store, revision, &checkpoint.id_paths)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether an id path of `args` names a file whose upload this store still holds.
fn uploading(store: &EmbeddedStore, args: &value::Value, paths: &[String]) -> RemoteResult<bool> {
    for path in paths {
        let Some(id) = args.pointer(path).and_then(value::Value::as_str) else {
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

pub(super) fn local_id_of(store: &EmbeddedStore, table: &str, text: &str) -> RemoteResult<String> {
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

/// A `table|suffix` local id that has no hosted mapping yet: a row whose insert has not settled.
fn is_unresolved_local_id(text: &str) -> bool {
    match text.split_once('|') {
        Some((table, suffix)) => !suffix.is_empty() && is_local_id_table(table),
        None => false,
    }
}
