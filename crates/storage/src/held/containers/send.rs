//! docs/spec/fields/held.yaml, Minted

use std::collections::BTreeSet;
use std::ops::Bound;
use std::rc::Rc;

use rustc_hash::FxHashSet;

use super::Refold;
use crate::error::StorageError;
use crate::held::record::{Dot, Pair, Phase};
use crate::held::session;
use crate::held::view::lost;
use sequence::Writer;
use sequence::chunk::fold::{self, Edited};
use sequence::chunk::items::ItemId;
use sequence::chunk::key::{Author, Tie, Who};
use sequence::chunk::op::Op;
use value::Value;

use super::{Base, Containers, Rank, UNINDEXED};

impl Containers {
    /// docs/spec/sync/peers.yaml, Indexed
    pub fn index(&mut self, place: u32, tie: Tie, index: u32) -> Result<(), StorageError> {
        let slot = self.slot_of((place, tie))?;
        self.slotted(slot, index);
        Ok(())
    }

    pub(super) fn slotted(&mut self, slot: u32, index: u32) {
        if self.indexes.insert(slot, index) == Some(index) {
            return;
        }
        let ready = self.ready();
        self.reindex(slot, index);
        self.rename(ready, session::index(slot), index);
    }

    /// docs/spec/sync/reclaim.yaml, Ahead
    pub fn copied(&mut self, folded: i64, index: Option<u32>) {
        self.counter = self.counter.max(folded);
        if let Some(index) = index.or(self.own) {
            self.copied = Some(index);
            self.own = self.own.filter(|own| *own != index);
            self.unsaved_owners = true;
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub(super) fn owned(&mut self, own: u32) {
        if self.copied == Some(own) {
            return;
        }
        let ready = self.ready();
        self.own = Some(own);
        self.rename(ready, UNINDEXED, own);
    }

    pub(super) fn reindex(&mut self, slot: u32, index: u32) {
        self.unkeep();
        for record in self.records.values_mut().chain(self.foreign.values_mut()) {
            let mut renamed = false;
            for edited in &mut record.edits {
                renamed |= session::indexed(&mut edited.ops, slot, index);
            }
            if renamed {
                self.unsaved_records.push(record.dot());
            }
        }
    }

    pub(super) fn ready(&mut self) -> bool {
        !self.refold.stale() && self.fresh().is_ok()
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub(super) fn rename(&mut self, ready: bool, from: u32, to: u32) {
        self.unkeep();
        self.readdress(from, to);
        if ready && self.renamed(from, to).is_err() {
            self.refold = Refold::Renamed;
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed
    #[must_use]
    pub fn indexed(&self, place: u32, tie: Tie) -> bool {
        self.members
            .find((place, tie))
            .is_some_and(|slot| self.indexes.contains_key(&slot))
    }

    /// docs/spec/fields/held.yaml, Minted
    pub fn mint(&mut self, from: i64, limit: usize) -> Vec<i64> {
        let mut minted = Vec::new();
        let from = self.unsent().max(from);
        for (_, record) in self
            .records
            .range_mut(from..)
            .filter(|(_, record)| record.stage.phase() != Phase::Sent)
            .take(limit)
        {
            if record.stage.phase() == Phase::Local {
                record.stage.mint();
                minted.push(record.counter);
            }
        }
        self.unsaved_records
            .extend(minted.iter().copied().map(Dot::own));
        minted
    }

    /// docs/spec/fields/held.yaml, Stepped
    pub(super) fn unsent(&mut self) -> i64 {
        let mut stepped = 0;
        let first = self
            .records
            .range(self.unsent..)
            .inspect(|_| stepped += 1)
            .find(|(_, record)| record.stage.phase() != Phase::Sent)
            .map_or(self.counter + 1, |(counter, _)| *counter);
        self.folds.stepped += stepped;
        self.unsent = first;
        first
    }

    /// docs/spec/mutations/revisions.yaml, Patch
    pub fn stamp(&mut self, minted: &[i64], writer: Writer, pair: Pair) {
        for counter in minted {
            if let Some(record) = self.records.get_mut(*counter) {
                record.writer = Some(writer);
                record.pair = record.pair.minted(pair);
                self.unsaved_records.push(Dot::own(*counter));
            }
        }
    }

    pub fn send(&mut self, count: usize) -> Vec<(i64, Vec<Edited>)> {
        let mut out = Vec::new();
        let from = self.unsent();
        for (_, record) in self.records.range_mut(from..) {
            if out.len() == count || record.stage.phase() == Phase::Local {
                break;
            }
            if record.stage.phase() == Phase::Sent {
                continue;
            }
            record.stage.send();
            out.push((record.counter, record.edits.clone()));
        }
        out
    }

    /// docs/spec/fields/held.yaml, Reissued
    pub fn keep(&mut self, counter: i64) {
        if let Some(record) = self.records.get_mut(counter)
            && record.stage.phase() == Phase::Sent
        {
            self.unsent = self.unsent.min(counter);
            record.stage.mint();
        }
    }

    /// docs/spec/fields/held.yaml, Released
    pub fn release(&mut self, counter: i64) {
        if let Some(record) = self.records.get_mut(counter)
            && record.stage.phase() != Phase::Local
        {
            self.unsent = self.unsent.min(counter);
            record.stage.release();
            record.writer = None;
            record.pair = Pair::default();
            self.unsaved_records.push(Dot::own(counter));
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn write_as(&mut self, writer: Writer) -> Result<(), StorageError> {
        match self.owners.writer {
            Some(current) if current == writer => {}
            Some(_) => {
                let ours = self
                    .records
                    .keys()
                    .next_back()
                    .is_some_and(|last| self.owners.of(*last).is_none())
                    || self.own.is_none() && self.heads(self.own_index());
                if ours {
                    let held = self.own_index();
                    if let Some(retired) = self.owners.retire(self.own, self.counter, self.offs)?
                        && self.own.is_none()
                        && self.rename_head(held, retired.held).is_err()
                    {
                        self.refold.mark(true);
                    }
                }
                self.owners.writer = Some(writer);
                self.own = None;
                self.copied = None;
                self.unsaved_owners = true;
            }
            None => {
                self.owners.writer = Some(writer);
                self.unsaved_owners = true;
            }
        }
        self.tie = writer.tie();
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Rekeyed; docs/spec/sync/reclaim.yaml, Owners
    pub const fn whole(&mut self) {
        self.unfolded = self.sequence;
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn named_as(&mut self, writer: Writer, index: u32) -> Result<(), StorageError> {
        if self.owners.writer == Some(writer) {
            if self.own.is_none() {
                self.owned(index);
            }
            return Ok(());
        }
        let Some(retired) = self.owners.name(writer, index) else {
            return Ok(());
        };
        let held = retired.held;
        self.unsaved_owners = true;
        self.unkeep();
        for record in self.records.values_mut().chain(self.foreign.values_mut()) {
            let mut renamed = false;
            for edited in &mut record.edits {
                renamed |= session::moved(&mut edited.ops, held, index);
            }
            if renamed {
                self.unsaved_records.push(record.dot());
            }
        }
        for (sequence, landing) in &mut self.retained {
            let mut renamed = false;
            for record in &mut landing.folded {
                for edited in &mut Rc::make_mut(record).edits {
                    renamed |= session::moved(&mut edited.ops, held, index);
                }
            }
            if renamed {
                self.unsaved_landings.insert(*sequence);
            }
        }
        if self.rename_head(held, index).is_err() {
            self.refold.mark(true);
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub(super) fn retire_spent(&mut self) {
        let records = &self.records;
        let left = self.owners.retire_unheld(
            self.unsaved_records
                .iter()
                .filter(|dot| dot.place == crate::held::record::Place::Own)
                .map(|dot| dot.counter),
            &|from, through| records.range(from..=through).next().is_some(),
        );
        self.unsaved_owners |= left;
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub(crate) fn unlist(&mut self, writer: Writer) {
        self.unsaved_owners |= self.owners.spend(writer);
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(super) fn unname(&mut self, own: u32, past: i64) {
        let index = Who::Index(own);
        let mut minted = FxHashSet::default();
        for record in self
            .records
            .range(past.saturating_add(1)..)
            .map(|(_, record)| record)
            .filter(|record| record.stage.phase() == Phase::Local)
        {
            for op in record.edits.iter().flat_map(|edited| &edited.ops) {
                if let Op::Put { items, .. } | Op::Nest { items, .. } = op {
                    minted.extend(
                        items
                            .iter()
                            .filter(|item| item.id.author.who() == index)
                            .map(|item| item.id.counter),
                    );
                }
            }
        }
        if minted.is_empty() {
            return;
        }
        let mut moved = false;
        for record in self
            .records
            .range_mut(past.saturating_add(1)..)
            .map(|(_, record)| record)
            .filter(|record| record.stage.phase() == Phase::Local)
        {
            let mut renamed = false;
            for op in record.edits.iter_mut().flat_map(|edited| &mut edited.ops) {
                ids(op, &mut |id| {
                    let own = id.author.who() == index && minted.contains(&id.counter);
                    if own {
                        id.author = Author::new(Who::OWN, id.author.minter());
                    }
                    renamed |= own;
                });
            }
            if renamed {
                self.unsaved_records.push(Dot::own(record.counter));
            }
            moved |= renamed;
        }
        self.refold.mark(moved);
    }

    /// docs/spec/mutations/revisions.yaml, Shown
    pub fn image(&mut self, counter: i64) -> Result<Value, StorageError> {
        self.images(&[counter])?.pop().ok_or_else(|| lost("record"))
    }

    /// docs/spec/mutations/revisions.yaml, Shown; docs/spec/fields/base.yaml, Device
    pub fn images(&mut self, counters: &[i64]) -> Result<Vec<Value>, StorageError> {
        self.fresh()?;
        let mut images = Vec::with_capacity(counters.len());
        let elsewhere: BTreeSet<u64> = self
            .foreign
            .values()
            .chain(
                self.retained
                    .values()
                    .flat_map(|landing| landing.folded.iter().map(|record| &**record)),
            )
            .map(|each| each.sequence)
            .collect();
        let mut below: Option<(u64, i64, Option<Rank>, Base)> = None;
        for &counter in counters {
            let at = self
                .records
                .get(&counter)
                .map(|record| record.sequence)
                .ok_or_else(|| lost("record"))?;
            let extended = match &mut below {
                Some((was, after, last, base))
                    if *was <= at && {
                        let since = (Bound::Excluded(*was), Bound::Included(at));
                        elsewhere.range(since).next().is_none()
                            && self.retained.range(since).next().is_none()
                    } =>
                {
                    *was = at;
                    let laid = (Bound::Excluded(*after), Bound::Included(counter));
                    *after = counter;
                    let mut laid = self.records.range(laid).map(|(_, record)| (record, true));
                    self.extend_by(base, last, &mut laid)?
                }
                _ => false,
            };
            if !extended {
                let (base, last) = self.taken(at, &|record| match record.author {
                    None => record.counter <= counter,
                    Some(_) => record.sequence <= at,
                })?;
                below = Some((at, counter, last, base));
            }
            let base = below.as_ref().map(|(.., base)| base);
            let image = fold::render(&self.kind, &self.over(base));
            images.push(image.map_err(crate::fields::engine)?);
        }
        Ok(images)
    }
}

pub(super) fn ids(op: &mut Op, id: &mut dyn FnMut(&mut ItemId)) {
    match op {
        Op::Put { items, .. } => {
            for item in items {
                id(&mut item.id);
            }
        }
        Op::Nest { parent, items, .. } => {
            if let Some(parent) = parent {
                id(parent);
            }
            for item in items {
                id(&mut item.id);
            }
        }
        Op::Drop { items } => items.each(id),
        Op::Set { id: item, .. }
        | Op::Move { id: item, .. }
        | Op::Keyed {
            item: Some(item), ..
        } => id(item),
        Op::Hang {
            id: item, parent, ..
        } => {
            id(item);
            if let Some(parent) = parent {
                id(parent);
            }
        }
        Op::Insert { .. } | Op::Delete { .. } | Op::Mark { .. } | Op::Keyed { item: None, .. } => {}
        Op::Ahead(inner) => ids(inner, id),
    }
}
