//! Minting, stamping and sending the own records.

use std::rc::Rc;

use rustc_hash::FxHashSet;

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

use super::{Containers, UNINDEXED};

impl Containers {
    /// docs/spec/sync/peers.yaml, Indexed: member `place`'s writer of tie `tie` holds `index` in
    /// the field's dictionary, so every record naming it by its slot's index names it by `index`
    /// instead, as the deployment's chunks do, and the view is renamed where it stands. Another
    /// writer of the same place keeps its own slot.
    pub fn index(&mut self, place: u32, tie: Tie, index: u32) -> Result<(), StorageError> {
        if self.session == Some(place) && tie == self.tie {
            if self.own.is_none() {
                self.owned(index)?;
            }
            return Ok(());
        }
        let slot = self.slot_of((place, tie))?;
        self.slotted(slot, index);
        Ok(())
    }

    /// Slot `slot`'s writer holds `index`: every record and the view name it so.
    pub(super) fn slotted(&mut self, slot: u32, index: u32) {
        if self.indexes.insert(slot, index) == Some(index) {
            return;
        }
        let ready = self.ready();
        self.reindex(slot, index);
        self.rename(ready, session::index(slot), index);
    }

    /// This writer holds `own` in the field's dictionary, given by its first landing: the index
    /// the view held its keys and ids under, its slot's in a session or `UNINDEXED` with none, is
    /// renamed where the view holds it (Indexed).
    pub(super) fn owned(&mut self, own: u32) -> Result<(), StorageError> {
        let ready = self.ready();
        self.own = Some(own);
        let from = match self.own_slot()? {
            Some(slot) => {
                self.indexes.insert(slot, own);
                self.reindex(slot, own);
                session::index(slot)
            }
            None => UNINDEXED,
        };
        self.rename(ready, from, own);
        Ok(())
    }

    /// Every record naming slot `slot` by its index names it by `index`.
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

    /// Whether the view stands folded with every move under it, as a naming renames it; a stale
    /// view folds every record again for its own cause.
    pub(super) fn ready(&mut self) -> bool {
        !self.stale && self.fresh().is_ok()
    }

    /// The view's writer index `from` put as `to` where it stands ([`Containers::renamed`]) when
    /// it was `ready`; a rename that fails leaves it to fold every record again.
    pub(super) fn rename(&mut self, ready: bool, from: u32, to: u32) {
        self.unkeep();
        if ready && self.renamed(from, to).is_err() {
            self.stale = true;
            self.naming = true;
        }
    }

    /// Whether member `place`'s writer of tie `tie` holds an index in the field's dictionary here
    /// (docs/spec/sync/peers.yaml, Indexed).
    #[must_use]
    pub fn indexed(&self, place: u32, tie: Tie) -> bool {
        self.members
            .find((place, tie))
            .is_some_and(|slot| self.indexes.contains_key(&slot))
    }

    /// C2 for a field whose records are keyed when written: the first `limit` unsent records,
    /// in counter order, are minted, each local one now; answers those it minted now.
    pub fn mint(&mut self, limit: usize) -> Vec<i64> {
        let mut minted = Vec::new();
        let from = self.unsent();
        for (_, record) in self
            .records
            .range_mut(from..)
            .filter(|(_, record)| record.phase != Phase::Sent)
            .take(limit)
        {
            if record.phase == Phase::Local {
                record.phase = Phase::Minted;
                minted.push(record.counter);
            }
        }
        self.unsaved_records
            .extend(minted.iter().copied().map(Dot::own));
        minted
    }

    /// The first record not on the wire, the bound moved past every record sent since: each
    /// record is stepped over once, until one before the bound leaves the wire again.
    pub(super) fn unsent(&mut self) -> i64 {
        let mut stepped = 0;
        let first = self
            .records
            .range(self.unsent..)
            .inspect(|_| stepped += 1)
            .find(|(_, record)| record.phase != Phase::Sent)
            .map_or(self.counter + 1, |(counter, _)| *counter);
        self.folds.stepped += stepped;
        self.unsent = first;
        first
    }

    /// The records `minted` name the writer whose call carries them and the pair they keyed
    /// against.
    pub fn stamp(&mut self, minted: &[i64], writer: Writer, pair: Pair) {
        for counter in minted {
            if let Some(record) = self.records.get_mut(counter) {
                record.writer = Some(writer);
                record.pair = pair;
                self.unsaved_records.push(Dot::own(*counter));
            }
        }
    }

    /// C3: how many of the minted unsent records, in counter order, one call carries: the longest
    /// prefix whose rows fit `bound` bytes. A record alone past it is refused.
    pub fn size(&self, bound: usize) -> Result<usize, StorageError> {
        let mut bytes = 0;
        let mut taken = 0;
        for (_, record) in self.records.range(self.unsent..) {
            match record.phase {
                Phase::Sent => continue,
                Phase::Local => break,
                Phase::Minted => {}
            }
            let row = record.row(self.tie)?.len() + crate::held::call::RECORD_FRAME;
            if bytes + row > bound {
                if taken == 0 {
                    return Err(crate::held::call::oversized(row, bound));
                }
                break;
            }
            bytes += row;
            taken += 1;
        }
        Ok(taken)
    }

    /// The first `count` minted records go on the wire: their ops, in counter order.
    pub fn send(&mut self, count: usize) -> Vec<(i64, Vec<Edited>)> {
        let mut out = Vec::new();
        let from = self.unsent();
        for (_, record) in self.records.range_mut(from..) {
            if out.len() == count || record.phase == Phase::Local {
                break;
            }
            if record.phase == Phase::Sent {
                continue;
            }
            record.phase = Phase::Sent;
            out.push((record.counter, record.edits.clone()));
        }
        out
    }

    /// A record on the wire the deployment answered not run, or whose call closed: it leads the
    /// next call byte for byte.
    pub fn keep(&mut self, counter: i64) {
        if let Some(record) = self.records.get_mut(&counter)
            && record.phase == Phase::Sent
        {
            self.unsent = self.unsent.min(counter);
            record.phase = Phase::Minted;
        }
    }

    /// C6: a minted record the deployment never logged goes back to local, for the next call to
    /// mint under the writer it carries. Its ops were keyed when written, under the keys and ids
    /// its fold holds in the view, so they stay.
    pub fn release(&mut self, counter: i64) {
        if let Some(record) = self.records.get_mut(&counter)
            && record.phase != Phase::Local
        {
            self.unsent = self.unsent.min(counter);
            record.phase = Phase::Local;
            record.writer = None;
            record.pair = Pair::default();
            self.unsaved_records.push(Dot::own(counter));
        }
    }

    /// The writer this device writes under from now on (docs/spec/sync/reclaim.yaml, Owners): one
    /// other than the current one succeeds it, the current one retiring with every record the
    /// field holds of it, which keep their keys, ids and tie, or, holding none, while the head
    /// holds its items under an index no answer named; its items in the view go under a
    /// held index of their own until the dictionary names it, where they stand, and the head's
    /// documents naming its unnamed index are renamed to that held index (`rename_head`). No
    /// record moves.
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
                        self.stale = true;
                    }
                }
                self.owners.writer = Some(writer);
                self.own = None;
                self.unsaved_owners = true;
            }
            None => {
                self.owners.writer = Some(writer);
                self.unsaved_owners = true;
            }
        }
        self.tie = writer.tie();
        self.own_slot().map(drop)
    }

    /// The records pending now were folded over another log than the one landing: one born from
    /// another value than their seed's (docs/spec/fields/log.yaml, Unlanded), whose documents
    /// share the seed's incarnation numbers but none of their content, or a retired writer's,
    /// which can hold its records a power cut took back from this device and no pending record
    /// holds (docs/spec/sync/reclaim.yaml, Owners). Each of them leaving folds the view again
    /// whole, never as the names it touched.
    pub const fn whole(&mut self) {
        self.unfolded = self.sequence;
    }

    /// docs/spec/sync/peers.yaml, Indexed: a writer of this device's holds `index` in the field's
    /// dictionary, as a chunk answer asked as it or a status of it names: a retired one's items
    /// held under its held index take `index`, in every record naming them, those its retained
    /// landings folded among them, and in the head, the view folded again over it.
    pub fn named_as(&mut self, writer: Writer, index: u32) -> Result<(), StorageError> {
        if self.owners.writer == Some(writer) {
            if self.own.is_none() {
                self.owned(index)?;
            }
            return Ok(());
        }
        let Some(retired) = self.owners.named(writer) else {
            return Ok(());
        };
        if retired.index.is_some() {
            return Ok(());
        }
        let held = retired.held;
        retired.index = Some(index);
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
            self.stale = true;
        }
        Ok(())
    }

    /// The retired writers none of whose records the field holds leave it once a dictionary named
    /// them, or a status showed none will ([`crate::held::Field::unlisted`]). A named one stays
    /// spent, so a member's frame naming its items by this member's place and its tie reads them
    /// under that index ([`Containers::member_index`]).
    pub(super) fn retire_spent(&mut self) {
        let mut floors = Vec::with_capacity(self.owners.retired.len());
        let mut floor = i64::MIN;
        for retired in &self.owners.retired {
            floors.push(floor);
            floor = retired.through;
        }
        let records = &self.records;
        let left = self.owners.spend(&|at, retired| {
            let from = floors.get(at).copied().unwrap_or(i64::MIN);
            retired.index.is_none()
                || records
                    .range(from.saturating_add(1)..=retired.through)
                    .next()
                    .is_some()
        });
        self.unsaved_owners |= left;
    }

    /// The retired writer `writer` leaves ([`crate::held::Field::unlisted`]).
    pub(crate) fn unlist(&mut self, writer: Writer) {
        self.unsaved_owners |= self.owners.spend(&|_, retired| retired.writer != writer);
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: each item id an unsent own record minted under the
    /// retired writer's index `own` put under its own writer's name (`Who::OWN`) wherever an
    /// unsent record names it; an item a logged record minted keeps the index the deployment
    /// holds it under.
    pub(super) fn unname(&mut self, own: u32, past: i64) {
        let index = Who::Index(own);
        let mut minted = FxHashSet::default();
        for record in self
            .records
            .range(past.saturating_add(1)..)
            .map(|(_, record)| record)
            .filter(|record| record.phase == Phase::Local)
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
            .filter(|record| record.phase == Phase::Local)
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
        self.stale |= moved;
    }

    /// The view as it showed once the record `counter` was written: the head taken back over
    /// every landing since, and over it the own records through `counter`, pending or left since,
    /// and the placed ones the view held then.
    // docs/spec/mutations/revisions.yaml, Shown
    pub fn image(&mut self, counter: i64) -> Result<Value, StorageError> {
        self.fresh()?;
        let at = self
            .records
            .get(&counter)
            .map(|record| record.sequence)
            .ok_or_else(|| lost("record"))?;
        let (base, _) = self.taken(at, &|record| match record.author {
            None => record.counter <= counter,
            Some(_) => record.sequence <= at,
        })?;
        fold::render(&self.kind, &self.over(Some(&base))).map_err(crate::fields::engine)
    }
}

/// Each item id `op` names put through `id`.
fn ids(op: &mut Op, id: &mut dyn FnMut(&mut ItemId)) {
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
        Op::Drop { id: item }
        | Op::Set { id: item, .. }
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
