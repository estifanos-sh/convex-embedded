//! docs/spec/sync/push.yaml, Serial

use crate::store::Access::Partition;
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, VecDeque};

use sequence::Writer;
use storage::{
    Answered, CommitSeq, Facts, Failure, Locus, Record, Rejection, Unreleased, WIRE_ENDPOINT_PUSH,
    WriteOutcome, handles, stored,
};
use value::{Limits, QueryKey, Version};

use super::signed::Signed;
use super::{
    fielded::{Flight, Minted, Verdicts},
    held::{Taken, Watch},
    ops::Waiter,
    reads::Reads,
    session::{Session, function_result_error},
};
use crate::{
    RemoteError, RemoteMutationCause, RemoteMutationOutcome, RemoteMutationSettlement,
    RemoteResult, RemoteTick,
    config::RemoteFunction,
    held::{Answer, Code, Held, Settled, Verdict},
    protocol,
    push::{
        Ask, Authored, PushEnvelope, RejectionCode, Removal, ReplicaId, Reseal,
        RuntimeWireIdentity, Spent, Stance, Thrown, Write, Wrote,
    },
    sync::{FunctionResult, SerializedArgs, SessionRequestSeqNumber, Timestamp},
    tick::{ChangedRow, TickEvent},
};

/// docs/spec/sync/push.yaml, Serial
#[derive(Default)]
pub(super) enum Lane {
    #[default]
    Idle,
    Waits {
        seq: CommitSeq,
        on: On,
    },
    Sent {
        seq: CommitSeq,
        request: SessionRequestSeqNumber,
        flown: Box<Flown>,
    },
    Asked {
        request: SessionRequestSeqNumber,
        why: Why,
        flown: Box<Flown>,
    },
    Stopped(Stop),
}

/// docs/spec/sync/remote.yaml, Batched
pub(super) enum On {
    /// docs/spec/files/upload.yaml, Bind
    Upload,
    /// docs/spec/sync/keys.yaml, Withheld
    Sender,
    /// docs/spec/sync/peers.yaml, Return
    #[cfg_attr(
        not(feature = "counters"),
        expect(dead_code, reason = "the harness's stall report")
    )]
    Placed { writer: Writer, counter: u64 },
    /// docs/spec/mutations/online.yaml, Barrier
    Barrier,
    /// docs/spec/sync/keys.yaml, Resealed
    Reseal {
        mutation: String,
        named: Vec<Reseal>,
    },
    /// docs/spec/sync/keys.yaml, Told
    Told {
        mutation: String,
        removals: Vec<Removal>,
    },
    /// docs/spec/storage/durability.md, Sent
    Fence,
    /// docs/spec/sync/remote.yaml, Keyless
    Keys {
        field: String,
        row: super::reads::Seat,
        unkeyed: bool,
    },
    /// docs/spec/sync/remote.yaml, Keyless
    Keyed,
    /// docs/spec/sync/peers.yaml, Waited
    Shown(Unanswered),
}

/// docs/spec/mutations/admission.yaml, Asked
#[derive(Clone, Copy)]
pub(super) enum Why {
    File(CommitSeq),
    Receipt(CommitSeq),
    /// docs/spec/sync/reclaim.yaml, Sealed
    Seal,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Stop {
    /// docs/spec/mutations/admission.yaml, Unbound
    Unbound,
    /// docs/spec/sync/reset.md, Pushed
    Moved,
    /// docs/spec/storage/migration.md, Policy
    Cut,
}

/// docs/spec/sync/push.yaml, Serial
pub(super) struct Flown {
    sent_at: u64,
    /// docs/spec/mutations/admission.yaml, Partitioned
    seated: bool,
    /// docs/spec/sync/reclaim.yaml, Fresh
    retired: bool,
    counter: u64,
    held: Option<Flight>,
    /// docs/spec/sync/reclaim.yaml, Sealed
    sealing: Vec<storage::Replica>,
    reply: Option<(FunctionResult, Option<Timestamp>)>,
    /// docs/spec/sync/push.yaml, Sent
    spelled: Vec<(String, String)>,
}

impl Flown {
    /// docs/spec/sync/push.yaml, Sent
    fn local(&self, reference: &mut String) {
        if let Some((_, local)) = self.spelled.iter().find(|(sent, _)| sent == reference) {
            reference.clone_from(local);
        }
    }

    /// docs/spec/sync/push.yaml, Sent
    fn localized(&self, landed: Vec<(String, value::Shared)>) -> Vec<(String, value::Shared)> {
        landed
            .into_iter()
            .map(|(mut reference, chunks)| {
                self.local(&mut reference);
                (reference, chunks)
            })
            .collect()
    }
}

/// docs/spec/sync/push.yaml, Sent
fn spell(session: &Session, envelope: &mut PushEnvelope) -> RemoteResult<Vec<(String, String)>> {
    session.store.step(Partition, |store| {
        let mut ids = Resolved::new(store);
        let mut spelled = Vec::new();
        for held in &mut envelope.held {
            if let Some(hosted) = ids.hosted(&held.table, &held.row_id)? {
                spelled.push((
                    storage::reference(&held.table, &hosted, &held.name),
                    storage::reference(&held.table, &held.row_id, &held.name),
                ));
                held.row_id = hosted;
            }
        }
        Ok(spelled)
    })
}

/// docs/spec/storage/outbox.md, Refused
const UNFILED: &str = "the deployment refused the sender record this write is sealed under";

/// docs/spec/fields/log.yaml, Refused, Unshown
const UNKEYED: &str = "a collaborative field's write was refused before it was keyed";
/// docs/spec/fields/log.yaml, Unshown
pub(super) const UNSHOWN: &str = "no page brings the key this write's field waits for";

/// docs/spec/sync/peers.yaml, Waited
struct Shown {
    table: String,
    id: String,
    pages: Vec<QueryKey>,
    asleep: Vec<QueryKey>,
}

impl Shown {
    fn owed(&mut self, reads: &Reads) -> bool {
        for _ in 0..2 {
            while let Some(page) = self.pages.pop() {
                match reads.open(page) {
                    Some(false) => {
                        self.pages.push(page);
                        return true;
                    }
                    None => self.asleep.push(page),
                    Some(true) => {}
                }
            }
            std::mem::swap(&mut self.pages, &mut self.asleep);
        }
        false
    }
}

/// docs/spec/sync/peers.yaml, Waited
#[derive(Default)]
pub(super) struct Unanswered {
    ahead: Vec<Shown>,
    /// docs/spec/sync/peers.yaml, Waited
    passed: Vec<Shown>,
}

impl Unanswered {
    fn read(store: &storage::Step<'_>, shown: Vec<(String, String)>) -> RemoteResult<Self> {
        let mut ahead = Vec::with_capacity(shown.len());
        for (table, id) in shown {
            let pages = store.fields().disclosers(&table, &id)?;
            #[cfg(feature = "counters")]
            crate::HOLDERS.fetch_add(pages.len() as u64, std::sync::atomic::Ordering::Relaxed);
            ahead.push(Shown {
                table,
                id,
                pages,
                asleep: Vec::new(),
            });
        }
        Ok(Self {
            ahead,
            passed: Vec::new(),
        })
    }

    fn stands(&mut self, store: &storage::Step<'_>, reads: &Reads) -> RemoteResult<bool> {
        let mut passed = Vec::new();
        for _ in 0..2 {
            while let Some(mut row) = self.ahead.pop() {
                if row.owed(reads) && store.rooms().foreign(&row.table, &row.id)? {
                    self.ahead.push(row);
                    self.passed.append(&mut passed);
                    return Ok(true);
                }
                if !row.pages.is_empty() {
                    passed.push(row);
                }
            }
            std::mem::swap(&mut self.ahead, &mut self.passed);
        }
        self.passed = passed;
        Ok(false)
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

/// docs/spec/storage/durability.md, Sent
#[derive(Default)]
struct Synced {
    /// docs/spec/storage/durability.md, Sent
    through: Option<i64>,
    asked: Option<Awaited>,
}

/// docs/spec/storage/durability.md, Asked, Sent
struct Awaited {
    fence: u64,
    through: i64,
    sends: Option<u32>,
}

impl Synced {
    /// docs/spec/storage/durability.md, Sent
    fn holds(&self, seq: i64) -> bool {
        self.through.is_some_and(|through| seq <= through)
    }

    /// docs/spec/storage/durability.md, Asked, Sent
    fn ask(&mut self, session: &Session) -> RemoteResult<()> {
        let (sends, through, fence) = session.store.step(Partition, |store| {
            let sends = store.replica().arm()?;
            let through = store
                .writes()
                .last()?
                .map_or_default(CommitSeq::cast_signed);
            Ok((sends, through, store.wal().fence_after()?))
        })?;
        self.asked = Some(Awaited {
            fence,
            through,
            sends,
        });
        Ok(())
    }

    /// docs/spec/storage/durability.md, Asked, Sent
    fn returned(&self, session: &Session) -> RemoteResult<bool> {
        let Some(asked) = &self.asked else {
            return Ok(false);
        };
        let fences = session
            .store
            .step(Partition, |store| Ok(store.wal().fences()?))?;
        Ok(asked.fence <= fences)
    }

    /// docs/spec/storage/durability.md, Marker, Sent
    fn take(&mut self, session: &mut Session) -> RemoteResult<()> {
        if self.returned(session)?
            && let Some(asked) = self.asked.take()
        {
            self.through = Some(asked.through);
            if let Some(sends) = asked.sends {
                session.effects.push(super::Effect::Mark { sends });
            }
        }
        Ok(())
    }
}

/// docs/spec/sync/remote.yaml, Batched; docs/spec/sync/reclaim.yaml, Rotate
#[derive(Default)]
enum Bound {
    #[default]
    Unloaded,
    Rotated,
    Loaded(ReplicaId),
}

/// docs/spec/sync/push.yaml, Serial
struct Front {
    seq: CommitSeq,
    record: Box<Record>,
    failure: Option<Failure>,
}

/// docs/spec/sync/reclaim.yaml, Owners
struct Author {
    replica: ReplicaId,
    retired: bool,
    sealing: Vec<storage::Replica>,
}

/// docs/spec/sync/link.yaml, Ticked
struct Told {
    mutation: String,
    function: String,
    seq: CommitSeq,
    inserts: Vec<(String, String)>,
    ended: Vec<(String, String)>,
    framed: Option<crate::link::room::Principal>,
    rows: usize,
}

/// docs/spec/sync/push.yaml, Serial
#[derive(Default)]
pub(crate) struct Pushes {
    pub(super) lane: Lane,
    /// docs/spec/storage/durability.md, Sent
    synced: Synced,
    /// docs/spec/sync/push.yaml, Durable
    acked: Option<u64>,
    answers: Answers,
    bound: Bound,
    /// docs/spec/sync/reclaim.yaml, Taken
    taken: Option<u64>,
    /// docs/spec/mutations/admission.yaml, Partitioned
    seat: Option<String>,
    /// docs/spec/sync/push.yaml, Resent
    suspect: Option<CommitSeq>,
    /// docs/spec/sync/push.yaml, Refused
    reasked: Option<u64>,
    /// docs/spec/mutations/admission.yaml, Asked
    unasked: Option<u64>,
    /// docs/spec/sync/keys.yaml, Resealed
    resealed: Option<(CommitSeq, Vec<Reseal>)>,
    /// docs/spec/sync/keys.yaml, Told
    declined: Option<CommitSeq>,
    /// docs/spec/sync/driver.yaml, Heard
    pub(super) asked_again: Option<(CommitSeq, super::reads::Seat)>,
    /// docs/spec/fields/log.yaml, Unshown
    pub(super) unshown: Option<CommitSeq>,
    /// docs/spec/runtime/kernel.yaml, Barred
    pub(super) barred: Option<i64>,
    /// docs/spec/sync/remote.yaml, Batched
    dropped: Vec<SessionRequestSeqNumber>,
    /// docs/spec/sync/push.yaml, Untyped; docs/spec/sync/remote.yaml, Retried
    pub(crate) retry: super::ops::Retry,
    /// docs/spec/fields/log.yaml, Hold
    pub(super) committed_at: Option<Timestamp>,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    pub(super) held: Option<Held>,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    pub(super) watch: Watch,
    /// docs/spec/sync/peers.yaml, Return
    pub(crate) shared: Option<u64>,
    /// docs/spec/mutations/admission.yaml, Asked
    pub(crate) asked: Option<u64>,
    /// docs/spec/sync/peers.yaml, Status
    pub(super) placed: Vec<storage::PlacedHeld>,
    /// docs/spec/sync/peers.yaml, Dropped
    pub(super) left: Vec<storage::LeftHeld>,
    /// docs/spec/sync/peers.yaml, Enrolled
    pub(crate) followed: Vec<String>,
    /// docs/spec/fields/sequencer.yaml, Lag
    pub(super) gone: BTreeSet<String>,
    /// docs/spec/runtime/dispatch.yaml, Harness
    #[cfg(feature = "counters")]
    smuggled: Vec<storage::Replica>,
}

impl Pushes {
    /// docs/spec/sync/reset.md, Held; docs/spec/sync/push.yaml, Lost
    pub(super) fn resend(&mut self, _: Signed<'_>, session: &mut Session) -> RemoteResult<()> {
        if matches!(self.lane, Lane::Stopped(Stop::Moved)) {
            self.lane = Lane::Idle;
        }
        if let Some(resent) = session.resend()?
            && let Lane::Sent { request, .. } | Lane::Asked { request, .. } = &mut self.lane
        {
            *request = resent;
        }
        Ok(())
    }

    fn front(session: &Session) -> RemoteResult<String> {
        session.store.step(Partition, |store| {
            Ok(match store.writes().next()? {
                Some((_, Unreleased::Queued(record) | Unreleased::Refused { record, .. })) => {
                    record.push.mutation_id.clone()
                }
                _ => String::new(),
            })
        })
    }

    /// docs/spec/sync/keys.yaml, Told
    pub(crate) fn told(&self) -> Option<(&str, CommitSeq, &[Removal])> {
        match &self.lane {
            Lane::Waits {
                seq,
                on: On::Told { mutation, removals },
            } => Some((mutation, *seq, removals)),
            _ => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Told
    pub(crate) fn answered_told(&mut self, declined: bool) {
        if let Lane::Waits {
            seq,
            on: On::Told { .. },
        } = self.lane
        {
            self.declined = declined.then_some(seq);
            self.lane = Lane::Idle;
        }
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub(crate) fn resealing(&self) -> Option<(&str, &[Reseal])> {
        match &self.lane {
            Lane::Waits {
                on: On::Reseal { mutation, named },
                ..
            } => Some((mutation, named)),
            _ => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub(crate) fn resealed(&mut self, mutation_id: &str) {
        let lane = std::mem::take(&mut self.lane);
        if let Lane::Waits {
            seq,
            on: On::Reseal { mutation, named },
        } = lane
        {
            if mutation == mutation_id {
                self.resealed = Some((seq, named));
            } else {
                self.lane = Lane::Waits {
                    seq,
                    on: On::Reseal { mutation, named },
                };
            }
        } else {
            self.lane = lane;
        }
    }

    /// docs/spec/sync/remote.yaml, Keyless
    pub(crate) fn keyable(&mut self) {
        if matches!(
            self.lane,
            Lane::Waits {
                on: On::Keys { .. },
                ..
            }
        ) {
            self.lane = Lane::Idle;
        }
    }

    /// docs/spec/sync/remote.yaml, Keyless
    pub(crate) const fn keyless(&self) -> bool {
        matches!(
            self.lane,
            Lane::Waits {
                on: On::Keys { .. },
                ..
            }
        )
    }

    /// docs/spec/sync/remote.yaml, Keyless
    pub(crate) fn keyed(&mut self) -> bool {
        let keyed = matches!(self.lane, Lane::Waits { on: On::Keyed, .. });
        if keyed {
            self.lane = Lane::Idle;
        }
        keyed
    }

    /// docs/spec/mutations/admission.yaml, Unbound
    pub(crate) fn rebind(&mut self) {
        if matches!(
            self.lane,
            Lane::Stopped(Stop::Unbound | Stop::Moved) | Lane::Waits { .. }
        ) {
            self.lane = Lane::Idle;
        }
        self.asked_again = None;
        self.seat = None;
    }

    /// docs/spec/sync/remote.yaml, Settled
    pub(crate) fn answered(&mut self, result: FunctionResult, at: Option<Timestamp>) {
        if let Lane::Sent { flown, .. } | Lane::Asked { flown, .. } = &mut self.lane
            && flown.reply.is_none()
        {
            flown.reply = Some((result, at));
        }
    }

    /// docs/spec/sync/push.yaml, Lost, Resent
    pub(crate) fn reopened(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        self.severed(session);
        // docs/spec/sync/auth/switch.yaml, Paused
        if let Some((request, flown)) = self.alone()
            && flown.reply.is_none()
            && session.base.withheld(request)
        {
            let suspect = self.suspect;
            self.forget(session, tick)?;
            self.suspect = suspect;
        }
        for request in self.dropped.drain(..) {
            session.base.forget(request);
        }
        Ok(())
    }

    /// docs/spec/sync/push.yaml, Lost
    fn severed(&mut self, session: &mut Session) {
        let Some(reason) = session.crashed.take() else {
            return;
        };
        let (Lane::Sent { request, flown, .. }
        | Lane::Asked {
            request,
            flown,
            why: Why::File(_) | Why::Receipt(_),
        }) = &mut self.lane
        else {
            return;
        };
        if flown.reply.is_none() && session.base.carried(*request) {
            session.base.forget(*request);
            session.ops.answered(*request);
            let message = format!("the deployment closed the socket with 1011: {reason}");
            flown.reply = Some((FunctionResult::ErrorMessage(message), None));
        }
    }

    /// docs/spec/sync/push.yaml, Resent
    pub(crate) fn rejoin(&self, session: &mut Session) {
        if self.alone().is_none() {
            session.base.rejoin();
        }
    }

    /// docs/spec/sync/push.yaml, Resent
    fn alone(&self) -> Option<(SessionRequestSeqNumber, &Flown)> {
        match &self.lane {
            Lane::Sent {
                seq,
                request,
                flown,
                ..
            }
            | Lane::Asked {
                request,
                flown,
                why: Why::File(seq) | Why::Receipt(seq),
                ..
            } => (self.suspect == Some(*seq)).then_some((*request, flown)),
            Lane::Idle
            | Lane::Waits { .. }
            | Lane::Asked { why: Why::Seal, .. }
            | Lane::Stopped(_) => None,
        }
    }

    /// docs/spec/sync/push.yaml, Resent; docs/spec/sync/reset.md, Held
    pub(crate) const fn held(&mut self) {
        self.suspect = None;
    }

    /// docs/spec/sync/replication.yaml, Unaccepted
    pub(crate) fn forget(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        self.suspect = None;
        match std::mem::take(&mut self.lane) {
            Lane::Sent { request, flown, .. } | Lane::Asked { request, flown, .. } => {
                self.unheard(session, tick, &flown, Answer::Kept)?;
                session.ops.answered(request);
                session.ops.unhold_push();
                if session.base.handed(request) {
                    self.dropped.push(request);
                } else {
                    session.base.forget(request);
                }
            }
            lane => self.lane = lane,
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(crate) fn inflight(&self) -> usize {
        match self.lane {
            Lane::Sent { .. }
            | Lane::Asked {
                why: Why::File(_) | Why::Receipt(_),
                ..
            } => 1,
            _ => 0,
        }
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn owed(&self, uploading: bool, liftable: bool) -> bool {
        !self.retry.waiting()
            && match self.lane {
                Lane::Stopped(_) => false,
                Lane::Waits { on: On::Upload, .. } => uploading,
                Lane::Waits {
                    on: On::Sender | On::Placed { .. },
                    ..
                } => liftable,
                _ => true,
            }
    }

    /// docs/spec/storage/durability.md, Sent
    pub(crate) const fn syncing(&self) -> bool {
        self.synced.asked.is_some()
    }

    /// docs/spec/storage/durability.md, Sent
    pub(crate) fn synced(&self, session: &Session) -> RemoteResult<bool> {
        self.synced.returned(session)
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/reclaim.yaml, Taken
    #[cfg(feature = "counters")]
    pub(crate) const fn remint(&mut self) {
        self.taken = Some(0);
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/reclaim.yaml, Sealed
    #[cfg(feature = "counters")]
    pub(crate) fn smuggle(&mut self, id: [u8; 16]) {
        self.smuggled.push(storage::Replica { id, key: None });
    }

    #[cfg(feature = "counters")]
    pub(crate) fn stall(&self) -> String {
        match &self.lane {
            Lane::Idle => "idle".to_owned(),
            Lane::Waits { seq, on } => format!(
                "waits seq={seq} on={}",
                match on {
                    On::Upload => "upload".to_owned(),
                    On::Sender => "sender".to_owned(),
                    On::Placed { writer, counter } => {
                        format!("placed {} {counter}", value::Hex::encode(&writer.0))
                    }
                    On::Barrier => "barrier".to_owned(),
                    On::Reseal { .. } => "reseal".to_owned(),
                    On::Told { .. } => "told".to_owned(),
                    On::Fence => "fence".to_owned(),
                    On::Keys { field, .. } => format!("keys {field}"),
                    On::Keyed => "keyed".to_owned(),
                    On::Shown(_) => "shown".to_owned(),
                }
            ),
            Lane::Sent { seq, .. } => format!("sent seq={seq}"),
            Lane::Asked { .. } => "asking".to_owned(),
            Lane::Stopped(stop) => format!("stopped {stop:?}"),
        }
    }

    /// docs/spec/sync/peers.yaml, Waited
    pub(crate) fn released(&mut self, session: &Session, reads: &Reads) -> RemoteResult<bool> {
        let Lane::Waits {
            on: On::Shown(waited),
            ..
        } = &mut self.lane
        else {
            return Ok(false);
        };
        let stands = session
            .store
            .step(Partition, |store| waited.stands(store, reads))?;
        if !stands {
            self.lane = Lane::Idle;
        }
        Ok(!stands)
    }

    /// docs/spec/storage/durability.md, Sent
    fn follow(&mut self, session: &mut Session) -> RemoteResult<()> {
        self.synced.take(session)?;
        if self.syncing() || !session.open() {
            return Ok(());
        }
        let (Lane::Sent { seq, .. }
        | Lane::Asked {
            why: Why::File(seq) | Why::Receipt(seq),
            ..
        }) = self.lane
        else {
            return Ok(());
        };
        let sent = seq.cast_signed();
        if !self.synced.holds(sent.saturating_add(1)) && Self::trails(session, sent)? {
            self.synced.ask(session)?;
        }
        Ok(())
    }

    /// docs/spec/storage/durability.md, Sent
    fn trails(session: &Session, sent: i64) -> RemoteResult<bool> {
        session.store.step(Partition, |store| {
            Ok(store.wal().committed()? > sent
                && store
                    .writes()
                    .last()?
                    .is_some_and(|last| last.cast_signed() > sent))
        })
    }

    /// docs/spec/storage/durability.md, Marker, Sent
    fn sends(&mut self, session: &Session, front: Option<CommitSeq>) -> RemoteResult<bool> {
        let sends = session.store.step(Partition, |store| {
            let armed = store.replica().armed()?;
            if armed && self.synced.holds(store.wal().committed()?) {
                return Ok(true);
            }
            Ok(front.is_none_or(|front| armed && self.synced.holds(front.cast_signed())))
        })?;
        if !sends {
            self.synced.ask(session)?;
        }
        Ok(sends)
    }

    /// docs/spec/sync/push.yaml, Durable
    fn names(&mut self, session: &Session, sent: CommitSeq) -> RemoteResult<()> {
        if self.answers.unnamed(self.acked) > 0 && Self::trails(session, sent.cast_signed())? {
            self.synced.ask(session)?;
        }
        Ok(())
    }

    fn name(&mut self, session: &Session) -> RemoteResult<()> {
        let fences = session
            .store
            .step(Partition, |store| Ok(store.wal().fences()?))?;
        self.answers.fence(fences);
        self.acked = self.answers.fenced;
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn load(&mut self, session: &Session) -> RemoteResult<()> {
        let replica = session.replica()?;
        if matches!(&self.bound, Bound::Loaded(loaded) if *loaded == replica) {
            return Ok(());
        }
        let (answered, begun) = session.store.step(Partition, |store| {
            Ok((store.fields().acked()?, store.wal().begun()?))
        })?;
        self.acked = None;
        self.answers = Answers {
            fenced: None,
            unfenced: answered.map(|wire| (begun, wire)).into_iter().collect(),
        };
        self.bound = Bound::Loaded(replica);
        self.synced = Synced::default();
        self.seat = None;
        self.suspect = None;
        self.reasked = None;
        self.unasked = None;
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Rotate, Taken
    fn reclaim(&mut self, session: &Session, tick: &mut RemoteTick) -> RemoteResult<()> {
        let reclaimed = session
            .store
            .step(Partition, |store| Ok(store.fields().reclaim()?))?;
        let key = session.replica()?.replica().key;
        let through = match (reclaimed, self.taken) {
            (_, Some(_)) => None,
            (Some(through), None) => Some(through),
            (None, None) => return Ok(()),
        };
        let rotated = session.store.step(Partition, move |store| {
            // docs/spec/sync/reclaim.yaml, Rotate, Fresh
            if let Some(through) = through
                && store.writes().unsettled_through(through)?
            {
                return Ok(None);
            }
            Ok(Some(store.replica().rotate(key)?))
        })?;
        let Some(storage::Rotated {
            replica: fresh,
            unkeyed,
            written,
        }) = rotated
        else {
            return Ok(());
        };
        told(tick, (Vec::new(), written));
        self.taken = None;
        if let Some(held) = self.held.as_mut() {
            held.rotate(fresh.writer());
            held.respelled(unkeyed);
        }
        self.acked = None;
        self.answers = Answers::default();
        self.bound = Bound::Rotated;
        self.reasked = None;
        self.unasked = None;
        self.resealed = None;
        self.declined = None;
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Owners, Sealed
    fn author(&self, session: &Session, front: Option<CommitSeq>) -> RemoteResult<Author> {
        let current = session.replica()?;
        let front = front.map(CommitSeq::cast_signed);
        let (id, sealing) = session.store.step(Partition, |store| {
            let retired = store.replica().retired()?;
            if retired.is_empty() {
                return Ok((None, Vec::new()));
            }
            // docs/spec/sync/reclaim.yaml, Sealed
            let barrier = least(store.writes().barrier()?, self.barred);
            let id = retired
                .iter()
                .find(|(_, through)| front.is_some_and(|front| front <= *through))
                .map(|(replica, _)| *replica);
            let drained = retired
                .into_iter()
                .filter(|(_, through)| {
                    front.is_none_or(|front| front > *through)
                        && barrier.is_none_or(|barrier| barrier > *through)
                })
                .map(|(replica, _)| replica)
                .collect::<Vec<_>>();
            Ok((id, drained))
        })?;
        let retired = id.and_then(ReplicaId::decode);
        #[cfg_attr(
            not(feature = "counters"),
            expect(unused_mut, reason = "the harness's sealing")
        )]
        let mut sealing = if retired.is_some() {
            Vec::new()
        } else {
            sealing
        };
        #[cfg(feature = "counters")]
        sealing.extend_from_slice(&self.smuggled);
        Ok(Author {
            retired: retired.is_some(),
            replica: retired.unwrap_or(current),
            sealing,
        })
    }

    /// docs/spec/sync/push.yaml, Serial
    pub(super) fn dispatch(
        &mut self,
        signed: Signed<'_>,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        #[cfg(feature = "counters")]
        crate::KEYLESS.with_borrow_mut(|keyless| keyless.entered += 1);
        match &self.lane {
            Lane::Stopped(_)
            | Lane::Waits {
                on: On::Reseal { .. } | On::Keys { .. } | On::Told { .. },
                ..
            } => return Ok(()),
            Lane::Sent { .. } | Lane::Asked { .. } => return self.follow(session),
            Lane::Waits {
                on: On::Shown(_), ..
            } => {
                if !self.released(session, reads)? {
                    return Ok(());
                }
            }
            Lane::Idle | Lane::Waits { .. } => {}
        }
        self.synced.take(session)?;
        if self.syncing() || session.refused() {
            return Ok(());
        }
        // docs/spec/sync/reset.md, Pushed
        let Some(epoch) = session.epoch()? else {
            return Ok(());
        };
        self.lane = Lane::Idle;
        while self.turn(signed, session, reads, tick, &epoch)? {}
        Ok(())
    }

    /// docs/spec/sync/push.yaml, Serial
    fn turn(
        &mut self,
        signed: Signed<'_>,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        epoch: &storage::Epoch,
    ) -> RemoteResult<bool> {
        if !matches!(self.bound, Bound::Rotated) {
            self.load(session)?;
            self.reclaim(session, tick)?;
        }
        if let Bound::Rotated = self.bound {
            session
                .store
                .step(Partition, |store| Ok(store.wal().fence_write()?))?;
            self.rotated(session, tick)?;
            session.follow(false)?;
            self.load(session)?;
        }
        let front = session
            .store
            .step(Partition, |store| Ok(store.writes().next()?))?;
        let front = match front {
            None => None,
            Some((seq, Unreleased::Queued(record))) => Some(Front {
                seq,
                record,
                failure: None,
            }),
            Some((seq, Unreleased::Refused { record, failure })) => Some(Front {
                seq,
                record,
                failure: Some(failure),
            }),
            Some((_, Unreleased::Applied { .. } | Unreleased::Cut { .. })) => {
                self.lane = Lane::Stopped(Stop::Cut);
                return Ok(false);
            }
        };
        let seq = front.as_ref().map(|front| front.seq);
        let mut author = self.author(session, seq)?;
        // docs/spec/sync/push.yaml, Resent
        if seq.is_some() && self.suspect == seq {
            author.sealing.clear();
        }
        if front.is_none() {
            if author.sealing.is_empty() {
                self.retry = super::ops::Retry::Clear;
                return Ok(false);
            }
            if self.retry.waiting() {
                return Ok(false);
            }
        }
        session.need()?;
        if !session.open() {
            return Ok(false);
        }
        self.name(session)?;
        if !self.sends(session, seq)? {
            if let Some(seq) = seq {
                self.lane = Lane::Waits { seq, on: On::Fence };
            }
            return Ok(false);
        }
        if let Some(front) = front {
            return self.record(signed, session, reads, tick, (epoch, author), front);
        }
        self.ask(signed, session, epoch, author, Why::Seal, None, (None, 0))?;
        Ok(false)
    }

    /// docs/spec/sync/remote.yaml, Batched
    #[expect(
        clippy::too_many_lines,
        reason = "one record's every wait, in the order each is decided"
    )]
    fn record(
        &mut self,
        signed: Signed<'_>,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (epoch, author): (&storage::Epoch, Author),
        Front {
            seq,
            record,
            failure,
        }: Front,
    ) -> RemoteResult<bool> {
        let writer = session.replica()?.writer();
        let batch = author.replica.writer();
        let (mut envelope, shown, files) = session.store.step(Partition, |store| {
            let fields = store.fields();
            if fields.writer()?.is_some_and(|bound| bound != writer) {
                return Err(RemoteError::foreign(
                    "the store's records are another deployment's or replica's".to_owned(),
                ));
            }
            let facts = store.writes().facts(&record)?;
            prepared(*record, facts, &session.config.runtime)
        })?;
        envelope.declined = self.declined == Some(seq);
        let counter = envelope.counter;
        let filing = failure.is_some();
        let forwarded = session
            .store
            .step(Partition, |store| Ok(store.writes().barrier()?))?;
        let barrier = least(forwarded, self.barred);
        if barrier.is_some_and(|barrier| seq.cast_signed() > barrier) {
            self.lane = Lane::Waits {
                seq,
                on: On::Barrier,
            };
            return Ok(false);
        }
        let bound = session.store.step(Partition, |store| {
            bind(&mut Resolved::new(store), &mut envelope)
        })?;
        if !bound {
            self.lane = Lane::Waits {
                seq,
                on: On::Upload,
            };
            return Ok(false);
        }
        if self.shared.is_some_and(|below| counter >= below) {
            self.lane = Lane::Waits {
                seq,
                on: On::Placed {
                    writer: batch,
                    counter,
                },
            };
            return Ok(false);
        }
        if !filing {
            // docs/spec/sync/keys.yaml, Withheld
            let order = session.store.step(Partition, |store| {
                Order::read(store, &session.borne, &envelope, &files)
            })?;
            match order {
                Order::Held => {
                    self.lane = Lane::Waits {
                        seq,
                        on: On::Sender,
                    };
                    return Ok(false);
                }
                Order::Refused => {
                    return self.refuse(session, seq, limit_or(Rejection::Rejected, UNFILED));
                }
                Order::Free => {}
            }
            let asks = self.asked.is_some_and(|asked| counter < asked)
                && self.unasked != Some(counter)
                || self.reasked == Some(counter);
            if asks {
                self.ask(
                    signed,
                    session,
                    epoch,
                    author,
                    Why::Receipt(seq),
                    None,
                    (Some(&envelope), 0),
                )?;
                return Ok(false);
            }
            if !shown.is_empty() {
                let waited = session.store.step(Partition, |store| {
                    let mut waited = Unanswered::read(store, shown)?;
                    Ok(waited.stands(store, reads)?.then_some(waited))
                })?;
                if let Some(waited) = waited {
                    self.lane = Lane::Waits {
                        seq,
                        on: On::Shown(waited),
                    };
                    return Ok(false);
                }
            }
            envelope.roots = session.borne.carried(&envelope.inserts);
        }
        #[cfg(feature = "counters")]
        crate::KEYLESS.with_borrow_mut(|keyless| keyless.ran += 1);
        let minted = self.mint(session, tick, writer, &mut envelope)?;
        let (cursors, unkeyed, oversized) = match minted {
            Minted::Keyless {
                field,
                row,
                unkeyed,
            } => {
                #[cfg(feature = "counters")]
                crate::keyless(true);
                self.lane = Lane::Waits {
                    seq,
                    on: On::Keys {
                        field,
                        row,
                        unkeyed,
                    },
                };
                return Ok(false);
            }
            Minted::Ready {
                entries,
                unkeyed,
                oversized,
            } => (entries, unkeyed, oversized),
        };
        if !filing {
            if unkeyed {
                return self.refuse(session, seq, limit_or(Rejection::Rejected, UNKEYED));
            }
            if let Some(reason) = &oversized {
                let limit = Rejection::Inadmissible(storage::Refusal::LimitExceeded);
                return self.refuse(session, seq, limit_or(limit, reason));
            }
        }
        #[cfg(feature = "counters")]
        crate::keyless_sent();
        if filing {
            self.ask(
                signed,
                session,
                epoch,
                author,
                Why::File(seq),
                Some(cursors),
                (Some(&envelope), counter),
            )?;
            return Ok(false);
        }
        self.write(
            signed,
            session,
            tick,
            (epoch, author),
            (seq, envelope),
            cursors,
        )
    }

    /// docs/spec/mutations/replay.yaml, Transport
    fn write(
        &mut self,
        signed: Signed<'_>,
        session: &mut Session,
        tick: &mut RemoteTick,
        (epoch, author): (&storage::Epoch, Author),
        (seq, envelope): (CommitSeq, PushEnvelope),
        flight: super::fielded::Entries,
    ) -> RemoteResult<bool> {
        let Author {
            replica,
            retired,
            sealing,
        } = author;
        let batch = replica.writer();
        let counter = envelope.counter;
        let partition = session.store.partition()?;
        let root = session.root()?;
        // docs/spec/sync/peers.yaml, Moved
        let moved = session
            .store
            .step(Partition, |store| Ok(store.fields().succeeded()?))?
            .filter(|moved| moved.writer == batch && counter == 0);
        let (held, call) = self.flight(session, batch, flight)?;
        let seat = (!retired)
            .then(|| self.seat.as_deref().zip(self.acked))
            .flatten();
        let seated = seat.is_some();
        let standing = standing(seat, &partition, &replica, &root);
        let mut outgoing = envelope.clone();
        let spelled = spell(session, &mut outgoing)?;
        let write = Write {
            epoch,
            push: Authored::Own {
                standing,
                moved,
                retired: &sealing,
                held: call.as_ref(),
                replayed: retired,
            },
            record: &outgoing,
            resealed: self
                .resealed
                .as_ref()
                .filter(|(at, _)| *at == seq)
                .map_or(&[], |(_, named)| named),
        };
        let function = write.function()?;
        let args = write.args();
        let flown = Flown {
            sent_at: session.clock.monotonic_ms(),
            seated,
            retired,
            counter,
            held,
            sealing,
            reply: None,
            spelled,
        };
        if args.len() > Limits::FUNCTION_ARGUMENT_BYTES {
            self.unheard(session, tick, &flown, Answer::Kept)?;
            let limit = Rejection::Inadmissible(storage::Refusal::LimitExceeded);
            let reason = format!(
                "the write's arguments are {} bytes, past Convex's {}",
                args.len(),
                Limits::FUNCTION_ARGUMENT_BYTES
            );
            return self.refuse(session, seq, limit_or(limit, &reason));
        }
        // docs/spec/sync/reclaim.yaml, Sealed
        if !flown.sealing.is_empty() {
            Self::arm(session)?;
        }
        let request = self.send(signed, session, Some(seq), function, args)?;
        session.borne.fly(envelope.roots.iter().map(|(id, _)| *id));
        tick.push_attempted += 1;
        self.lane = Lane::Sent {
            seq,
            request,
            flown: Box::new(flown),
        };
        self.names(session, seq)?;
        Ok(false)
    }

    /// docs/spec/mutations/admission.yaml, Asked
    #[expect(
        clippy::too_many_arguments,
        reason = "an ask's parts, and the sign-in it goes under"
    )]
    fn ask(
        &mut self,
        signed: Signed<'_>,
        session: &mut Session,
        epoch: &storage::Epoch,
        Author {
            replica,
            retired,
            sealing,
        }: Author,
        why: Why,
        flight: Option<super::fielded::Entries>,
        (envelope, counter): (Option<&PushEnvelope>, u64),
    ) -> RemoteResult<()> {
        let partition = session.store.partition()?;
        let root = session.root()?;
        let batch = replica.writer();
        let (held, call) = match flight {
            Some(flight) => self.flight(session, batch, flight)?,
            None => (None, None),
        };
        let failure = match why {
            Why::File(_) => session.store.step(Partition, |store| {
                Ok(match store.writes().next()? {
                    Some((_, Unreleased::Refused { failure, .. })) => Some(failure),
                    _ => None,
                })
            })?,
            Why::Receipt(_) | Why::Seal => None,
        };
        let seat = (!retired)
            .then(|| self.seat.as_deref().zip(self.acked))
            .flatten();
        let mut outgoing = envelope.cloned();
        let spelled = match &mut outgoing {
            Some(outgoing) => spell(session, outgoing)?,
            None => Vec::new(),
        };
        let envelope = outgoing.as_ref();
        let asked: Vec<&PushEnvelope> = match why {
            Why::Receipt(_) => envelope.into_iter().collect(),
            Why::File(_) | Why::Seal => Vec::new(),
        };
        let refused: Vec<(&PushEnvelope, &Failure)> =
            envelope.into_iter().zip(failure.as_ref()).collect();
        let args = Ask {
            contract: &session.config.runtime.contract_id,
            epoch,
            standing: standing(seat, &partition, &replica, &root),
            asked: &asked,
            retired: &sealing,
            held: call.as_ref(),
            refused: &refused,
            roots: &[],
        }
        .args();
        let flown = Flown {
            sent_at: session.clock.monotonic_ms(),
            seated: seat.is_some(),
            retired,
            counter: envelope.map_or(counter, |envelope| envelope.counter),
            held,
            sealing,
            reply: None,
            spelled,
        };
        if !flown.sealing.is_empty() {
            Self::arm(session)?;
        }
        let function = RemoteFunction::parse(protocol::ASK)?;
        let record = match why {
            Why::File(seq) | Why::Receipt(seq) => Some(seq),
            Why::Seal => None,
        };
        let request = self.send(signed, session, record, function, args)?;
        self.lane = Lane::Asked {
            request,
            why,
            flown: Box::new(flown),
        };
        match why {
            Why::File(seq) | Why::Receipt(seq) => self.names(session, seq),
            Why::Seal => Ok(()),
        }
    }

    /// docs/spec/sync/push.yaml, Resent
    fn send(
        &self,
        _: Signed<'_>,
        session: &mut Session,
        record: Option<CommitSeq>,
        function: RemoteFunction,
        args: SerializedArgs,
    ) -> RemoteResult<SessionRequestSeqNumber> {
        if record.is_some() && self.suspect == record {
            session.mutation_alone(Waiter::Push, function, args)
        } else {
            session.mutation_args(Waiter::Push, function, args)
        }
    }

    /// docs/spec/storage/durability.md, Marker; docs/spec/sync/reclaim.yaml, Sealed
    fn arm(session: &mut Session) -> RemoteResult<()> {
        let armed = session.store.step(Partition, |store| {
            let replica = store.replica();
            let armed = replica.arm()?;
            replica.fence()?;
            Ok(armed)
        })?;
        if let Some(sends) = armed {
            session.effects.push(super::Effect::Mark { sends });
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Sealed
    fn sealed(session: &Session, sealing: &[storage::Replica]) -> RemoteResult<()> {
        if sealing.is_empty() {
            return Ok(());
        }
        let sealing: Vec<[u8; 16]> = sealing.iter().map(|replica| replica.id).collect();
        session
            .store
            .step(Partition, |store| Ok(store.replica().sealed(&sealing)?))
    }

    /// docs/spec/sync/push.yaml, Refused
    pub(super) fn refuse(
        &mut self,
        session: &Session,
        seq: CommitSeq,
        failure: Failure,
    ) -> RemoteResult<bool> {
        let now = session.clock;
        session.store.step(Partition, move |store| {
            store
                .writes()
                .settle(seq, WriteOutcome::Heard(failure), None, now)?;
            Ok(())
        })?;
        self.suspect = None;
        self.lane = Lane::Idle;
        Ok(true)
    }

    /// docs/spec/sync/push.yaml, Lost
    pub(crate) fn settle(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        #[cfg(feature = "counters")]
        let _dispatch = storage::Phase::enter("dispatch");
        match std::mem::take(&mut self.lane) {
            Lane::Sent {
                seq,
                request,
                mut flown,
            } => {
                if let Some(reply) = flown.reply.take() {
                    self.wrote(session, reads, tick, (seq, &flown), reply)
                } else {
                    self.lane = Lane::Sent {
                        seq,
                        request,
                        flown,
                    };
                    Ok(())
                }
            }
            Lane::Asked {
                request,
                why,
                mut flown,
            } => {
                if let Some(reply) = flown.reply.take() {
                    self.inquired(session, reads, tick, (why, &flown), reply)
                } else {
                    self.lane = Lane::Asked {
                        request,
                        why,
                        flown,
                    };
                    Ok(())
                }
            }
            lane => {
                self.lane = lane;
                Ok(())
            }
        }
    }

    /// docs/spec/sync/push.yaml, Answered
    fn wrote(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (seq, flown): (CommitSeq, &Flown),
        (result, at): (FunctionResult, Option<Timestamp>),
    ) -> RemoteResult<()> {
        Self::timed(session, tick, flown);
        self.retry = super::ops::Retry::Clear;
        match result {
            FunctionResult::Value(value) => {
                let Wrote {
                    mut receipt,
                    seat,
                    landed,
                    ..
                } = Wrote::decode(&value)?;
                let at = at.ok_or_else(|| {
                    RemoteError::protocol("a write's answer names no commit timestamp")
                })?;
                self.committed_at = Some(at);
                self.seat = seat.or_else(|| self.seat.take());
                for reminted in &mut receipt.reminted {
                    flown.local(&mut reminted.field);
                }
                let outcome = WriteOutcome::Applied {
                    at: Version::new(at.nanos()),
                    receipt,
                };
                let landed = flown.localized(landed);
                self.settled(session, reads, tick, (seq, flown), outcome, &landed)
            }
            FunctionResult::ConvexError(thrown) if thrown.data.get("kind").is_some() => {
                let thrown = Thrown::decode(&thrown.data)?;
                self.thrown(session, reads, tick, (seq, flown), thrown)
            }
            failed => self.untyped(session, tick, (seq, flown), &failed),
        }
    }

    /// docs/spec/sync/push.yaml, Refused, Resent
    fn thrown(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (seq, flown): (CommitSeq, &Flown),
        thrown: Thrown,
    ) -> RemoteResult<()> {
        match thrown {
            Thrown::Refused { failure } => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                self.refuse(session, seq, failure)?;
            }
            Thrown::Spent {
                answer,
                ready_through,
            } => {
                self.spent(session, reads, tick, (seq, flown), (answer, ready_through))?;
            }
            Thrown::Filed => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                self.suspect = None;
                self.reasked = Some(flown.counter);
            }
            Thrown::Clock { clock } => {
                let counter = flown.counter;
                session.store.step(Partition, move |store| {
                    Ok(store.fields().reclock(counter, clock)?)
                })?;
                self.not_run(session, tick, flown, &[])?;
            }
            Thrown::Reseal { reseal } => {
                let on = On::Reseal {
                    mutation: Self::front(session)?,
                    named: reseal,
                };
                self.waits(session, tick, flown, (seq, on))?;
            }
            Thrown::Rekey { removals } if removals.is_empty() => {
                self.unheard(session, tick, flown, Answer::Rekeyed)?;
            }
            // docs/spec/sync/keys.yaml, Told
            Thrown::Rekey { removals } => {
                let mutation = Self::front(session)?;
                let on = On::Told { mutation, removals };
                self.waits(session, tick, flown, (seq, on))?;
            }
            Thrown::Moved => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                self.suspect = None;
                self.lane = Lane::Stopped(Stop::Moved);
            }
            Thrown::Unbound => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                self.unbound(flown);
            }
        }
        Ok(())
    }

    /// docs/spec/sync/link.yaml, Called
    fn waits(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        flown: &Flown,
        (seq, on): (CommitSeq, On),
    ) -> RemoteResult<()> {
        self.not_run(session, tick, flown, &[])?;
        self.suspect = None;
        self.lane = Lane::Waits { seq, on };
        Ok(())
    }

    /// docs/spec/mutations/admission.yaml, Unbound
    fn unbound(&mut self, flown: &Flown) {
        if flown.seated {
            self.seat = None;
        } else {
            self.lane = Lane::Stopped(Stop::Unbound);
        }
    }

    /// docs/spec/sync/push.yaml, Untyped, Resent, Refused
    fn untyped(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        (seq, flown): (CommitSeq, &Flown),
        failed: &FunctionResult,
    ) -> RemoteResult<()> {
        self.unheard(session, tick, flown, Answer::Kept)?;
        let message = match failed {
            FunctionResult::ErrorMessage(message) => message.clone(),
            thrown => {
                let error = function_result_error(WIRE_ENDPOINT_PUSH, thrown);
                if !matches!(error, RemoteError::Protocol(_)) {
                    return Err(error);
                }
                stated(thrown, &error)
            }
        };
        let reason = crate::tick::bounded_cause(&message);
        tick.push_error(format!("{WIRE_ENDPOINT_PUSH} failed: {reason}"));
        if self.suspect == Some(seq) {
            self.refuse(session, seq, limit_or(Rejection::Rejected, &reason))?;
        }
        self.suspect = Some(seq);
        Ok(())
    }

    /// docs/spec/mutations/admission.yaml, Resend, Asked
    fn spent(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (seq, flown): (CommitSeq, &Flown),
        (answer, ready_through): (Spent, i64),
    ) -> RemoteResult<()> {
        match answer {
            Spent::Resent { at, filed } => {
                let outcome = match filed {
                    crate::push::Filed::Applied(mut receipt) => {
                        for reminted in &mut receipt.reminted {
                            flown.local(&mut reminted.field);
                        }
                        WriteOutcome::Applied {
                            at: Version::new(at.nanos()),
                            receipt: *receipt,
                        }
                    }
                    crate::push::Filed::Refused(failure) => WriteOutcome::Refused(failure),
                };
                self.settled(session, reads, tick, (seq, flown), outcome, &[])
            }
            // docs/spec/sync/reclaim.yaml, Reclaimed
            Spent::Acked | Spent::Reclaimed => {
                let outcome = WriteOutcome::Refused(limit_or(
                    Rejection::Reclaimed,
                    RejectionCode::Reclaimed.text(),
                ));
                self.settled(session, reads, tick, (seq, flown), outcome, &[])?;
                let through = u64::try_from(ready_through).unwrap_or(0);
                session.store.step(Partition, move |store| {
                    Ok(store.fields().reclaimed(through)?)
                })
            }
            // docs/spec/mutations/admission.yaml, Gap
            Spent::Behind => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                if i64::try_from(flown.counter)
                    .is_ok_and(|counter| counter > ready_through.saturating_add(1))
                {
                    return Err(RemoteError::Epoch);
                }
                Ok(())
            }
            // docs/spec/sync/reclaim.yaml, Taken
            Spent::Taken => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                self.taken = Some(self.taken.map_or(flown.counter, |at| at.min(flown.counter)));
                Ok(())
            }
        }
    }

    /// docs/spec/mutations/admission.yaml, Asked
    fn inquired(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (why, flown): (Why, &Flown),
        (result, at): (FunctionResult, Option<Timestamp>),
    ) -> RemoteResult<()> {
        Self::timed(session, tick, flown);
        let value = match result {
            FunctionResult::Value(value) => value,
            failed => {
                return match why {
                    // docs/spec/sync/push.yaml, Untyped
                    Why::Seal => {
                        let error = function_result_error(protocol::ASK, &failed);
                        tick.push_error(crate::tick::bounded_cause(&error.to_string()));
                        self.retry = super::ops::Retry::Backoff;
                        Ok(())
                    }
                    // docs/spec/sync/push.yaml, Resent
                    Why::File(seq) if self.suspect == Some(seq) => {
                        self.unheard(session, tick, flown, Answer::Kept)?;
                        Err(refused(&failed))
                    }
                    Why::File(seq) | Why::Receipt(seq) => {
                        self.untyped(session, tick, (seq, flown), &failed)
                    }
                };
            }
        };
        self.retry = super::ops::Retry::Clear;
        self.committed_at = at.or(self.committed_at);
        let asked = crate::push::Asked::decode(&value)?;
        if asked.unbound {
            self.unheard(session, tick, flown, Answer::Kept)?;
            self.unbound(flown);
            return Ok(());
        }
        Self::sealed(session, &flown.sealing)?;
        self.seat = asked.seat.or_else(|| self.seat.take());
        let (Why::File(seq) | Why::Receipt(seq)) = why else {
            return Ok(());
        };
        let Some((answer, ready_through)) = asked.answers.into_iter().next() else {
            return Err(RemoteError::protocol("an ask answers none of its counters"));
        };
        self.reasked = None;
        if matches!(why, Why::Receipt(_)) && matches!(answer, Spent::Behind) {
            self.unasked = Some(flown.counter);
        }
        self.spent(session, reads, tick, (seq, flown), (answer, ready_through))?;
        if let Some(held) = self.held.as_ref()
            && !asked.landed.is_empty()
        {
            let chunks = self.watch.landed(held, &flown.localized(asked.landed))?;
            let answer = Answer::Ran {
                ts: self.ts(),
                verdicts: Vec::new(),
                chunks,
            };
            told(tick, self.held_answer(session, true, answer)?);
        }
        Ok(())
    }

    fn ts(&self) -> u64 {
        self.committed_at
            .map_or_default(|at| u64::try_from(at.nanos()).unwrap_or(0))
    }

    fn timed(session: &Session, tick: &mut RemoteTick, flown: &Flown) {
        let hosted_ms = session.clock.monotonic_ms().saturating_sub(flown.sent_at);
        tick.push_hosted_ms_max = tick.push_hosted_ms_max.max(hosted_ms);
    }

    /// docs/spec/sync/push.yaml, Untyped; docs/spec/fields/log.yaml, Hold, Flipped
    fn unheard(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        flown: &Flown,
        answer: Answer,
    ) -> RemoteResult<()> {
        told(
            tick,
            self.held_answer(session, flown.held.is_some(), answer)?,
        );
        Ok(())
    }

    /// docs/spec/sync/link.yaml, Called
    fn not_run(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        flown: &Flown,
        landed: &[(String, value::Shared)],
    ) -> RemoteResult<()> {
        let chunks = match self.held.as_ref() {
            Some(held) => self.watch.landed(held, landed)?,
            None => Vec::new(),
        };
        let answer = Answer::Ran {
            ts: self.ts(),
            verdicts: vec![Verdict::NotRun; flown.held.as_ref().map_or(0, |held| held.records)],
            chunks,
        };
        self.unheard(session, tick, flown, answer)
    }

    /// docs/spec/mutations/settlement.yaml, Atomic
    #[expect(
        clippy::too_many_lines,
        reason = "one settlement: the held verdicts, the store's commit, then what it tells"
    )]
    fn settled(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (seq, flown): (CommitSeq, &Flown),
        outcome: WriteOutcome,
        landed: &[(String, value::Shared)],
    ) -> RemoteResult<()> {
        #[cfg(feature = "counters")]
        let _settle = storage::Phase::enter("settle");
        let (code, mapped, cause, data) = match &outcome {
            WriteOutcome::Applied { receipt, .. } => (None, receipt.ids.clone(), None, None),
            WriteOutcome::Heard(failure) | WriteOutcome::Refused(failure) => {
                let code = match failure.rejection {
                    Rejection::Rejected => RejectionCode::Rejected,
                    Rejection::Inadmissible(refusal) => RejectionCode::Inadmissible(refusal),
                    Rejection::Reclaimed => RejectionCode::Reclaimed,
                };
                (
                    Some(code),
                    Vec::new(),
                    Some(cause(code, failure)),
                    failure.data.clone().map(std::sync::Arc::new),
                )
            }
        };
        let committed_at = match &outcome {
            WriteOutcome::Applied { at, .. } => Some(at.nanos()),
            WriteOutcome::Heard(_) | WriteOutcome::Refused(_) => {
                self.committed_at.map(Timestamp::nanos)
            }
        };
        let through = session
            .results_ts
            .filter(|_| !reads.holding())
            .map(|ts| Version::new(ts.nanos()));
        let fences = session.store.step(Partition, |store| {
            let wal = store.wal();
            Ok((wal.fences()?, wal.begun()?))
        })?;
        let verdict = code.map_or(Verdict::Applied, |code| {
            Verdict::Refused(Code::decode(code.as_str()).unwrap_or(Code::Rejected))
        });
        let mut verdicts = self
            .held
            .as_ref()
            .zip(flown.held.as_ref())
            .map(|(held, flight)| {
                Verdicts::new(
                    held,
                    committed_at.map_or_default(|at| u64::try_from(at).unwrap_or(0)),
                    vec![verdict; flight.records],
                    data,
                )
            });
        let now = session.clock;
        let settling = session.store.step(Partition, |store| {
            let writes = store.writes();
            let Some((front, Unreleased::Queued(record) | Unreleased::Refused { record, .. })) =
                writes.next()?
            else {
                return Ok(None);
            };
            if front != seq {
                return Ok(None);
            }
            let told = describe(store, seq, &record)?;
            let live = |query: QueryKey| reads.live(query);
            let answered = through.map(|through| Answered {
                through,
                live: &live,
            });
            let (settled, written) = match verdicts.as_mut() {
                Some(verdicts) => writes.answer(seq, outcome, verdicts, answered.as_ref(), now)?,
                None => (
                    writes.settle(seq, outcome, answered.as_ref(), now)?,
                    storage::Written::default(),
                ),
            };
            Ok(Some((told, settled, written)))
        })?;
        let (verdicted, decided) = verdicts.map_or_default(Verdicts::taken);
        let Some((record, settled, written)) = settling else {
            return self.unheard(session, tick, flown, Answer::Kept);
        };
        if !flown.retired {
            self.answers.settled(fences, flown.counter);
        }
        self.resealed = None;
        self.reasked = None;
        if let Some(held) = self.held.as_mut() {
            held.decide(decided);
            held.respelled(settled.unkeyed.clone());
        }
        told(tick, (verdicted, written));
        Self::report(
            session,
            tick,
            (record, settled),
            (code, cause, mapped),
            (committed_at, flown),
        )?;
        Self::sealed(session, &flown.sealing)?;
        if flown.held.is_some() {
            let chunks = match self.held.as_ref() {
                Some(held) => self.watch.landed(held, landed)?,
                None => Vec::new(),
            };
            let answer = Answer::Ran {
                ts: committed_at.map_or_default(|at| u64::try_from(at).unwrap_or(0)),
                verdicts: Vec::new(),
                chunks,
            };
            told(tick, self.held_answer(session, true, answer)?);
        } else {
            told(tick, self.held_heard(session)?);
        }
        #[cfg(feature = "counters")]
        crate::keyless(false);
        Ok(())
    }

    /// docs/spec/sync/link.yaml, Ticked; docs/spec/sync/push.yaml, Settles
    fn report(
        session: &mut Session,
        tick: &mut RemoteTick,
        (record, settled): (Told, storage::Settled),
        (code, cause, hosted): (
            Option<RejectionCode>,
            Option<RemoteMutationCause>,
            Vec<Option<String>>,
        ),
        (committed_at, flown): (Option<i64>, &Flown),
    ) -> RemoteResult<()> {
        let (landed, changed) = session.store.step(Partition, |store| {
            let writes = store.writes();
            let landed = settled
                .released
                .rows
                .iter()
                .map(|&doc| writes.names(doc))
                .collect::<Result<Vec<_>, _>>()?;
            let changed = settled
                .changed
                .rows
                .iter()
                .map(|change| Ok((writes.names(change.doc)?, change.op)))
                .collect::<Result<Vec<_>, storage::StorageError>>()?;
            Ok((landed, changed))
        })?;
        // docs/spec/queries/watches.yaml, Stood
        if !settled.released.writes.is_empty() {
            session
                .effects
                .push(super::Effect::Landed(storage::page::Landed {
                    released: settled.released.clone(),
                    ..storage::page::Landed::default()
                }));
        }
        tick.rows_applied += settled.released.committed.len();
        for commit in &settled.released.committed {
            tick.committed(commit);
        }
        tick.events.extend(
            landed.into_iter().map(|(table, document_id)| {
                TickEvent::Landed(storage::RowKey { table, document_id })
            }),
        );
        for ((table, id), op) in changed {
            tick.row(ChangedRow {
                table,
                id,
                fields: Vec::new(),
                deleted: op == storage::RowChangeOp::Delete,
            });
        }
        // docs/spec/storage/ids.md, First
        for (table, id) in record.ended {
            tick.ended(&table, id);
        }
        for rejection in &settled.refused {
            tick.push_failed += 1;
            tick.push_error(Code::rejecting(*rejection).stated().to_owned());
        }
        let outcome = match code {
            None => {
                tick.push_accepted += 1;
                tick.pushed += 1;
                RemoteMutationOutcome::Applied
            }
            Some(code) => {
                tick.push_failed += 1;
                RemoteMutationOutcome::Rejected(code)
            }
        };
        tick.revisions(settled.kept.iter().cloned(), crate::Retained::Archive);
        tick.revisions(settled.flipped.iter().cloned(), crate::Retained::Flip);
        let mut retained_revisions = settled.kept;
        retained_revisions.extend(settled.flipped);
        let mapped = record
            .inserts
            .into_iter()
            .zip(hosted)
            .filter_map(|((table, local), hosted)| Some((table, local, hosted?)))
            .collect();
        tick.settlement(RemoteMutationSettlement {
            mutation_id: record.mutation,
            committed_at,
            commit_seq: record.seq.cast_signed(),
            function: record.function,
            outcome,
            cause,
            retained_revisions,
            hosted_ms: session.clock.monotonic_ms().saturating_sub(flown.sent_at),
            rows: record.rows,
            mapped,
            framed: record.framed,
            rooms: settled.framed,
        });
        Ok(())
    }
}

/// docs/spec/mutations/admission.yaml, Partitioned
fn standing<'a>(
    seat: Option<(&'a str, u64)>,
    partition: &'a str,
    replica: &'a ReplicaId,
    root: &'a ReplicaId,
) -> Stance<'a> {
    match seat {
        Some((seat, acked)) => Stance::Seat {
            seat,
            acked,
            replica,
        },
        None => Stance::Partition {
            partition,
            replica,
            root,
        },
    }
}

/// docs/spec/sync/push.yaml, Refused
pub(super) fn limit_or(rejection: Rejection, reason: &str) -> Failure {
    Failure {
        rejection,
        reason: Some(reason.chars().take(crate::push::PUSH_REASON_MAX).collect()),
        data: None,
    }
}

/// docs/spec/errors/redaction.yaml, Redacted
fn cause(code: RejectionCode, failure: &Failure) -> RemoteMutationCause {
    let described = failure.data.as_ref().and_then(|data| {
        let value::Value::Object(fields) = data else {
            return None;
        };
        match (fields.get("code"), fields.get("message")) {
            (Some(value::Value::String(code)), Some(value::Value::String(message))) => {
                Some((code.as_str(), message.as_str()))
            }
            _ => None,
        }
    });
    match (&failure.reason, described) {
        (Some(_), Some((inner, message))) => RemoteMutationCause::new(Some(inner), message),
        (Some(reason), None) => RemoteMutationCause::new(Some(code.as_str()), reason),
        (None, _) => RemoteMutationCause::new(Some(code.as_str()), code.text()),
    }
}

/// docs/spec/runtime/kernel.yaml, Barred
fn least(forwarded: Option<i64>, deferred: Option<i64>) -> Option<i64> {
    forwarded.into_iter().chain(deferred).min()
}

/// docs/spec/sync/link.yaml, Ticked
fn describe(store: &storage::Step<'_>, seq: CommitSeq, record: &Record) -> RemoteResult<Told> {
    let push = &record.push;
    let mut ended = Vec::with_capacity(push.after_images.len());
    for image in &push.after_images {
        let (table, row_id) = match image {
            storage::push::Image::Value { table, row_id, .. }
            | storage::push::Image::Deleted { table, row_id } => (table, row_id),
        };
        ended.push((table.clone(), filed(store, table, row_id)?));
    }
    let facts = store.writes().facts(record)?;
    Ok(Told {
        mutation: push.mutation_id.clone(),
        function: push.function_name.clone(),
        seq,
        inserts: push
            .inserts
            .iter()
            .map(|insert| (insert.table.clone(), insert.local_id.clone()))
            .collect(),
        ended,
        framed: facts
            .frames
            .iter()
            .find_map(|frame| crate::link::room::Principal::framed(&frame.room, &frame.header)),
        rows: record.docs.len(),
    })
}

/// docs/spec/sync/keys.yaml, Withheld; docs/spec/sync/peers.yaml, Waited
type Prepared = (PushEnvelope, Vec<(String, String)>, BTreeSet<String>);

/// docs/spec/sync/remote.yaml, Batched
fn prepared(
    record: Record,
    mut facts: Facts,
    runtime: &RuntimeWireIdentity,
) -> RemoteResult<Prepared> {
    let shown = std::mem::take(&mut facts.shown);
    let files = stored(
        std::iter::once(&record.push.args).chain(record.push.after_images.iter().filter_map(
            |image| match image {
                storage::push::Image::Value { value, .. } => Some(value),
                storage::push::Image::Deleted { .. } => None,
            },
        )),
    );
    let mut envelope = PushEnvelope::decode(record.push, record.sealed, facts)?;
    // docs/spec/storage/outbox.md, Reconcile
    envelope.crossed = record.replayed.is_some();
    if envelope.runtime.contract_id != runtime.contract_id {
        return Err(RemoteError::foreign(format!(
            "queued mutation {} uses wire contract {} (this app uses {}); local data was preserved, so update the app before replaying it",
            envelope.mutation_id, envelope.runtime.contract_id, runtime.contract_id
        )));
    }
    envelope.runtime.clone_from(runtime);
    Ok((envelope, shown, files))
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

/// docs/spec/storage/ids.md, Behind
pub(super) fn bind(ids: &mut Resolved<'_, '_>, envelope: &mut PushEnvelope) -> RemoteResult<bool> {
    let store = ids.store;
    if names_upload(store, envelope)? {
        return Ok(false);
    }
    ids.bind(&mut envelope.args)?;
    for (table, row_id) in &mut envelope.reads {
        if let Some(hosted) = ids.hosted(table, row_id)? {
            *row_id = hosted;
        }
    }
    for image in &mut envelope.sealed {
        if let Some(hosted) = ids.hosted(&image.table, &image.row)? {
            image.row = hosted;
        }
    }
    for file in &mut envelope.files {
        if let Some(hosted) = ids.named(&file.storage_id)?.and_then(Locus::hosted) {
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
            ids.bind(revision)?;
        }
        if let Some(hosted) = ids.hosted(&checkpoint.table, &checkpoint.row_id)? {
            checkpoint.row_id = hosted;
        } else if checkpoint.revision.is_none() {
            checkpoint.insert = inserted
                .get(&(checkpoint.table.as_str(), checkpoint.row_id.as_str()))
                .copied();
        }
    }
    let mut written = Vec::with_capacity(envelope.written.len());
    for (table, mut row_id) in envelope.written.drain(..) {
        match ids.named(&row_id)? {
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

/// docs/spec/storage/ids.md, Behind
#[derive(Default)]
pub(super) struct Ids {
    resolved: HashMap<String, Locus<'static>>,
}

impl Ids {
    /// docs/spec/storage/ids.md, Behind
    fn resolve(
        &mut self,
        store: &storage::Step<'_>,
        table: &str,
        text: &str,
    ) -> RemoteResult<Option<Cow<'_, Locus<'static>>>> {
        let Some(id) = minted(text) else {
            return Ok(None);
        };
        if id.table() != Some(table) {
            return Ok(filing(store, table, text)?.map(|locus| Cow::Owned(locus.into_owned())));
        }
        if !self.resolved.contains_key(text) {
            let Some(locus) = filing(store, table, text)? else {
                return Ok(None);
            };
            self.resolved.insert(text.to_owned(), locus.into_owned());
        }
        Ok(self.resolved.get(text).map(Cow::Borrowed))
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(super) fn hosted(
        &mut self,
        store: &storage::Step<'_>,
        table: &str,
        text: &str,
    ) -> RemoteResult<Option<String>> {
        Ok(match self.resolve(store, table, text)? {
            Some(Cow::Owned(locus)) => locus.hosted(),
            Some(Cow::Borrowed(
                Locus::Hosted { 0: hosted, .. }
                | Locus::Minted {
                    hosted: Some(hosted),
                    ..
                },
            )) => Some(hosted.clone()),
            Some(Cow::Borrowed(_)) | None => None,
        })
    }
}

/// docs/spec/storage/ids.md, Behind
pub(super) struct Resolved<'s, 'b> {
    pub(super) store: &'s storage::Step<'b>,
    ids: Ids,
}

impl<'s, 'b> Resolved<'s, 'b> {
    /// docs/spec/storage/ids.md, Behind
    pub(super) fn new(store: &'s storage::Step<'b>) -> Self {
        Self {
            store,
            ids: Ids::default(),
        }
    }

    /// docs/spec/storage/ids.md, Behind
    fn resolve(&mut self, table: &str, text: &str) -> RemoteResult<Option<Locus<'static>>> {
        Ok(self
            .ids
            .resolve(self.store, table, text)?
            .map(Cow::into_owned))
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(super) fn named(&mut self, text: &str) -> RemoteResult<Option<Locus<'static>>> {
        match minted(text) {
            Some(id) => self.resolve(id.table().unwrap_or_default(), text),
            None => Ok(None),
        }
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(super) fn hosted(&mut self, table: &str, text: &str) -> RemoteResult<Option<String>> {
        self.ids.hosted(self.store, table, text)
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(super) fn bind(&mut self, value: &mut value::Value) -> RemoteResult<()> {
        match value {
            value::Value::String(text) => {
                if let Some(hosted) = self.named(text)?.and_then(Locus::hosted) {
                    *text = hosted;
                }
            }
            value::Value::Array(items) => {
                for item in items {
                    self.bind(item)?;
                }
            }
            value::Value::Object(fields) => {
                let mut renamed = Vec::new();
                for (key, field) in fields.iter_mut() {
                    self.bind(field)?;
                    if let Some(hosted) = self.named(key)?.and_then(Locus::hosted) {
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
}

/// docs/spec/sync/remote.yaml, Batched
fn names_upload(store: &storage::Step<'_>, envelope: &PushEnvelope) -> RemoteResult<bool> {
    Ok(store.upload().waits(
        &envelope.args,
        &envelope.files,
        envelope
            .revision_checkpoints
            .iter()
            .filter_map(|checkpoint| checkpoint.revision.as_ref()),
    )?)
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
    match minted(text) {
        Some(id) => filing(store, id.table().unwrap_or_default(), text),
        None => Ok(None),
    }
}

/// docs/spec/sync/remote.yaml, Batched
pub(super) fn filing<'a>(
    store: &storage::Step<'_>,
    table: &str,
    row_id: &'a str,
) -> RemoteResult<Option<Locus<'a>>> {
    Ok(match minted(row_id) {
        Some(id) => {
            #[cfg(feature = "counters")]
            crate::RESOLVED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            #[cfg(feature = "counters")]
            crate::Resolutions::resolved(table, row_id);
            Some(store.id().resolve(table, id)?)
        }
        None => None,
    })
}

/// docs/spec/storage/outbox.md, Rejected
pub(super) fn filed(store: &storage::Step<'_>, table: &str, row_id: &str) -> RemoteResult<String> {
    if let Some(filed) = filing(store, table, row_id)? {
        return Ok(filed.into_id());
    }
    Ok(match value::RowId::decode(row_id) {
        Some(id) => store.id().resolve(table, id)?.into_id(),
        None => row_id.to_owned(),
    })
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

/// docs/spec/sync/keys.yaml, Withheld
pub fn unfiled(
    store: &storage::Step<'_>,
    handles: &std::collections::BTreeSet<[u8; seal::HANDLE]>,
) -> Result<Vec<([u8; 32], storage::SenderState)>, storage::StorageError> {
    let principal = store.standing().key();
    let mut roots = Vec::new();
    for handle in handles {
        #[cfg(feature = "counters")]
        let _read = storage::Phase::enter("dispatch: ordered read");
        let handle = ::value::Hex::encode(handle);
        roots.extend(store.keyrings().unsent_roots(&principal, &handle)?);
    }
    Ok(roots)
}

/// docs/spec/sync/keys.yaml, Withheld, Stubbed
#[derive(Clone, Copy, PartialEq, Eq)]
enum Order {
    Free,
    Held,
    Refused,
}

impl Order {
    /// docs/spec/sync/keys.yaml, Withheld, Borne
    fn read(
        store: &storage::Step<'_>,
        borne: &super::keyrings::Borne,
        envelope: &PushEnvelope,
        files: &std::collections::BTreeSet<String>,
    ) -> RemoteResult<Self> {
        let mut heads = Vec::new();
        let principal = store.standing().key();
        let owing = !files.is_empty() && {
            #[cfg(feature = "counters")]
            let _read = storage::Phase::enter("dispatch: ordered read");
            store.keyrings().unsent_any(&principal)?
        };
        for file in files.iter().filter(|_| owing) {
            #[cfg(feature = "counters")]
            let _read = storage::Phase::enter("dispatch: ordered read");
            let hosted = named(store, file)?.and_then(Locus::hosted);
            heads.extend(
                store
                    .file()
                    .sealed_head(hosted.as_deref().unwrap_or(file))?,
            );
        }
        let handles = handles(&envelope.args, &envelope.sealed, &heads);
        if handles.is_empty() {
            return Ok(Self::Free);
        }
        let carried = borne.roots(&envelope.inserts);
        let mut order = Self::Free;
        for (root, standing) in unfiled(store, &handles)? {
            match standing {
                storage::SenderState::Refused => return Ok(Self::Refused),
                storage::SenderState::Unanswered if !carried.contains(&root) => {
                    order = Self::Held;
                }
                storage::SenderState::Unanswered => {}
            }
        }
        Ok(order)
    }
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
