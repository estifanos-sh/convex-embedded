//! docs/spec/sync/peers.yaml, Placed, Enrolled

use crate::error::StorageError;
use crate::held::record::{Dot, Mutation, Place};
use crate::held::session;
use crate::held::view::{inc_of, lost};
use sequence::chunk::fold::{Content, Doc as Read};
use sequence::chunk::key::Tie;
use sequence::chunk::keyed;
use sequence::chunk::op::Op;
use sequence::chunk::text::Span;
use sequence::{Kind, Writer};
use std::rc::Rc;

use super::{Containers, Draft, Landed, Layer, Rank};
use std::ops::Bound;

impl Containers {
    /// docs/spec/sync/peers.yaml, Left; docs/spec/fields/base.yaml, Device
    pub fn forget(&mut self, dot: Dot) -> bool {
        self.depart(dot, false)
    }

    /// docs/spec/sync/peers.yaml, Left
    pub fn refuse(&mut self, counter: i64) {
        self.depart(Dot::own(counter), true);
    }

    /// docs/spec/fields/conflicts.yaml, Fix
    fn depart(&mut self, dot: Dot, refused: bool) -> bool {
        let Some((mut record, rank, resolved)) = (match dot.place {
            Place::Own => self.records.remove(dot.counter),
            Place::Member(_) => self.unseat(&dot).map(|record| {
                let rank = record.frame_rank();
                (record, rank, super::own::Resolved::default())
            }),
        }) else {
            return false;
        };
        // docs/spec/fields/kinds.yaml, Composed
        let held: Vec<Option<Vec<String>>> = record
            .edits
            .iter()
            .map(|edited| match self.addressed(&record, edited) {
                Ok(std::borrow::Cow::Owned(address)) => Some(address),
                _ => None,
            })
            .collect();
        for (edited, held) in record.edits.iter_mut().zip(held) {
            if let Some(address) = held {
                edited.address = address;
            }
        }
        self.placed_at.remove(&(record.sequence, dot));
        self.unsaved_records.push(dot);
        // docs/spec/sync/peers.yaml, Placed
        if let Some(writer) = record.writer.filter(|_| record.room().is_some())
            && !self.holds_room(writer)
            && self.fed.remove(&writer).is_some()
        {
            self.unsaved_owners = true;
        }
        self.unkeep();
        self.leave_items(&record);
        self.unnote(dot);
        self.ranks.remove(&(rank, record.dot()));
        self.relent(resolved, true);
        self.refold.mark(record.sequence <= self.unfolded);
        let named = self.departed(&record).unwrap_or_else(|_| {
            self.refold.mark(true);
            true
        });
        if refused && !named {
            self.dirty.extend(self.unnoted.drain(..));
        }
        let record = Rc::new(record);
        if !named {
            self.landed.push(Rc::clone(&record));
        }
        if self
            .retained
            .last_key_value()
            .is_none_or(|(sequence, _)| *sequence != self.sequence)
        {
            self.sequence += 1;
            self.retained.insert(self.sequence, Landed::default());
        }
        if record.writer.is_some_and(|writer| writer.tie() != self.tie) {
            self.carried = self.sequence;
        }
        if let Some((sequence, landing)) = self.retained.iter_mut().next_back() {
            landing.folded.push(record);
            self.unsaved_landings.insert(*sequence);
        }
        self.collect();
        true
    }

    /// docs/spec/fields/log.yaml, Reseeded
    pub(super) fn unrouted(&mut self) -> Result<(), StorageError> {
        let mut gone = Vec::new();
        for (dot, record) in &self.foreign {
            if record.room().is_none() {
                continue;
            }
            'edits: for edited in &record.edits {
                let Some(at) = self.slot_in(record, edited) else {
                    continue;
                };
                let head = &self.at(at)?.head;
                for span in edited.ops.iter().flat_map(keys) {
                    let inc = inc_of(&span.run)?;
                    if inc <= self.floor || (!head.router.holds(inc) && !head.maps.holds(inc)) {
                        gone.push(*dot);
                        break 'edits;
                    }
                }
            }
        }
        for dot in gone {
            self.forget(dot);
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Folded
    pub fn room_ranked(
        &mut self,
        counters: &[i64],
        room: super::Roomed,
    ) -> Result<(), StorageError> {
        let bursts = self.bursts(counters)?;
        let (framed, resolved) = self.records.frame(counters, room);
        self.relent(resolved, true);
        if bursts && self.quiet() && !self.refold.stale() {
            let burst = framed
                .into_iter()
                .map(|(counter, was, _)| (self.restamped(counter, was), Dot::own(counter)))
                .collect();
            return self.burst(burst);
        }
        for (counter, was, before) in framed {
            self.restamped(counter, was);
            let framing = before.map(|(principal, rank)| super::Framed::room(principal, rank));
            self.reranked(Dot::own(counter), framing, was)?;
        }
        if self.folds.items.tighten.is_empty() {
            return Ok(());
        }
        self.fresh()
    }

    /// docs/spec/sync/peers.yaml, Folded
    fn restamped(&mut self, counter: i64, was: Rank) -> Rank {
        let dot = Dot::own(counter);
        let rank = self.records.rank_at(counter).unwrap_or(was);
        if self.ranks.remove(&(was, dot)) {
            self.ranks.insert((rank, dot));
        }
        self.refile(dot, rank);
        self.unsaved_records.push(dot);
        rank
    }

    /// docs/spec/fields/merge.yaml, Last; docs/spec/fields/held.yaml, Reranked
    pub(super) fn relent(&mut self, resolved: super::own::Resolved, live: bool) {
        self.folds.lending += resolved.compared;
        for (dot, was, to) in resolved.moved {
            let (low, high) = if to < was { (to, was) } else { (was, to) };
            let passed = live
                && low != high
                && self
                    .ranks
                    .range((Bound::Excluded((low, dot)), Bound::Excluded((high, dot))))
                    .next()
                    .is_some();
            if self.ranks.remove(&(was, dot)) {
                self.ranks.insert((to, dot));
            }
            self.folds.lent += 1;
            if live {
                self.refile(dot, to);
            }
            if passed {
                self.folds.items.tighten.insert(dot);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Folded
    fn fold_ranked(&mut self, ranked: &[(Rank, Dot)]) -> Result<u64, StorageError> {
        let mut view = std::mem::take(&mut self.view);
        let mut traced = self.traces.take().unwrap_or_default();
        traced.empty();
        let order: Vec<&Draft> = ranked
            .iter()
            .filter_map(|(_, dot)| self.pending(*dot))
            .collect();
        let count = order.len() as u64;
        let folded = self.fold_into(&Layer::new(), &Layer::new(), &mut view, &order, &mut traced);
        drop(order);
        self.view = view;
        self.refold.mark(folded.is_err());
        folded?;
        self.folds.records += count;
        self.note(&traced);
        self.recycle(traced);
        Ok(count)
    }

    /// docs/spec/fields/held.yaml, Reranked
    fn bursts(&self, counters: &[i64]) -> Result<bool, StorageError> {
        if counters.len() < 2 {
            return Ok(false);
        }
        for counter in counters {
            let Some(record) = self.records.get(counter) else {
                return Ok(false);
            };
            if record.room().is_some() || !self.resets(record)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// docs/spec/fields/held.yaml, Reranked
    fn burst(&mut self, mut burst: Vec<(Rank, Dot)>) -> Result<(), StorageError> {
        burst.sort_unstable();
        let topped = burst.first().is_some_and(|low| {
            self.ranks
                .range((Bound::Excluded(*low), Bound::Unbounded))
                .all(|above| burst.binary_search(above).is_ok())
        }) && self.admitted(&burst)?;
        if !topped {
            self.folds
                .items
                .tighten
                .extend(burst.iter().map(|(_, dot)| *dot));
            return self.fresh();
        }
        for &(_, dot) in &burst {
            self.unnote(dot);
        }
        let count = self.fold_ranked(&burst)?;
        self.folds.reframed += count;
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn framed(&mut self, counter: i64) -> Result<Option<Vec<u8>>, StorageError> {
        if !self.records.contains_key(&counter) {
            return Ok(None);
        }
        self.unsaved_owners |= self.owners.frame();
        let Some(record) = self.records.get(&counter) else {
            return Ok(None);
        };
        let writers: Vec<(u32, Tie)> = std::iter::once((self.own_index(), self.tie))
            .chain(
                self.owners
                    .retired()
                    .map(|retired| (retired.holds(), retired.writer.tie())),
            )
            .collect();
        let spelling = session::Dialect::Framed {
            own: self.held_of(counter),
            members: &self.members,
            writers: &writers,
        };
        session::written(&record.edits, &spelling, Some(self.author_of(counter).1)).map(Some)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    #[must_use]
    pub fn dictionary_of(&self, counter: i64) -> Option<u32> {
        self.owners
            .of(counter)
            .map_or(self.own, |retired| retired.index)
    }

    /// docs/spec/sync/peers.yaml, Enrolled, Placed
    pub fn place_room(
        &mut self,
        writer: Writer,
        counter: i64,
        room: super::Roomed,
        (rows, index): (&[u8], Option<u32>),
    ) -> Result<Option<Dot>, StorageError> {
        if self.fed.get(&writer).is_some_and(|fed| counter <= *fed) {
            return Ok(None);
        }
        let member = (session::ROOMED, writer.tie());
        let slot = self.slot_of(member)?;
        let dot = Dot::member(slot, counter);
        if self.foreign.contains_key(&dot) {
            return Ok(None);
        }
        if let Some(index) = index
            && writer.tie() != self.tie
            && !self.indexes.contains_key(&slot)
        {
            self.slotted(slot, index);
        }
        let mut edits = self.rows.framed(rows, writer.tie()).map_err(|refusal| {
            StorageError::undecoded("a room frame's held rows", refusal.to_string())
        })?;
        let named = self.member_index(member)?;
        let mut unframing = std::mem::take(&mut self.rows);
        let unframed =
            unframing.unframe(&mut edits, named, &mut |member| self.member_index(member));
        self.rows = unframing;
        unframed?;
        self.fresh()?;
        self.sequence += 1;
        if writer.tie() != self.tie {
            self.carried = self.sequence;
        }
        let mut record = Draft::new(counter, Mutation::default(), u32::MAX, self.sequence, edits);
        record.author = Some(session::ROOMED);
        record.slot = slot;
        record.writer = Some(writer);
        Ok(self.enter(dot, record.with_room(room))?.then_some(dot))
    }

    /// docs/spec/sync/peers.yaml, Placed
    pub fn fed(&mut self, writer: Writer, counter: i64) -> bool {
        if self.fed.get(&writer).is_some_and(|fed| counter <= *fed) {
            return false;
        }
        let caught: Vec<Dot> = self
            .foreign
            .iter()
            .filter(|(dot, record)| record.writer == Some(writer) && dot.counter <= counter)
            .map(|(dot, _)| *dot)
            .collect();
        for dot in caught {
            self.forget(dot);
        }
        if self.holds_room(writer) {
            self.fed.insert(writer, counter);
            self.unsaved_owners = true;
        }
        true
    }

    /// docs/spec/sync/peers.yaml, Placed
    fn holds_room(&self, writer: Writer) -> bool {
        #[cfg(feature = "counters")]
        crate::held::LOOKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.rooms.contains_key(&writer)
    }

    /// docs/spec/sync/peers.yaml, Placed
    pub(super) fn seat(&mut self, dot: Dot, record: Draft) -> Option<Draft> {
        if let Some(writer) = record.writer.filter(|_| record.room().is_some()) {
            let held = self.rooms.entry(writer).or_default();
            *held = held.saturating_add(1);
        }
        let was = self.foreign.insert(dot, record)?;
        self.unseated(&was);
        Some(was)
    }

    fn unseat(&mut self, dot: &Dot) -> Option<Draft> {
        let record = self.foreign.remove(dot)?;
        self.unseated(&record);
        Some(record)
    }

    fn unseated(&mut self, record: &Draft) {
        if let Some(writer) = record.writer.filter(|_| record.room().is_some())
            && let Some(held) = self.rooms.get_mut(&writer)
        {
            *held = held.saturating_sub(1);
            if *held == 0 {
                self.rooms.remove(&writer);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Enrolled
    pub(crate) fn roomed(&self, writer: Writer, counter: i64) -> Option<Dot> {
        let slot = self.members.find((session::ROOMED, writer.tie()))?;
        let dot = Dot::member(slot, counter);
        self.foreign.contains_key(&dot).then_some(dot)
    }

    /// docs/spec/sync/peers.yaml, Dropped
    pub(crate) fn landed_room(&mut self, dot: Dot) {
        if let Some(record) = self.foreign.get_mut(&dot)
            && !record.stage.answered()
        {
            record.stage.settle(crate::held::record::Answer::Answered);
            self.unsaved_records.push(dot);
        }
    }

    /// docs/spec/sync/peers.yaml, Placed; docs/spec/fields/conflicts.yaml, Framed
    pub(super) fn enter(&mut self, dot: Dot, record: Draft) -> Result<bool, StorageError> {
        self.hold_edits(&record)?;
        let mut view = std::mem::take(&mut self.view);
        let mut traced = self.traces.take().unwrap_or_default();
        #[cfg(feature = "counters")]
        let folding = crate::Phase::enter("enter: fold");
        let folded = self.fold_into(
            &Layer::new(),
            &Layer::new(),
            &mut view,
            &[&record],
            &mut traced,
        );
        #[cfg(feature = "counters")]
        drop(folding);
        self.view = view;
        self.refold.mark(folded.is_err());
        folded?;
        #[cfg(feature = "counters")]
        let ranking = crate::Phase::enter("enter: ranks");
        self.ranks.insert((self.rank(&record), dot));
        #[cfg(feature = "counters")]
        drop(ranking);
        #[cfg(feature = "counters")]
        let keeping = crate::Phase::enter("enter: unkeep");
        self.unkeep();
        #[cfg(feature = "counters")]
        drop(keeping);
        #[cfg(feature = "counters")]
        let foreign = crate::Phase::enter("enter: foreign");
        let sequence = record.sequence;
        if let Some(was) = self.seat(dot, record) {
            self.placed_at.remove(&(was.sequence, dot));
        }
        self.placed_at.insert((sequence, dot));
        #[cfg(feature = "counters")]
        drop(foreign);
        #[cfg(feature = "counters")]
        let _unsaved = crate::Phase::enter("enter: unsaved");
        self.unsaved_records.push(dot);
        #[cfg(feature = "counters")]
        let noting = crate::Phase::enter("enter: note");
        self.note(&traced);
        self.recycle(traced);
        #[cfg(feature = "counters")]
        drop(noting);
        self.folds.records += 1;
        #[cfg(feature = "counters")]
        let _crossing = crate::Phase::enter("enter: crossed");
        if self.crossed(dot)
            || self.unfloored(dot)?
            || (self.overtaken(dot) && !self.repainted(dot)?)
        {
            self.folds.items.tighten.insert(dot);
            self.fresh()?;
        }
        Ok(true)
    }

    /// docs/spec/fields/conflicts.yaml, Framed
    fn unfloored(&mut self, dot: Dot) -> Result<bool, StorageError> {
        let mut traced = self.traces.take().unwrap_or_default();
        let unfloored = self.floorless(dot, &mut traced.spelling);
        self.traces = Some(traced);
        unfloored
    }

    /// docs/spec/fields/conflicts.yaml, Framed
    fn floorless(&self, dot: Dot, spelling: &mut Vec<u8>) -> Result<bool, StorageError> {
        let Some(record) = self.pending(dot) else {
            return Ok(false);
        };
        for edited in &record.edits {
            if self.keyed_at(&edited.address)?.is_none()
                || !edited
                    .ops
                    .iter()
                    .all(|op| matches!(op, Op::Keyed { item: None, .. }))
            {
                return Ok(false);
            }
        }
        let rank = self.rank(record);
        for edited in &record.edits {
            let Some((at, kind)) = self.keyed_at(&edited.address)? else {
                return Ok(false);
            };
            if self
                .fine
                .strippers_above(at, rank)
                .filter(|other| *other != dot)
                .filter_map(|other| self.pending(other))
                .any(|other| other.framing().is_none())
            {
                return Ok(true);
            }
            for op in &edited.ops {
                let Op::Keyed { path, edit, .. } = op else {
                    return Ok(false);
                };
                if let Some((prefix, true)) =
                    keyed::resets(kind, path, edit).map_err(crate::fields::engine)?
                {
                    if self.stripped(at, kind, &prefix, (rank, dot), spelling)? {
                        return Ok(true);
                    }
                    continue;
                }
                let summed =
                    match keyed::reaches(kind, path, edit).map_err(crate::fields::engine)? {
                        Some((name, Some(_))) if self.fine.sums(at, &name) => Some(name),
                        _ => None,
                    };
                let crossing = &mut |name: &[u8]| {
                    summed.as_deref() != Some(name)
                        && self
                            .fine
                            .touchers(at, name)
                            .filter(|other| *other != dot)
                            .filter_map(|other| self.pending(other))
                            .any(|other| self.rank(other) > rank && other.framing().is_none())
                };
                if keyed::touches(kind, path, edit, spelling, crossing)
                    .map_err(crate::fields::engine)?
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// docs/spec/fields/conflicts.yaml, Framed: a pending record ranked above a strip that wrote
    /// under its prefix unframed, or summed there, left no floor the strip meets.
    fn stripped(
        &self,
        at: usize,
        kind: &Kind,
        prefix: &[u8],
        (rank, dot): (Rank, Dot),
        spelling: &mut Vec<u8>,
    ) -> Result<bool, StorageError> {
        let under = &mut |name: &[u8]| name.starts_with(prefix);
        for other in self
            .fine
            .touchers_above(at, rank)
            .filter(|other| *other != dot)
        {
            let Some(record) = self.pending(other) else {
                continue;
            };
            let unframed = record.framing().is_none();
            for edited in &record.edits {
                if self.slot(&edited.address) != Some(at) {
                    continue;
                }
                for op in &edited.ops {
                    let Op::Keyed {
                        item: None,
                        path,
                        edit,
                    } = op
                    else {
                        continue;
                    };
                    let sums = matches!(
                        keyed::reaches(kind, path, edit).map_err(crate::fields::engine)?,
                        Some((_, Some(_)))
                    );
                    if (unframed || sums)
                        && keyed::touches(kind, path, edit, spelling, under)
                            .map_err(crate::fields::engine)?
                    {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    fn keyed_at(&self, address: &[String]) -> Result<Option<(usize, &Kind)>, StorageError> {
        let Some(at) = self.slot(address) else {
            return Ok(None);
        };
        if self.containers.get(&at).map(|held| &held.content) != Some(&Content::Keyed) {
            return Ok(None);
        }
        Ok(Some((
            at,
            self.containers
                .get(&at)
                .map(|held| &held.kind)
                .ok_or_else(|| lost("container"))?,
        )))
    }

    /// docs/spec/fields/held.yaml, Reranked; docs/spec/sync/peers.yaml, Placed
    fn overtaken(&self, dot: Dot) -> bool {
        let Some(record) = self.pending(dot) else {
            return false;
        };
        if !record
            .edits
            .iter()
            .flat_map(|edited| &edited.ops)
            .any(Op::ordered)
        {
            return false;
        }
        let rank = self.rank(record);
        self.readers.reads(dot).any(|(at, doc)| {
            self.readers
                .above(&(at, doc), rank, None)
                .any(|reader| reader != dot)
        })
    }

    /// docs/spec/fields/held.yaml, Reranked
    fn repainted(&mut self, dot: Dot) -> Result<bool, StorageError> {
        let marks = |record: &Draft| {
            record
                .edits
                .iter()
                .flat_map(|edited| &edited.ops)
                .all(|op| matches!(op, Op::Mark { .. }))
        };
        let Some(record) = self.pending(dot) else {
            return Ok(false);
        };
        if self.refold.stale() || !marks(record) {
            return Ok(false);
        }
        let placed = (self.rank(record), dot);
        let mut above: Vec<(Rank, Dot)> = Vec::new();
        for read in self.readers.reads(dot) {
            for reader in self.readers.above(&read, placed.0, None) {
                let ranked = (self.rank_of(reader), reader);
                if ranked > placed {
                    above.push(ranked);
                }
            }
        }
        above.sort_unstable();
        above.dedup();
        if !above
            .iter()
            .all(|(_, other)| self.pending(*other).is_some_and(marks))
        {
            return Ok(false);
        }
        for &(_, other) in &above {
            self.unnote(other);
        }
        let count = self.fold_ranked(&above)?;
        self.folds.repainted += count;
        Ok(true)
    }

    /// docs/spec/fields/conflicts.yaml, Retracted
    fn crossed(&self, dot: Dot) -> bool {
        let rank = self.rank_of(dot);
        self.readers.reads(dot).any(|(at, doc)| {
            let Read::Entry(id) = doc else {
                return false;
            };
            if !self.fine.wrote_entry(at, &id, (rank, dot)) {
                return self.fine.written_above(at, &id, rank);
            }
            self.readers
                .above(&(at, doc), rank, None)
                .filter(|reader| *reader != dot)
                .any(|reader| {
                    !self
                        .fine
                        .wrote_entry(at, &id, (self.rank_of(reader), reader))
                })
        })
    }
}

fn keys(op: &Op) -> &[Span] {
    match op {
        Op::Insert { spans, .. }
        | Op::Put { spans, .. }
        | Op::Nest { spans, .. }
        | Op::Delete { spans }
        | Op::Mark { spans, .. } => spans,
        Op::Move { span, .. } | Op::Hang { span, .. } => std::slice::from_ref(span),
        Op::Ahead(inner) => keys(inner),
        Op::Drop { .. } | Op::Set { .. } | Op::Keyed { .. } => &[],
    }
}
