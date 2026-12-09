//! Records entering and leaving the view: placed, stamped, decided.

use crate::error::StorageError;
use crate::held::record::{Dot, Mutation, Place};
use crate::held::session;
use crate::held::view::lost;
use sequence::chunk::fold::{Content, Doc as Read};
use sequence::chunk::key::Tie;
use sequence::chunk::keyed;
use sequence::chunk::op::Op;
use sequence::chunk::rank::{CHAIN, PRINCIPAL};
use sequence::{Kind, Writer};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::{Containers, Draft, Landed, Rank, Reset};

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
        self.unsaved_records.push(dot);
        self.unkeep();
        if record.hidden {
            return true;
        }
        self.unnote(dot);
        self.frames.resets.unfile(dot);
        self.ranks.remove(&self.rank(&record));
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

    /// This member's place while a session is open: its unindexed writer folds under the
    /// place's index, which a fold of every record again takes up.
    pub fn name(&mut self, session: Option<u32>) -> Result<(), StorageError> {
        if self.session == session {
            return Ok(());
        }
        self.session = session;
        self.unkeep();
        self.refold.mark(self.own.is_none());
        if let Some(slot) = self.own_slot()?
            && let Some(own) = self.own
        {
            self.slotted(slot, own);
        }
        let ranks: BTreeMap<Rank, Dot> = self
            .records
            .values()
            .chain(self.foreign.values().filter(|record| !record.hidden))
            .map(|record| (self.rank(record), record.dot()))
            .collect();
        self.ranks = ranks;
        for dot in self.readers.dots() {
            if let Some(rank) = self.pending(dot).map(|record| self.rank(record)) {
                self.refile(dot, rank);
            }
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Stamp: the principal and writer this device's own framed
    /// records rank under, and the stamp the commit now writing records gives each, 0 where no
    /// session frames them.
    pub fn frame_as(&mut self, principal: [u8; PRINCIPAL], own: Option<Writer>, stamp: u64) {
        self.frames.principal = Some(principal);
        self.frames.own = own;
        self.frames.stamp = stamp;
    }

    /// docs/spec/sync/peers.yaml, Chain: own records `counters`' frame went out chained `chain`,
    /// which their ranks take from now on. The chain digests the frame, whose rows spell the
    /// edits each record's write authored and folded, so the write folded it at a zero chain: a
    /// framed record folds again at its chain ([`Self::reranked`]). A text's fold and its marks'
    /// keep no floor and read no rank, so a record that edits only those folds alike at any chain
    /// and stands.
    pub fn chained(&mut self, counters: &[i64], chain: [u8; CHAIN]) -> Result<(), StorageError> {
        let mut moved = Vec::with_capacity(counters.len());
        for &counter in counters {
            let Some(record) = self.records.get(&counter) else {
                continue;
            };
            if record.chain == chain || record.room.is_some() {
                continue;
            }
            let (was, refolds) = (
                self.framing(record),
                self.framing(record).is_some() && self.floored(record),
            );
            if let Some(record) = self.records.get_mut(&counter) {
                record.chain = chain;
            }
            let dot = Dot::own(counter);
            self.unsaved_records.push(dot);
            if refolds {
                moved.push((dot, was));
            }
        }
        self.reranked(&moved)
    }

    /// docs/spec/sync/peers.yaml, Stamp: own records `counters`' frame waited on its gate, and
    /// its first send gave it `stamp`, past the one its queuing commit gave each. Their ranks
    /// take the stamp from now on, and a framed record folds again at it as a new chain has it
    /// ([`Self::chained`]).
    pub fn restamp(&mut self, counters: &[i64], stamp: u64) -> Result<(), StorageError> {
        let mut moved = Vec::with_capacity(counters.len());
        for &counter in counters {
            let Some(record) = self.records.get(&counter) else {
                continue;
            };
            if record.stamp == stamp || record.room.is_some() {
                continue;
            }
            let (was, framed, dot) = (self.rank(record), self.framing(record), record.dot());
            if let Some(record) = self.records.get_mut(&counter) {
                record.stamp = stamp;
            }
            let Some(record) = self.records.get(&counter) else {
                continue;
            };
            let rank = self.rank(record);
            let refolds = self.framing(record).is_some() && self.floored(record);
            if self.ranks.remove(&was).is_some() {
                self.ranks.insert(rank, dot);
            }
            self.refile(dot, rank);
            self.unsaved_records.push(dot);
            if refolds {
                moved.push((dot, framed));
            }
        }
        self.reranked(&moved)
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
            let (was, framed, dot) = (self.rank(record), self.framing(record), record.dot());
            if let Some(record) = self.records.get_mut(&counter) {
                record.room = Some(room);
            }
            let Some(record) = self.records.get(&counter) else {
                continue;
            };
            let rank = self.rank(record);
            if self.ranks.remove(&was).is_some() {
                self.ranks.insert(rank, dot);
            }
            self.refile(dot, rank);
            self.unsaved_records.push(dot);
            moved.push((dot, framed));
        }
        self.reranked(&moved)
    }

    /// Whether `record` edits a container whose fold reads a framed op's rank against a floor: a
    /// keyed container's names, a list's or a tree's items (docs/spec/fields/merge.yaml, Last).
    fn floored(&self, record: &Draft) -> bool {
        record.edits.iter().any(|edited| {
            self.addresses
                .iter()
                .position(|held| *held == edited.address)
                .and_then(|at| self.contents.get(at))
                .is_some_and(|content| !matches!(content, Content::Text | Content::Marks))
        })
    }

    /// The own record `counter`'s rows as a frame of member `me` carries them: name 0 the writer
    /// it pushes under, each other writer by its place and tie, this device's own retired ones
    /// under `me` (docs/spec/sync/peers.yaml, Indexed).
    pub fn framed(&mut self, counter: i64, me: u32) -> Result<Option<Vec<u8>>, StorageError> {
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
            me,
            own: self.held_of(counter),
            members: &self.members,
            writers: &writers,
        };
        session::written(&record.edits, &spelling, Some(self.author_of(counter).1)).map(Some)
    }

    /// docs/spec/sync/peers.yaml, Placed: member `author`'s record `counter`, pushed under
    /// `writer` as `push`, sent with `stamp` in its frame `frame` chained `chain`, its `rows` as
    /// that frame spells them, renamed where they stand and folded over the view as it arrives
    /// ([`Containers::enter`]). A placed record is its author's writer and counter, its dot the
    /// slot the field holds that writer under: each writer of an author is held under its own
    /// index and decided through its own pushes, so a fresh writer at its author's open stands
    /// apart from the one it succeeds, and its record at a counter a cut took back from its author
    /// stands beside the one framed there before (docs/spec/sync/reclaim.yaml, Fresh;
    /// `lean/Embedded/Cut.lean`, `writer_unequivocal`). A record placed already, or one its
    /// writer's pushes are decided through, places nothing, and answers none; one whose writer no
    /// status has answered here is held out of the view until one does
    /// (docs/spec/sync/peers.yaml, Released). Another record at a counter of its writer this
    /// member holds, a restored copy's, stands there only above the one held, by stamp, which
    /// leaves pending as a released one does, so every member holds one record there whatever
    /// order the two reach it in (docs/spec/sync/reclaim.yaml, Peered). A record the field holds as
    /// a room record already places nothing: a room row's writes place from room frames alone
    /// (docs/spec/sync/peers.yaml, Ranked). Answers the dot it placed.
    pub fn place(
        &mut self,
        (author, writer): (u32, Writer),
        counter: i64,
        (stamp, frame, push, chain): (u64, u64, u64, [u8; CHAIN]),
        rows: &[u8],
        principal: [u8; PRINCIPAL],
    ) -> Result<Option<Dot>, StorageError> {
        #[cfg(feature = "counters")]
        let framed = crate::Phase::enter("place: frame rows");
        let mut edits = self
            .rows
            .framed(rows, writer.tie())
            .map_err(|refusal| StorageError::unread("a frame's held rows", &refusal))?;
        #[cfg(feature = "counters")]
        drop(framed);
        self.frames.principal = Some(principal);
        if self.roomed(writer, counter).is_some() {
            return Ok(None);
        }
        let slot = self.slot_of((author, writer.tie()))?;
        let dot = Dot::member(slot, counter);
        let decided = self
            .decided
            .get(&slot)
            .copied()
            .flatten()
            .is_some_and(|through| frame <= through.saturating_add(1));
        if decided {
            return Ok(None);
        }
        if let Some(held) = self.foreign.get(&dot) {
            if held.stamp >= stamp {
                return Ok(None);
            }
            self.depart(dot, false);
            self.fresh()?;
        }
        #[cfg(feature = "counters")]
        let unspelt = crate::Phase::enter("place: unspell");
        let named = self.member_index((author, writer.tie()))?;
        let mut unframing = std::mem::take(&mut self.rows);
        let unframed =
            unframing.unframe(&mut edits, named, &mut |member| self.member_index(member));
        self.rows = unframing;
        unframed?;
        #[cfg(feature = "counters")]
        drop(unspelt);
        #[cfg(feature = "counters")]
        let freshened = crate::Phase::enter("place: fresh");
        self.fresh()?;
        #[cfg(feature = "counters")]
        drop(freshened);
        self.sequence += 1;
        let mut record = Draft::new(counter, Mutation::default(), u32::MAX, self.sequence, edits);
        record.author = Some(author);
        record.slot = slot;
        record.stamp = stamp;
        record.frame = frame;
        record.push = push;
        record.chain = chain;
        record.writer = Some(writer);
        if !self.decided.contains_key(&slot) {
            record.hidden = true;
            self.unkeep();
            self.foreign.insert(dot, record);
            self.unsaved_records.push(dot);
            return Ok(Some(dot));
        }
        Ok(self.enter(dot, record)?.then_some(dot))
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
    /// holds it out, so it enters the view at once. One placed already places nothing; a session
    /// member's copy of it, its sibling's frame having come first, leaves for it, so the record is
    /// held once, as the room ranks it, whichever frame came first. A frame naming its writer's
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
        let sessioned: Vec<Dot> = self
            .members
            .tied(writer.tie())
            .map(|slot| Dot::member(slot, counter))
            .filter(|dot| {
                self.foreign
                    .get(dot)
                    .is_some_and(|record| record.writer == Some(writer))
            })
            .collect();
        for dot in sessioned {
            self.depart(dot, false);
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

    /// docs/spec/sync/peers.yaml, Ranked, Released: the room decided `writer`'s record `counter`,
    /// by a landing's marks, a verdict, a removal or a cut: it leaves pending as a released one
    /// does ([`Self::forget`]). Answers whether the field held it.
    pub fn unplace(&mut self, writer: Writer, counter: i64) -> bool {
        match self.members.find((session::ROOMED, writer.tie())) {
            Some(slot) => self.forget(Dot::member(slot, counter)),
            None => false,
        }
    }

    /// docs/spec/sync/peers.yaml, Waited: whether own record `counter` stands on a placed record
    /// it saw, one the deployment has not admitted, so that it goes after it.
    pub fn rests(&mut self, counter: i64) -> Result<bool, StorageError> {
        Ok(self.resting(counter)?.is_some())
    }

    /// The placed record own record `counter` rests on ([`Self::rests`]): its author, writer and
    /// frame, and its counter here.
    pub fn resting(
        &mut self,
        counter: i64,
    ) -> Result<Option<(u32, Writer, u64, u64)>, StorageError> {
        self.fresh()?;
        let Some(seen) = self.records.get(&counter).map(|record| record.sequence) else {
            return Ok(None);
        };
        let reads = self.folds.reads;
        let rest = match self.entry_rest(Dot::own(counter), seen) {
            Some(dot) => Some(dot),
            None => self.sum_rest(counter, seen)?,
        };
        self.folds.asked += u64::from(self.folds.reads > reads);
        Ok(rest.and_then(|dot| {
            let record = self
                .foreign
                .get(&dot)
                .filter(|record| record.room.is_none())?;
            Some((
                record.author?,
                record.writer?,
                record.frame,
                u64::try_from(dot.counter).ok()?,
            ))
        }))
    }

    /// A placed record below sequence `seen` whose fold read an item's entry `mine`'s fold read,
    /// one of the two having written it.
    fn entry_rest(&mut self, mine: Dot, seen: u64) -> Option<Dot> {
        let mut sharing = 0;
        let mut rest = None;
        for (at, doc) in self.readers.reads(mine) {
            let Read::Entry(id) = doc else {
                continue;
            };
            self.folds.reads += 1;
            rest = if self.fine.writers(at, &id).any(|(_, writer)| writer == mine) {
                sharing += 1;
                self.readers.placed_below(&(at, doc), seen).next()
            } else {
                self.fine
                    .writers(at, &id)
                    .map(|(_, writer)| writer)
                    .filter(|writer| matches!(writer.place, Place::Member(_)))
                    .inspect(|_| sharing += 1)
                    .find(|writer| self.placed_at(*writer).is_some_and(|placed| placed < seen))
            };
            if rest.is_some() {
                break;
            }
        }
        self.folds.sharing += sharing;
        rest
    }

    /// A placed record below sequence `seen` that resets a name own record `counter` sums a
    /// count of.
    fn sum_rest(&mut self, counter: i64, seen: u64) -> Result<Option<Dot>, StorageError> {
        let Some(record) = self.records.get(&counter) else {
            return Ok(None);
        };
        let mut sums = BTreeSet::new();
        for edited in &record.edits {
            let Some(at) = self
                .addresses
                .iter()
                .position(|held| *held == edited.address)
            else {
                continue;
            };
            let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?;
            for op in &edited.ops {
                if let sequence::chunk::op::Op::Keyed {
                    item: None,
                    path,
                    edit,
                } = op
                    && let Some((name, Some(_))) = sequence::chunk::keyed::reaches(kind, path, edit)
                        .map_err(crate::fields::engine)?
                {
                    sums.insert((at, name));
                }
            }
        }
        if sums.is_empty() {
            return Ok(None);
        }
        let mut rest = None;
        for (at, name) in &sums {
            self.folds.reads += 1;
            let (first, looked) = self.frames.resets.first(*at, name, seen);
            self.folds.sharing += looked;
            rest = rest.into_iter().chain(first).min();
        }
        Ok(rest.map(|(_, dot)| dot))
    }

    /// The names `record`'s keyed ops reset, by container, and whether each reset covers the
    /// names under it.
    pub(super) fn resets_of(&self, record: &Draft) -> Result<Vec<Reset>, StorageError> {
        let keyed = record
            .edits
            .iter()
            .flat_map(|edited| &edited.ops)
            .filter(|op| matches!(op, sequence::chunk::op::Op::Keyed { .. }))
            .count();
        let mut resets = Vec::with_capacity(keyed);
        for edited in &record.edits {
            let Some(at) = self
                .addresses
                .iter()
                .position(|held| *held == edited.address)
            else {
                continue;
            };
            let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?;
            for op in &edited.ops {
                if let sequence::chunk::op::Op::Keyed {
                    item: None,
                    path,
                    edit,
                } = op
                    && let Some((name, under)) = sequence::chunk::keyed::resets(kind, path, edit)
                        .map_err(crate::fields::engine)?
                {
                    let name = if under { name } else { self.shared(at, &name) };
                    resets.push((at, under, name));
                }
            }
        }
        Ok(resets)
    }

    /// docs/spec/sync/peers.yaml, Released: member `author`'s writer of tie `tie` is decided
    /// through frame `through`, none where none is, so a frame of it at or below it places no
    /// more, and each record of it held out past it enters the view, for no chunks this device
    /// holds can carry it. One at or below it stays out until its status releases it. Held out,
    /// it entered no fold of the records ranked above it, and those that read what it reads
    /// folded without it: a delete of a char it inserts struck nothing there. They fold again with
    /// it from the head, in rank order, so the view is the fold of every pending record in rank
    /// order (Placed). Another writer of the same author is decided through its own pushes.
    pub fn decide(
        &mut self,
        author: u32,
        tie: Tie,
        through: Option<u64>,
    ) -> Result<(), StorageError> {
        let slot = self.slot_of((author, tie))?;
        let at = self.decided.entry(slot).or_insert(through);
        *at = (*at).max(through);
        let through = *at;
        let mut shown: Vec<Dot> = self
            .foreign
            .iter()
            .filter(|(_, record)| {
                record.hidden
                    && record.author == Some(author)
                    && record.writer.map(|writer| writer.tie()) == Some(tie)
                    && through.is_none_or(|through| record.frame > through.saturating_add(1))
            })
            .map(|(dot, _)| *dot)
            .collect();
        shown.sort_unstable();
        if shown.is_empty() {
            return Ok(());
        }
        self.fresh()?;
        for dot in shown {
            let Some(mut record) = self.foreign.remove(&dot) else {
                continue;
            };
            record.hidden = false;
            self.sequence += 1;
            record.sequence = self.sequence;
            self.enter(dot, record)?;
            if self.overtaken(dot) {
                self.folds.items.tighten.insert(dot);
            }
        }
        self.fresh()
    }

    /// Whether a pending record ranked above `dot` read a text chunk `dot`'s fold read: a strike
    /// of a char not yet inserted keeps nothing the insert meets. A list's or a tree's entries
    /// are [`Self::crossed`]'s.
    fn overtaken(&self, dot: Dot) -> bool {
        let rank = self.rank_of(dot);
        self.readers
            .reads(dot)
            .filter(|(at, doc)| {
                matches!(doc, Read::Chunk(_))
                    && matches!(self.contents.get(*at), Some(Content::Text | Content::Marks))
            })
            .any(|read| {
                self.readers
                    .above(&read, rank, None)
                    .any(|reader| reader != dot)
            })
    }

    /// docs/spec/sync/peers.yaml, Placed: `record` folded over the view as it arrives: its framed
    /// ops meet the floors the view holds as the deployment's fold meets them
    /// (docs/spec/fields/conflicts.yaml, Framed), so the order frames arrive in changes no framed
    /// write's outcome; one that crosses a record ranked above it ([`Self::crossed`]) folds again
    /// with it from the head, in rank order.
    pub(super) fn enter(&mut self, dot: Dot, record: Draft) -> Result<bool, StorageError> {
        #[cfg(feature = "counters")]
        let resetting = crate::Phase::enter("enter: resets");
        let resets = self.resets_of(&record)?;
        #[cfg(feature = "counters")]
        drop(resetting);
        let mut view = std::mem::take(&mut self.view);
        let mut traced = self.traces.take().unwrap_or_default();
        #[cfg(feature = "counters")]
        let folding = crate::Phase::enter("enter: fold");
        let folded = self.fold_into(&[], &[], &mut view, &[&record], &mut traced);
        #[cfg(feature = "counters")]
        drop(folding);
        self.view = view;
        self.refold.mark(folded.is_err());
        folded?;
        #[cfg(feature = "counters")]
        let filing = crate::Phase::enter("enter: file");
        self.frames.resets.file(dot, record.sequence, resets);
        #[cfg(feature = "counters")]
        drop(filing);
        #[cfg(feature = "counters")]
        let ranking = crate::Phase::enter("enter: ranks");
        self.ranks.insert(self.rank(&record), dot);
        #[cfg(feature = "counters")]
        drop(ranking);
        #[cfg(feature = "counters")]
        let keeping = crate::Phase::enter("enter: unkeep");
        self.unkeep();
        #[cfg(feature = "counters")]
        drop(keeping);
        #[cfg(feature = "counters")]
        let foreign = crate::Phase::enter("enter: foreign");
        self.foreign.insert(dot, record);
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
                .any(|other| self.framing(other).is_none())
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
                        .any(|other| self.rank(other) > rank && self.framing(other).is_none())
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
        let Some(at) = self.addresses.iter().position(|held| *held == address) else {
            return Ok(None);
        };
        if self.contents.get(at) != Some(&Content::Keyed) {
            return Ok(None);
        }
        Ok(Some((
            at,
            self.kinds.get(at).ok_or_else(|| lost("container"))?,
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

    /// docs/spec/sync/peers.yaml, Stamp: the greatest stamp of `principal`'s floors and of every
    /// mark the chunks landed since the last take, 0 for none; the rest are dropped with it.
    pub fn absorbed(&mut self, principal: [u8; PRINCIPAL]) -> u64 {
        let marked = std::mem::take(&mut self.frames.marked);
        std::mem::take(&mut self.frames.absorbed)
            .get(&principal)
            .copied()
            .unwrap_or_default()
            .max(marked)
    }
}
