//! docs/spec/sync/push.yaml, Serial

use crate::store::Access::Partition;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

use sequence::Writer;
use storage::{Locus, WIRE_ENDPOINT_PUSH};
use value::Limits;

use super::{
    held::Taken,
    ops::Waiter,
    outcome::{Effect, Entry, Event, Refusal, State, Wire},
    session::{Session, function_result_error},
    settle::Settlement,
};
use crate::{
    RemoteError, RemoteResult, RemoteTick,
    held::{Answer, Code, Held, Resumed, Settled, Verdict},
    json::Json,
    protocol,
    push::{
        Batch, Batched, HeldCall, PushEnvelope, RecordAnswer, RejectionCode, ReplicaId,
        RuntimeWireIdentity,
    },
    sync::{FunctionResult, SessionRequestSeqNumber, Timestamp},
};

/// docs/spec/sync/push.yaml, Closed, Untyped, Durable
enum Reply {
    /// docs/spec/sync/remote.yaml, Batched
    Wire,
    /// docs/spec/sync/remote.yaml, Settled
    Answered(FunctionResult, Option<Timestamp>),
    /// docs/spec/sync/remote.yaml, Settled
    Read {
        answers: VecDeque<RecordAnswer>,
        at: Option<Timestamp>,
    },
}

/// docs/spec/sync/remote.yaml, Batched
struct Call {
    request: SessionRequestSeqNumber,
    sent: VecDeque<Arc<PushEnvelope>>,
    carried: usize,
    room: usize,
    reply: Reply,
    sent_at: u64,
    /// docs/spec/sync/pages.yaml, Echo
    born: Option<Born>,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    held: bool,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    whole: bool,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    landed: Vec<(String, value::Shared)>,
    /// docs/spec/fields/feeds.yaml, Reasked
    grants: Vec<crate::push::RowGrant>,
    /// docs/spec/sync/remote.yaml, Batched
    went: VecDeque<Entry>,
    /// docs/spec/sync/reclaim.yaml, Fresh
    retired: bool,
    /// docs/spec/sync/reclaim.yaml, Sealed
    sealing: Vec<[u8; 16]>,
}

impl Call {
    fn new(
        request: SessionRequestSeqNumber,
        ready: Vec<Ready>,
        sent_at: u64,
        held: Option<&HeldCall>,
        (retired, sealing): (bool, Vec<[u8; 16]>),
    ) -> Self {
        let went = ready.iter().map(|ready| ready.went).collect();
        let sent = ready
            .into_iter()
            .map(|ready| ready.envelope)
            .collect::<VecDeque<_>>();
        // docs/spec/fields/log.yaml, Prepared
        let holds = sent.iter().any(|envelope| !envelope.held.is_empty());
        Self {
            went,
            born: Born::of(&sent),
            request,
            carried: sent.len(),
            room: 0,
            sent,
            reply: Reply::Wire,
            sent_at,
            held: held.is_some() && holds,
            whole: held.is_some_and(|held| held.whole),
            landed: Vec::new(),
            grants: Vec::new(),
            retired,
            sealing,
        }
    }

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
    minted: BTreeSet<(String, String)>,
}

impl Born {
    fn of(sent: &VecDeque<Arc<PushEnvelope>>) -> Option<Self> {
        let mut born: Option<Self> = None;
        for envelope in sent {
            if envelope.inserts.is_empty() {
                continue;
            }
            let held = born.get_or_insert_with(Self::default);
            held.counter = envelope.counter;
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
        self.minted.extend(other.minted.iter().cloned());
    }
}

/// docs/spec/sync/pages.yaml, Echo
#[derive(Clone, Copy)]
pub(crate) struct Echo<'a> {
    call: Option<&'a Born>,
    crossed: Option<&'a Born>,
    fenced: bool,
}

impl Echo<'_> {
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

/// docs/spec/sync/remote.yaml, Batched
struct Ready {
    envelope: Arc<PushEnvelope>,
    entry: String,
    /// docs/spec/sync/remote.yaml, Batched
    went: Entry,
}

impl Ready {
    /// docs/spec/mutations/admission.yaml, Asked
    fn asked(&self) -> bool {
        self.went == Entry::Asked
    }

    fn entries(ready: &[Self], asked: bool) -> Vec<Json<'_>> {
        ready
            .iter()
            .filter(|ready| ready.asked() == asked)
            .map(|ready| Json::Raw(&ready.entry))
            .collect()
    }
}

/// docs/spec/sync/remote.yaml, Batched
#[derive(Default)]
struct Mints {
    entries: Vec<(String, i64)>,
    fence: bool,
    /// docs/spec/sync/remote.yaml, Batched
    cursors: BTreeMap<String, (i64, usize)>,
    /// docs/spec/sync/remote.yaml, Batched
    born: BTreeMap<String, BTreeSet<String>>,
}

impl Mints {
    /// docs/spec/sync/remote.yaml, Batched
    fn bear(&mut self, envelope: &PushEnvelope) {
        for insert in &envelope.inserts {
            self.born
                .entry(insert.table.clone())
                .or_default()
                .insert(insert.local_id.clone());
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded; docs/spec/sync/push.yaml, Lost
    fn keys(
        &self,
        store: &storage::Step<'_>,
        held: &mut Held,
        envelope: &PushEnvelope,
    ) -> RemoteResult<bool> {
        let fields = store.fields();
        for entry in &envelope.held {
            let born = self
                .born
                .get(&entry.table)
                .is_some_and(|rows| rows.contains(&entry.row_id));
            let keyed = fields.minted(&entry.held, |holds| {
                let minted = holds
                    .fields
                    .get(&entry.held)
                    .and_then(|field| field.record(entry.counter))
                    .is_some_and(|record| record.stage.phase() != storage::held::Phase::Local);
                if minted {
                    return Ok(true);
                }
                Ok(held
                    .keys(&mut holds.fields, &entry.held, Some(envelope.counter), born)
                    .map_err(storage::StorageError::from)?
                    && held
                        .named(&mut holds.fields, &entry.held, entry.counter)
                        .map_err(storage::StorageError::from)?)
            })?;
            if !keyed {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// docs/spec/fields/log.yaml, Unlanded
    fn behind(store: &storage::Step<'_>, held: &mut Held) -> RemoteResult<()> {
        let Some(last) = store.remote().envelope().last()? else {
            return Ok(());
        };
        if held.behind().is_some_and(|walked| *walked >= last) {
            return Ok(());
        }
        for name in store.fields().owned()? {
            held.hold(&name);
        }
        held.walked(last);
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Unlanded
    fn unkeyed(store: &storage::Step<'_>, envelope: &mut PushEnvelope) -> RemoteResult<bool> {
        let fields = store.fields();
        let written = envelope.held.len();
        let mut kept = Vec::with_capacity(written);
        for entry in std::mem::take(&mut envelope.held) {
            let held = fields.minted(&entry.held, |holds| {
                Ok(holds
                    .fields
                    .get(&entry.held)
                    .is_some_and(|field| field.record(entry.counter).is_some()))
            })?;
            if held {
                kept.push(entry);
            }
        }
        let refused = kept.len() != written;
        envelope.held = kept;
        Ok(refused)
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn mint(
        &mut self,
        store: &storage::Step<'_>,
        held: &mut Held,
        envelope: &mut PushEnvelope,
    ) -> RemoteResult<Vec<(String, i64)>> {
        let fields = store.fields();
        let mut entries = Vec::with_capacity(envelope.held.len());
        for entry in &mut envelope.held {
            if let Some(hosted) = hosted_id_of(store, &entry.table, &entry.row_id)? {
                entry.row_id = hosted;
            }
            let mut at = self.cursors.get(&entry.held).copied();
            let (ops, pair, fence, (writer, emptied)) = fields.minted(&entry.held, |holds| {
                let (ops, pair, fence) = held
                    .minted(&mut holds.fields, &entry.held, entry.counter, &mut at)
                    .map_err(storage::StorageError::from)?;
                let field = holds.fields.get(&entry.held);
                let writer = field
                    .and_then(|field| field.writer_of(entry.counter))
                    .unwrap_or(held.writer);
                let emptied = field
                    .and_then(|field| field.record(entry.counter))
                    .is_some_and(|record| record.emptied);
                Ok((ops, pair, fence, (writer, emptied)))
            })?;
            self.fence |= fence;
            if let Some(at) = at {
                self.cursors.insert(entry.held.clone(), at);
            }
            let mut rows = Vec::with_capacity(ops.len());
            let own = writer.tie();
            for edited in ops {
                let row = sequence::chunk::op::Row { ops: edited.ops }
                    .encode(sequence::chunk::op::Row::OWN, Some(own))
                    .map_err(|error| storage::StorageError::Invariant(error.to_string()))?;
                rows.push((edited.address, row));
            }
            entry.minted = Some((rows, pair));
            entry.emptied = emptied;
            entries.push((entry.held.clone(), entry.counter));
        }
        Ok(entries)
    }
}

/// docs/spec/sync/reclaim.yaml, Settled; docs/spec/sync/push.yaml, Untyped
#[derive(Clone, Copy)]
struct Limit {
    records: usize,
    through: Option<u64>,
    below: Option<u64>,
    asked: Option<u64>,
}

/// docs/spec/fields/log.yaml, Unlanded
const UNKEYED: &str =
    "a collaborative field's write was refused as it was keyed on the field's first answer";

/// docs/spec/sync/push.yaml, Carried; docs/spec/runtime/limits/transactions.yaml, Room
const CARRIES: usize = 1 + Limits::PUSH_CONTEXTS - Limits::SETTLE_CONTEXTS;

/// docs/spec/sync/remote.yaml, Batched
enum Next {
    /// docs/spec/sync/remote.yaml, Batched
    Hold,
    /// docs/spec/sync/reclaim.yaml, Sealed
    Drained,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    Send {
        ready: Vec<Ready>,
        cut: bool,
        held: Option<Member>,
    },
}
enum Member {
    Empty(HeldCall),
    Flight {
        entries: Vec<(String, i64)>,
        fence: bool,
    },
}

impl Member {
    /// docs/spec/sync/link.yaml, Called; docs/spec/storage/durability.md, Marker
    fn send(
        self,
        session: &Session,
        batch: Writer,
        held: &mut Held,
        watch: &super::held::Watch,
        after: Option<Timestamp>,
    ) -> RemoteResult<HeldCall> {
        let mut call = match self {
            Self::Empty(call) => call,
            Self::Flight { entries, fence } => {
                // docs/spec/storage/end.md, Failed
                let plan = session.store.step(Partition, |store| {
                    let (plan, _) = store.fields().held(&[], |holds| {
                        held.prepare(&mut holds.fields, &entries, fence)
                            .map_err(storage::StorageError::from)
                    })?;
                    Ok(plan)
                })?;
                if plan.call.writer != batch {
                    return Err(foreign_writer());
                }
                let sent = held.sent(plan);
                let mut call = carried(&sent);
                call.forget = watch.marked(&sent.forget);
                call
            }
        };
        call.after = after.map(Timestamp::nanos);
        Ok(call)
    }
}

/// docs/spec/sync/push.yaml, Untyped, Closed
#[derive(Clone, Default)]
enum Failed {
    #[default]
    None,
    /// docs/spec/sync/remote.yaml, Batched
    Halved {
        through: u64,
        carries: usize,
        doubles: bool,
        answered: usize,
    },
    /// docs/spec/sync/push.yaml, Untyped, Refused
    Refuse {
        counter: u64,
        refusal: Refusal,
        failed: value::Value,
        through: u64,
        carries: usize,
    },
}

impl Failed {
    const fn carries(&self) -> usize {
        match self {
            Self::None => CARRIES,
            Self::Halved { carries, .. } | Self::Refuse { carries, .. } => *carries,
        }
    }

    const fn through(&self) -> Option<u64> {
        match self {
            Self::None => None,
            Self::Halved { through, .. } => Some(*through),
            Self::Refuse { counter, .. } => Some(*counter),
        }
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn state(&self, envelope: &PushEnvelope) -> State {
        match self {
            Self::Refuse {
                counter, refusal, ..
            } if *counter == envelope.counter => State::Stub(*refusal),
            Self::None | Self::Halved { .. } | Self::Refuse { .. } => State::Queued,
        }
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn entry<'a>(&'a self, envelope: &'a PushEnvelope, went: Entry) -> Json<'a> {
        match (self, went) {
            (_, Entry::Asked) => envelope.asked(),
            (Self::Refuse { failed, .. }, Entry::Stub(_)) => envelope.failed(Json::Value(failed)),
            (_, Entry::Pushed | Entry::Stub(_) | Entry::Oversize) => envelope.pushed(),
        }
    }

    /// docs/spec/sync/push.yaml, Untyped
    fn refuse(&mut self, sent: &VecDeque<Arc<PushEnvelope>>, reason: &str) {
        let Some(front) = sent.front() else {
            return;
        };
        let carries = match self {
            Self::None => 1,
            Self::Halved { carries, .. } | Self::Refuse { carries, .. } => *carries,
        };
        self.stub(front.counter, Refusal::Rejected, rejected(reason), carries);
    }

    /// docs/spec/sync/push.yaml, Refused
    fn refused(&mut self, counter: u64, refusal: Refusal, failed: value::Value) {
        let carries = match self {
            Self::None => CARRIES,
            Self::Halved { carries, .. } | Self::Refuse { carries, .. } => *carries,
        };
        self.stub(counter, refusal, failed, carries);
    }

    fn stub(&mut self, counter: u64, refusal: Refusal, failed: value::Value, carries: usize) {
        let through = match self {
            Self::None => counter,
            Self::Halved { through, .. } | Self::Refuse { through, .. } => (*through).max(counter),
        };
        *self = Self::Refuse {
            counter,
            refusal,
            failed,
            through,
            carries,
        };
    }

    /// docs/spec/sync/push.yaml, Closed
    fn halve(&mut self, sent: &VecDeque<Arc<PushEnvelope>>, doubles: bool) {
        let Some(back) = sent.back() else {
            return;
        };
        let through = match self {
            Self::Halved { through, .. } | Self::Refuse { through, .. } => {
                back.counter.max(*through)
            }
            Self::None => back.counter,
        };
        *self = Self::Halved {
            through,
            carries: sent.len().div_ceil(2),
            doubles,
            answered: 0,
        };
    }

    /// docs/spec/sync/push.yaml, Untyped
    fn answered(&mut self, ran: usize) {
        if let Self::Halved {
            carries,
            doubles,
            answered,
            ..
        } = self
        {
            *answered = (*answered).max(ran);
            if *doubles {
                *carries = carries.saturating_mul(2).min(CARRIES);
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn settled(&mut self, counter: u64, ran: usize) -> Option<usize> {
        match self {
            Self::Halved {
                through,
                doubles,
                answered,
                ..
            } if counter >= *through => {
                let proved = (!*doubles).then_some((*answered).max(ran));
                *self = Self::None;
                proved
            }
            Self::Refuse { through, .. } if counter >= *through => {
                *self = Self::None;
                None
            }
            Self::Refuse {
                counter: refused,
                through,
                carries,
                ..
            } if *refused == counter => {
                *self = Self::Halved {
                    through: *through,
                    carries: *carries,
                    doubles: true,
                    answered: 0,
                };
                None
            }
            Self::None | Self::Halved { .. } | Self::Refuse { .. } => None,
        }
    }
}

/// docs/spec/sync/push.yaml, Untyped
#[derive(Default)]
struct Failure {
    state: Failed,
    fits: Option<usize>,
}

impl Failure {
    fn carries(&self) -> usize {
        let carries = self.state.carries();
        self.fits.map_or(carries, |fits| carries.min(fits))
    }

    fn settled(&mut self, counter: u64, ran: usize) {
        if let Some(proved) = self.state.settled(counter, ran) {
            self.fits = Some(self.fits.map_or(proved, |fits| fits.min(proved)));
        }
    }
}

/// docs/spec/sync/push.yaml, Durable
#[derive(Default)]
struct Answers {
    fenced: Option<u64>,
    /// docs/spec/storage/durability.md, Asked
    unfenced: VecDeque<(u64, u64)>,
}

impl Answers {
    fn settled(&mut self, (fences, begun): (u64, u64), wire: u64) {
        self.fence(fences);
        match self.unfenced.back_mut() {
            Some((at, newest)) if *at == begun => *newest = (*newest).max(wire),
            _ => self.unfenced.push_back((begun, wire)),
        }
    }

    fn fence(&mut self, fences: u64) {
        while let Some((_, wire)) = self.unfenced.pop_front_if(|(at, _)| *at < fences) {
            self.fenced = Some(self.fenced.map_or(wire, |held| held.max(wire)));
        }
    }

    fn unnamed(&self, named: Option<u64>) -> u64 {
        self.unfenced.back().map_or_default(|(_, wire)| {
            wire.saturating_add(1)
                .saturating_sub(named.map_or_default(|named| named.saturating_add(1)))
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
    /// docs/spec/sync/reclaim.yaml, Rotate
    reclaimed: Option<u64>,
    /// docs/spec/sync/reclaim.yaml, Taken
    taken: Option<u64>,
    /// docs/spec/sync/remote.yaml, Batched
    remainder: bool,
    /// docs/spec/sync/push.yaml, Untyped
    failure: Failure,
    /// docs/spec/sync/push.yaml, Carried
    window: Option<usize>,
    /// docs/spec/sync/remote.yaml, Settled
    carried: RemoteTick,
    /// docs/spec/fields/log.yaml, Behind
    committed_at: Option<Timestamp>,
    /// docs/spec/sync/remote.yaml, Batched
    replica: Option<ReplicaId>,
    /// docs/spec/sync/remote.yaml, Batched
    batch: Option<ReplicaId>,
    /// docs/spec/mutations/admission.yaml, Unbound
    unbound: bool,
    /// docs/spec/sync/remote.yaml, Batched
    dropped: Vec<SessionRequestSeqNumber>,
    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) answered: u64,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    held: Option<Held>,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    watch: super::held::Watch,
    /// docs/spec/sync/peers.yaml, Return
    pub(crate) shared: Option<u64>,
    /// docs/spec/mutations/admission.yaml, Asked
    pub(crate) asked: Option<u64>,
    /// docs/spec/mutations/admission.yaml, Asked
    unasked: Option<u64>,
    /// docs/spec/sync/peers.yaml, Released
    placed: Vec<storage::PlacedHeld>,
    /// docs/spec/sync/peers.yaml, Ranked
    left: Vec<storage::LeftHeld>,
    /// docs/spec/sync/peers.yaml, Ranked
    pub(crate) followed: Vec<String>,
    /// docs/spec/fields/log.yaml, Unlanded
    pub(crate) keyed: bool,
    /// docs/spec/fields/sequencer.yaml, Lag
    gone: BTreeSet<String>,
    /// docs/spec/fields/log.yaml, Hold
    waiting: Option<Stall>,
}

/// docs/spec/fields/log.yaml, Hold
struct Stall {
    counter: u64,
    wait: crate::push::Wait,
    passed: bool,
}

impl PushLane {
    /// docs/spec/fields/log.yaml, Owed
    pub(crate) fn waits(&self) -> Option<&crate::push::Wait> {
        self.waiting
            .as_ref()
            .filter(|waiting| !waiting.passed)
            .map(|waiting| &waiting.wait)
    }

    /// docs/spec/fields/log.yaml, Hold
    fn waited(&self, front: Option<u64>) -> Option<(u64, u64)> {
        self.waiting
            .as_ref()
            .filter(|waiting| front.is_none_or(|front| front == waiting.counter))
            .map(|waiting| (waiting.counter, waiting.wait.backlog))
    }

    /// docs/spec/fields/log.yaml, Hold
    pub(crate) fn pass(&mut self) {
        if let Some(waiting) = self.waiting.as_mut() {
            waiting.passed = true;
            self.remainder = true;
        }
    }

    /// docs/spec/fields/sequencer.yaml, Lag; docs/spec/sync/status.yaml, Idle
    pub(crate) fn lagging(&mut self, session: &Session) -> RemoteResult<usize> {
        let Some(held) = self.held.as_mut() else {
            return Ok(0);
        };
        let mut moved = Vec::new();
        if held.lagging() > 0 || !self.gone.is_empty() {
            let (stood, fell) = session
                .store
                .step(Partition, |store| Ok(store.fields().fallen()?))?
                .into_iter()
                .partition(|name| self.gone.contains(name));
            held.fell(fell);
            moved = stood;
        }
        moved.extend(held.lag_moved());
        moved.sort_unstable();
        moved.dedup();
        let mut lags = Vec::new();
        for name in moved {
            if held.lags(&name) || held.trails(&name) {
                lags.push(name);
            } else {
                held.lag(&name, false);
                self.gone.remove(&name);
            }
        }
        if !lags.is_empty() {
            let standing = session
                .store
                .step(Partition, |store| Ok(store.fields().standing(&lags)?))?;
            for (name, stands) in lags.into_iter().zip(standing) {
                held.lag(&name, stands);
                if stands {
                    self.gone.remove(&name);
                } else {
                    self.gone.insert(name);
                }
            }
        }
        Ok(held.lagging())
    }

    /// docs/spec/sync/hosted.yaml, Resolved
    pub(crate) fn trailing(&self) -> bool {
        self.held.as_ref().is_some_and(Held::trailing)
    }

    #[cfg(feature = "counters")]
    pub(crate) fn reads(&self) -> usize {
        self.watch.count()
    }

    #[cfg(feature = "counters")]
    pub(crate) fn transitions(&self) -> u64 {
        self.watch.transitions
    }

    #[cfg(feature = "counters")]
    pub(crate) fn walked(&self) -> u64 {
        self.held.as_ref().map_or_default(|held| held.counts.walked)
    }

    #[cfg(feature = "counters")]
    pub(crate) fn deferred(&self) -> (u64, usize) {
        self.held
            .as_ref()
            .map_or_default(|held| (held.counts.deferred, held.deferring().len()))
    }

    #[cfg(feature = "counters")]
    pub(crate) fn stall(&self) -> String {
        let call = self.call.as_ref().map_or_else(
            || "none".to_owned(),
            |call| {
                format!(
                    "sent={} answered={} answers={}",
                    call.sent.len(),
                    matches!(call.reply, Reply::Answered(..)),
                    match &call.reply {
                        Reply::Read { answers, .. } => answers.len(),
                        Reply::Wire | Reply::Answered(..) => 0,
                    }
                )
            },
        );
        format!(
            "call[{call}] remainder={} reclaimed={} unbound={}",
            self.remainder,
            self.reclaimed.is_some(),
            self.unbound
        )
    }

    /// docs/spec/mutations/admission.yaml, Unbound
    pub(crate) fn rebind(&mut self) {
        self.unbound = false;
    }

    /// docs/spec/sync/remote.yaml, Settled
    pub(crate) fn answered(&mut self, result: FunctionResult, at: Option<Timestamp>) {
        if let Some(call) = self.call.as_mut()
            && let Reply::Wire = call.reply
        {
            call.reply = Reply::Answered(result, at);
        }
    }

    /// docs/spec/sync/remote.yaml, Settled
    pub(crate) fn carried(&mut self) -> RemoteTick {
        std::mem::take(&mut self.carried)
    }

    /// docs/spec/sync/push.yaml, Closed
    pub(crate) fn reopened(&mut self, session: &mut Session) {
        for request in self.dropped.drain(..) {
            session.base.forget(request);
        }
        if let Some(born) = self
            .call
            .as_ref()
            .filter(|call| matches!(call.reply, Reply::Wire) && session.base.handed(call.request))
            .and_then(Call::bearing)
        {
            self.crossed.get_or_insert_with(Born::default).join(born);
        }
        if let Some((limit, request)) = session.lost.take() {
            self.lost(session, &limit, request);
        }
        let Some(call) = self.call.take_if(|call| {
            call.went.front().is_some_and(|&entry| {
                State::Wire(entry, Wire::Sent)
                    .step(Event::Close {
                        alone: call.sent.len() == 1,
                    })
                    .1
                    .iter()
                    .any(|effect| effect == Effect::Halve)
            }) && matches!(call.reply, Reply::Wire)
                && session.base.handed(call.request)
        }) else {
            return;
        };
        session.base.forget(call.request);
        session.ops.answered(call.request);
        self.failure.state.halve(&call.sent, true);
        match self.held_answer(session, call.held, Answer::Kept) {
            Ok(taken) => told(&mut self.carried, taken),
            Err(error) => self.carried.push_error(error.to_string()),
        }
    }

    /// docs/spec/sync/push.yaml, Closed
    fn lost(&mut self, session: &mut Session, limit: &str, request: SessionRequestSeqNumber) {
        let Some(call) = self
            .call
            .as_mut()
            .filter(|call| call.request == request && matches!(call.reply, Reply::Wire))
        else {
            return;
        };
        session.base.forget(request);
        session.ops.answered(request);
        call.reply = Reply::Answered(
            FunctionResult::ErrorMessage(format!(
                "{limit}: the deployment closed the socket as the call crossed a Convex limit"
            )),
            None,
        );
    }

    /// docs/spec/sync/replication.yaml, Unaccepted
    pub(crate) fn forget(&mut self, session: &mut Session) {
        let Some(call) = self.call.take() else {
            return;
        };
        if let Some(born) = call.bearing() {
            self.crossed.get_or_insert_with(Born::default).join(born);
        }
        session.ops.answered(call.request);
        if session.base.handed(call.request) {
            self.dropped.push(call.request);
        } else {
            session.base.forget(call.request);
        }
        match self.held_answer(session, call.held, Answer::Kept) {
            Ok(taken) => told(&mut self.carried, taken),
            Err(error) => self.carried.push_error(error.to_string()),
        }
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    fn held_of<'h>(
        (slot, watch, carried): (
            &'h mut Option<Held>,
            &mut super::held::Watch,
            &mut RemoteTick,
        ),
        session: &Session,
        writer: Writer,
    ) -> RemoteResult<(&'h mut Held, HeldCall)> {
        if let Some(held) = slot.as_mut() {
            Self::took(held, watch, session)?;
        }
        let held = match slot {
            Some(held) if held.writer == writer => held,
            _ => {
                let (_, written) = session
                    .store
                    .step(Partition, |store| Ok(store.replica().retake()?))?;
                told(carried, (Vec::new(), written));
                slot.insert(Self::resumed(session, writer)?)
            }
        };
        let bound = HeldCall::new(
            value::Hex::encode(&writer.0),
            watch.marked(&held.revised()),
            true,
            Vec::new(),
        );
        Ok((held, bound))
    }

    /// docs/spec/fields/merge.yaml, Assigned; docs/spec/fields/feeds.yaml, Reasked
    fn took(
        held: &mut Held,
        watch: &mut super::held::Watch,
        session: &Session,
    ) -> RemoteResult<()> {
        let (refused, granted) = session.store.step(Partition, |store| {
            let fields = store.fields();
            let granted = fields
                .granted()?
                .into_iter()
                .map(|(table, row)| {
                    let hosted = hosted_id_of(store, &table, &row)?.unwrap_or_else(|| row.clone());
                    Ok((table, row, hosted))
                })
                .collect::<RemoteResult<Vec<_>>>()?;
            Ok((fields.refused()?, granted))
        })?;
        watch.handed(granted);
        held.respelled(refused);
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Unlanded; docs/spec/sync/push.yaml, Lost
    fn resumed(session: &Session, writer: Writer) -> RemoteResult<Held> {
        session.store.step(Partition, |store| {
            let ((minted, unsent), _) = store.fields().held(&[], |holds| {
                let mut minted = Vec::new();
                let mut unsent = Vec::new();
                for (name, field) in &holds.fields {
                    let mut local = false;
                    for record in field.recorded() {
                        if record.stage.phase() == storage::held::Phase::Local {
                            local = true;
                            continue;
                        }
                        minted.push(Resumed {
                            name: name.clone(),
                            counter: record.counter,
                            writer: record.writer,
                            answered: record.stage.answered(),
                            retracted: record.stage.retracted(),
                        });
                    }
                    if local {
                        unsent.push(name.clone());
                    }
                }
                Ok((minted, unsent))
            })?;
            let lost: BTreeSet<String> = minted
                .iter()
                .filter(|record| !record.answered)
                .map(|record| record.name.clone())
                .collect();
            if !lost.is_empty() {
                let names: Vec<String> = lost.into_iter().collect();
                store.fields().held(&names, |holds| {
                    for record in minted.iter().filter(|record| !record.answered) {
                        if let Some(field) = holds.fields.get_mut(&record.name) {
                            field.keep(record.counter);
                        }
                    }
                    Ok(())
                })?;
            }
            let mut held = Held::resume(writer, &minted);
            for name in &unsent {
                held.hold(name);
            }
            Ok(held)
        })
    }

    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    pub(crate) fn held_turn(
        &mut self,
        session: &mut Session,
        paged: &mut super::held::Paged,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let Some(replica) = ReplicaId::decode(session.store.replica()?) else {
            return Ok(tick);
        };
        let writer = Writer::replica(replica.as_str());
        if self.held.as_ref().is_none_or(|held| held.writer != writer) {
            let resumed = Self::resumed(session, writer)?;
            let (placed, left) = Self::placed_held(session)?;
            self.held = Some(resumed);
            self.gone.clear();
            self.placed.extend(placed);
            self.left.extend(left);
        }
        let Some(held) = self.held.as_mut() else {
            return Ok(tick);
        };
        for name in self.followed.drain(..) {
            held.hold(&name);
        }
        Self::took(held, &mut self.watch, session)?;
        if !self.placed.is_empty() {
            held.placed(std::mem::take(&mut self.placed));
        }
        if !self.left.is_empty() {
            let ts = u64::try_from(session.base.version().ts.nanos()).unwrap_or(0);
            held.left(std::mem::take(&mut self.left), ts);
        }
        let transitions = self.watch.transitions;
        let turned = self.watch.turn(session, held, paged, &mut tick);
        self.keyed |= self.watch.transitions != transitions && held.waited();
        match turned {
            Ok(()) => Ok(tick),
            Err(error) => self.failed(tick, error),
        }
    }

    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    pub(crate) fn withholding(&self) -> bool {
        self.watch.withholding()
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(crate) fn place(&mut self, held: Vec<storage::PlacedHeld>) {
        self.placed.extend(held);
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub(crate) fn leave(&mut self, left: Vec<storage::LeftHeld>) {
        self.left.extend(left);
    }

    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    fn placed_held(
        session: &Session,
    ) -> RemoteResult<(Vec<storage::PlacedHeld>, Vec<storage::LeftHeld>)> {
        session.store.step(Partition, |store| {
            Ok(store
                .fields()
                .held(&[], |holds| {
                    let (mut placed, mut left) = (Vec::new(), Vec::new());
                    for (name, field) in &holds.fields {
                        for (dot, writer) in field.placed() {
                            placed.push(storage::PlacedHeld {
                                field: name.clone(),
                                dot,
                                writer,
                            });
                        }
                        for dot in field.decided() {
                            left.push(storage::LeftHeld {
                                field: name.clone(),
                                dot,
                                landed: true,
                            });
                        }
                    }
                    Ok((placed, left))
                })?
                .0)
        })
    }

    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    fn held_answer(
        &mut self,
        session: &Session,
        carried: bool,
        answer: Answer,
    ) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut().filter(|held| carried && held.busy()) else {
            return Ok(Taken::default());
        };
        Self::took(held, &mut self.watch, session)?;
        held.heard = session
            .store
            .step(Partition, |store| Ok(store.fields().heard()?))?;
        let mut names = held.flying();
        names.extend(held.deferring());
        if let Answer::Ran { chunks, .. } = &answer {
            names.extend(chunks.iter().map(|(name, _)| name.clone()));
        }
        names.sort_unstable();
        names.dedup();
        session.store.step(Partition, |store| {
            Ok(store.fields().held(&names, |holds| {
                let settled = held
                    .answer(&mut holds.fields, answer)
                    .map_err(storage::StorageError::from)?;
                super::held::reject(holds, &settled, None);
                Ok(settled)
            })?)
        })
    }

    /// docs/spec/sync/pages.yaml, Applied
    pub(super) fn held_retract(&mut self, session: &Session, through: u64) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut() else {
            return Ok(Taken::default());
        };
        if !held.retracts(through) {
            return Ok(Taken::default());
        }
        Self::took(held, &mut self.watch, session)?;
        let names = held.retracted(through);
        session.store.step(Partition, |store| {
            Ok(store.fields().held(&names, |holds| {
                held.retract(&mut holds.fields, through)
                    .map_err(storage::StorageError::from)?;
                Ok(Vec::new())
            })?)
        })
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    fn held_heard(&mut self, session: &Session) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut() else {
            return Ok(Taken::default());
        };
        Self::took(held, &mut self.watch, session)?;
        let deferring = held.deferring();
        if deferring.is_empty() {
            return Ok(Taken::default());
        }
        let heard = session
            .store
            .step(Partition, |store| Ok(store.fields().heard()?))?;
        session.store.step(Partition, |store| {
            Ok(store.fields().held(&deferring, |holds| {
                let settled = held
                    .hear(&mut holds.fields, heard)
                    .map_err(storage::StorageError::from)?;
                super::held::reject(holds, &settled, None);
                Ok(settled)
            })?)
        })
    }

    /// docs/spec/sync/reset.md, Denied
    pub(crate) fn denied(
        &mut self,
        session: &Session,
        result: Option<&FunctionResult>,
    ) -> RemoteResult<()> {
        let denied = Session::denied(result)?;
        if denied.is_empty() {
            return Ok(());
        }
        let Some(replica) = ReplicaId::decode(session.store.replica()?) else {
            return Ok(());
        };
        let (held, _) = Self::held_of(
            (&mut self.held, &mut self.watch, &mut self.carried),
            session,
            Writer::replica(replica.as_str()),
        )?;
        session.store.step(Partition, |store| {
            let (places, _) = store.fields().held(&[], |holds| {
                Ok(holds
                    .places
                    .iter()
                    .map(|(name, place)| (name.clone(), place.clone()))
                    .collect::<Vec<_>>())
            })?;
            let mut named = HashMap::with_capacity(places.len());
            for (name, place) in places {
                let row = hosted_id_of(store, &place.table, &place.row)?
                    .unwrap_or_else(|| place.row.clone());
                named.insert(storage::reference(&place.table, &row, &place.name), name);
            }
            let (records, logged): (Vec<_>, Vec<_>) = denied
                .into_iter()
                .partition(|(field, ..)| named.contains_key(field));
            let records: Vec<(String, i64, Code, Writer)> = records
                .into_iter()
                .filter_map(|(field, counter, code, writer)| {
                    Some((named.get(&field)?.clone(), counter, code, writer))
                })
                .collect();
            if !records.is_empty() {
                let mut fields: Vec<String> =
                    records.iter().map(|(name, ..)| name.clone()).collect();
                fields.sort_unstable();
                fields.dedup();
                store.fields().held(&fields, |holds| {
                    let settled = held
                        .denied(&mut holds.fields, &records)
                        .map_err(storage::StorageError::from)?;
                    super::held::reject(holds, &settled, None);
                    Ok(())
                })?;
            }
            let logged: Vec<(Writer, String, u64, storage::Rejection)> = logged
                .into_iter()
                .filter_map(|(field, counter, code, writer)| {
                    Some((
                        writer,
                        field,
                        u64::try_from(counter).ok()?,
                        code.rejection(),
                    ))
                })
                .collect();
            if !logged.is_empty() {
                store.fields().denied(&logged)?;
            }
            Ok(())
        })
    }

    /// docs/spec/sync/reclaim.yaml, Taken
    fn rotated(&mut self, session: &Session) -> RemoteResult<Taken> {
        let writer = Writer::replica(session.replica()?.as_str());
        Self::held_of(
            (&mut self.held, &mut self.watch, &mut self.carried),
            session,
            writer,
        )?;
        self.held_heard(session)
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(crate) fn inflight(&self) -> usize {
        self.call.as_ref().map_or_default(|call| call.sent.len())
    }

    /// docs/spec/sync/pages.yaml, Echo
    pub(crate) fn echo(&self, fenced: bool) -> Echo<'_> {
        Echo {
            call: self.call.as_ref().and_then(Call::bearing),
            crossed: self.crossed.as_ref(),
            fenced,
        }
    }

    /// docs/spec/sync/push.yaml, Lost
    #[expect(
        clippy::too_many_lines,
        reason = "each answer's outcome taken up in counter order, one effect at a time"
    )]
    pub(crate) fn settle(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        #[cfg(feature = "counters")]
        let _dispatch = storage::Phase::enter("dispatch");
        let mut tick = RemoteTick::default();
        if !self.receive(session, &mut tick)? {
            return Ok(tick);
        }
        let Some(call) = self.call.as_mut() else {
            return Ok(tick);
        };
        let Reply::Read {
            at: committed_at, ..
        } = call.reply
        else {
            return Ok(tick);
        };
        let hosted_ms = session.clock.monotonic_ms().saturating_sub(call.sent_at);
        tick.push_hosted_ms_max = tick.push_hosted_ms_max.max(hosted_ms);
        let fences = session.store.step(Partition, |store| {
            let wal = store.wal();
            Ok((wal.fences()?, wal.begun()?))
        })?;
        let mut reclaimed = None;
        let mut stopped = false;
        let mut first = call.carried == call.sent.len();
        let halved = matches!(self.failure.state, Failed::Halved { .. });
        let mut ran = call.carried.saturating_sub(call.sent.len());
        'answers: while let Reply::Read { answers, .. } = &mut call.reply
            && let Some(answer) = answers.front_mut()
        {
            let (Some(sent), Some(&entry)) = (call.sent.front(), call.went.front()) else {
                break;
            };
            let wire = sent.counter;
            // docs/spec/mutations/admission.yaml, Counter
            let gap = first
                && i64::try_from(wire).is_ok_and(|counter| counter > answer.ready_through + 1);
            self.waiting.take_if(|waiting| waiting.counter == wire);
            let (_, effects) =
                State::Wire(entry, Wire::Answered(answer.outcome)).step(Event::Deliver { gap });
            for effect in effects.iter() {
                let settled = match effect {
                    Effect::Apply(verdict) => Ok(verdict),
                    Effect::Archive(code) => Err(code),
                    Effect::Reclaim => {
                        reclaimed =
                            reclaimed.max(Some(u64::try_from(answer.ready_through).unwrap_or(0)));
                        continue;
                    }
                    Effect::Remint => {
                        self.taken = Some(self.taken.map_or(wire, |at| at.min(wire)));
                        continue;
                    }
                    Effect::Unask => {
                        self.unasked = Some(self.unasked.map_or(wire, |at| at.min(wire)));
                        continue;
                    }
                    Effect::Unbind => {
                        self.unbound = true;
                        continue;
                    }
                    Effect::Reclock => {
                        let clock = answer.clock.unwrap_or(0);
                        if let Err(error) = session.store.step(Partition, move |store| {
                            Ok(store.fields().reclock(wire, clock)?)
                        }) {
                            return self.failed(tick, error);
                        }
                        self.answered = self.answered.wrapping_add(1);
                        continue;
                    }
                    // docs/spec/mutations/admission.yaml, Counter
                    Effect::Resend => {
                        self.crossed = None;
                        stopped = true;
                        break 'answers;
                    }
                    Effect::Forget => return Err(RemoteError::Epoch),
                    // docs/spec/fields/log.yaml, Hold
                    Effect::Owe => {
                        if let Some(wait) = answer.wait.take() {
                            self.waiting = Some(Stall {
                                counter: wire,
                                wait,
                                passed: false,
                            });
                        }
                        self.crossed = None;
                        stopped = true;
                        break 'answers;
                    }
                    _ => continue,
                };
                let mut verdicts = self
                    .held
                    .as_mut()
                    .filter(|held| call.held && held.busy() && !sent.held.is_empty())
                    .map(|held| Verdicts {
                        held,
                        ts: committed_at
                            .map_or_default(|at| u64::try_from(at.nanos()).unwrap_or(0)),
                        pending: held_verdicts(sent, answer, settled.err()),
                        settled: Vec::new(),
                        data: answer.data.as_ref().map(Arc::clone),
                    });
                let written = Settlement {
                    envelope: sent,
                    answer,
                    settled,
                    hosted_ms,
                    committed_at,
                }
                .write(
                    session,
                    verdicts
                        .as_mut()
                        .map(|verdicts| verdicts as &mut dyn storage::RemoteVerdicts),
                );
                let settled = verdicts.map_or_default(|verdicts| verdicts.settled);
                match written {
                    Ok((written, answered)) => {
                        self.answered = self.answered.wrapping_add(1);
                        tick.merge(written);
                        told(&mut tick, (settled, answered));
                    }
                    Err(error) => return self.failed(tick, error),
                }
            }
            first = false;
            ran += 1;
            self.failure.settled(wire, ran);
            if !call.retired {
                self.crossed.take_if(|crossed| wire >= crossed.counter);
                self.answers.settled(fences, wire);
            }
            call.sent.pop_front();
            call.went.pop_front();
            answers.pop_front();
        }
        if halved && !first {
            self.failure.state.answered(ran);
        }
        // docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
        stopped |= !call.sent.is_empty();
        self.remainder |= stopped;
        #[cfg(feature = "counters")]
        if call.held && crate::CUT.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.call = None;
            return Ok(tick);
        }
        match self.ended(session, &mut tick, reclaimed, committed_at) {
            Ok(()) => Ok(tick),
            Err(error) => self.failed(tick, error),
        }
    }

    /// docs/spec/sync/remote.yaml, Settled
    fn ended(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        reclaimed: Option<u64>,
        committed_at: Option<Timestamp>,
    ) -> RemoteResult<()> {
        if let Some(call) = &mut self.call
            && !call.grants.is_empty()
        {
            session.store.step(Partition, |store| {
                Ok(store.fields().grants(&call.grants)?)
            })?;
            call.grants.clear();
        }
        if let Some(held) = self.held.as_mut() {
            Self::took(held, &mut self.watch, session)?;
        }
        if let Some(call) = &self.call
            && call.held
        {
            let verdicts = call
                .sent
                .iter()
                .flat_map(|envelope| envelope.held.iter().map(|_| Verdict::NotRun))
                .collect();
            let ts = committed_at.map_or_default(|at| u64::try_from(at.nanos()).unwrap_or(0));
            let chunks = match self.held.as_ref() {
                Some(held) => self.watch.landed(held, &call.landed)?,
                None => Vec::new(),
            };
            told(
                tick,
                self.held_answer(
                    session,
                    true,
                    Answer::Ran {
                        ts,
                        verdicts,
                        chunks,
                    },
                )?,
            );
        } else {
            told(tick, self.held_heard(session)?);
        }
        if let Some(call) = &self.call
            && !call.sealing.is_empty()
        {
            let sealing = &call.sealing;
            session
                .store
                .step(Partition, |store| Ok(store.replica().sealed(sealing)?))?;
        }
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
        session.store.step(Partition, move |store| {
            Ok(store.fields().reclaimed(through)?)
        })?;
        self.reclaimed = Some(self.reclaimed.map_or(through, |held| held.max(through)));
        Ok(())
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
        failed: &FunctionResult,
    ) -> RemoteResult<bool> {
        let Some(call) = self.call.as_mut() else {
            return Ok(false);
        };
        let carried = call.held;
        // docs/spec/fields/log.yaml, Behind
        if carried && !call.whole && unread(failed) {
            self.call = None;
            self.remainder = true;
            told(tick, self.held_answer(session, true, Answer::Unread)?);
            return Ok(false);
        }
        if carried && rekeyed(failed) {
            self.call = None;
            told(tick, self.held_answer(session, true, Answer::Rekeyed)?);
            return Ok(false);
        }
        if let Some((counter, refusal, value)) = refusal_named(failed)? {
            let Some(at) = call.sent.iter().position(|sent| sent.counter == counter) else {
                return Err(refused(failed));
            };
            let Some(&entry) = call.went.get(at) else {
                return Err(refused(failed));
            };
            let (_, effects) = State::Wire(entry, Wire::Sent).step(Event::Refused(refusal));
            for effect in effects.iter() {
                match effect {
                    Effect::Stubbed => self.failure.state.refused(counter, refusal, value.clone()),
                    _ => return Err(refused(failed)),
                }
            }
            self.call = None;
            told(tick, self.held_answer(session, carried, Answer::Kept)?);
            return Ok(false);
        }
        // docs/spec/sync/push.yaml, Untyped
        let Some(&entry) = call.went.front() else {
            return Err(refused(failed));
        };
        let (_, effects) = State::Wire(entry, Wire::Sent).step(Event::Fail {
            alone: call.sent.len() == 1,
        });
        let message = match failed {
            FunctionResult::ErrorMessage(message) => message.clone(),
            thrown => {
                let error = function_result_error(WIRE_ENDPOINT_PUSH, thrown);
                if !matches!(error, RemoteError::Protocol(_)) {
                    return Err(error);
                }
                Self::stated(thrown, &error)
            }
        };
        let reason = crate::tick::bounded_cause(&message);
        let line = format!("{WIRE_ENDPOINT_PUSH} failed: {reason}");
        for effect in effects.iter() {
            match effect {
                Effect::Stubbed => self.failure.state.refuse(&call.sent, &reason),
                Effect::Halve => self.failure.state.halve(&call.sent, false),
                _ => return Err(refused(failed)),
            }
        }
        tick.push_error(line);
        self.call = None;
        told(tick, self.held_answer(session, carried, Answer::Kept)?);
        Ok(false)
    }

    /// docs/spec/sync/remote.yaml, Settled
    fn receive(&mut self, session: &Session, tick: &mut RemoteTick) -> RemoteResult<bool> {
        let Some(call) = self.call.as_mut() else {
            return Ok(false);
        };
        let (result, committed_at) = match std::mem::replace(&mut call.reply, Reply::Wire) {
            Reply::Wire => return Ok(false),
            read @ Reply::Read { .. } => {
                call.reply = read;
                return Ok(true);
            }
            Reply::Answered(result, at) => (result, at),
        };
        let value = match result {
            FunctionResult::Value(value) => value,
            // docs/spec/sync/push.yaml, Untyped
            failed => return self.rolled(session, tick, &failed),
        };
        self.committed_at = committed_at;
        let Batched {
            answers,
            room,
            landed,
            grants,
            trace,
        } = RecordAnswer::decode_batch(&value, call.sent.iter().map(|sent| &**sent))?;
        tick.hosted.push(trace);
        call.room = room;
        call.landed = landed;
        call.grants = grants;
        call.reply = Reply::Read {
            answers: answers.into(),
            at: committed_at,
        };
        Ok(true)
    }

    /// docs/spec/storage/durability.md, Cached
    fn failed(&mut self, tick: RemoteTick, error: RemoteError) -> RemoteResult<RemoteTick> {
        self.carried.merge(tick);
        Err(error)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate, Taken
    fn reclaim(&mut self, session: &Session) -> RemoteResult<Option<storage::Written>> {
        self.reclaimed = session
            .store
            .step(Partition, |store| Ok(store.fields().reclaim()?))?;
        let through = match (self.reclaimed, self.taken.take()) {
            (_, Some(_)) => None,
            (Some(through), None) => Some(through),
            (None, None) => return Ok(None),
        };
        let rotated = session.store.step(Partition, move |store| {
            let queue = store.remote().envelope();
            if let Some(through) = through
                && let Some(front) = queue.after(None)?
                && front.push.counter <= through
            {
                return Ok(None);
            }
            Ok(Some(store.replica().rotate()?))
        })?;
        let Some(storage::Rotated {
            id: fresh,
            released,
            written,
        }) = rotated
        else {
            return Ok(None);
        };
        session
            .store
            .step(Partition, |store| Ok(store.wal().fence_write()?))?;
        if let Some(held) = self.held.as_mut() {
            held.rotate(Writer::replica(&value::Hex::encode(&fresh)), released);
        }
        self.failure = Failure::default();
        self.crossed = None;
        self.window = None;
        self.reclaimed = None;
        self.acked = None;
        self.answers = Answers::default();
        self.remainder = false;
        self.replica = None;
        self.unasked = None;
        Ok(Some(written))
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn load(&mut self, session: &Session) -> RemoteResult<()> {
        let replica = session.replica()?;
        if self.replica.as_ref() == Some(&replica) {
            return Ok(());
        }
        self.failure = Failure::default();
        self.crossed = None;
        self.window = None;
        let (reclaimed, answered, begun) = session.store.step(Partition, |store| {
            Ok((
                store.fields().reclaim()?,
                store.fields().acked()?,
                store.wal().begun()?,
            ))
        })?;
        self.reclaimed = reclaimed;
        self.acked = None;
        self.answers = Answers {
            fenced: None,
            unfenced: answered.map(|wire| (begun, wire)).into_iter().collect(),
        };
        self.replica = Some(replica);
        Ok(())
    }

    fn name(&mut self, session: &Session) -> RemoteResult<()> {
        let fences = session
            .store
            .step(Partition, |store| Ok(store.wal().fences()?))?;
        self.answers.fence(fences);
        self.acked = self.answers.fenced;
        if self.answers.unnamed(self.acked) >= Limits::SEQUENCER_BATCH as u64 {
            session
                .store
                .step(Partition, |store| Ok(store.wal().fence_ask()?))?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn limit(&self, failed: &Failed, carries: usize, retired: bool) -> Limit {
        if retired {
            return Limit {
                records: carries,
                through: failed.through(),
                below: None,
                asked: None,
            };
        }
        Limit {
            records: carries,
            through: [self.reclaimed, failed.through()]
                .into_iter()
                .flatten()
                .min(),
            below: self.shared,
            asked: [self.asked, self.unasked].into_iter().flatten().min(),
        }
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn due(&mut self, session: &mut Session, tick: &mut RemoteTick) -> RemoteResult<bool> {
        self.load(session)?;
        if let Some(written) = self.reclaim(session)? {
            told(tick, (Vec::new(), written));
            told(tick, self.rotated(session)?);
            self.load(session)?;
            session.follow(false)?;
        }
        let queued = session
            .store
            .step(Partition, |store| Ok(store.remote().pending().read()?))?
            .mutations
            > 0;
        // docs/spec/sync/reclaim.yaml, Sealed
        let sealing = !queued
            && session.store.step(Partition, |store| {
                Ok(!store.replica().retired()?.is_empty())
            })?;
        if !self.remainder && !queued && !sealing {
            self.failure = Failure::default();
            return Ok(false);
        }
        session.need()?;
        if !session.open() {
            return Ok(false);
        }
        self.name(session)?;
        Ok(true)
    }

    pub(crate) fn dispatch(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if self.call.is_some() || self.unbound || session.refused() || self.waits().is_some() {
            return Ok(tick);
        }
        // docs/spec/sync/reset.md, Pushed
        let Some(epoch) = session.epoch()? else {
            return Ok(tick);
        };
        if !self.due(session, &mut tick)? {
            return Ok(tick);
        }
        let current_replica = session.replica()?;
        let root = session.root()?;
        let writer = Writer::replica(current_replica.as_str());
        let (replica, retired, sealing) = self.batch(session, current_replica)?;
        let acknowledged = if retired { None } else { self.acked };
        // docs/spec/mutations/admission.yaml, Partitioned
        let partition = match acknowledged {
            Some(_) => None,
            None => Some(session.store.partition()?),
        };
        let current = session.config.runtime.clone();
        let failed = self.failure.state.clone();
        let carries = self.failure.carries();
        let carries = self.window.map_or(carries, |window| carries.min(window));
        let limit = self.limit(&failed, carries, retired);
        let batch = Writer::replica(replica.as_str());
        let waited = self.waited(None);
        let (held, bound) = Self::held_of(
            (&mut self.held, &mut self.watch, &mut self.carried),
            session,
            writer,
        )?;
        let frame = Batch {
            carried: false,
            epoch: &epoch,
            partition: partition.as_deref(),
            replica: &replica,
            root: &root,
            runtime: &session.config.runtime,
            acked: acknowledged,
            retired: &sealing,
            held: Some(&bound),
            asked: Some(Vec::new()),
            records: Vec::new(),
            waited,
        }
        .measure();
        let (ready, cut, member) = match session.store.step(Partition, |store| {
            Self::next(
                store,
                (writer, batch, held),
                &current,
                frame,
                &failed,
                limit,
            )
        })? {
            Next::Hold => return Ok(tick),
            Next::Drained if !sealing.is_empty() => (Vec::new(), false, None),
            Next::Drained => {
                self.drained();
                return Ok(tick);
            }
            Next::Send { ready, cut, held } => (ready, cut, held),
        };
        Self::arm(session, !sealing.is_empty())?;
        let member = member
            .map(|plan| plan.send(session, batch, held, &self.watch, self.committed_at))
            .transpose()?;
        self.remainder = cut;
        tick.push_attempted += ready.len();
        let asked = ready.iter().any(Ready::asked);
        let args = Batch {
            carried: false,
            epoch: &epoch,
            partition: partition.as_deref(),
            replica: &replica,
            root: &root,
            runtime: &session.config.runtime,
            acked: acknowledged,
            retired: &sealing,
            held: member.as_ref(),
            asked: asked.then(|| Ready::entries(&ready, true)),
            records: Ready::entries(&ready, false),
            waited: self.waited(ready.first().map(|ready| ready.envelope.counter)),
        }
        .args();
        let request = session.mutation_args(Waiter::Push, protocol::push_function()?, args)?;
        self.call = Some(Call::new(
            request,
            ready,
            session.clock.monotonic_ms(),
            member.as_ref(),
            (retired, sealing),
        ));
        Ok(tick)
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn drained(&mut self) {
        self.remainder = false;
        self.failure = Failure::default();
        self.crossed = None;
    }

    /// docs/spec/storage/durability.md, Marker; docs/spec/sync/reclaim.yaml, Sealed
    fn arm(session: &mut Session, sealing: bool) -> RemoteResult<()> {
        let armed = session.store.step(Partition, |store| {
            let replica = store.replica();
            let armed = replica.arm()?;
            if armed.is_none() && sealing {
                replica.fence()?;
            }
            Ok(armed)
        })?;
        if let Some(sends) = armed {
            session.effects.push(super::Effect::Mark { sends });
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Owners, Sealed
    fn batch(
        &mut self,
        session: &Session,
        current: ReplicaId,
    ) -> RemoteResult<(ReplicaId, bool, Vec<[u8; 16]>)> {
        let (front, drained) = Self::front(session)?;
        let retired = front.is_some();
        let replica = front.unwrap_or(current);
        if self.batch.as_ref() != Some(&replica) {
            self.failure = Failure::default();
            self.window = None;
            self.batch = Some(replica.clone());
        }
        let sealing = if retired { Vec::new() } else { drained };
        Ok((replica, retired, sealing))
    }

    /// docs/spec/sync/reclaim.yaml, Owners, Sealed
    fn front(session: &Session) -> RemoteResult<(Option<ReplicaId>, Vec<[u8; 16]>)> {
        let (id, drained) = session.store.step(Partition, |store| {
            let retired = store.replica().retired()?;
            if retired.is_empty() {
                return Ok((None, Vec::new()));
            }
            let front = store.remote().envelope().after(None)?;
            let front = front.map(|front| front.push.commit_seq);
            let id = retired
                .iter()
                .find(|(_, through)| front.is_some_and(|front| front <= *through))
                .map(|(id, _)| *id);
            let drained = retired
                .into_iter()
                .filter(|(_, through)| front.is_none_or(|front| front > *through))
                .map(|(id, _)| id)
                .collect::<Vec<_>>();
            Ok((id, drained))
        })?;
        Ok((id.and_then(ReplicaId::decode), drained))
    }

    /// docs/spec/sync/remote.yaml, Batched
    #[expect(
        clippy::too_many_lines,
        reason = "one walk of the queue, each record's every way of going beside the others"
    )]
    fn next(
        store: &storage::Step<'_>,
        (writer, batch, held): (Writer, Writer, &mut Held),
        runtime: &RuntimeWireIdentity,
        frame: usize,
        failed: &Failed,
        limit: Limit,
    ) -> RemoteResult<Next> {
        let fields = store.fields();
        let queue = store.remote().envelope();
        #[cfg(feature = "counters")]
        let read = storage::Phase::enter("dispatch: queued read");
        let front = queue.after(None)?;
        #[cfg(feature = "counters")]
        drop(read);
        let Some(front) = front else {
            return Ok(Next::Drained);
        };
        if fields.writer()?.is_some_and(|bound| bound != writer) {
            return Err(RemoteError::foreign(
                "the store's records are another deployment's or replica's".to_owned(),
            ));
        }
        let record = store.replica().retired()?;
        let room = Limits::FUNCTION_ARGUMENT_BYTES.saturating_sub(frame);
        let mut used = 0;
        let mut ready: Vec<Ready> = Vec::new();
        let mut cut = false;
        let mut minting = Mints::default();
        let mut queued = Some(front);
        while let Some(item) = queued.take() {
            if fields.landing(&item.push)? {
                break;
            }
            let of = record
                .iter()
                .find(|(_, through)| item.push.commit_seq <= *through)
                .map_or(writer, |(id, _)| Writer::replica(&value::Hex::encode(id)));
            if of != batch {
                break;
            }
            #[cfg(feature = "counters")]
            let bound = storage::Phase::enter("dispatch: envelope bound");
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
            #[cfg(feature = "counters")]
            drop(bound);
            if limit
                .through
                .is_some_and(|through| envelope.counter > through)
                || limit.below.is_some_and(|below| envelope.counter >= below)
            {
                break;
            }
            let asks = limit.asked.is_some_and(|asked| envelope.counter < asked)
                && ready.iter().all(Ready::asked);
            let event = if asks { Event::Ask } else { Event::Send };
            let Some(went) = failed.state(&envelope).step(event).0.entry() else {
                break;
            };
            let mut unkeyed = false;
            let entries = match went {
                Entry::Asked => Vec::new(),
                Entry::Pushed | Entry::Stub(_) | Entry::Oversize => {
                    if !minting.keys(store, held, &envelope)? {
                        Mints::behind(store, held)?;
                        break;
                    }
                    unkeyed = Mints::unkeyed(store, &mut envelope)?;
                    minting.mint(store, held, &mut envelope)?
                }
            };
            let (went, entry) = if unkeyed {
                (
                    Entry::Stub(Refusal::Rejected),
                    envelope.failed(Json::Owned(rejected(UNKEYED))),
                )
            } else {
                (went, failed.entry(&envelope, went))
            };
            let mut bytes = entry.measure();
            let (went, entry) = if used + bytes > room {
                if !ready.is_empty() {
                    cut = true;
                    break;
                }
                let (went, entry) = past(&envelope, went, entry, frame + used + bytes);
                bytes = entry.measure();
                (went, entry)
            } else {
                (went, entry)
            };
            let mut text = String::with_capacity(entry.size());
            entry.write(&mut text);
            used += bytes;
            minting.entries.extend(entries);
            if went == Entry::Pushed {
                minting.bear(&envelope);
            }
            ready.push(Ready {
                entry: text,
                went,
                envelope: Arc::new(envelope),
            });
            if let Some(last) = ready.last() {
                let last = (last.envelope.commit_seq, last.envelope.mutation_id.as_str());
                if ready.len() >= limit.records {
                    cut = queue.follows(last)?;
                    break;
                }
                #[cfg(feature = "counters")]
                let _read = storage::Phase::enter("dispatch: queued read");
                queued = queue.after(Some(last))?;
            }
        }
        if ready.is_empty() {
            return Ok(Next::Hold);
        }
        let held = if minting.entries.is_empty() {
            // docs/spec/fields/log.yaml, Prepared
            ready
                .iter()
                .any(|ready| !ready.envelope.unfolded.is_empty())
                .then(|| {
                    Member::Empty(HeldCall::new(
                        value::Hex::encode(&batch.0),
                        Vec::new(),
                        false,
                        Vec::new(),
                    ))
                })
        } else {
            Some(Member::Flight {
                entries: minting.entries,
                fence: minting.fence,
            })
        };
        Ok(Next::Send { ready, cut, held })
    }
}

/// docs/spec/storage/ids.md, Behind
pub(super) fn bind(store: &storage::Step<'_>, envelope: &mut PushEnvelope) -> RemoteResult<bool> {
    envelope.local_images = envelope
        .written
        .iter()
        .map(|(table, row_id)| Ok((table.clone(), filed(store, table, row_id)?)))
        .collect::<RemoteResult<_>>()?;
    if names_upload(store, envelope)? {
        return Ok(false);
    }
    bind_ids(store, &mut envelope.args)?;
    let sip = value::Sip::new(&envelope.mutation_id);
    let places: HashMap<&str, usize> = envelope
        .inserts
        .iter()
        .enumerate()
        .map(|(place, insert)| (insert.local_id.as_str(), place))
        .collect();
    for row in &mut envelope.rows {
        if let Some(value) = &mut row.value {
            bind_ids(store, value)?;
        }
        let place = places.get(row.row_id.as_str()).copied();
        let key =
            hosted_id_of(store, &row.table, &row.row_id)?.unwrap_or_else(|| row.row_id.clone());
        row.bind(key, place, &sip);
    }
    for row in &mut envelope.fields {
        if let Some(hosted) = hosted_id_of(store, &row.table, &row.row_id)? {
            row.row_id = hosted;
        }
        if let Some(expected) = &mut row.expected {
            bind_ids(store, expected)?;
        }
    }
    for (table, row_id) in &mut envelope.reads {
        if let Some(hosted) = hosted_id_of(store, table, row_id)? {
            *row_id = hosted;
        }
    }
    for (table, row_id, _) in &mut envelope.unfolded {
        if let Some(hosted) = hosted_id_of(store, table, row_id)? {
            *row_id = hosted;
        }
    }
    for image in &mut envelope.sealed {
        if let Some(hosted) = hosted_id_of(store, &image.table, &image.row)? {
            image.row = hosted;
        }
    }
    for file in &mut envelope.files {
        if let Some(hosted) = named(store, &file.storage_id)?.and_then(Locus::hosted) {
            file.storage_id = hosted;
        }
    }
    let mut inserted: HashMap<(&str, &str), usize> = HashMap::new();
    if !envelope.revision_checkpoints.is_empty() {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for insert in &envelope.inserts {
            #[cfg(feature = "counters")]
            crate::PLACES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let count = counts.entry(insert.table.as_str()).or_default();
            inserted
                .entry((insert.table.as_str(), insert.local_id.as_str()))
                .or_insert(*count);
            *count += 1;
        }
    }
    for checkpoint in &mut envelope.revision_checkpoints {
        if let Some(revision) = &mut checkpoint.revision {
            bind_ids(store, revision)?;
        }
        if let Some(hosted) = hosted_id_of(store, &checkpoint.table, &checkpoint.row_id)? {
            checkpoint.row_id = hosted;
        } else if checkpoint.revision.is_none() {
            checkpoint.insert = inserted
                .get(&(checkpoint.table.as_str(), checkpoint.row_id.as_str()))
                .copied();
        }
    }
    let mut written = Vec::with_capacity(envelope.written.len());
    for (table, mut row_id) in envelope.written.drain(..) {
        match named(store, &row_id)? {
            Some(Locus::Minted { hosted: None, .. }) => continue,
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

/// docs/spec/sync/remote.yaml, Batched
fn bind_ids(store: &storage::Step<'_>, value: &mut value::Value) -> RemoteResult<()> {
    match value {
        value::Value::String(text) => {
            if let Some(hosted) = named(store, text)?.and_then(Locus::hosted) {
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
                if let Some(hosted) = named(store, key)?.and_then(Locus::hosted) {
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

/// docs/spec/sync/remote.yaml, Batched
fn names_upload(store: &storage::Step<'_>, envelope: &PushEnvelope) -> RemoteResult<bool> {
    if uploading(store, &envelope.args)? {
        return Ok(true);
    }
    for file in &envelope.files {
        if store.upload().read(&file.storage_id)?.is_some() {
            return Ok(true);
        }
    }
    for checkpoint in &envelope.revision_checkpoints {
        if let Some(revision) = &checkpoint.revision
            && uploading(store, revision)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// docs/spec/sync/remote.yaml, Batched
fn uploading(store: &storage::Step<'_>, value: &value::Value) -> RemoteResult<bool> {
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

/// docs/spec/sync/remote.yaml, Batched
fn minted(text: &str) -> Option<value::RowId<'_>> {
    value::RowId::decode(text).filter(|id| id.table().is_some())
}

/// docs/spec/sync/remote.yaml, Batched
pub(super) fn named<'a>(
    store: &storage::Step<'_>,
    text: &'a str,
) -> RemoteResult<Option<Locus<'a>>> {
    let Some(id) = minted(text) else {
        return Ok(None);
    };
    Ok(Some(
        store.id().resolve(id.table().unwrap_or_default(), id)?,
    ))
}

/// docs/spec/sync/remote.yaml, Batched
pub(super) fn filing<'a>(
    store: &storage::Step<'_>,
    table: &str,
    row_id: &'a str,
) -> RemoteResult<Option<Locus<'a>>> {
    Ok(match minted(row_id) {
        Some(id) => Some(store.id().resolve(table, id)?),
        None => None,
    })
}

/// docs/spec/sync/remote.yaml, Batched
pub(super) fn filed(store: &storage::Step<'_>, table: &str, row_id: &str) -> RemoteResult<String> {
    Ok(filing(store, table, row_id)?.map_or_else(|| row_id.to_owned(), Locus::into_id))
}

/// docs/spec/sync/remote.yaml, Batched
pub(super) fn hosted_id_of(
    store: &storage::Step<'_>,
    table: &str,
    text: &str,
) -> RemoteResult<Option<String>> {
    Ok(match minted(text) {
        Some(id) => store.id().resolve(table, id)?.hosted(),
        None => None,
    })
}

/// docs/spec/sync/push.yaml, Refused
fn refusal_named(failed: &FunctionResult) -> RemoteResult<Option<(u64, Refusal, value::Value)>> {
    let FunctionResult::ConvexError(thrown) = failed else {
        return Ok(None);
    };
    let Some(named) = thrown.data.get("embeddedRefused") else {
        return Ok(None);
    };
    let counter = match named.get("counter") {
        Some(value::Value::Float64(number)) => {
            crate::codec::Number::decode(*number).and_then(|counter| u64::try_from(counter).ok())
        }
        Some(value::Value::Int64(counter)) => u64::try_from(*counter).ok(),
        _ => None,
    };
    let stub = named.get("failed");
    let refusal = match stub
        .and_then(|stub| stub.get("error"))
        .and_then(|error| error.get("code"))
        .and_then(value::Value::as_str)
    {
        Some("EMBEDDED_REJECTED") => Some(Refusal::Rejected),
        Some("EMBEDDED_INADMISSIBLE") => Some(Refusal::LimitExceeded),
        _ => None,
    };
    counter
        .zip(refusal)
        .zip(stub)
        .map(|((counter, refusal), stub)| Some((counter, refusal, stub.clone())))
        .ok_or_else(|| refused(failed))
}

/// docs/spec/sync/push.yaml, Untyped
fn rejected(reason: &str) -> value::Value {
    let error = [
        ("code", value::Value::String("EMBEDDED_REJECTED".into())),
        ("reason", value::Value::String(reason.into())),
    ]
    .into_iter()
    .collect::<value::Object>();
    value::Value::Object(std::iter::once(("error", value::Value::Object(error))).collect())
}

/// docs/spec/fields/log.yaml, Behind
fn unread(failed: &FunctionResult) -> bool {
    matches!(
        failed,
        FunctionResult::ConvexError(thrown)
            if thrown.data.get("embeddedUnread") == Some(&value::Value::Boolean(true))
    )
}

/// docs/spec/fields/log.yaml, Rekeyed
fn rekeyed(failed: &FunctionResult) -> bool {
    matches!(
        failed,
        FunctionResult::ConvexError(thrown)
            if thrown.data.get("embeddedRekey") == Some(&value::Value::Boolean(true))
    )
}

/// docs/spec/sync/push.yaml, Stub
fn past<'a>(
    envelope: &'a PushEnvelope,
    went: Entry,
    entry: Json<'a>,
    size: usize,
) -> (Entry, Json<'a>) {
    let (past, effects) = State::Wire(went, Wire::Sent).step(Event::Past);
    let entry = effects.iter().fold(entry, |entry, effect| match effect {
        Effect::Oversize => envelope.oversize(size),
        _ => entry,
    });
    (past.entry().unwrap_or(went), entry)
}

/// docs/spec/fields/log.yaml, Prepared; docs/spec/storage/durability.md, Cached
struct Verdicts<'h> {
    held: &'h mut Held,
    ts: u64,
    pending: Vec<Verdict>,
    settled: Vec<Settled>,
    /// docs/spec/errors/redaction.yaml, Settlement
    data: Option<Arc<value::Value>>,
}

impl storage::RemoteVerdicts for Verdicts<'_> {
    fn names(&mut self) -> Vec<String> {
        self.held.answering(self.pending.len())
    }

    fn answer(&mut self, holds: &mut storage::Holds) -> Result<Vec<String>, storage::StorageError> {
        let verdicts = std::mem::take(&mut self.pending);
        let verdicted = self.held.verdicts(&mut holds.fields, self.ts, verdicts)?;
        super::held::reject(holds, &verdicted.settled, self.data.as_ref());
        self.settled = verdicted.settled;
        Ok(verdicted.shown.into_iter().collect())
    }
}

/// docs/spec/sync/reclaim.yaml, Reclaimed
fn held_verdicts(
    envelope: &PushEnvelope,
    answer: &RecordAnswer,
    refused: Option<RejectionCode>,
) -> Vec<Verdict> {
    let default = refused.map_or(Verdict::Applied, |_| Verdict::Refused(Code::Rejected));
    (0..envelope.held.len())
        .map(|at| {
            answer
                .held
                .get(at)
                .cloned()
                .unwrap_or_else(|| default.clone())
        })
        .collect()
}

/// docs/spec/sync/peers.yaml, Indexed
fn carried(call: &crate::held::Call) -> HeldCall {
    HeldCall::new(
        value::Hex::encode(&call.writer.0),
        Vec::new(),
        call.whole,
        Vec::new(),
    )
}

/// docs/spec/sync/push.yaml, Untyped
#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(failed: &FunctionResult) -> RemoteError {
    match function_result_error(WIRE_ENDPOINT_PUSH, failed) {
        RemoteError::Protocol(message) => RemoteError::fault(message),
        error => error,
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn foreign_writer() -> RemoteError {
    RemoteError::fault(
        "a push's held records stand under another writer than its replica's".to_owned(),
    )
}

/// docs/spec/principles.yaml, `NoLoss`, Typed
pub(super) fn told(tick: &mut RemoteTick, (settled, written): Taken) {
    for commit in &written.committed {
        tick.committed(commit);
    }
    tick.revisions(written.kept, crate::Retained::Archive);
    for settled in settled {
        if let Settled::Refused { code, .. } = settled {
            tick.push_failed += 1;
            tick.push_error(code.stated().to_owned());
        }
    }
}
