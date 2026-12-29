//! docs/spec/sync/push.yaml, Serial

mod answered;
mod ids;
mod waits;

use crate::store::Access::Partition;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use storage::{CommitSeq, Facts, Failure, Record, Rejection, Unreleased, WriteOutcome, stored};
use value::{Limits, Version};

pub(super) use ids::{Ids, Resolved, bind};
pub(super) use waits::On;
pub use waits::unfiled;
use waits::{Order, Unanswered};

use super::signed::Signed;
use super::{
    fielded::{Entries, Minted},
    held::{Taken, Watch},
    link::Session,
    ops::{Retry, Waiter},
    reads::{Reads, Seat},
};
use crate::{
    RemoteError, RemoteResult, RemoteTick,
    config::RemoteFunction,
    held::{Answer, Held, Settled},
    protocol,
    push::{
        Ask, Authored, PushEnvelope, Removal, ReplicaId, Reseal, RuntimeWireIdentity, Stance, Write,
    },
    sync::{FunctionResult, SerializedArgs, SessionRequestSeqNumber, Timestamp},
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
        request: SessionRequestSeqNumber,
        call: Call,
        flown: Rc<Flown>,
    },
    Stopped(Stop),
}

#[derive(Clone, Copy)]
pub(super) enum Call {
    /// docs/spec/mutations/replay.yaml, Transport
    Write(CommitSeq),
    /// docs/spec/mutations/admission.yaml, Asked
    Ask(Why),
}

impl Call {
    const fn seq(self) -> Option<CommitSeq> {
        match self {
            Self::Write(seq) | Self::Ask(Why::File(seq) | Why::Receipt(seq)) => Some(seq),
            Self::Ask(Why::Seal) => None,
        }
    }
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
    held: Option<usize>,
    /// docs/spec/sync/reclaim.yaml, Sealed
    sealing: Vec<storage::Replica>,
    reply: OnceCell<(FunctionResult, Option<Timestamp>)>,
    /// docs/spec/mutations/settlement.yaml, Atomic
    committed: OnceCell<u64>,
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
    fn localized(&self, mut landed: Vec<(String, value::Shared)>) -> Vec<(String, value::Shared)> {
        for (reference, _) in &mut landed {
            self.local(reference);
        }
        landed
    }

    fn applied(&self, at: Timestamp, mut receipt: storage::Receipt) -> WriteOutcome {
        for reminted in &mut receipt.reminted {
            self.local(&mut reminted.field);
        }
        WriteOutcome::Applied {
            at: Version::new(at.nanos()),
            receipt,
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
            self.fenced = self.fenced.max(Some(wire));
        }
    }

    fn unnamed(&self) -> bool {
        self.unfenced
            .back()
            .is_some_and(|&(_, wire)| self.fenced < Some(wire))
    }
}

/// docs/spec/storage/durability.md, Sent
#[derive(Default)]
struct Synced {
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
        self.asked = Some(session.store.step(Partition, |store| {
            let through = store
                .writes()
                .last()?
                .map_or_default(CommitSeq::cast_signed);
            let sends = store.identity().arm()?;
            Ok(Awaited {
                fence: store.lifecycle().fence_after()?,
                through,
                sends,
            })
        })?);
        Ok(())
    }

    /// docs/spec/storage/durability.md, Asked, Sent
    fn returned(&self, session: &Session) -> RemoteResult<bool> {
        let Some(asked) = &self.asked else {
            return Ok(false);
        };
        let fences = session
            .store
            .step(Partition, |store| Ok(store.lifecycle().fences()?.done))?;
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

/// docs/spec/sync/reclaim.yaml, Owners
struct Author {
    replica: ReplicaId,
    retired: bool,
    sealing: Vec<storage::Replica>,
}

type Head = (CommitSeq, Box<Record>, Option<Failure>);

/// docs/spec/sync/push.yaml, Serial
#[derive(Default)]
pub(crate) struct Pushes {
    pub(super) lane: Lane,
    /// docs/spec/storage/durability.md, Sent
    synced: Synced,
    /// docs/spec/sync/push.yaml, Durable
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
    pub(super) asked_again: Option<(CommitSeq, Seat)>,
    /// docs/spec/fields/log.yaml, Unshown
    pub(super) unshown: Option<CommitSeq>,
    /// docs/spec/runtime/kernel.yaml, Barred
    pub(super) barred: Option<i64>,
    /// docs/spec/sync/remote.yaml, Batched
    dropped: Vec<SessionRequestSeqNumber>,
    /// docs/spec/sync/push.yaml, Untyped; docs/spec/sync/remote.yaml, Retried
    pub(crate) retry: Retry,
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
    /// docs/spec/runtime/kernel.yaml, Mapped
    pub(super) concluded: Option<CommitSeq>,
    /// docs/spec/sync/pages.yaml, Hidden
    pub(super) hidden: BTreeMap<value::QueryKey, storage::page::Request>,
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
            && let Lane::Sent { request, .. } = &mut self.lane
        {
            *request = resent;
        }
        Ok(())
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
        match std::mem::take(&mut self.lane) {
            Lane::Waits {
                seq,
                on: On::Reseal { mutation, named },
            } if mutation == mutation_id => self.resealed = Some((seq, named)),
            lane => self.lane = lane,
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
    pub(crate) fn keyable(&mut self) {
        if self.keyless() {
            self.lane = Lane::Idle;
        }
    }

    /// docs/spec/sync/remote.yaml, Keyless
    pub(crate) const fn keyed(&self) -> bool {
        matches!(self.lane, Lane::Waits { on: On::Keyed, .. })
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
        if let Lane::Sent { flown, .. } = &self.lane {
            flown.reply.get_or_init(|| (result, at));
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
            && flown.reply.get().is_none()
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
        if let Lane::Sent {
            request,
            call,
            flown,
        } = &self.lane
            && call.seq().is_some()
            && flown.reply.get().is_none()
            && session.base.carried(*request)
        {
            session.base.forget(*request);
            session.ops.answered(*request);
            let message = format!("the deployment closed the socket with 1011: {reason}");
            flown
                .reply
                .get_or_init(|| (FunctionResult::ErrorMessage(message), None));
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
                request,
                call,
                flown,
            } => call
                .seq()
                .is_some_and(|seq| self.suspect == Some(seq))
                .then_some((*request, flown)),
            Lane::Idle | Lane::Waits { .. } | Lane::Stopped(_) => None,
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
        if let Lane::Sent { request, flown, .. } = &self.lane {
            let (request, flown) = (*request, Rc::clone(flown));
            self.unheard(session, tick, &flown, Answer::Kept)?;
            session.ops.answered(request);
            session.ops.unhold_push();
            if session.base.handed(request) {
                self.dropped.push(request);
            } else {
                session.base.forget(request);
            }
            self.lane = Lane::Idle;
        }
        self.suspect = None;
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(crate) fn inflight(&self) -> usize {
        usize::from(matches!(self.lane, Lane::Sent { call, .. } if call.seq().is_some()))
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
            Lane::Waits { seq, on } => {
                let on = match on {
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
                };
                format!("waits seq={seq} on={on}")
            }
            Lane::Sent {
                call: Call::Write(seq),
                ..
            } => format!("sent seq={seq}"),
            Lane::Sent {
                call: Call::Ask(_), ..
            } => "asking".to_owned(),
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
        Ok(!stands)
    }

    /// docs/spec/storage/durability.md, Sent
    fn follow(&mut self, session: &mut Session) -> RemoteResult<()> {
        self.synced.take(session)?;
        if self.syncing() || !session.open() {
            return Ok(());
        }
        let Lane::Sent { call, .. } = self.lane else {
            return Ok(());
        };
        let Some(sent) = call.seq().map(CommitSeq::cast_signed) else {
            return Ok(());
        };
        if !self.synced.holds(sent.saturating_add(1)) && Self::trails(session, sent)? {
            self.synced.ask(session)?;
        }
        Ok(())
    }

    /// docs/spec/storage/durability.md, Sent
    fn trails(session: &Session, sent: i64) -> RemoteResult<bool> {
        session.store.step(Partition, |store| {
            Ok(store.lifecycle().fences()?.committed > sent
                && store
                    .writes()
                    .last()?
                    .is_some_and(|last| last.cast_signed() > sent))
        })
    }

    /// docs/spec/storage/durability.md, Marker, Sent
    fn sends(&mut self, session: &Session, front: Option<CommitSeq>) -> RemoteResult<bool> {
        let sends = session.store.step(Partition, |store| {
            let armed = store.identity().armed()?;
            if armed && self.synced.holds(store.lifecycle().fences()?.committed) {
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
        if self.answers.unnamed() && Self::trails(session, sent.cast_signed())? {
            self.synced.ask(session)?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn load(&mut self, session: &Session) -> RemoteResult<()> {
        let replica = session.replica()?;
        if matches!(&self.bound, Bound::Loaded(loaded) if *loaded == replica) {
            return Ok(());
        }
        let (answered, begun) = session.store.step(Partition, |store| {
            Ok((store.held().acked()?, store.lifecycle().fences()?.begun))
        })?;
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
            .step(Partition, |store| Ok(store.held().reclaim()?))?;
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
            Ok(Some(store.identity().rotate(key)?))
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
        self.rotate_held(fresh.writer(), unkeyed);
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
        let (id, drained) = session.store.step(Partition, |store| {
            let retired = store.identity().retired()?;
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
            expect(unused_mut, reason = "docs/spec/sync/reclaim.yaml, Sealed")
        )]
        let mut sealing = if retired.is_some() {
            Vec::new()
        } else {
            drained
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
            Lane::Sent { .. } => return self.follow(session),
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
                .step(Partition, |store| Ok(store.lifecycle().fence_write()?))?;
            self.rotated(session, tick)?;
            session.follow(false)?;
            self.load(session)?;
        }
        let next = session
            .store
            .step(Partition, |store| Ok(store.writes().next()?))?;
        let head: Option<Head> = match next {
            None => None,
            Some((seq, Unreleased::Queued(record))) => Some((seq, record, None)),
            Some((seq, Unreleased::Refused { record, failure })) => {
                Some((seq, record, Some(failure)))
            }
            Some((_, Unreleased::Applied { .. } | Unreleased::Cut { .. })) => {
                self.lane = Lane::Stopped(Stop::Cut);
                return Ok(false);
            }
        };
        let seq = head.as_ref().map(|(seq, ..)| *seq);
        let mut author = self.author(session, seq)?;
        // docs/spec/sync/push.yaml, Resent
        if seq.is_some() && self.suspect == seq {
            author.sealing.clear();
        }
        if head.is_none() {
            if author.sealing.is_empty() {
                self.retry = Retry::Clear;
                return Ok(self.rest());
            }
            if self.retry.waiting() {
                return Ok(self.rest());
            }
        }
        session.need()?;
        if !session.open() {
            return Ok(self.rest());
        }
        let fences = session
            .store
            .step(Partition, |store| Ok(store.lifecycle().fences()?.done))?;
        self.answers.fence(fences);
        if !self.sends(session, seq)? {
            if let Some(seq) = seq {
                return Ok(self.wait(seq, On::Fence));
            }
            return Ok(self.rest());
        }
        if let Some(head) = head {
            return self.record(signed, session, reads, tick, (epoch, author), head);
        }
        self.ask(
            signed,
            session,
            epoch,
            author,
            Why::Seal,
            None,
            (None, None),
        )?;
        Ok(false)
    }

    fn wait(&mut self, seq: CommitSeq, on: On) -> bool {
        self.lane = Lane::Waits { seq, on };
        false
    }

    /// docs/spec/sync/remote.yaml, Turn
    fn rest(&mut self) -> bool {
        self.lane = Lane::Idle;
        false
    }

    /// docs/spec/sync/remote.yaml, Batched
    #[expect(clippy::too_many_lines, reason = "docs/spec/sync/remote.yaml, Batched")]
    fn record(
        &mut self,
        signed: Signed<'_>,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (epoch, author): (&storage::Epoch, Author),
        (seq, record, failure): Head,
    ) -> RemoteResult<bool> {
        let writer = session.replica()?.writer();
        let batch = author.replica.writer();
        let (mut envelope, shown, files) = session.store.step(Partition, |store| {
            if store.held().writer()?.is_some_and(|bound| bound != writer) {
                return Err(RemoteError::foreign(
                    "the store's records are another deployment's or replica's".to_owned(),
                ));
            }
            let facts = store.writes().facts(&record)?;
            prepared(*record, facts, &session.config.runtime)
        })?;
        envelope.declined = self.declined == Some(seq);
        let counter = envelope.counter;
        let forwarded = session
            .store
            .step(Partition, |store| Ok(store.writes().barrier()?))?;
        if least(forwarded, self.barred).is_some_and(|barrier| seq.cast_signed() > barrier) {
            return Ok(self.wait(seq, On::Barrier));
        }
        let bound = session.store.step(Partition, |store| {
            bind(&mut Resolved::new(store), &mut envelope)
        })?;
        if !bound {
            return Ok(self.wait(seq, On::Upload));
        }
        if self.shared.is_some_and(|below| counter >= below) {
            let on = On::Placed {
                writer: batch,
                counter,
            };
            return Ok(self.wait(seq, on));
        }
        // docs/spec/mutations/admission.yaml, Asked
        let asks = failure.is_none()
            && (self.asked.is_some_and(|asked| counter < asked) && self.unasked != Some(counter)
                || self.reasked == Some(counter));
        if failure.is_none() && !asks {
            // docs/spec/sync/keys.yaml, Withheld
            let order = session.store.step(Partition, |store| {
                Order::read(store, &session.borne, &envelope, &files)
            })?;
            match order {
                Order::Held => return Ok(self.wait(seq, On::Sender)),
                Order::Refused => {
                    return self.refuse(session, seq, limit_or(Rejection::Rejected, UNFILED));
                }
                Order::Free => {}
            }
            if !shown.is_empty() {
                let waited = session.store.step(Partition, |store| {
                    let mut waited = Unanswered::read(store, shown)?;
                    Ok(waited.stands(store, reads)?.then_some(waited))
                })?;
                if let Some(waited) = waited {
                    return Ok(self.wait(seq, On::Shown(waited)));
                }
            }
            envelope.roots = session.borne.carried(&envelope.inserts);
        }
        #[cfg(feature = "counters")]
        crate::KEYLESS.with_borrow_mut(|keyless| keyless.ran += 1);
        let (entries, unkeyed, oversized) = match self.mint(session, tick, writer, &mut envelope)? {
            Minted::Keyless {
                field,
                row,
                filed,
                unkeyed,
            } => {
                #[cfg(feature = "counters")]
                crate::keyless(true);
                let on = On::Keys {
                    field,
                    row,
                    filed,
                    unkeyed,
                };
                return Ok(self.wait(seq, on));
            }
            Minted::Ready {
                entries,
                unkeyed,
                oversized,
            } => (entries, unkeyed, oversized),
        };
        if failure.is_none() && !asks {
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
        let why = match failure {
            Some(_) => Some(Why::File(seq)),
            None => asks.then_some(Why::Receipt(seq)),
        };
        if let Some(why) = why {
            let subject = (Some(&envelope), failure.as_ref());
            self.ask(signed, session, epoch, author, why, Some(entries), subject)?;
            return Ok(false);
        }
        self.write(
            signed,
            session,
            tick,
            (epoch, author),
            (seq, envelope),
            entries,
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
        entries: Entries,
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
            .step(Partition, |store| Ok(store.held().succeeded()?))?
            .filter(|moved| moved.writer == batch && counter == 0);
        let (held, call) = self.flight(session, batch, entries)?;
        let seat = (!retired)
            .then(|| self.seat.as_deref().zip(self.answers.fenced))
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
            reply: OnceCell::new(),
            committed: OnceCell::new(),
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
            arm(session)?;
        }
        self.send(signed, session, Call::Write(seq), function, args, flown)?;
        session.borne.fly(envelope.roots.iter().map(|(id, _)| *id));
        tick.push_attempted += 1;
        self.names(session, seq)?;
        Ok(false)
    }

    /// docs/spec/mutations/admission.yaml, Asked
    #[expect(
        clippy::too_many_arguments,
        reason = "docs/spec/mutations/admission.yaml, Asked"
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
        entries: Option<Entries>,
        (envelope, failure): (Option<&PushEnvelope>, Option<&Failure>),
    ) -> RemoteResult<()> {
        let partition = session.store.partition()?;
        let root = session.root()?;
        let batch = replica.writer();
        let (held, call) = match entries {
            Some(entries) => self.flight(session, batch, entries)?,
            None => (None, None),
        };
        let seat = (!retired)
            .then(|| self.seat.as_deref().zip(self.answers.fenced))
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
        let refused: Vec<(&PushEnvelope, &Failure)> = envelope.into_iter().zip(failure).collect();
        let args = Ask {
            contract: &session.config.runtime.contract_id,
            epoch,
            standing: standing(seat, &partition, &replica, &root),
            asked: &asked,
            retired: &sealing,
            held: call.as_ref(),
            refused: &refused,
            replayed: retired && matches!(why, Why::File(_)),
            roots: &[],
        }
        .args();
        let flown = Flown {
            sent_at: session.clock.monotonic_ms(),
            seated: seat.is_some(),
            retired,
            counter: envelope.map_or_default(|envelope| envelope.counter),
            held,
            sealing,
            reply: OnceCell::new(),
            committed: OnceCell::new(),
            spelled,
        };
        if !flown.sealing.is_empty() {
            arm(session)?;
        }
        let function = RemoteFunction::parse(protocol::ASK)?;
        let call = Call::Ask(why);
        self.send(signed, session, call, function, args, flown)?;
        match call.seq() {
            Some(seq) => self.names(session, seq),
            None => Ok(()),
        }
    }

    /// docs/spec/sync/push.yaml, Resent
    fn send(
        &mut self,
        _: Signed<'_>,
        session: &mut Session,
        call: Call,
        function: RemoteFunction,
        args: SerializedArgs,
        flown: Flown,
    ) -> RemoteResult<()> {
        let alone = call.seq().is_some_and(|seq| self.suspect == Some(seq));
        let request = if alone {
            session.mutation_alone(Waiter::Push, function, args)?
        } else {
            session.mutation_args(Waiter::Push, function, args)?
        };
        self.lane = Lane::Sent {
            request,
            call,
            flown: Rc::new(flown),
        };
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
            .step(Partition, |store| Ok(store.identity().sealed(&sealing)?))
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
        Ok(true)
    }
}

/// docs/spec/storage/outbox.md, Refused
const UNFILED: &str = "the deployment refused the sender record this write is sealed under";

/// docs/spec/fields/log.yaml, Refused, Unshown
const UNKEYED: &str = "a collaborative field's write was refused before it was keyed";

/// docs/spec/storage/durability.md, Marker; docs/spec/sync/reclaim.yaml, Sealed
fn arm(session: &mut Session) -> RemoteResult<()> {
    let armed = session.store.step(Partition, |store| {
        let identity = store.identity();
        let armed = identity.arm()?;
        identity.fence()?;
        Ok(armed)
    })?;
    if let Some(sends) = armed {
        session.effects.push(super::Effect::Mark { sends });
    }
    Ok(())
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

/// docs/spec/runtime/kernel.yaml, Barred
fn least(forwarded: Option<i64>, deferred: Option<i64>) -> Option<i64> {
    forwarded.into_iter().chain(deferred).min()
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
