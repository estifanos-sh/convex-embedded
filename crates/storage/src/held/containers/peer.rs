//! Records entering and leaving the view: placed, stamped, decided, taken back.

use crate::error::StorageError;
use crate::held::record::{Dot, Mutation, Place};
use crate::held::session;
use crate::held::undo::Undo;
use crate::held::view::lost;
use rustc_hash::FxHashSet;
use sequence::Writer;
use sequence::chunk::fold::Edited;
use sequence::chunk::items::Ids;
use sequence::chunk::keyed::{Reached, Slot, Slots};
use sequence::chunk::rank::PRINCIPAL;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use value::Value;

use super::{ALONE, Containers, Draft, Landed, Rank, Traces};

impl Containers {
    /// docs/spec/sync/peers.yaml, Released: a record leaves pending, this device's own or another
    /// member's, folded by the deployment or refused there. The view folds again only what the
    /// head left unlike the record's fold over it, and the record joins the landing at the
    /// current sequence, so every live client that saw it still bases on it, and its window
    /// names the leave (docs/spec/fields/base.yaml, Device). A placed record held out of the view
    /// leaves nothing behind. Answers the record, whose revision is the caller's to keep on a
    /// refusal (docs/spec/mutations/revisions.yaml).
    pub fn forget(&mut self, dot: Dot) -> Option<Draft> {
        let record = match dot.place {
            Place::Own => self.records.remove(&dot.counter),
            Place::Member(_) => self.foreign.remove(&dot),
        }?;
        self.unsaved_records.insert(dot);
        if record.hidden {
            return Some(record);
        }
        self.unnote(dot);
        self.unrank(&record);
        self.landed.push(record.clone());
        if self
            .retained
            .last_key_value()
            .is_none_or(|(sequence, _)| *sequence != self.sequence)
        {
            self.sequence += 1;
            self.retained.insert(self.sequence, Landed::default());
        }
        if let Some((_, landing)) = self.retained.iter_mut().next_back() {
            landing.folded.push(record.clone());
        }
        self.collect();
        Some(record)
    }

    /// This member's place while a session is open: its unindexed writer folds under the
    /// place's index, which a fold of every record again takes up.
    pub fn name(&mut self, session: Option<u32>) {
        if self.session == session {
            return;
        }
        self.session = session;
        self.stale |= self.own.is_none();
        if let (Some(me), Some(own)) = (session, self.own) {
            self.index(me, own);
        }
        let ranks: BTreeMap<Rank, Dot> = self
            .records
            .values()
            .chain(self.foreign.values().filter(|record| !record.hidden))
            .map(|record| (self.rank(record), record.dot()))
            .collect();
        self.ranks = ranks;
        for dot in self.fine.dots().into_iter().chain(self.readers.dots()) {
            if let Some(rank) = self.pending(dot).map(|record| self.rank(record)) {
                self.fine.refile(dot, rank);
                self.readers.refile(dot, rank);
            }
        }
    }

    /// The own record `counter` went out on a session's link with `stamp`, which ranks it. Records
    /// go out in counter order, each stamp past every stamp placed (docs/spec/sync/peers.yaml,
    /// Stamp), so it stands where it folded: above every record placed, below every unsent one.
    pub fn stamped(&mut self, counter: i64, stamp: u64) {
        let Some(record) = self.records.get(&counter) else {
            return;
        };
        let was = self.rank(record);
        if let Some(record) = self.records.get_mut(&counter) {
            record.stamp = stamp;
        }
        self.unsaved_records.insert(Dot::own(counter));
        let rank = (stamp, self.session.unwrap_or(ALONE), counter);
        if let Some(dot) = self.ranks.remove(&was) {
            self.ranks.insert(rank, dot);
        }
        self.fine.refile(Dot::own(counter), rank);
        self.readers.refile(Dot::own(counter), rank);
    }

    /// The own record `counter`'s rows as a frame of member `me` carries them.
    pub fn framed(&self, counter: i64, me: u32) -> Result<Option<Vec<u8>>, StorageError> {
        self.records
            .get(&counter)
            .map(|record| session::written(&record.edits, me))
            .transpose()
    }

    /// docs/spec/sync/peers.yaml, Placed: member `author`'s record `counter`, pushed under
    /// `writer`, sent with `stamp` in its frame `frame`, its `edits` as that frame spells them,
    /// folded over the view at its rank: each record ranked above it taken back over, newest
    /// first, by what takes the view back over its fold, then it and they folded again in rank
    /// order. A record placed already, or one its author's pushes are decided through, places
    /// nothing, and answers false; one whose author no status has answered here is held out of
    /// the view until one does (docs/spec/sync/peers.yaml, Released).
    pub fn place(
        &mut self,
        (author, writer): (u32, Writer),
        counter: i64,
        (stamp, frame): (u64, u64),
        edits: Vec<Edited>,
        principal: [u8; PRINCIPAL],
    ) -> Result<bool, StorageError> {
        self.frames.principal = Some(principal);
        let dot = Dot {
            place: Place::Member(author),
            counter,
        };
        let decided = self
            .decided
            .get(&author)
            .copied()
            .flatten()
            .is_some_and(|through| frame <= through.saturating_add(1));
        if self.foreign.contains_key(&dot) || decided {
            return Ok(false);
        }
        let mut read = edits;
        for edited in &mut read {
            edited.ops = session::unspelled(&edited.ops, Some(author))?;
            for (place, index) in &self.indexes {
                session::indexed(&mut edited.ops, *place, *index);
            }
        }
        self.fresh()?;
        self.sequence += 1;
        let mut record = Draft::new(counter, Mutation::default(), u32::MAX, self.sequence, read);
        record.author = Some(author);
        record.stamp = stamp;
        record.frame = frame;
        record.writer = Some(writer);
        if !self.decided.contains_key(&author) {
            record.hidden = true;
            self.foreign.insert(dot, record);
            self.unsaved_records.insert(dot);
            return Ok(true);
        }
        self.enter(dot, record)
    }

    /// docs/spec/sync/peers.yaml, Waited: whether own record `counter` sums a count that a placed
    /// record it saw resets, one the deployment has not admitted, so that it goes after it.
    pub fn rests(&mut self, counter: i64) -> Result<bool, StorageError> {
        self.fresh()?;
        let Some(record) = self.records.get(&counter) else {
            return Ok(false);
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
                if let sequence::chunk::op::Op::Keyed { path, edit } = op
                    && let Some((name, Some(_))) = sequence::chunk::keyed::reaches(kind, path, edit)
                        .map_err(crate::fields::engine)?
                {
                    sums.insert((at, name));
                }
            }
        }
        if sums.is_empty() {
            return Ok(false);
        }
        let seen = record.sequence;
        let mine = Dot::own(counter);
        self.folds.asked += 1;
        let mut placed = FxHashSet::default();
        for doc in self.readers.reads(mine).into_iter().flatten() {
            self.folds.reads += 1;
            placed.extend(self.readers.placed_below(doc, seen));
        }
        self.folds.sharing += placed.len() as u64;
        for dot in placed {
            let Some(record) = self.foreign.get(&dot) else {
                continue;
            };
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
                    let sequence::chunk::op::Op::Keyed { path, edit } = op else {
                        continue;
                    };
                    let Some((name, under)) = sequence::chunk::keyed::resets(kind, path, edit)
                        .map_err(crate::fields::engine)?
                    else {
                        continue;
                    };
                    let rests = if under {
                        sums.range((at, Arc::clone(&name))..)
                            .next()
                            .is_some_and(|(held, sum)| *held == at && sum.starts_with(&name))
                    } else {
                        sums.contains(&(at, name))
                    };
                    if rests {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// docs/spec/sync/peers.yaml, Released: member `author`'s pushes are decided through record
    /// `through`, none where none is, so a frame of one at or below it places no more, and each
    /// record of it held out past it enters the view, for no chunks this device holds can carry
    /// it. One at or below it stays out until its status releases it.
    pub fn decide(&mut self, author: u32, through: Option<u64>) -> Result<(), StorageError> {
        let at = self.decided.entry(author).or_insert(through);
        *at = (*at).max(through);
        let through = *at;
        let shown: Vec<Dot> = self
            .foreign
            .iter()
            .filter(|(_, record)| {
                record.hidden
                    && record.author == Some(author)
                    && through.is_none_or(|through| record.frame > through.saturating_add(1))
            })
            .map(|(dot, _)| *dot)
            .collect();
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
        }
        Ok(())
    }

    /// `record` folded into the view where it ranks: every record ranked above it taken back,
    /// newest first, and folded again over it.
    pub(super) fn enter(&mut self, dot: Dot, record: Draft) -> Result<bool, StorageError> {
        let rank = self.rank(&record);
        let above: Vec<Dot> = self
            .ranks
            .range((std::ops::Bound::Excluded(rank), std::ops::Bound::Unbounded))
            .map(|(_, dot)| *dot)
            .collect();
        for dot in above.iter().rev() {
            self.revert(*dot)?;
        }
        self.ranks.insert(rank, dot);
        self.foreign.insert(dot, record);
        self.unsaved_records.insert(dot);
        let mut folded = Vec::with_capacity(above.len() + 1);
        folded.push(dot);
        folded.extend(above);
        let refolded = self.refold(&folded);
        self.stale |= refolded.is_err();
        refolded?;
        self.folds.records += folded.len() as u64;
        self.folds.late += u64::from(folded.len() > 1);
        self.folds.reverted += folded.len() as u64 - 1;
        Ok(true)
    }

    /// The pending record `dot` taken back over in the view, its reads no longer kept: its ops'
    /// undo folded over the view, then what it kept for an item's put, each keyed entry and each
    /// text chunk put back as it stood before it.
    pub(super) fn revert(&mut self, dot: Dot) -> Result<(), StorageError> {
        let Some(undos) = self.undos.remove(&dot) else {
            return Ok(());
        };
        let mut edits = Vec::new();
        let mut rest = Vec::with_capacity(undos.len());
        for (at, mut undo) in undos {
            if !undo.ops.is_empty() {
                edits.push(Edited {
                    address: self
                        .addresses
                        .get(at)
                        .ok_or_else(|| lost("container"))?
                        .clone(),
                    ops: std::mem::take(&mut undo.ops),
                });
            }
            rest.push((at, undo));
        }
        if !edits.is_empty() {
            let undone = Draft::new(0, Mutation::default(), 0, 0, edits);
            let mut view = std::mem::take(&mut self.view);
            let folded = self.fold_into(
                &[],
                &[],
                &mut view,
                &[&undone],
                &mut Traces::default(),
                None,
            );
            self.view = view;
            folded?;
        }
        for (at, undo) in rest {
            let reached = self.reached(dot, at, undo.steps.len())?;
            self.restore(at, undo, reached)?;
        }
        self.unnote(dot);
        Ok(())
    }

    /// The name each of the first `steps` keyed ops of record `dot` in container `at` puts or
    /// sums where none stands, in op order: the ops a put's name is derived from rather than kept
    /// beside its undo, and the difference a sum adds, which takes its entry back whatever the
    /// head holds.
    pub(super) fn reached(
        &self,
        dot: Dot,
        at: usize,
        steps: usize,
    ) -> Result<Vec<Option<Reached>>, StorageError> {
        if steps == 0 {
            return Ok(Vec::new());
        }
        let address = self.addresses.get(at).ok_or_else(|| lost("container"))?;
        let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?;
        let record = self.pending(dot).ok_or_else(|| lost("record"))?;
        let mut out = Vec::with_capacity(steps);
        for op in record
            .edits
            .iter()
            .filter(|edited| edited.address == *address)
            .flat_map(|edited| edited.ops.iter())
        {
            let sequence::chunk::op::Op::Keyed { path, edit } = op else {
                return Err(lost("keyed op"));
            };
            out.push(
                sequence::chunk::keyed::reaches(kind, path, edit).map_err(crate::fields::engine)?,
            );
        }
        Ok(out)
    }

    /// Container `at`'s kept drops and moves, keyed entries and text chunks `undo` holds, put
    /// back in the view as they stood; `reached` is [`Containers::reached`]'s.
    pub(super) fn restore(
        &mut self,
        at: usize,
        undo: Undo,
        reached: Vec<Option<Reached>>,
    ) -> Result<(), StorageError> {
        if undo.kept.is_empty() && undo.steps.is_empty() && undo.chunks.is_empty() {
            return Ok(());
        }
        let (Some(view), Some(head)) = (self.view.get_mut(at), self.head.get(at)) else {
            return Err(lost("container"));
        };
        for (id, kept) in undo.kept {
            let index = if view.index.shelves().is_empty() {
                &head.index
            } else {
                &view.index
            };
            let number = index.find(&id).map_err(crate::fields::engine)?;
            let ids = view.ids.entry(number).or_insert_with(|| {
                head.ids
                    .get(&number)
                    .cloned()
                    .unwrap_or_else(|| Ids::new(number, Vec::new()))
            });
            match kept {
                Some(kept) => ids.keep(kept),
                None => drop(ids.met(&id)),
            }
        }
        for (stood, reached) in undo.steps.into_iter().zip(reached).rev() {
            let (reached_name, sum) = reached.unzip();
            let sum = sum.flatten();
            let added = reached_name
                .clone()
                .filter(|name| stood.iter().all(|(held, _)| held != name));
            for (name, slot) in added.map(|name| (name, None)).into_iter().chain(stood) {
                let directory = if view.directory.shelves().is_empty() {
                    &head.directory
                } else {
                    &view.directory
                };
                let number = directory.find(&name).map_err(crate::fields::engine)?;
                let slots = view.slots.entry(number).or_insert_with(|| {
                    head.slots
                        .get(&number)
                        .cloned()
                        .unwrap_or_else(|| Slots::new(number, Vec::new()))
                });
                let summed = match (&slot, sum, slots.get(&name)) {
                    (
                        Some(
                            prior @ Slot {
                                value: Some(Value::Int64(_)),
                                ..
                            },
                        ),
                        Some(difference),
                        Some(Value::Int64(standing)),
                    ) if reached_name.as_deref() == Some(&*name) => {
                        standing.checked_sub(difference).map(|sum| Slot {
                            value: Some(Value::Int64(sum)),
                            ..prior.clone()
                        })
                    }
                    _ => None,
                };
                slots.restore(&name, summed.or(slot));
            }
        }
        for chunk in undo.chunks {
            view.chunks.insert(chunk.inc, chunk);
        }
        self.reshape(at)
    }

    /// The pending records `dots`, in rank order, folded over the view after every record ranked
    /// below them, each one's reads and undo kept beside it.
    pub(super) fn refold(&mut self, dots: &[Dot]) -> Result<(), StorageError> {
        for dot in dots {
            self.unnote(*dot);
        }
        let mut view = std::mem::take(&mut self.view);
        let mut undos = std::mem::take(&mut self.undos);
        let mut traced = self.traces.take().unwrap_or_default();
        let records: Vec<&Draft> = dots.iter().filter_map(|dot| self.pending(*dot)).collect();
        let folded = self.fold_into(&[], &[], &mut view, &records, &mut traced, Some(&mut undos));
        drop(records);
        self.view = view;
        self.undos = undos;
        folded?;
        self.note(&traced);
        self.recycle(traced);
        Ok(())
    }

    /// A record leaving pending leaves the rank order and its undo.
    pub(super) fn unrank(&mut self, record: &Draft) {
        let rank = self.rank(record);
        self.ranks.remove(&rank);
        self.undos.remove(&record.dot());
    }

    /// docs/spec/sync/peers.yaml, Stamp: the greatest stamp of `principal`'s floors the chunks
    /// landed since the last take, 0 for none; the rest are dropped with it.
    pub fn absorbed(&mut self, principal: [u8; PRINCIPAL]) -> u64 {
        std::mem::take(&mut self.frames.absorbed)
            .get(&principal)
            .copied()
            .unwrap_or_default()
    }
}
