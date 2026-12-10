//! The push lane (docs/spec/sync/push.yaml, Serial): the replica's queued mutations, each with the
//! rows it logged, sent as one `embedded:push` batch call, and each answer settled in counter order.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

use sequence::Writer;
use storage::{EmbeddedStore, Locus, WIRE_ENDPOINT_PUSH};
use value::Limits;

use super::{
    held::Taken,
    ops::Waiter,
    outcome::{Effect, Entry, Event, State, Wire},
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

/// Where the call's reply stands (docs/spec/sync/push.yaml, Closed, Untyped, Durable).
enum Reply {
    /// On the wire: no reply yet.
    Wire,
    /// The deployment's answer to the call, and the commit timestamp it named.
    Answered(FunctionResult, Option<Timestamp>),
    /// The answers read from it, which have yet to settle, and the commit timestamp the answer
    /// named, which their settlements carry.
    Read {
        answers: VecDeque<RecordAnswer>,
        at: Option<Timestamp>,
    },
}

/// The one batch call on the wire, the replica it went under, and where its reply stands.
struct Call {
    request: SessionRequestSeqNumber,
    sent: VecDeque<Arc<PushEnvelope>>,
    carried: usize,
    room: usize,
    reply: Reply,
    sent_at: u64,
    /// docs/spec/sync/pages.yaml, Echo
    born: Option<Born>,
    /// Whether it carries held records (`arch/writers/wcutover-wire.md`, Push), each answered in
    /// the commit that settles its push ([`Verdicts`]).
    held: bool,
    /// Whether its held member asked the check to read every chunk, as an unread call goes again.
    whole: bool,
    /// The chunks of each held field the call folded in its write, by wire reference.
    landed: Vec<(String, value::Shared)>,
    /// What each record of `sent` went as.
    went: VecDeque<Entry>,
    /// Whether it carries a retired writer's records (docs/spec/sync/reclaim.yaml, Fresh), whose
    /// answers move none of the current writer's acknowledgements.
    retired: bool,
    /// The retired writers it names sealed, which leave the replica once it is answered
    /// (docs/spec/sync/reclaim.yaml, Sealed).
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
        // docs/spec/fields/log.yaml, Prepared: a call that names only unfolded fields carries no
        // held record, so its answer is heard as such a call's.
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

/// One queued mutation the next call carries, and its entry of the call, written once as JSON.
struct Ready {
    envelope: Arc<PushEnvelope>,
    entry: String,
    /// What the record goes as.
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

/// The held records a call carries, minted as its records are chosen: each record's held
/// entries in order, and whether a mint fenced the call.
#[derive(Default)]
struct Mints {
    entries: Vec<(String, i64)>,
    fence: bool,
    /// Each field's last mint of the call: its counter and how many unsent records it minted.
    cursors: BTreeMap<String, (i64, usize)>,
    /// The rows the call's pushed records insert, by table, each its local id.
    born: BTreeMap<String, BTreeSet<String>>,
}

impl Mints {
    /// Whether `envelope` goes now: its held fields keyed ([`Self::keys`]) and its frame stamped.
    fn ready(
        &self,
        store: &EmbeddedStore,
        held: &mut Held,
        envelope: &PushEnvelope,
    ) -> RemoteResult<bool> {
        let framed = store
            .session()
            .framed(envelope.commit_seq, envelope.counter)?;
        Ok(self.keys(store, held, envelope)? && store.session().stamped(framed, true)?)
    }

    /// `envelope` goes pushed: the rows it inserts are the call's.
    fn bear(&mut self, envelope: &PushEnvelope) {
        for insert in &envelope.inserts {
            self.born
                .entry(insert.table.clone())
                .or_default()
                .insert(insert.local_id.clone());
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded: whether every held field `envelope` writes is keyed
    /// against a state the deployment holds ([`Held::keys`]), or its record was minted already and
    /// goes again as it went (docs/spec/sync/push.yaml, Lost); a record that is not waits, and
    /// every one after it, until its field's chunk answer lands, and one that can name another
    /// retired writer's items no dictionary named waits until a status names them
    /// ([`Held::named`]). A record of a row a pushed record before it in the call inserts is
    /// keyed on the seed of the value that insert stored.
    fn keys(
        &self,
        store: &EmbeddedStore,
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

    /// docs/spec/fields/log.yaml, Unlanded: every held field a queued record writes is held, so
    /// the chunks of each field a waiting burst writes are asked for in the one turn dispatch
    /// stops at it, rather than each once dispatch reaches its record. They are read by field,
    /// again only once a push was queued past the last one they covered ([`Held::behind`]).
    fn behind(store: &EmbeddedStore, held: &mut Held) -> RemoteResult<()> {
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

    /// docs/spec/fields/log.yaml, Unlanded: whether a held record of `envelope` left its field
    /// unsent, refused as its re-key keyed it on the field's first answer; each such entry
    /// leaves the envelope, which goes as its stub, the deployment refusing it unrun.
    fn unkeyed(store: &EmbeddedStore, envelope: &mut PushEnvelope) -> RemoteResult<bool> {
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

    /// The held entries of `envelope` minted, each under its row's hosted id: what the call
    /// takes in once the record fits it.
    fn mint(
        &mut self,
        store: &EmbeddedStore,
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
            let (ops, pair, stamp, fence, (writer, emptied)) =
                fields.minted(&entry.held, |holds| {
                    let (ops, pair, stamp, fence) = held
                        .minted(&mut holds.fields, &entry.held, entry.counter, &mut at)
                        .map_err(storage::StorageError::from)?;
                    let field = holds.fields.get(&entry.held);
                    let writer = field
                        .and_then(|field| field.writer_of(entry.counter))
                        .unwrap_or(held.writer);
                    let emptied = field
                        .and_then(|field| field.record(entry.counter))
                        .is_some_and(|record| record.emptied);
                    Ok((ops, pair, stamp, fence, (writer, emptied)))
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
            entry.stamp = stamp;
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

/// docs/spec/fields/log.yaml, Unlanded: the reason a record goes as its stub once its re-key
/// refused a held record it wrote.
const UNKEYED: &str =
    "a collaborative field's write was refused as it was keyed on the field's first answer";

/// docs/spec/sync/push.yaml, Carried: the most records one call carries, its first and one for
/// each context the push's room holds past it, as each later record's replay opens at least one
/// (docs/spec/runtime/limits/transactions.yaml, Room).
const CARRIES: usize = 1 + Limits::PUSH_CONTEXTS - Limits::SETTLE_CONTEXTS;

/// What the store holds to send now.
enum Next {
    /// The queue's front waits for its upload.
    Hold,
    /// No mutation is queued: a call of no records still goes while retired writers wait to be
    /// named sealed (docs/spec/sync/reclaim.yaml, Sealed).
    Drained,
    /// The queued mutations the next call carries, oldest first, and whether Convex's bounds on
    /// one call (its arguments' bytes, an array's items) held back records that could go now.
    /// `held` is the call's held member when it carries a held record; `behind` whether any
    /// mutation stays queued after the call's last.
    Send {
        ready: Vec<Ready>,
        cut: bool,
        behind: bool,
        held: Option<(HeldCall, Vec<u64>)>,
    },
}

/// docs/spec/sync/push.yaml, Untyped, Closed
#[derive(Clone, Default)]
enum Failed {
    #[default]
    None,
    /// The records through `through` go in calls of at most `carries`, halved by a failure, and
    /// doubled by an answer after a close or a stub's refusal (`doubles`); `answered` is the
    /// largest call answered since the last failure.
    Halved {
        through: u64,
        carries: usize,
        doubles: bool,
        answered: usize,
    },
    /// The record at `counter`, whose call alone failed with `reason`, goes as its stub, and the
    /// records past it through `through` then in calls of at most `carries`.
    Refuse {
        counter: u64,
        reason: String,
        through: u64,
        carries: usize,
    },
}

impl Failed {
    const fn carries(&self) -> usize {
        match self {
            Self::None => CARRIES,
            Self::Halved { carries, .. } => *carries,
            Self::Refuse { .. } => 1,
        }
    }

    const fn through(&self) -> Option<u64> {
        match self {
            Self::None => None,
            Self::Halved { through, .. } => Some(*through),
            Self::Refuse { counter, .. } => Some(*counter),
        }
    }

    /// What `envelope` stands as before it goes: the stub of its call's failure, or queued.
    fn state(&self, envelope: &PushEnvelope) -> State {
        match self {
            Self::Refuse { counter, .. } if *counter == envelope.counter => State::Stub,
            Self::None | Self::Halved { .. } | Self::Refuse { .. } => State::Queued,
        }
    }

    /// The entry `envelope` goes as, its outcome's step having chosen `went`.
    fn entry<'a>(&'a self, envelope: &'a PushEnvelope, went: Entry) -> Json<'a> {
        match (self, went) {
            (_, Entry::Asked) => envelope.asked(),
            (Self::Refuse { reason, .. }, Entry::Stub) => envelope.failed(reason),
            (_, Entry::Pushed | Entry::Stub | Entry::Oversize) => envelope.pushed(),
        }
    }

    /// docs/spec/sync/push.yaml, Untyped: the front record of `sent`, whose call alone failed with
    /// `reason`, goes as its stub.
    fn refuse(&mut self, sent: &VecDeque<Arc<PushEnvelope>>, reason: String) {
        let Some(front) = sent.front() else {
            return;
        };
        let (through, carries) = match self {
            Self::None => (front.counter, 1),
            Self::Halved {
                through, carries, ..
            }
            | Self::Refuse {
                through, carries, ..
            } => ((*through).max(front.counter), *carries),
        };
        *self = Self::Refuse {
            counter: front.counter,
            reason,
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

    /// The largest call answered since an untyped failure, once its last record is answered.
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
        self.unfenced.map_or_default(|(_, wire)| {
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
    /// The counter through which the deployment settled a replica a push of which it answered
    /// reclaimed or acked: a copy of this store pushed under this replica (a store restored from
    /// an older copy of itself, docs/spec/sync/reclaim.yaml, Rotate). Once every record through it
    /// is answered, the store takes a fresh replica and the rest go under it.
    reclaimed: Option<u64>,
    /// The first push answered `taken`: its counter holds another record, so the store rotates
    /// before the next call, every record it holds unresolved re-minted under the fresh writer
    /// (docs/spec/sync/reclaim.yaml, Taken). Held only until the rotation, for the record goes
    /// again under the old writer and meets the same answer if it is lost.
    taken: Option<u64>,
    /// The records past what the last call answered go at once: a split at a record boundary or a
    /// resend from `readyThrough + 1`.
    remainder: bool,
    /// What the last call the deployment failed without a typed answer leaves the next to carry.
    failure: Failure,
    /// docs/spec/sync/push.yaml, Carried
    window: Option<usize>,
    /// What a settle that failed had settled, durably, for the host to see before the driver
    /// ends.
    carried: RemoteTick,
    /// The commit timestamp the writer's last answered call named, which its next held call
    /// carries (docs/spec/fields/log.yaml, Behind).
    committed_at: Option<Timestamp>,
    /// The replica the lane's counters and acknowledgements are of.
    replica: Option<ReplicaId>,
    /// The writer the lane's last call went under, whose failures its next call carries.
    batch: Option<ReplicaId>,
    /// docs/spec/mutations/admission.yaml, Unbound
    unbound: bool,
    /// The calls let go while their socket can still answer them, released from the client once
    /// it is gone.
    dropped: Vec<SessionRequestSeqNumber>,
    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) answered: u64,
    /// The replica's held fields as the driver sends and lands them (`crate::held`).
    held: Option<Held>,
    /// The reads the held state holds open (`super::held`).
    watch: super::held::Watch,
    /// docs/spec/sync/peers.yaml, Return: the counter at and past which an open session holds
    /// this device's records back.
    pub(crate) shared: Option<u64>,
    /// docs/spec/mutations/admission.yaml, Asked: the counter below which an open session heard
    /// a carrier's push admit this device's records, whose answers it asks rather than push them.
    pub(crate) asked: Option<u64>,
    /// The first counter an asked answer did not admit: from it on, every record is pushed.
    unasked: Option<u64>,
    /// docs/spec/sync/peers.yaml, Released: the held records placement filed since the held
    /// state last took them.
    placed: Vec<storage::PlacedHeld>,
    /// docs/spec/sync/peers.yaml, Ranked: the room records their rooms decided since the held
    /// state last took them.
    left: Vec<storage::LeftHeld>,
    /// docs/spec/fields/log.yaml, Unlanded: a held transition landed while a record waited on its
    /// field's chunk answer, so the lane sends again.
    pub(crate) keyed: bool,
    /// docs/spec/fields/sequencer.yaml, Lag: the held fields whose record waits on its fold,
    /// counted not lagging since the device no longer held their row; a refusal putting the row
    /// back counts each again.
    gone: BTreeSet<String>,
    /// docs/spec/fields/log.yaml, Hold: the record answered `held`, which with every record
    /// after it waits unsent until its row's owed key is answered (`passed`).
    waiting: Option<Stall>,
}

/// docs/spec/fields/log.yaml, Hold: a `held` record's counter and the row it waits on.
struct Stall {
    counter: u64,
    wait: crate::push::Wait,
    passed: bool,
}

impl PushLane {
    /// docs/spec/fields/log.yaml, Owed: the row a `held` record waits on, until its key is
    /// answered.
    pub(crate) fn waits(&self) -> Option<&crate::push::Wait> {
        self.waiting
            .as_ref()
            .filter(|waiting| !waiting.passed)
            .map(|waiting| &waiting.wait)
    }

    /// docs/spec/fields/log.yaml, Hold: the counter and backlog a call states whose first record
    /// is the one last answered `held` (`front`, none to measure the most a call states).
    fn waited(&self, front: Option<u64>) -> Option<(u64, u64)> {
        self.waiting
            .as_ref()
            .filter(|waiting| front.is_none_or(|front| front == waiting.counter))
            .map(|waiting| (waiting.counter, waiting.wait.backlog))
    }

    /// docs/spec/fields/log.yaml, Hold: the `held` record's row key is answered, so it goes
    /// again, with every record after it.
    pub(crate) fn pass(&mut self) {
        if let Some(waiting) = self.waiting.as_mut() {
            waiting.passed = true;
            self.remainder = true;
        }
    }

    /// docs/spec/fields/sequencer.yaml, Lag: the held fields counted lagging, each field whose
    /// held state moved since the last count, whose row a commit deleted, or whose row a refusal
    /// put back after it counted gone, counted again, its row read only then. A field whose page
    /// moved past its chunk answer counts too, its chunks owed (docs/spec/sync/status.yaml, Idle).
    pub(crate) fn lagging(&mut self, session: &Session) -> RemoteResult<usize> {
        let Some(held) = self.held.as_mut() else {
            return Ok(0);
        };
        let mut moved = Vec::new();
        if held.lagging() > 0 || !self.gone.is_empty() {
            let (stood, fell) = session
                .store
                .read(|store| Ok(store.fields().fallen()?))?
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
                .read(|store| Ok(store.fields().standing(&lags)?))?;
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

    /// docs/spec/sync/hosted.yaml, Resolved: whether a held field of a row that stands trails
    /// the row its page showed, as [`Self::lagging`] last counted it.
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

    /// The deployment answered the call on the wire, committed at `at`.
    pub(crate) fn answered(&mut self, result: FunctionResult, at: Option<Timestamp>) {
        if let Some(call) = self.call.as_mut()
            && let Reply::Wire = call.reply
        {
            call.reply = Reply::Answered(result, at);
        }
    }

    /// What a failed settle settled before it failed.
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

    /// docs/spec/sync/push.yaml, Closed: the call `request` on a socket the deployment closed
    /// naming a limit is answered as failed untyped, so the failure path takes it up: its records
    /// halved or its one record's stub sent next, since its replay would cross the limit on every
    /// socket.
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

    /// The replica's held state under `writer`, and the most a call's held member measures. The
    /// lane's own rotation took the state over as it rotated (docs/spec/sync/reclaim.yaml,
    /// Rotate); any other writer stands on a cleared or rotated store: its held state is resumed
    /// from the store, whose rotation moved its fields in its own transaction, once the store's
    /// held fields took the writer over from any writer a rotation retired that one still holds
    /// unanswered records of (a store before its rotation moved them retired them so).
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
            Self::refiled(held, watch, session)?;
        }
        let held = match slot.take() {
            Some(held) if held.writer == writer => held,
            _ => {
                let (_, written) = session.store.write(|store| Ok(store.replica().retake()?))?;
                told(carried, (Vec::new(), written));
                Self::resumed(session, writer)?
            }
        };
        let bound = HeldCall::new(
            value::Hex::encode(&writer.0),
            watch.marked(&held.revised()),
            true,
            Vec::new(),
        );
        Ok((slot.insert(held), bound))
    }

    /// docs/spec/storage/ids.md, Settled: the held fields the store refiled since the held state
    /// last took them, taken up by it and by its reads' wire references before either names one,
    /// and the unsent records their respelling refused (docs/spec/fields/merge.yaml, Assigned).
    fn refiled(
        held: &mut Held,
        watch: &mut super::held::Watch,
        session: &Session,
    ) -> RemoteResult<()> {
        let (renamed, refused) = session.store.read(|store| {
            let fields = store.fields();
            Ok((fields.renamed()?, fields.refused()?))
        })?;
        watch.renamed(&renamed);
        held.renamed(renamed);
        held.respelled(refused);
        Ok(())
    }

    /// The held state the store holds under `writer` as it opened: each held record the store
    /// read in answered, its push queued no more, waits on its fold again; each
    /// field with an unsent record is held, so every such field's chunks are asked for at once
    /// rather than each once the record before it went (docs/spec/fields/log.yaml, Unlanded). A
    /// minted record whose push the outbox still holds goes again byte for byte
    /// (docs/spec/sync/push.yaml, Lost): one a driver this one replaced over the same store left
    /// on the wire is minted again, as a store read from disk holds it.
    fn resumed(session: &Session, writer: Writer) -> RemoteResult<Held> {
        session.store.read(|store| {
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

    /// Takes up what the held fields' reads answered and holds open what their state names, the
    /// held state resumed from the store at the first turn its replica stands, and again at the
    /// first after a clear.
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
            self.held = Some(Self::resumed(session, writer)?);
            self.gone.clear();
            self.placed.extend(Self::placed_held(session)?);
        }
        let Some(held) = self.held.as_mut() else {
            return Ok(tick);
        };
        Self::refiled(held, &mut self.watch, session)?;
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

    /// Whether a held chunk answer waits untaken for its row to render.
    pub(crate) fn withholding(&self) -> bool {
        self.watch.withholding()
    }

    /// docs/spec/sync/peers.yaml, Released: the records placement filed, which the held state
    /// takes at its next turn.
    pub(crate) fn place(&mut self, held: Vec<storage::PlacedHeld>) {
        self.placed.extend(held);
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room records their rooms decided, which the held
    /// state takes at its next turn.
    pub(crate) fn leave(&mut self, left: Vec<storage::LeftHeld>) {
        self.left.extend(left);
    }

    /// The records placed in the store's held fields as it opened: each waits on its author's
    /// push again.
    fn placed_held(session: &Session) -> RemoteResult<Vec<storage::PlacedHeld>> {
        session.store.read(|store| {
            Ok(store
                .fields()
                .held(&[], |holds| {
                    Ok(holds
                        .fields
                        .iter()
                        .flat_map(|(name, field)| {
                            field
                                .placed()
                                .into_iter()
                                .map(|(author, dot, writer, frame, push)| storage::PlacedHeld {
                                    field: name.clone(),
                                    author,
                                    dot,
                                    writer,
                                    record: push,
                                    frame,
                                })
                        })
                        .collect::<Vec<_>>())
                })?
                .0)
        })
    }

    /// The held records of the call that went answer `answer`, what they settled and the commits
    /// that showed the views the answer moved; nothing for a call that carried none, or whose
    /// held state a clear took while it was on the wire.
    fn held_answer(
        &mut self,
        session: &Session,
        carried: bool,
        answer: Answer,
    ) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut().filter(|held| carried && held.busy()) else {
            return Ok(Taken::default());
        };
        Self::refiled(held, &mut self.watch, session)?;
        held.heard = session.store.read(|store| Ok(store.fields().heard()?))?;
        let mut names = held.flying();
        names.extend(held.deferring());
        if let Answer::Ran { chunks, .. } = &answer {
            names.extend(chunks.iter().map(|(name, _)| name.clone()));
        }
        names.sort_unstable();
        names.dedup();
        session.store.write(|store| {
            Ok(store.fields().held(&names, |holds| {
                let settled = held
                    .answer(&mut holds.fields, answer)
                    .map_err(storage::StorageError::from)?;
                super::held::reject(holds, &settled);
                Ok(settled)
            })?)
        })
    }

    /// Takes each record answered retracted out of its field's view in the turn the release
    /// through `through` releases the rows its record wrote (docs/spec/sync/pages.yaml, Applied),
    /// named by the id the store files its row under.
    pub(super) fn held_retract(&mut self, session: &Session, through: u64) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut() else {
            return Ok(Taken::default());
        };
        if held.retracted(through).is_empty() {
            return Ok(Taken::default());
        }
        Self::refiled(held, &mut self.watch, session)?;
        let names = held.retracted(through);
        session.store.write(|store| {
            Ok(store.fields().held(&names, |holds| {
                held.retract(&mut holds.fields, through)
                    .map_err(storage::StorageError::from)?;
                Ok(Vec::new())
            })?)
        })
    }

    /// docs/spec/sync/reclaim.yaml, Wait: a call that carried no held record was answered, which
    /// moves the newest push the device holds an answer for, or the held state took over the
    /// writer the store rotated to: those whose wait that ended land, for no held call or
    /// transition may come to land them. Until it took over, the retired writer's records it
    /// holds are unanswered, so an answer of that writer landing then would take their rows.
    fn held_heard(&mut self, session: &Session) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut() else {
            return Ok(Taken::default());
        };
        Self::refiled(held, &mut self.watch, session)?;
        let deferring = held.deferring();
        if deferring.is_empty() {
            return Ok(Taken::default());
        }
        let heard = session.store.read(|store| Ok(store.fields().heard()?))?;
        session.store.write(|store| {
            Ok(store.fields().held(&deferring, |holds| {
                let settled = held
                    .hear(&mut holds.fields, heard)
                    .map_err(storage::StorageError::from)?;
                super::held::reject(holds, &settled);
                Ok(settled)
            })?)
        })
    }

    /// docs/spec/sync/reset.md, Denied: the records of the store's writers a reset cleared untold,
    /// the current one's and each one a fresh writer at an open retired, as the identity answer
    /// `result` names them, kept as `rejected` revisions before the store empties
    /// for the epoch it named: a held field's as the held state, resumed from the store where the
    /// driver holds none yet, holds it, by the place the store files it under, and a logged
    /// field's as the store holds its deferred row, so no read the driver holds open decides
    /// which.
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
        session.store.write(|store| {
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
                    super::held::reject(holds, &settled);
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

    /// docs/spec/sync/reclaim.yaml, Taken: the store rotated, and the held state takes its fresh
    /// writer over ([`Self::held_of`]) before the answers held back land ([`Self::held_heard`]).
    fn rotated(&mut self, session: &Session) -> RemoteResult<Taken> {
        let writer = Writer::replica(session.replica()?.as_str());
        Self::held_of(
            (&mut self.held, &mut self.watch, &mut self.carried),
            session,
            writer,
        )?;
        self.held_heard(session)
    }

    /// The records the call on the wire carries.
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

    /// Settle what the call on the wire answered, in counter order. A settlement the store could
    /// not write ends the driver, its push still queued, which the next driver sends again
    /// (docs/spec/sync/push.yaml, Lost).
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
        let fences = session.store.read(|store| Ok(store.wal().fences()?))?;
        let mut reclaimed = None;
        let mut stopped = false;
        let mut first = true;
        let halved = matches!(self.failure.state, Failed::Halved { .. });
        let mut ran = 0;
        'answers: while let Reply::Read { answers, .. } = &mut call.reply
            && let Some(answer) = answers.pop_front()
        {
            let (Some(sent), Some(&entry)) = (call.sent.front(), call.went.front()) else {
                break;
            };
            let wire = sent.counter;
            // A counter past the next the deployment admits, at the front of a call: the device
            // holds a record for every counter and sends the first it holds unsettled, so the
            // deployment holds no admission of records it answered.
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
                        if let Err(error) = session
                            .store
                            .write(move |store| Ok(store.fields().reclock(wire, clock)?))
                        {
                            return self.failed(tick, error);
                        }
                        self.answered = self.answered.wrapping_add(1);
                        continue;
                    }
                    // docs/spec/mutations/admission.yaml, Counter: the deployment admits nothing
                    // past a record it did not settle, and the device sends it and every later
                    // one again.
                    Effect::Resend => {
                        self.crossed = None;
                        stopped = true;
                        break 'answers;
                    }
                    Effect::Forget => return Err(RemoteError::Epoch),
                    // docs/spec/fields/log.yaml, Hold: it and every record after it wait
                    // unsent on its row's owed key.
                    Effect::Owe => {
                        if let Some(wait) = answer.wait {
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
                let watch = &mut self.watch;
                let mut verdicts = self
                    .held
                    .as_mut()
                    .filter(|held| call.held && held.busy() && !sent.held.is_empty())
                    .map(|held| Verdicts {
                        held,
                        watch,
                        ts: committed_at
                            .map_or_default(|at| u64::try_from(at.nanos()).unwrap_or(0)),
                        pending: held_verdicts(sent, &answer, settled.err()),
                        settled: Vec::new(),
                    });
                let written = Settlement {
                    envelope: sent,
                    answer: &answer,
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
        }
        if halved && !first {
            self.failure.state.answered(ran);
        }
        // A call that answered fewer records than it carried ran those its transaction held: a
        // split at a record boundary.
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

    /// The call's answers, committed at `committed_at`, are settled, and a reclaimed or acked
    /// answer marks the replica.
    fn ended(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        reclaimed: Option<u64>,
        committed_at: Option<Timestamp>,
    ) -> RemoteResult<()> {
        if let Some(held) = self.held.as_mut() {
            Self::refiled(held, &mut self.watch, session)?;
        }
        let mut call = self.call.take();
        if let Some(call) = &mut call
            && call.held
        {
            let verdicts = call
                .sent
                .iter()
                .flat_map(|envelope| envelope.held.iter().map(|_| Verdict::NotRun))
                .collect();
            let ts = committed_at.map_or_default(|at| u64::try_from(at.nanos()).unwrap_or(0));
            let landed = std::mem::take(&mut call.landed);
            let chunks = match self.held.as_ref() {
                Some(held) => self.watch.landed(held, landed)?,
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
        if let Some(call) = &call
            && !call.sealing.is_empty()
        {
            let sealing = &call.sealing;
            session
                .store
                .write(|store| Ok(store.replica().sealed(sealing)?))?;
        }
        let (carried, sent, room) =
            call.map_or((0, 0, 0), |call| (call.carried, call.sent.len(), call.room));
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
        // docs/spec/fields/log.yaml, Behind: a call its check read whole that is unread again
        // fails untyped, its records ending as their stubs rather than going whole forever.
        if carried && !call.whole && unread(failed) {
            self.call = None;
            self.remainder = true;
            told(tick, self.held_answer(session, true, Answer::Unread)?);
            return Ok(false);
        }
        // docs/spec/sync/push.yaml, Untyped: a failure of a call of no record blames none.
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
                Effect::Stubbed => self.failure.state.refuse(&call.sent, reason.clone()),
                Effect::Halve => self.failure.state.halve(&call.sent, false),
                _ => return Err(refused(failed)),
            }
        }
        tick.push_error(line);
        self.call = None;
        told(tick, self.held_answer(session, carried, Answer::Kept)?);
        Ok(false)
    }

    /// Takes up the call's result once it arrives: whether the call holds answers to settle.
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
            trace,
        } = RecordAnswer::decode_batch(&value, call.sent.iter().map(|sent| &**sent))?;
        tick.hosted.push(trace);
        call.room = room;
        call.landed = landed;
        // docs/spec/fields/conflicts.yaml, Front: a record settled by this commit or before it
        // registered the store at or before it.
        let registers = answers.iter().zip(&call.went).any(|(answer, &entry)| {
            State::Wire(entry, Wire::Answered(answer.outcome))
                .step(Event::Deliver { gap: false })
                .1
                .iter()
                .any(|effect| effect == Effect::Register)
        });
        if registers && let Some(ts) = committed_at.and_then(|at| u64::try_from(at.nanos()).ok()) {
            session
                .store
                .read(|store| Ok(store.session().registered(ts)?))?;
        }
        call.reply = Reply::Read {
            answers: answers.into(),
            at: committed_at,
        };
        Ok(true)
    }

    /// A failure ends the driver, and what settled before it is carried to the tick its host
    /// observes; the next driver resumes the held state from the store
    /// (docs/spec/storage/durability.md, Cached).
    fn failed(&mut self, tick: RemoteTick, error: RemoteError) -> RemoteResult<RemoteTick> {
        self.carried.merge(tick);
        Err(error)
    }

    /// A push of the replica was answered reclaimed or acked: a copy of this store pushed under it.
    /// Its records through the counter the deployment settled go under it until each is answered
    /// (a receipt for one the copy pushed as this store holds it, `reclaimed` or `acked` for any
    /// other, which settles rejected and is archived). Then the store takes a fresh replica in one
    /// transaction: every record the store holds unresolved goes again under the fresh writer from
    /// counter 0 (docs/spec/sync/reclaim.yaml, Rotate). A push answered `taken` rotates at once:
    /// the records before it are answered, and it and every later one are this store's alone, run
    /// nowhere (docs/spec/sync/reclaim.yaml, Taken). The rotation is fenced before any record goes
    /// under the fresh writer, so no power cut takes it back to rotate again to another and run a
    /// record the fresh writer ran twice. What its held fields' take-over wrote, where it rotated.
    fn reclaim(&mut self, session: &Session) -> RemoteResult<Option<storage::Written>> {
        self.reclaimed = session.store.read(|store| Ok(store.fields().reclaim()?))?;
        let through = match (self.reclaimed, self.taken.take()) {
            (_, Some(_)) => None,
            (Some(through), None) => Some(through),
            (None, None) => return Ok(None),
        };
        let rotated = session.store.write(move |store| {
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
        session.store.read(|store| Ok(store.wal().fence_write()?))?;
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

    /// The store's replica, taken up by the lane's first batch and again by one after a rotation.
    fn load(&mut self, session: &Session) -> RemoteResult<()> {
        let replica = session.replica()?;
        if self.replica.as_ref() == Some(&replica) {
            return Ok(());
        }
        self.failure = Failure::default();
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

    /// Send the next batch: every queued mutation, once no call is on the wire.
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

    /// Whether a call goes now: records or a cut's remainder wait, and the session is open.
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
            .read(|store| Ok(store.remote().pending().read()?))?
            .mutations
            > 0;
        // docs/spec/sync/reclaim.yaml, Sealed
        let sealing = !queued
            && session
                .store
                .read(|store| Ok(!store.replica().retired()?.is_empty()))?;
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

    #[expect(
        clippy::too_many_lines,
        reason = "one call's frame measured, its records chosen and its arguments sent in one turn"
    )]
    pub(crate) fn dispatch(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if self.call.is_some() || self.unbound || session.refused() || self.waits().is_some() {
            return Ok(tick);
        }
        // A push names the epoch its store replicated, which the session's first identity read
        // names: none goes before it answers (docs/spec/sync/reset.md, Pushed).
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
            low: Some(sequence::SAFE),
            from: Some(sequence::SAFE),
            retired: &sealing,
            held: Some(&bound),
            asked: Some(Vec::new()),
            records: Vec::new(),
            waited,
        }
        .measure();
        let (ready, cut, behind, member) = match session.store.write(|store| {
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
            Next::Drained if !sealing.is_empty() => (Vec::new(), false, false, None),
            Next::Drained => {
                self.drained();
                return Ok(tick);
            }
            Next::Send {
                ready,
                cut,
                behind,
                held,
            } => {
                let held = held.map(|call| member(&self.watch, call, self.committed_at));
                (ready, cut, behind, held)
            }
        };
        Self::arm(session, !sealing.is_empty())?;
        let low = low(session, &ready, behind)?;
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
            low,
            from: (!retired)
                .then(|| succeeded(session, &ready))
                .transpose()?
                .flatten(),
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

    /// The queue drained: nothing remains of a cut call, and no failure or crossing stands.
    fn drained(&mut self) {
        self.remainder = false;
        self.failure = Failure::default();
        self.crossed = None;
    }

    /// docs/spec/storage/durability.md, Marker: the first send of the stretch follows the fence
    /// that keeps the marker, its writer and every record it carries; a call naming a writer
    /// sealed follows one that keeps the answers that drained it (docs/spec/sync/reclaim.yaml,
    /// Sealed).
    fn arm(session: &Session, sealing: bool) -> RemoteResult<()> {
        session.store.read(|store| {
            let replica = store.replica();
            if !replica.arm()? && sealing {
                replica.fence()?;
            }
            Ok(())
        })
    }

    /// docs/spec/sync/reclaim.yaml, Owners, Sealed: a call carries one writer's records, the
    /// queue's first, a retired writer's before the current one's, a new writer starting its own
    /// window; the current writer's names every retired writer none of whose records is queued.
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

    /// docs/spec/sync/reclaim.yaml, Owners, Sealed: the retired writer whose records head the
    /// queue, none where the current writer's do, and the retired writers none of whose records
    /// the queue holds.
    fn front(session: &Session) -> RemoteResult<(Option<ReplicaId>, Vec<[u8; 16]>)> {
        let (id, drained) = session.store.read(|store| {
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

    /// The batch the store holds: each queued mutation, oldest first, bound to the hosted ids the
    /// store knows. A record naming a file whose upload the store holds ends the batch before it:
    /// it goes once the upload maps it. A batch holds as many records as one Convex array and as
    /// many as the call's arguments hold within Convex's bound, `frame` being the call's without
    /// them; a record that alone crosses it goes as its `oversize` entry. A record whose call alone
    /// the deployment failed untyped goes as its stub (`failed`), as one whose re-key refused a
    /// held record it wrote does.
    #[expect(
        clippy::too_many_lines,
        reason = "one walk of the queue, each record's every way of going beside the others"
    )]
    fn next(
        store: &EmbeddedStore,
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
            envelope.chain = store.outbox().chain(&envelope.mutation_id)?;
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
            // docs/spec/sync/peers.yaml, Stamp: a frame waiting on its gate holds its record,
            // and every one after it, until a landing opens the gate, its fields' chunks asked
            // for meanwhile; the push that registers the store stamps as it goes.
            let mut unkeyed = false;
            let entries = match went {
                Entry::Asked => Vec::new(),
                Entry::Pushed | Entry::Stub | Entry::Oversize => {
                    if !minting.ready(store, held, &envelope)? {
                        Mints::behind(store, held)?;
                        break;
                    }
                    unkeyed = Mints::unkeyed(store, &mut envelope)?;
                    minting.mint(store, held, &mut envelope)?
                }
            };
            let (went, entry) = if unkeyed {
                (Entry::Stub, envelope.failed(UNKEYED))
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
        held.gate(store.session().gate()?);
        let Some(last) = ready.last() else {
            return Ok(Next::Hold);
        };
        let behind =
            cut || queue.follows((last.envelope.commit_seq, last.envelope.mutation_id.as_str()))?;
        let held = if minting.entries.is_empty() {
            // docs/spec/fields/log.yaml, Prepared: a call naming only unfolded fields still names
            // its writer, whose `S` its check reads.
            ready
                .iter()
                .any(|ready| !ready.envelope.unfolded.is_empty())
                .then(|| {
                    (
                        HeldCall::new(value::Hex::encode(&batch.0), Vec::new(), false, Vec::new()),
                        Vec::new(),
                    )
                })
        } else {
            let (call, _) = fields.held(&[], |holds| {
                held.fly(&mut holds.fields, &minting.entries, minting.fence)
                    .map_err(storage::StorageError::from)
            })?;
            // docs/spec/sync/reclaim.yaml, Owners: a call carries one writer's records, under the
            // replica it pushes as.
            if call.writer != batch {
                return Err(foreign_writer());
            }
            Some((carried(&call), call.forget))
        };
        Ok(Next::Send {
            ready,
            cut,
            behind,
            held,
        })
    }
}

/// Binds a queued mutation to the hosted ids the store holds (docs/spec/storage/ids.md, Behind);
/// `false` while it names a file whose upload the store holds.
pub(super) fn bind(store: &EmbeddedStore, envelope: &mut PushEnvelope) -> RemoteResult<bool> {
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
    for swap in &mut envelope.swaps {
        if let Some(hosted) = hosted_id_of(store, &swap.table, &swap.row)? {
            swap.row = hosted;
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

/// Binds every id at any position in `value`, a string or a record's key, that this device minted
/// for a row whose settlement answered its hosted id, to that hosted id.
fn bind_ids(store: &EmbeddedStore, value: &mut value::Value) -> RemoteResult<()> {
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

/// Whether a file the record names, in its arguments, the files its run stored or a revision it
/// carries, is one whose upload this store still holds: the record waits for the upload to map it
/// rather than go naming a file no replay will map.
fn names_upload(store: &EmbeddedStore, envelope: &PushEnvelope) -> RemoteResult<bool> {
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
pub(super) fn named<'a>(store: &EmbeddedStore, text: &'a str) -> RemoteResult<Option<Locus<'a>>> {
    let Some(id) = minted(text) else {
        return Ok(None);
    };
    Ok(Some(
        store.id().resolve(id.table().unwrap_or_default(), id)?,
    ))
}

/// Where the row a push wrote, `row_id` of `table`, is filed, when this device minted its id.
pub(super) fn filing<'a>(
    store: &EmbeddedStore,
    table: &str,
    row_id: &'a str,
) -> RemoteResult<Option<Locus<'a>>> {
    Ok(match minted(row_id) {
        Some(id) => Some(store.id().resolve(table, id)?),
        None => None,
    })
}

/// The id the row a push wrote, `row_id` of `table`, is filed under.
pub(super) fn filed(store: &EmbeddedStore, table: &str, row_id: &str) -> RemoteResult<String> {
    Ok(filing(store, table, row_id)?.map_or_else(|| row_id.to_owned(), Locus::into_id))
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

/// Whether the deployment threw the call back for a check that needs every chunk: `ConvexError`
/// data `{ embeddedUnread: true }` (`arch/writers/wcutover-wire.md`, Push, the answer).
fn unread(failed: &FunctionResult) -> bool {
    matches!(
        failed,
        FunctionResult::ConvexError(thrown)
            if thrown.data.get("embeddedUnread") == Some(&value::Value::Boolean(true))
    )
}

/// docs/spec/sync/push.yaml, Stub: what a record alone past its call's argument bound goes as,
/// `size` the call's arguments with it.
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

/// docs/spec/fields/log.yaml, Prepared: the verdicts of one settled push's held records, answered
/// at its call's commit `ts` over the store's held fields in the commit that settles the push,
/// the held state and the watch taking up the store's refilings first. A commit that fails ends
/// the driver, whose successor resumes the held state from the store
/// (docs/spec/storage/durability.md, Cached).
struct Verdicts<'h> {
    held: &'h mut Held,
    watch: &'h mut super::held::Watch,
    ts: u64,
    pending: Vec<Verdict>,
    settled: Vec<Settled>,
}

impl storage::RemoteVerdicts for Verdicts<'_> {
    fn names(&mut self, refiled: Vec<(String, String)>) -> Vec<String> {
        self.watch.renamed(&refiled);
        self.held.renamed(refiled);
        self.held.answering(self.pending.len())
    }

    fn answer(&mut self, holds: &mut storage::Holds) -> Result<Vec<String>, storage::StorageError> {
        let verdicts = std::mem::take(&mut self.pending);
        let verdicted = self.held.verdicts(&mut holds.fields, self.ts, verdicts)?;
        super::held::reject(holds, &verdicted.settled);
        self.settled = verdicted.settled;
        Ok(verdicted.shown.into_iter().collect())
    }
}

/// The verdicts of `envelope`'s held records its answer names, in the record's order: a refused
/// record refuses each of its fields, a reclaimed or acked one alike (docs/spec/sync/reclaim.yaml,
/// Reclaimed).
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

/// docs/spec/fields/conflicts.yaml, Front: the low a call of `ready` states, one less than the
/// least stamp among the frames it carries not yet admitted, the clock when it carries none and
/// none is queued behind it; none for a store with no session, or a call framing nothing with a
/// mutation queued behind it, whose frame may be stamped below the clock.
fn low(session: &Session, ready: &[Ready], behind: bool) -> RemoteResult<Option<u64>> {
    let least = ready
        .iter()
        .filter(|ready| !ready.asked())
        .flat_map(|ready| ready.envelope.held.iter())
        .map(|entry| entry.stamp)
        .filter(|stamp| (1..sequence::SAFE).contains(stamp))
        .min();
    Ok(match least {
        Some(least) => Some(least.saturating_sub(1)),
        None if behind => None,
        None => session.store.read(|store| Ok(store.session().stamp()?))?,
    })
}

/// docs/spec/sync/peers.yaml, Moved: what a batch carrying the replica's push 0 states of the
/// retired writer's push it took over.
fn succeeded(session: &Session, ready: &[Ready]) -> RemoteResult<Option<u64>> {
    if !ready.iter().any(|ready| ready.envelope.counter == 0) {
        return Ok(None);
    }
    session.store.read(|store| Ok(store.fields().succeeded()?))
}

/// The held member `call` carries: its writer, and the placed authors' writers whose indexes its
/// chunks name (docs/spec/sync/peers.yaml, Indexed).
fn carried(call: &crate::held::Call) -> HeldCall {
    HeldCall::new(
        value::Hex::encode(&call.writer.0),
        Vec::new(),
        call.whole,
        call.members
            .iter()
            .map(|member| value::Hex::encode(&member.0))
            .collect(),
    )
}

/// docs/spec/sync/push.yaml, Untyped: a push the deployment refused as it stands, however it
/// went, is one the device authored wrongly: a fault of the driver's own, in the deployment's
/// words.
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

/// The call's held member, naming the markers its fence made durable by the deployment's ids.
fn member(
    watch: &super::held::Watch,
    (mut call, forget): (HeldCall, Vec<u64>),
    after: Option<Timestamp>,
) -> HeldCall {
    call.forget = watch.marked(&forget);
    call.after = after.map(Timestamp::nanos);
    call
}

/// What held records settled, on `tick`: the commits that showed the views they moved, and each
/// refusal as a push error, so a watch shows the field it moved and the host learns the refusal.
/// docs/spec/principles.yaml, `NoLoss`; docs/spec/principles.yaml, Typed
pub(super) fn told(tick: &mut RemoteTick, (settled, written): Taken) {
    for commit in &written.committed {
        tick.committed(commit);
    }
    tick.revisions(written.kept);
    for settled in settled {
        if let Settled::Refused { code, .. } = settled {
            tick.push_failed += 1;
            tick.push_error(code.stated().to_owned());
        }
    }
}
