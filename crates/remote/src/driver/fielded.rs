//! docs/spec/fields/log.yaml, Prepared

use crate::store::Access::Partition;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use sequence::Writer;
use storage::{Locus, Rejection};

use super::{
    dispatch::{Lane, On, Pushes, Resolved, limit_or, told},
    held::{Paged, Taken, rejected},
    link::Session,
    reads::{Reads, Seat, Seats},
};
use crate::{
    RemoteError, RemoteResult, RemoteTick,
    held::{Answer, Held, Resumed, Settled, Verdict},
    push::{HeldCall, HeldEntry, PushEnvelope, ReplicaId},
    sync::Timestamp,
};

/// docs/spec/fields/log.yaml, Unshown
const UNSHOWN: &str = "no page brings the key this write's field waits for";

/// docs/spec/sync/driver.yaml, Heard
pub(super) enum Unhanded {
    Waits,
    Ask(Seat),
    /// docs/spec/mutations/online.yaml, Roused
    Wake(Vec<(value::QueryKey, Arc<storage::page::Request>)>),
    /// docs/spec/fields/log.yaml, Unshown
    Refused,
}

/// docs/spec/sync/remote.yaml, Batched
#[derive(Default)]
pub(super) struct Entries {
    entries: Vec<(String, i64)>,
    fence: bool,
}

pub(super) enum Minted {
    /// docs/spec/sync/remote.yaml, Keyless
    Keyless {
        field: String,
        /// docs/spec/fields/log.yaml, Unshown
        row: Seat,
        /// docs/spec/sync/driver.yaml, Heard
        filed: String,
        /// docs/spec/fields/log.yaml, Unshown
        unkeyed: bool,
    },
    Ready {
        entries: Entries,
        /// docs/spec/fields/log.yaml, Refused
        unkeyed: bool,
        /// docs/spec/fields/held.yaml, Sized
        oversized: Option<String>,
    },
}

impl Entries {
    /// docs/spec/fields/log.yaml, Unlanded; docs/spec/sync/push.yaml, Lost
    fn keys(
        ids: &mut Resolved<'_, '_>,
        held: &mut Held,
        envelope: &PushEnvelope,
    ) -> RemoteResult<Option<(String, Seat, String, bool)>> {
        let store = ids.store;
        let fields = store.held();
        for entry in &envelope.held {
            let mut unkeyed = false;
            let keyed = fields.minted(&entry.held, |holds| {
                // docs/spec/fields/log.yaml, Unshown
                let waits = holds
                    .fields
                    .get(&entry.held)
                    .and_then(|field| field.record(entry.counter))
                    .is_some_and(|record| record.stage.phase() == storage::held::Phase::Local);
                if !waits {
                    return Ok(true);
                }
                unkeyed = !held
                    .keys(&mut holds.fields, &entry.held, entry.counter)
                    .map_err(storage::StorageError::from)?;
                Ok(!unkeyed
                    && held
                        .named(&mut holds.fields, &entry.held, entry.counter)
                        .map_err(storage::StorageError::from)?)
            })?;
            if !keyed
                && !Self::unborn(ids, &entry.table, &entry.row_id)?
                && !Self::deleted(ids, &entry.table, &entry.row_id)?
                && !Self::sown(store, held, entry)?
            {
                let row = ids
                    .hosted(&entry.table, &entry.row_id)?
                    .unwrap_or_else(|| entry.row_id.clone());
                let row = Seat::new((entry.table.clone(), row));
                return Ok(Some((
                    entry.held.clone(),
                    row,
                    entry.row_id.clone(),
                    unkeyed,
                )));
            }
        }
        Ok(None)
    }

    /// docs/spec/fields/log.yaml, Sown
    fn sown(store: &storage::Step<'_>, held: &mut Held, entry: &HeldEntry) -> RemoteResult<bool> {
        let fields = store.held();
        let ids = store.ids();
        let sown = fields.minted(&entry.held, |holds| {
            Ok(held.sown(&holds.fields, &entry.held)
                && held
                    .named(&mut holds.fields, &entry.held, entry.counter)
                    .map_err(storage::StorageError::from)?)
        })?;
        if !sown {
            return Ok(false);
        }
        Ok(match ids.within(&entry.table, &entry.row_id)? {
            Some(doc) => fields.disclosers(doc)?.is_empty(),
            None => true,
        })
    }

    fn unborn(ids: &mut Resolved<'_, '_>, table: &str, row_id: &str) -> RemoteResult<bool> {
        Ok(match ids.named(row_id)? {
            Some(Locus::Minted {
                id, hosted: None, ..
            }) => ids
                .store
                .ids()
                .within(table, &id)?
                .map_or(Ok(None), |doc| ids.store.documents().row(doc))?
                .is_none(),
            _ => false,
        })
    }

    /// docs/spec/fields/log.yaml, Collected
    fn deleted(ids: &mut Resolved<'_, '_>, table: &str, row_id: &str) -> RemoteResult<bool> {
        Ok(match ids.named(row_id)? {
            Some(Locus::Minted { id, .. }) => ids.store.writes().gone(table, &id)?,
            _ => false,
        })
    }

    /// docs/spec/fields/log.yaml, Unlanded
    fn behind(store: &storage::Step<'_>, held: &mut Held) -> RemoteResult<()> {
        let Some(last) = store
            .writes()
            .last()?
            .map(|seq| (seq.cast_signed(), String::new()))
        else {
            return Ok(());
        };
        if held.behind().is_some_and(|walked| *walked >= last) {
            return Ok(());
        }
        for name in store.held().owned()? {
            held.hold(&name);
        }
        held.walked(last);
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Refused
    fn unkeyed(store: &storage::Step<'_>, envelope: &mut PushEnvelope) -> RemoteResult<bool> {
        let fields = store.held();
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

    /// docs/spec/sync/remote.yaml, Batched; docs/spec/fields/held.yaml, Sized
    fn take(
        &mut self,
        ids: &mut Resolved<'_, '_>,
        held: &mut Held,
        envelope: &mut PushEnvelope,
    ) -> RemoteResult<Option<String>> {
        let fields = ids.store.held();
        let mut oversized = None;
        let mut cursors = BTreeMap::<String, i64>::new();
        for entry in &mut envelope.held {
            if let Some(hosted) = ids.hosted(&entry.table, &entry.row_id)? {
                entry.row_id = hosted;
            }
            let mut at = cursors.get(&entry.held).copied();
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
                cursors.insert(entry.held.clone(), at);
            }
            let mut rows = Vec::with_capacity(ops.len());
            let own = writer.tie();
            for edited in ops {
                let row = sequence::chunk::op::Row { ops: edited.ops }
                    .encode(sequence::chunk::op::Row::OWN, Some(own))
                    .map_err(|error| storage::StorageError::Invariant(error.to_string()))?;
                if let Err(storage::StorageError::Inadmissible(_, reason)) =
                    storage::held::sized(&row)
                {
                    oversized = Some(reason);
                }
                rows.push((edited.address, row));
            }
            entry.minted = Some((rows, pair));
            entry.emptied = emptied;
            self.entries.push((entry.held.clone(), entry.counter));
        }
        Ok(oversized)
    }
}

impl Pushes {
    /// docs/spec/fields/sequencer.yaml, Lag; docs/spec/sync/status.yaml, Idle
    pub(crate) fn lagging(&mut self, session: &Session, seats: &Seats) -> RemoteResult<usize> {
        let lagging = self.lags(session, seats);
        // docs/spec/storage/end.md, Failed
        if lagging.is_err()
            && let Some(held) = self.held.as_mut()
        {
            held.unlag();
        }
        lagging
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    fn lags(&mut self, session: &Session, seats: &Seats) -> RemoteResult<usize> {
        let Some(held) = self.held.as_mut() else {
            return Ok(0);
        };
        let mut moved = Vec::new();
        if held.lagging() > 0 || !self.gone.is_empty() {
            let (stood, fell) = session
                .store
                .step(Partition, |store| Ok(store.held().fallen()?))?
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
            let followed = self.watch.followed(&name);
            if held.trails(&name) && followed
                || held.lags(&name) && (followed || self.watch.listed(&name, seats))
            {
                lags.push(name);
            } else {
                held.lag(&name, false);
                self.gone.remove(&name);
            }
        }
        if !lags.is_empty() {
            let standing = session
                .store
                .step(Partition, |store| Ok(store.held().standing(&lags)?))?;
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
        (self.held.as_ref()).is_some_and(|held| held.trailing(&|name| self.watch.followed(name)))
    }

    #[cfg(feature = "counters")]
    pub(crate) fn reads(&self) -> usize {
        self.watch.count()
    }

    /// docs/spec/fields/log.yaml, Unlanded; docs/spec/sync/push.yaml, Lost
    // docs/spec/sync/peers.yaml, Placed, Ranked; docs/spec/sync/reclaim.yaml, Rotate
    fn resumed<'h>(
        (slot, gone): (&'h mut Option<Held>, &mut BTreeSet<String>),
        session: &Session,
        writer: Writer,
        tick: &mut RemoteTick,
    ) -> RemoteResult<&'h mut Held> {
        if slot.as_ref().is_none_or(|held| held.writer != writer) {
            let retaken = session
                .store
                .step(Partition, |store| Ok(store.identity().retake()?))?;
            told(tick, (Vec::new(), retaken.written));
            *slot = None;
            gone.clear();
        }
        match slot {
            Some(held) => Ok(held),
            None => Ok(slot.insert(Self::stored(session, writer)?)),
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded; docs/spec/sync/push.yaml, Lost
    // docs/spec/sync/peers.yaml, Placed, Ranked
    fn stored(session: &Session, writer: Writer) -> RemoteResult<Held> {
        let ts = u64::try_from(session.base.version().ts.nanos()).unwrap_or(0);
        session.store.step(Partition, |store| {
            let ((minted, unsent, placed, left), _) = store.held().held(&[], |holds| {
                let (mut minted, mut unsent) = (Vec::new(), Vec::new());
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
                Ok((minted, unsent, placed, left))
            })?;
            let lost: BTreeSet<String> = minted
                .iter()
                .filter(|record| !record.answered)
                .map(|record| record.name.clone())
                .collect();
            if !lost.is_empty() {
                let names: Vec<String> = lost.into_iter().collect();
                store.held().held(&names, |holds| {
                    for record in minted.iter().filter(|record| !record.answered) {
                        if let Some(field) = holds.fields.get_mut(&record.name) {
                            field.keep(record.counter);
                        }
                    }
                    Ok(())
                })?;
            }
            let mut held = Held::resume(writer, &minted, placed, (left, ts));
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
        paged: &mut Paged,
        tick: &mut RemoteTick,
        seats: &mut Seats,
    ) -> RemoteResult<()> {
        let Some(replica) = ReplicaId::decode(session.store.replica()?) else {
            return Ok(());
        };
        let writer = replica.writer();
        let held = Self::resumed((&mut self.held, &mut self.gone), session, writer, tick)?;
        seats.write(held.writer);
        for name in self.followed.drain(..) {
            held.hold(&name);
        }
        if !self.placed.is_empty() {
            held.placed(std::mem::take(&mut self.placed));
        }
        if !self.left.is_empty() {
            let ts = u64::try_from(session.base.version().ts.nanos()).unwrap_or(0);
            held.left(std::mem::take(&mut self.left), ts);
        }
        let transitions = self.watch.transitions;
        let turned = self.watch.turn(session, held, paged, tick, seats);
        if self.watch.transitions != transitions
            && let Lane::Waits {
                seq,
                on: On::Keys { .. },
            } = self.lane
        {
            self.lane = Lane::Waits { seq, on: On::Keyed };
        }
        #[cfg(feature = "counters")]
        if self.watch.transitions != transitions {
            crate::keyless(false);
        }
        turned
    }

    /// docs/spec/sync/driver.yaml, Heard; docs/spec/fields/log.yaml, Unshown
    pub(super) fn unhanded(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        reads: &Reads,
    ) -> RemoteResult<Unhanded> {
        let Lane::Waits {
            seq,
            on:
                On::Keys {
                    ref field,
                    ref row,
                    ref filed,
                    unkeyed: true,
                },
        } = self.lane
        else {
            return Ok(Unhanded::Waits);
        };
        let (field, row, filed) = (field.clone(), Seat::clone(row), filed.clone());
        // docs/spec/fields/log.yaml, Unshown
        let seats = &reads.seats;
        if seats.holds(&row) {
            if !seats.stands(&row) {
                return Ok(Unhanded::Waits);
            }
            let asked = Some((seq, Seat::clone(&row)));
            if self.asked_again != asked {
                self.asked_again = asked;
                return Ok(Unhanded::Ask(row));
            }
        } else {
            // docs/spec/sync/driver.yaml, Heard
            let dormant = session.store.step(Partition, |store| {
                let docs: Vec<_> = store.ids().within(&row.0, &filed)?.into_iter().collect();
                Ok(store
                    .pages()
                    .dormant(&docs, &|query| reads.watches(query))?)
            })?;
            if !dormant.pages.is_empty() {
                let pages = dormant.pages.into_iter();
                return Ok(Unhanded::Wake(
                    pages.map(|(query, page)| (query, Arc::new(page))).collect(),
                ));
            }
            if !reads.answered() {
                return Ok(Unhanded::Waits);
            }
        }
        let mut names = self.watch.fields_of(&row);
        if !names.contains(&field) {
            names.push(field);
        }
        let writer = session.replica()?.writer();
        let held = Self::resumed((&mut self.held, &mut self.gone), session, writer, tick)?;
        let taken = session.store.step(Partition, |store| {
            Ok(store.held().settled(&names, |holds| {
                let settled = held
                    .unshown(&mut holds.fields, &names)
                    .map_err(storage::StorageError::from)?;
                let rejected = rejected(&settled, None);
                Ok((settled, rejected))
            })?)
        })?;
        // docs/spec/fields/log.yaml, Unshown
        let stands = taken.0.is_empty() || self.unshown == Some(seq);
        self.unshown = Some(seq);
        told(tick, taken);
        self.lane = Lane::Idle;
        if stands {
            self.refuse(session, seq, limit_or(Rejection::Rejected, UNSHOWN))?;
        }
        Ok(Unhanded::Refused)
    }

    /// docs/spec/fields/log.yaml, Unlanded; docs/spec/fields/held.yaml, Sized
    pub(super) fn mint(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        writer: Writer,
        envelope: &mut PushEnvelope,
    ) -> RemoteResult<Minted> {
        let held = Self::resumed((&mut self.held, &mut self.gone), session, writer, tick)?;
        session.store.step(Partition, |store| {
            let mut ids = Resolved::new(store);
            if let Some((field, row, filed, unkeyed)) = Entries::keys(&mut ids, held, envelope)? {
                Entries::behind(store, held)?;
                return Ok(Minted::Keyless {
                    field,
                    row,
                    filed,
                    unkeyed,
                });
            }
            let unkeyed = Entries::unkeyed(store, envelope)?;
            let mut entries = Entries::default();
            let oversized = entries.take(&mut ids, held, envelope)?;
            #[cfg(feature = "counters")]
            for mut forged in crate::pried((&envelope.args, envelope.counter))? {
                if let Some(hosted) = ids.hosted(&forged.table, &forged.row_id)? {
                    forged.row_id = hosted;
                }
                envelope.held.push(forged);
            }
            Ok(Minted::Ready {
                entries,
                unkeyed,
                oversized,
            })
        })
    }

    /// docs/spec/sync/link.yaml, Called; docs/spec/storage/durability.md, Marker
    pub(super) fn flight(
        &mut self,
        session: &Session,
        batch: Writer,
        Entries { entries, fence }: Entries,
    ) -> RemoteResult<(Option<usize>, Option<HeldCall>)> {
        let after = self.committed_at;
        let Some(held) = self.held.as_mut().filter(|_| !entries.is_empty()) else {
            return Ok((None, None));
        };
        // docs/spec/storage/end.md, Failed
        let plan = session.store.step(Partition, |store| {
            let (plan, _) = store.held().held(&[], |holds| {
                held.prepare(&mut holds.fields, &entries, fence)
                    .map_err(storage::StorageError::from)
            })?;
            Ok(plan)
        })?;
        if plan.call.writer != batch {
            return Err(foreign_writer());
        }
        let sent = held.sent(plan);
        // docs/spec/sync/peers.yaml, Indexed
        let mut call = HeldCall::new(value::Hex::encode(&sent.writer.0), sent.whole, Vec::new());
        call.after = after.map(Timestamp::nanos);
        Ok((Some(entries.len()), Some(call)))
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn restate(&self, paged: &Paged, seats: &mut Seats) -> RemoteResult<()> {
        match &self.held {
            Some(held) => self.watch.restate(held, paged, seats),
            None => Ok(()),
        }
    }

    /// docs/spec/sync/peers.yaml, Status
    pub(crate) fn place(&mut self, held: Vec<storage::PlacedHeld>) {
        for placed in &held {
            self.watch.rejoin(&placed.field);
        }
        self.placed.extend(held);
    }

    /// docs/spec/sync/peers.yaml, Dropped
    pub(crate) fn leave(&mut self, left: Vec<storage::LeftHeld>) {
        for gone in &left {
            self.watch.rejoin(&gone.field);
        }
        self.left.extend(left);
    }

    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    pub(super) fn held_answer(
        &mut self,
        session: &Session,
        carried: bool,
        answer: Answer,
    ) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut().filter(|held| carried && held.busy()) else {
            return Ok(Taken::default());
        };
        let heard = session
            .store
            .step(Partition, |store| Ok(store.held().heard()?))?;
        let names = held.calling(&answer, heard);
        let ((settled, delta), written) = session.store.step(Partition, |store| {
            Ok(store.held().settled(&names, |holds| {
                let answered = held
                    .answer(&mut holds.fields, answer, heard)
                    .map_err(storage::StorageError::from)?;
                let rejected = rejected(&answered.0, None);
                Ok((answered, rejected))
            })?)
        })?;
        held.apply(delta);
        Ok((settled, written))
    }

    /// docs/spec/sync/pages.yaml, Applied
    pub(super) fn held_retract(&mut self, session: &Session, through: u64) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut() else {
            return Ok(Taken::default());
        };
        if !held.retracts(through) {
            return Ok(Taken::default());
        }
        let names = held.retracted(through);
        let (retracted, written) = session.store.step(Partition, |store| {
            Ok(store.held().held(&names, |holds| {
                held.retract(&mut holds.fields, through)
                    .map_err(storage::StorageError::from)
            })?)
        })?;
        held.unpend(retracted);
        Ok((Vec::new(), written))
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    pub(super) fn held_heard(&mut self, session: &Session) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut() else {
            return Ok(Taken::default());
        };
        let deferring = held.deferring();
        if deferring.is_empty() {
            return Ok(Taken::default());
        }
        let heard = session
            .store
            .step(Partition, |store| Ok(store.held().heard()?))?;
        let ((settled, delta), written) = session.store.step(Partition, |store| {
            Ok(store.held().settled(&deferring, |holds| {
                let heard = held
                    .hear(&mut holds.fields, heard)
                    .map_err(storage::StorageError::from)?;
                let rejected = rejected(&heard.0, None);
                Ok((heard, rejected))
            })?)
        })?;
        held.apply(delta);
        Ok((settled, written))
    }

    /// docs/spec/sync/reclaim.yaml, Taken
    pub(super) fn rotated(&mut self, session: &Session, tick: &mut RemoteTick) -> RemoteResult<()> {
        let writer = session.replica()?.writer();
        Self::resumed((&mut self.held, &mut self.gone), session, writer, tick)?;
        told(tick, self.held_heard(session)?);
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(super) fn rotate_held(&mut self, writer: Writer, unkeyed: Vec<(String, i64)>) {
        if let Some(held) = self.held.as_mut() {
            held.rotate(writer);
            held.respelled(unkeyed);
        }
    }

    pub(super) fn verdicts(
        &self,
        carried: Option<usize>,
        ts: u64,
        verdict: Verdict,
        data: Option<Arc<value::Value>>,
    ) -> Option<Verdicts<'_>> {
        self.held
            .as_ref()
            .zip(carried)
            .map(|(held, records)| Verdicts {
                held,
                ts,
                pending: vec![verdict; records],
                settled: Vec::new(),
                decided: crate::held::Decided::default(),
                data,
            })
    }

    /// docs/spec/fields/merge.yaml, Assigned
    pub(super) fn decided(&mut self, decided: crate::held::Decided, unkeyed: Vec<(String, i64)>) {
        if let Some(held) = self.held.as_mut() {
            held.decide(decided);
            held.respelled(unkeyed);
        }
    }

    /// docs/spec/sync/link.yaml, Called
    pub(super) fn ran(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        carried: bool,
        ts: u64,
        verdicts: Vec<Verdict>,
        landed: &[(String, value::Shared)],
    ) -> RemoteResult<()> {
        let chunks = match self.held.as_ref() {
            Some(held) => self.watch.landed(held, landed)?,
            None => Vec::new(),
        };
        let answer = Answer::Ran {
            ts,
            verdicts,
            chunks,
        };
        told(tick, self.held_answer(session, carried, answer)?);
        Ok(())
    }
}

/// docs/spec/fields/log.yaml, Prepared; docs/spec/storage/durability.md, Cached
pub(super) struct Verdicts<'h> {
    held: &'h Held,
    ts: u64,
    pending: Vec<Verdict>,
    settled: Vec<Settled>,
    decided: crate::held::Decided,
    /// docs/spec/errors/redaction.yaml, Settlement
    data: Option<Arc<value::Value>>,
}

impl Verdicts<'_> {
    pub(super) fn taken(self) -> (Vec<Settled>, crate::held::Decided) {
        (self.settled, self.decided)
    }
}

impl storage::RemoteVerdicts for Verdicts<'_> {
    fn names(&mut self) -> Vec<String> {
        self.held.answering(self.pending.len())
    }

    fn answer(
        &mut self,
        holds: &mut storage::Holds,
        gone: &[(String, String)],
    ) -> Result<(BTreeSet<String>, Vec<storage::Rejected>), storage::StorageError> {
        let mut verdicts = std::mem::take(&mut self.pending);
        // docs/spec/mutations/revisions.yaml, Unwritten
        if !gone.is_empty() {
            self.held.refusing(&mut verdicts, &|name| {
                holds.places.get(name).is_some_and(|place| {
                    let at = (place.table.as_str(), place.row.as_str());
                    gone.binary_search_by(|(table, row)| (table.as_str(), row.as_str()).cmp(&at))
                        .is_ok()
                })
            });
        }
        let verdicted = self.held.verdicts(&mut holds.fields, self.ts, verdicts)?;
        let rejected = rejected(&verdicted.settled, self.data.as_ref());
        self.settled = verdicted.settled;
        self.decided = verdicted.decided;
        Ok((verdicted.shown, rejected))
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
