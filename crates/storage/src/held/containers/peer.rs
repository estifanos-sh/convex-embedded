//! Records entering and leaving the view: room placed, room ranked, decided.

use crate::error::StorageError;
use crate::held::record::{Dot, Mutation, Place};
use crate::held::session;
use crate::held::view::lost;
use sequence::chunk::fold::{Content, Doc as Read};
use sequence::chunk::key::Tie;
use sequence::chunk::keyed;
use sequence::chunk::op::Op;
use sequence::{Kind, Writer};
use std::rc::Rc;

use super::{Containers, Draft, Landed, Layer};

impl Containers {
    /// docs/spec/sync/peers.yaml, Released: a record leaves pending, this device's own or another
    /// member's, folded by the deployment or refused there. The view folds again only what the
    /// head left unlike the record's fold over it: the names it touched (`lean/Embedded/Rerank.lean`,
    /// `depart_names`), and none where the head's floor held each of its ops out (`fold_stuck`).
    /// The record joins the landing at the
    /// current sequence, so every live client that saw it still bases on it, and its window
    /// names the leave (docs/spec/fields/base.yaml, Device). A placed record held out of the view
    /// leaves nothing behind. Answers whether it held the record; one record is shared by the
    /// landing and the retained window, never copied.
    pub fn forget(&mut self, dot: Dot) -> bool {
        self.depart(dot, false)
    }

    /// docs/spec/sync/peers.yaml, Released: the own record `counter` the deployment refused
    /// leaves pending as [`Containers::forget`] has it leave, and every document it read folds
    /// again: the head holds none of its ops, and its fold again over the head as it stood then,
    /// without the pending records it folded after, may do none of what it did to the view (a
    /// node under a parent a record below it inserted).
    pub fn refuse(&mut self, counter: i64) {
        self.depart(Dot::own(counter), true);
    }

    fn depart(&mut self, dot: Dot, refused: bool) -> bool {
        let Some(record) = (match dot.place {
            Place::Own => self.records.remove(&dot.counter),
            Place::Member(_) => self.foreign.remove(&dot),
        }) else {
            return false;
        };
        self.placed_at.remove(&(record.sequence, dot));
        self.unsaved_records.push(dot);
        self.unkeep();
        self.leave_items(&record);
        self.unnote(dot);
        self.ranks.remove(&record.rank());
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
        if let Some((sequence, landing)) = self.retained.iter_mut().next_back() {
            landing.folded.push(record);
            self.unsaved_landings.insert(*sequence);
        }
        self.collect();
        true
    }

    /// docs/spec/sync/peers.yaml, Ranked: own records `counters` write a room row, and their room
    /// frame, built in their commit, ranks them `room` under the room's principal: they rank so
    /// from now on, as every member and the deployment rank them, never by a session's stamp or
    /// chain, and fold again at it.
    pub fn room_ranked(
        &mut self,
        counters: &[i64],
        room: super::Roomed,
    ) -> Result<(), StorageError> {
        let mut moved = Vec::with_capacity(counters.len());
        for &counter in counters {
            let Some(record) = self.records.get(&counter) else {
                continue;
            };
            if record.room == Some(room) {
                continue;
            }
            let (was, framed, dot) = (record.rank(), record.framing(), record.dot());
            if let Some(record) = self.records.get_mut(&counter) {
                record.room = Some(room);
            }
            let Some(record) = self.records.get(&counter) else {
                continue;
            };
            let rank = record.rank();
            if self.ranks.remove(&was).is_some() {
                self.ranks.insert(rank, dot);
            }
            self.refile(dot, rank);
            self.unsaved_records.push(dot);
            moved.push((dot, framed));
        }
        self.reranked(&moved)
    }

    /// The own record `counter`'s rows as a room frame carries them: name 0 the writer it pushes
    /// under, each other writer by its tie (docs/spec/sync/peers.yaml, Indexed).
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
                    .retired
                    .iter()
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

    /// docs/spec/sync/peers.yaml, Indexed: the index the field's dictionary gave the writer own
    /// record `counter` pushes under, none while no landing named it.
    #[must_use]
    pub fn dictionary_of(&self, counter: i64) -> Option<u32> {
        self.owners
            .of(counter)
            .map_or(self.own, |retired| retired.index)
    }

    /// docs/spec/sync/peers.yaml, Ranked, Placed: a room record, `writer`'s record `counter` its
    /// frame ranks `room` under its room's principal, its `rows` as that frame spells them, its
    /// other writers by tie ([`session::ROOMED`]), folded over the view as it arrives
    /// ([`Containers::enter`]). Only the room decides it ([`Self::unplace`]): no status or marker
    /// holds it out, so it enters the view at once. One placed already places nothing. A frame
    /// naming its writer's
    /// dictionary `index` names it for a field holding that writer under none, which takes it
    /// before the rows unframe (Indexed). Answers the dot it placed.
    pub fn place_room(
        &mut self,
        writer: Writer,
        counter: i64,
        room: super::Roomed,
        (rows, index): (&[u8], Option<u32>),
    ) -> Result<Option<Dot>, StorageError> {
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
        let mut edits = self
            .rows
            .framed(rows, writer.tie())
            .map_err(|refusal| StorageError::unread("a room frame's held rows", &refusal))?;
        let named = self.member_index(member)?;
        let mut unframing = std::mem::take(&mut self.rows);
        let unframed =
            unframing.unframe(&mut edits, named, &mut |member| self.member_index(member));
        self.rows = unframing;
        unframed?;
        self.fresh()?;
        self.sequence += 1;
        let mut record = Draft::new(counter, Mutation::default(), u32::MAX, self.sequence, edits);
        record.author = Some(session::ROOMED);
        record.slot = slot;
        record.writer = Some(writer);
        record.room = Some(room);
        Ok(self.enter(dot, record)?.then_some(dot))
    }

    /// docs/spec/sync/peers.yaml, Ranked: the dot `writer`'s record `counter` is held under as a
    /// room record, none where the field holds it so for no room.
    pub(crate) fn roomed(&self, writer: Writer, counter: i64) -> Option<Dot> {
        let slot = self.members.find((session::ROOMED, writer.tie()))?;
        let dot = Dot::member(slot, counter);
        self.foreign.contains_key(&dot).then_some(dot)
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub(crate) fn landed_room(&mut self, dot: Dot) {
        if let Some(record) = self.foreign.get_mut(&dot)
            && !record.stage.answered()
        {
            record.stage.settle(crate::held::record::Answer::Answered);
            self.unsaved_records.push(dot);
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released: the room decided `writer`'s record `counter`,
    /// by a landing's marks, a verdict, a removal or a cut: it leaves pending as a released one
    /// does ([`Self::forget`]). Answers whether the field held it.
    pub fn unplace(&mut self, writer: Writer, counter: i64) -> bool {
        match self.members.find((session::ROOMED, writer.tie())) {
            Some(slot) => self.forget(Dot::member(slot, counter)),
            None => false,
        }
    }

    /// docs/spec/sync/peers.yaml, Placed: `record` folded over the view as it arrives: its framed
    /// ops meet the floors the view holds as the deployment's fold meets them
    /// (docs/spec/fields/conflicts.yaml, Framed), so the order frames arrive in changes no framed
    /// write's outcome; one that crosses a record ranked above it ([`Self::crossed`]) folds again
    /// with it from the head, in rank order.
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
        self.ranks.insert(record.rank(), dot);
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
        if let Some(was) = self.foreign.insert(dot, record) {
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
        if self.crossed(dot) || self.unfloored(dot)? {
            self.folds.items.tighten.insert(dot);
            self.fresh()?;
        }
        Ok(true)
    }

    /// docs/spec/fields/conflicts.yaml, Framed: whether a pending record ranked above placed
    /// record `dot` touched a name `dot` touches unframed (an own record no session stamped yet):
    /// its write applied in commit order and left no floor the placed one meets as it arrives, so
    /// the two fold again from the head in rank order, as a reopen folds them.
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
            let Some((_, kind)) = self.keyed_at(&edited.address)? else {
                return Ok(false);
            };
            for op in &edited.ops {
                let Op::Keyed {
                    item: None,
                    path,
                    edit,
                } = op
                else {
                    return Ok(false);
                };
                if keyed::strips(kind, path, edit).map_err(crate::fields::engine)? {
                    return Ok(false);
                }
            }
        }
        let rank = record.rank();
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
                let crossing = &mut |name: &[u8]| {
                    self.fine
                        .touchers(at, name)
                        .filter(|other| *other != dot)
                        .filter_map(|other| self.pending(other))
                        .any(|other| other.rank() > rank && other.framing().is_none())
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

    /// The keyed container at `address` and its kind, none where it is not one.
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

    /// docs/spec/fields/conflicts.yaml, Retracted: whether a pending record ranked above placed
    /// record `dot` read an item's entry `dot`'s fold wrote, or wrote one it read, the other only
    /// reading it: a drop of a node and a move under it, or out of it, decide apart in the two
    /// orders, which no floor settles, so both fold again from the head in rank order. Two writes
    /// of one entry stand in rank order under its floor (fields/merge.yaml, Last) and fold in place.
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
