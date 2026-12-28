//! docs/spec/fields/base.yaml, Device

use crate::error::StorageError;
use crate::held::fine::Lookup;
use crate::held::flush::{Doc, relaid};
use crate::held::record::{Mutation, Pair, Phase, Version};
use crate::held::view::lost;
use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{self, Content, Doc as Read, Edited};
use sequence::chunk::items::{Ids, Item, ItemId};
use sequence::chunk::key::{Author, Inc, Minter, Run, Tie, Who};
use sequence::chunk::keyed::Slots;
use sequence::chunk::map::Map;
use sequence::chunk::op::Op;
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Span, count};
use sequence::chunk::values::Valued;
use sequence::{Kind, Writer};
use std::collections::VecDeque;
use value::Value;

use super::rekey::{Rekey, Theirs};

/// docs/spec/fields/log.yaml, Sown
type Seeded = (Option<super::Origin>, Vec<(Vec<String>, super::Head)>);
use super::{
    Containers, Docs, Draft, Head, Landed, Layer, Retired, Seed, Traces, itemized, undeclared,
};
use crate::held::align::Snakes;

impl Containers {
    /// docs/spec/fields/base.yaml, Device
    pub fn write(
        &mut self,
        written: &Value,
        version: u64,
        client: u32,
        mutation: Mutation,
    ) -> Result<Option<i64>, StorageError> {
        let edits = self.edits(written, version, client)?;
        if edits.is_empty() {
            return Ok(None);
        }
        self.commit(edits, client, mutation).map(Some)
    }

    /// docs/spec/fields/log.yaml, Removed
    pub fn commit(
        &mut self,
        edits: Vec<Edited>,
        client: u32,
        mutation: Mutation,
    ) -> Result<i64, StorageError> {
        self.counter += 1;
        let counter = self.counter;
        if let Some(refused) = self.lay(Draft::new(counter, mutation, client, 0, edits))? {
            self.counter -= 1;
            return Err(refused);
        }
        Ok(self.counter)
    }

    /// docs/spec/fields/log.yaml, Reseeded
    fn lay(&mut self, mut record: Draft) -> Result<Option<StorageError>, StorageError> {
        self.sequence += 1;
        record.sequence = self.sequence;
        self.spell_unindexed(&mut record.edits);
        self.fresh()?;
        self.hold_edits(&record)?;
        self.restate(&mut record)?;
        let mut view = std::mem::take(&mut self.view);
        let mut traced = self.traces.take().unwrap_or_default();
        let folded = self.fold_into(
            &Layer::new(),
            &Layer::new(),
            &mut view,
            &[&record],
            &mut traced,
        );
        self.view = view;
        self.refold.mark(folded.is_err());
        if let Some(refused) = folded? {
            self.sequence -= 1;
            self.dirty.extend(
                traced
                    .docs
                    .into_iter()
                    .filter(|(_, _, doc)| Lookup::decode(doc).is_none())
                    .map(|(_, at, doc)| (at, doc)),
            );
            return Ok(Some(refused));
        }
        let dot = record.dot();
        self.ranks.insert((self.rank(&record), dot));
        self.folds.records += 1;
        self.unsaved_records.push(dot);
        self.records.place(record);
        self.note(&traced);
        self.recycle(traced);
        Ok(None)
    }

    /// docs/spec/mutations/admission.yaml, Reminted
    pub fn reminted(&mut self, counter: i64, mut rows: Vec<Edited>) -> Result<(), StorageError> {
        let record = self.records.get(&counter).ok_or_else(|| lost("record"))?;
        respelled(&mut rows, &record.edits);
        let mut keys: FxHashMap<(Vec<String>, Run, i64), (Run, i64)> = FxHashMap::default();
        let mut ids: FxHashMap<ItemId, ItemId> = FxHashMap::default();
        for edited in &record.edits {
            let theirs: Vec<&Edited> = rows
                .iter()
                .filter(|row| row.address == edited.address)
                .collect();
            let (mine, minted) = placed(std::slice::from_ref(&edited));
            let (logged, named) = placed(&theirs);
            for ((run, off), to) in mine.into_iter().zip(logged) {
                keys.insert((edited.address.clone(), run, off), to);
            }
            ids.extend(minted.into_iter().zip(named));
        }
        let later: Vec<i64> = self
            .records
            .range(counter.saturating_add(1)..)
            .map(|(later, _)| *later)
            .collect();
        for later in later {
            let draft = self.records.get_mut(later).ok_or_else(|| lost("record"))?;
            for edited in &mut draft.edits {
                let address = edited.address.clone();
                for op in &mut edited.ops {
                    renamed(
                        op,
                        &|run, off| keys.get(&(address.clone(), Run::clone(run), off)).cloned(),
                        &ids,
                    );
                }
            }
            self.unsaved_records.push(draft.dot());
        }
        let draft = self
            .records
            .get_mut(counter)
            .ok_or_else(|| lost("record"))?;
        draft.edits = rows;
        self.unsaved_records.push(draft.dot());
        self.refold.mark(true);
        let later: Vec<i64> = self
            .records
            .range(counter.saturating_add(1)..)
            .map(|(later, _)| *later)
            .collect();
        for later in later {
            self.release(later);
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Sown
    pub(crate) fn stand(&mut self) {
        if self.seed == Seed::Own {
            self.seed = Seed::Stood;
        }
    }

    /// docs/spec/fields/log.yaml, Sown
    #[must_use]
    pub const fn seeded(&self) -> bool {
        matches!(self.seed, Seed::Own)
    }

    /// docs/spec/fields/log.yaml, Rekeyed; docs/spec/fields/kinds.yaml, Commands
    pub fn reseed(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
        (foreign, seeded, carried): (bool, Option<Version>, bool),
    ) -> Result<Vec<Unkeyed>, StorageError> {
        self.stand();
        if foreign {
            self.whole();
        }
        let held = self.own_index();
        let heads = self.unanswered(heads)?;
        self.rekeyed(heads, own, (foreign, None, carried), seeded, &|_| held)
    }

    /// docs/spec/fields/log.yaml, Reseeded
    fn unanswered(
        &self,
        mut heads: Vec<(Vec<String>, Head)>,
    ) -> Result<Vec<(Vec<String>, Head)>, StorageError> {
        let answered: FxHashSet<&[String]> = heads
            .iter()
            .map(|(address, _)| address.as_slice())
            .collect();
        let blanks = self
            .containers
            .values()
            .filter(|held| {
                itemized(&held.address)
                    && !answered.contains(held.address.as_slice())
                    && held
                        .head
                        .router
                        .entries()
                        .iter()
                        .all(|entry| entry.inc <= self.floor)
            })
            .map(|held| {
                let blank = Docs::floored(held.content, self.floor)?;
                Ok((held.address.clone(), blank.answered(Vec::new())))
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        heads.extend(blanks);
        Ok(heads)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate, Owners
    pub fn rotate(&mut self, fresh: Writer) -> Result<Vec<Unkeyed>, StorageError> {
        let mut held = self.own_index();
        let answered = self
            .records
            .values()
            .filter(|record| record.stage.landed())
            .map(|record| record.counter)
            .max();
        let own = self.own.take();
        if self.owners.writer != Some(fresh)
            && let Some(through) = answered
        {
            let ready = self.ready();
            match self.owners.retire(own, through, self.offs) {
                Ok(Some(retired)) => {
                    if own.is_none() {
                        self.rename(ready, held, retired.held);
                    }
                    held = retired.holds();
                }
                Ok(None) => {}
                Err(refusal) => {
                    self.own = own;
                    return Err(refusal);
                }
            }
        }
        if let Some(own) = own {
            self.unname(own, answered.unwrap_or(i64::MIN));
        }
        self.owners.writer = Some(fresh);
        self.copied = None;
        self.tie = fresh.tie();
        self.unsaved_owners = true;
        if !self
            .records
            .values()
            .any(|record| record.stage.phase() == Phase::Local)
        {
            return Ok(Vec::new());
        }
        self.rekeyed(Vec::new(), None, (false, None, false), None, &|_| held)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn retake(&mut self, through: i64) -> Result<Vec<Unkeyed>, StorageError> {
        let Some(retired) = self.owners.retake(through) else {
            return Ok(Vec::new());
        };
        let (last, from, index) = (retired.through, retired.holds(), retired.index);
        self.unsaved_owners = true;
        if let Some(index) = index {
            self.unname(index, through);
        }
        if !self
            .records
            .range(through.saturating_add(1)..=last)
            .any(|(_, record)| record.stage.phase() == Phase::Local)
        {
            return Ok(Vec::new());
        }
        let own = self.own_index();
        let held = |counter: i64| {
            if counter > through && counter <= last {
                from
            } else {
                own
            }
        };
        self.rekeyed(Vec::new(), None, (false, None, false), None, &held)
    }

    fn holding(&self, counter: i64, held: &dyn Fn(i64) -> u32) -> u32 {
        self.owners
            .of(counter)
            .map_or_else(|| held(counter), Retired::holds)
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    fn kept(&self, rekeyed: &[i64], held: &dyn Fn(i64) -> u32) -> Vec<(&Draft, u32)> {
        self.records
            .values()
            .filter(|record| !rekeyed.contains(&record.counter))
            .map(|record| (record, self.holding(record.counter, held)))
            .collect()
    }

    /// docs/spec/fields/log.yaml, Reseeded
    fn rekeyed(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
        (foreign, bare, carried): (bool, Option<(u32, u32)>, bool),
        seeded: Option<Version>,
        held: &dyn Fn(i64) -> u32,
    ) -> Result<Vec<Unkeyed>, StorageError> {
        let unsent: Vec<i64> = self
            .records
            .values()
            .filter(|record| record.stage.phase() != Phase::Sent || record.pair.replaced(seeded))
            .map(|record| record.counter)
            .collect();
        if unsent.is_empty() {
            self.replace(heads, own, (true, carried, foreign))?;
            self.refold.mark(foreign);
            return Ok(Vec::new());
        }
        if self.own.is_none()
            && let Some(own) = own
        {
            self.owned(own);
        }
        // docs/spec/fields/base.yaml, Restart
        let floor = self.floor();
        let shown = self.based(floor, 0)?;
        let records = unsent
            .iter()
            .map(|counter| {
                let record = self.records.get(counter).ok_or_else(|| lost("record"))?;
                let held = self.holding(*counter, held);
                Ok((record, held, self.author_of(*counter)))
            })
            .collect::<Result<Vec<(&Draft, u32, (Author, Tie))>, StorageError>>()?;
        let kept = self.kept(&unsent, held);
        let mut snakes = Snakes::default();
        let theirs = Theirs {
            heads: &heads,
            foreign,
            bare,
        };
        #[cfg(feature = "counters")]
        let mapping = crate::Phase::enter("reseed: map");
        let rekey = Rekey::new(self, &theirs, &records, &kept, &mut snakes);
        #[cfg(feature = "counters")]
        drop(mapping);
        let Snakes { counted, .. } = snakes;
        let mut rekey = rekey?;
        #[cfg(feature = "counters")]
        let rewriting = crate::Phase::enter("reseed: rewrite");
        let mut offs = self.offs;
        let mut rewritten = Vec::with_capacity(records.len());
        let mut refused = Vec::new();
        for (at, (record, held, author)) in records.iter().enumerate() {
            match rekey.record(record, (*held, *author), &mut offs) {
                Ok(edits) => rewritten.push((at, edits)),
                Err(refusal) => refused.push((at, refusal)),
            }
        }
        drop(rekey);
        self.offs = offs;
        counted.add(&mut self.folds);
        let seed = self.containers.clone();
        let taken = self.untaken(&unsent)?;
        #[cfg(feature = "counters")]
        drop(rewriting);
        self.refold.mark(true);
        #[cfg(feature = "counters")]
        let _jumping = crate::Phase::enter("reseed: jump");
        self.replace(heads, own, (true, carried, foreign))?;
        let after = self.retained.split_off(&(self.sequence + 1));
        let behind = std::mem::replace(&mut self.retained, after);
        self.unsaved_landings.extend(behind.into_keys());
        #[cfg(feature = "counters")]
        let _laying = crate::Phase::enter("reseed: lay");
        let mut broke: Option<StorageError> = None;
        for (at, edits) in rewritten {
            let record = taken.get(at).ok_or_else(|| lost("record"))?;
            let refusal = match &broke {
                Some(first) => Some(again(first)),
                None => self.lay(unminted(record.keyed(edits)))?,
            };
            if let Some(refusal) = refusal {
                broke.get_or_insert_with(|| again(&refusal));
                refused.push((at, refusal));
            }
        }
        if let (Some(low), Some(top)) = (taken.first(), taken.last()) {
            let resolved = self.records.settle(low.counter, top.counter);
            self.relent(resolved, true);
        }
        // docs/spec/fields/base.yaml, Restart
        if self.read()? != shown {
            self.rekeyed_carried = self.sequence;
        }
        if refused.is_empty() {
            return Ok(Vec::new());
        }
        #[cfg(feature = "counters")]
        let _unkeying = crate::Phase::enter("reseed: unkeyed");
        refused.sort_by_key(|(at, _)| *at);
        let mut before = Self::empty(self.kind.clone())?;
        before.floored(self.floor)?;
        before.hold(seed);
        before.own = self.own;
        before.tie = self.tie;
        before.owners = self.owners.clone();
        before.unkeyed(&taken.iter().collect::<Vec<&Draft>>(), refused)
    }

    /// docs/spec/fields/log.yaml, Reseeded
    fn untaken(&mut self, unsent: &[i64]) -> Result<Vec<Draft>, StorageError> {
        let taken = self.records.take(unsent);
        if taken.len() != unsent.len() {
            return Err(lost("record"));
        }
        let taken = taken
            .into_iter()
            .map(|(record, rank)| {
                let dot = record.dot();
                self.unnote(dot);
                self.ranks.remove(&(rank, dot));
                self.unsaved_records.push(dot);
                record
            })
            .collect();
        Ok(taken)
    }

    /// docs/spec/fields/log.yaml, Rekeyed
    fn reseeded(&self, value: &Value) -> Result<Option<Seeded>, StorageError> {
        let first = Self::seed(self.kind.clone(), value)?;
        if first.raw.is_some() {
            return Ok(None);
        }
        let origin = first.origin;
        let addresses: Vec<Vec<String>> = first
            .containers
            .values()
            .map(|held| held.address.clone())
            .collect();
        let maps = vec![Vec::new(); addresses.len()];
        Ok(Some((origin, first.answered(addresses, maps)?)))
    }

    /// docs/spec/fields/log.yaml, Confirmed
    pub fn rebirth(
        &mut self,
        value: &Value,
        (own, bare): (Option<u32>, Option<(u32, u32)>),
    ) -> Result<(), StorageError> {
        let Some((origin, heads)) = self.reseeded(value)? else {
            return Ok(());
        };
        self.stand();
        self.replace(heads, own, (true, true, false))?;
        if let Some(bare) = bare {
            self.respell(bare);
        }
        self.origin = origin;
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Confirmed
    pub fn reborn(
        &mut self,
        value: &Value,
        (own, bare): (Option<u32>, Option<(u32, u32)>),
    ) -> Result<Vec<Unkeyed>, StorageError> {
        let Some((origin, heads)) = self.reseeded(value)? else {
            return Ok(Vec::new());
        };
        let held = self.own_index();
        self.stand();
        let unkeyed = self.rekeyed(heads, own, (false, bare, true), None, &|_| held)?;
        if let Some(bare) = bare {
            self.respell(bare);
        }
        self.origin = origin;
        Ok(unkeyed)
    }

    /// docs/spec/fields/log.yaml, Born
    pub fn reborn_spelled(
        &mut self,
        (own, bare): (Option<u32>, (u32, u32)),
    ) -> Result<Vec<Unkeyed>, StorageError> {
        let mut value =
            fold::render(&self.kind, &self.shown(&Layer::new())).map_err(crate::fields::engine)?;
        self.spell(&mut value, bare);
        self.reborn(&value, (own, Some(bare)))
    }

    /// docs/spec/fields/merge.yaml, Assigned
    pub fn respelled(
        &mut self,
        renamed: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Vec<Unkeyed>, StorageError> {
        match self.renamed_seed(renamed)? {
            Some(value) => self.reborn(&value, (None, None)),
            None => Ok(Vec::new()),
        }
    }

    /// docs/spec/fields/merge.yaml, Assigned
    pub fn respells(&self, minted: &dyn Fn(&str) -> bool) -> Result<bool, StorageError> {
        let renamed = self.renamed_seed(&|id| minted(id).then(|| id.to_owned()))?;
        Ok(renamed.is_some())
    }

    fn renamed_seed(
        &self,
        renamed: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<Value>, StorageError> {
        if !self.seeded() || self.raw.is_some() || self.origin.is_none_or(|origin| origin.named) {
            return Ok(None);
        }
        let mut value =
            fold::render(&self.kind, &self.shown(&Layer::new())).map_err(crate::fields::engine)?;
        Ok(value.rename(renamed).then_some(value))
    }

    /// docs/spec/fields/log.yaml, Unstarted
    fn respell(&mut self, (from, index): (u32, u32)) {
        if self.foreign.is_empty() {
            return;
        }
        let held: FxHashSet<ItemId> = self
            .containers
            .values()
            .flat_map(|held| held.head.chunks.values())
            .filter_map(|chunk| chunk.items.as_ref())
            .flat_map(|items| items.list.iter())
            .map(|item| item.id)
            .filter(|id| id.author.who() == Who::Index(index))
            .collect();
        let mut renamed = false;
        for record in self.foreign.values_mut() {
            let mut moved = false;
            for edited in &mut record.edits {
                for op in &mut edited.ops {
                    moved |= expected(op, &mut |id| match spelled(*id, (from, index)) {
                        Some(spelled) if held.contains(&spelled) => {
                            *id = spelled;
                            true
                        }
                        _ => false,
                    });
                }
            }
            if moved {
                self.unsaved_records.push(record.dot());
                renamed = true;
            }
        }
        if renamed {
            self.unkeep();
            self.refold.mark(true);
        }
    }

    /// docs/spec/fields/log.yaml, Born; docs/spec/sync/peers.yaml, Placed;
    /// docs/spec/sync/reclaim.yaml, Resent
    pub fn spell(&self, value: &mut Value, (from, index): (u32, u32)) {
        each_id_mut(&self.kind, value, &mut |text| {
            if let Some(id) = ItemId::decode(text)
                && let Some(spelled) = spelled(id, (from, index))
            {
                *text = spelled.text();
            }
        });
    }

    pub(super) fn names(&self, value: &Value) -> bool {
        let mut named = false;
        each_item(&self.kind, value, &mut |item| {
            named |= matches!(item.get("_id"), Some(Value::String(_)));
        });
        named
    }

    /// docs/spec/fields/merge.yaml, Born
    pub(super) fn adopting(
        &self,
        value: &Value,
        (tie, index): (Tie, u32),
        counter: &mut i64,
    ) -> Result<Vec<Edited>, StorageError> {
        let author = Author::device(Who::Index(index));
        fold::diff(
            &self.kind,
            &self.shown(&Layer::new()),
            value,
            (author, tie),
            counter,
            true,
        )
        .map_err(crate::fields::engine)
    }

    /// docs/spec/fields/kinds.yaml, Opaque, Values; docs/spec/fields/base.yaml, Device
    pub(in crate::held) fn named(
        &self,
        written: &Value,
        doc: &Value,
    ) -> Result<Option<Value>, StorageError> {
        if !self.records.is_empty() {
            return Ok(None);
        }
        let mut unnamed = false;
        each_item(&self.kind, written, &mut |item| {
            unnamed |= unnamed_object(item);
        });
        if !unnamed || !bare(&self.kind, doc) {
            return Ok(None);
        }
        let rendered =
            fold::render(&self.kind, &self.shown(&Layer::new())).map_err(crate::fields::engine)?;
        let mut out = written.clone();
        Ok(adopt(&self.kind, &mut out, doc, &rendered).then_some(out))
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub(super) fn followed(&self, written: &Value) -> Result<Option<Value>, StorageError> {
        let own = |held: u32| {
            held == super::UNINDEXED
                || held == self.own_index()
                || self.members.ties(held, self.tie)
                || self.owners.owns(held, self.members.tie(held))
        };
        let named = |text: &str| {
            ItemId::decode(text).filter(|id| {
                id.author.minter() == Minter::Device
                    && matches!(id.author.who(), Who::Index(held) if own(held))
            })
        };
        let mut moved = FxHashSet::default();
        each_item(&self.kind, written, &mut |item| {
            for key in ["_id", "parent"] {
                if let Some(Value::String(text)) = item.get(key)
                    && let Some(id) = named(text)
                    && Who::Index(
                        self.owners
                            .minter(id.counter)
                            .map_or_else(|| self.own_index(), Retired::holds),
                    ) != id.author.who()
                {
                    moved.insert(id.counter);
                }
            }
        });
        if moved.is_empty() {
            return Ok(None);
        }
        let rendered =
            fold::render(&self.kind, &self.shown(&self.view)).map_err(crate::fields::engine)?;
        let mut held = FxHashMap::default();
        each_item(&self.kind, &rendered, &mut |item| {
            if let Some(Value::String(text)) = item.get("_id")
                && let Some(id) = named(text)
                && moved.contains(&id.counter)
            {
                held.insert(id.counter, text.clone());
            }
        });
        let mut out = written.clone();
        each_id_mut(&self.kind, &mut out, &mut |text| {
            if let Some(id) = named(text)
                && let Some(now) = held.get(&id.counter)
            {
                now.clone_into(text);
            }
        });
        Ok(Some(out))
    }

    /// docs/spec/fields/log.yaml, Flipped
    fn unkeyed(
        &self,
        records: &[&Draft],
        refused: Vec<(usize, StorageError)>,
    ) -> Result<Vec<Unkeyed>, StorageError> {
        if refused.is_empty() {
            return Ok(Vec::new());
        }
        let mut over = Layer::new();
        let mut traced = Traces::default();
        let mut shown = Vec::with_capacity(records.len());
        for record in records {
            folded(self.fold_into(
                &Layer::new(),
                &Layer::new(),
                &mut over,
                &[*record],
                &mut traced,
            ))?;
            shown
                .push(fold::render(&self.kind, &self.shown(&over)).map_err(crate::fields::engine)?);
        }
        let mut out = Vec::with_capacity(refused.len());
        for (at, refusal) in refused {
            let record = records.get(at).ok_or_else(|| lost("record"))?;
            let shown = shown
                .get_mut(at)
                .map(|shown| std::mem::replace(shown, Value::Null))
                .ok_or_else(|| lost("record"))?;
            out.push(Unkeyed {
                counter: record.counter,
                mutation: record.mutation.clone(),
                shown,
                refusal,
            });
        }
        Ok(out)
    }

    fn answered(
        mut self,
        addresses: Vec<Vec<String>>,
        maps: Vec<Vec<Map>>,
    ) -> Result<Vec<(Vec<String>, Head)>, StorageError> {
        addresses
            .into_iter()
            .zip(maps)
            .map(|(address, maps)| {
                let at = self.slot(&address).ok_or_else(undeclared)?;
                let docs = std::mem::take(&mut self.at_mut(at)?.head);
                Ok((address, docs.answered(maps)))
            })
            .collect()
    }

    /// docs/spec/fields/log.yaml, Viewed; docs/spec/fields/log.yaml, Carried
    pub fn jump(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
        carried: bool,
    ) -> Result<(), StorageError> {
        self.replace(heads, own, (self.origin.is_some(), carried, false))
    }

    /// docs/spec/fields/base.yaml, Restart
    #[must_use]
    pub fn carries(&self, writers: impl IntoIterator<Item = Writer>) -> bool {
        writers
            .into_iter()
            .any(|writer| self.owners.writer != Some(writer) && !self.owners.retires(writer))
    }

    /// docs/spec/sync/link.yaml, Failed
    fn shelved(&self, address: &[String], head: &Head) -> Result<(), StorageError> {
        let unshelved = match self.content_at(address) {
            Some(Content::List | Content::Tree) => head.index.shelves().is_empty(),
            Some(Content::Keyed) => head.directory.shelves().is_empty(),
            Some(Content::Marks) => head.valued.shelves.is_empty(),
            Some(Content::Text) | None => false,
        };
        let unrouted = head
            .chunks
            .iter()
            .find(|chunk| !head.router.holds(chunk.inc));
        match (unshelved, unrouted) {
            (true, _) => Err(StorageError::undecoded(
                "a head's directory",
                "holds no shelf".to_owned(),
            )),
            (false, Some(chunk)) => Err(StorageError::undecoded(
                "a head's chunk",
                format!("incarnation {} its router does not rank", chunk.inc),
            )),
            (false, None) => Ok(()),
        }
    }

    /// docs/spec/fields/log.yaml, Viewed; docs/spec/fields/log.yaml, Carried
    // docs/spec/fields/log.yaml, Carried
    #[expect(
        clippy::too_many_lines,
        reason = "one pass over the four kinds of document a head carries, each kept beside its twin"
    )]
    fn replace(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
        (whole, carried, reseeded): (bool, bool, bool),
    ) -> Result<(), StorageError> {
        for (address, head) in &heads {
            self.shelved(address, head)?;
        }
        if self.own.is_none()
            && let Some(own) = own
        {
            self.owned(own);
        }
        self.sequence += 1;
        if carried {
            self.carried = self.sequence;
        }
        self.unkeep();
        let mut landing = Landed::default();
        for (address, head) in heads {
            let at = self.hold_at(&address)?;
            let held = self
                .containers
                .get_mut(&at)
                .ok_or_else(|| lost("container"))?;
            let content = held.content;
            let docs = &mut held.head;
            let mut was = Docs {
                router: docs.router.clone(),
                index: docs.index.clone(),
                directory: docs.directory.clone(),
                ..Docs::default()
            };
            let before = self.was.entry(at).or_insert_with(|| Docs {
                router: docs.router.clone(),
                index: docs.index.clone(),
                directory: docs.directory.clone(),
                maps: docs.maps.clone(),
                ..Docs::default()
            });
            self.unsaved_shapes.insert(at);
            self.reshaped.insert(at);
            let carried: Vec<Chunk> = head
                .chunks
                .into_iter()
                .filter(|chunk| {
                    whole
                        || !docs.chunks.contains_key(&chunk.inc)
                        || standing(&docs.router, chunk.inc) != standing(&head.router, chunk.inc)
                })
                .collect();
            let touched: Vec<Inc> = carried.iter().map(|chunk| chunk.inc).collect();
            for chunk in carried {
                self.replaced.insert((at, Read::Chunk(chunk.inc)));
                self.unsaved_docs.insert((at, Doc::Chunk, chunk.inc));
                let inc = chunk.inc;
                if let Some(old) = docs.chunks.insert(inc, chunk) {
                    if !self.added.contains(&(at, Read::Chunk(inc))) {
                        before.chunks.entry(old.inc).or_insert_with(|| old.clone());
                    }
                    was.chunks.insert(old.inc, old);
                } else if !before.chunks.contains_key(&inc) {
                    self.added.insert((at, Read::Chunk(inc)));
                }
            }
            let carried: Vec<Ids> = head
                .ids
                .into_iter()
                .filter(|ids| {
                    whole
                        || !docs.ids.contains_key(&ids.number)
                        || docs.index.get(ids.number) != head.index.get(ids.number)
                })
                .collect();
            for ids in carried {
                self.replaced.insert((at, Read::Ids(ids.number)));
                self.unsaved_docs.insert((at, Doc::Ids, ids.number));
                let number = ids.number;
                if let Some(old) = docs.ids.insert(number, ids) {
                    if !self.added.contains(&(at, Read::Ids(number))) {
                        before.ids.entry(old.number).or_insert_with(|| old.clone());
                    }
                    was.ids.insert(old.number, old);
                } else if !before.ids.contains_key(&number) {
                    self.added.insert((at, Read::Ids(number)));
                }
            }
            let carried: Vec<Slots> = head
                .slots
                .into_iter()
                .filter(|slots| {
                    whole
                        || !docs.slots.contains_key(&slots.number)
                        || docs.directory.get(slots.number) != head.directory.get(slots.number)
                })
                .collect();
            for slots in carried {
                self.replaced.insert((at, Read::Slots(slots.number)));
                self.unsaved_docs.insert((at, Doc::Slots, slots.number));
                let number = slots.number;
                if let Some(old) = docs.slots.insert(number, slots) {
                    if !self.added.contains(&(at, Read::Slots(number))) {
                        before
                            .slots
                            .entry(old.number)
                            .or_insert_with(|| old.clone());
                    }
                    was.slots.insert(old.number, old);
                } else if !before.slots.contains_key(&number) {
                    self.added.insert((at, Read::Slots(number)));
                }
            }
            // docs/spec/fields/log.yaml, Carried
            for map in head.maps {
                if docs.maps.holds(map.inc) {
                    continue;
                }
                self.retired.insert((at, map.inc));
                self.unsaved_docs.insert((at, Doc::Chunk, map.inc));
                self.unsaved_docs.insert((at, Doc::Map, map.inc));
                if let Some(old) = docs.chunks.remove(&map.inc) {
                    if !self.added.contains(&(at, Read::Chunk(map.inc))) {
                        before.chunks.entry(old.inc).or_insert_with(|| old.clone());
                    }
                    was.chunks.entry(old.inc).or_insert(old);
                }
                docs.maps.insert(map);
            }
            if content == Content::Marks {
                was.values = docs.named(was.chunks.values());
                was.valued = docs.valued.clone();
                let last = |valued: &Valued| valued.shelves.last().map(|shelf| shelf.number);
                self.refold.mark(
                    head.valued.given != docs.valued.given
                        || last(&head.valued) != last(&docs.valued),
                );
                for values in head.values {
                    self.unsaved_docs.insert((at, Doc::Values, values.number));
                    docs.values.insert(values.number, values);
                }
                let shelved: FxHashSet<Inc> = head
                    .valued
                    .shelves
                    .iter()
                    .map(|shelf| shelf.number)
                    .collect();
                let unsaved = &mut self.unsaved_docs;
                docs.values.retain(|number, _| {
                    let kept = shelved.contains(number);
                    if !kept {
                        unsaved.insert((at, Doc::Values, *number));
                    }
                    kept
                });
                docs.valued = head.valued;
            }
            docs.router = head.router;
            docs.index = head.index;
            if relaid(&docs.directory, &head.directory) {
                self.unsaved_directories.insert(at);
            }
            docs.directory = head.directory;
            if matches!(content, Content::List | Content::Tree) {
                let ids = was
                    .chunks
                    .values()
                    .flat_map(|chunk| chunk.items.iter().flat_map(|items| items.list.iter()))
                    .map(|item| item.id)
                    .chain(
                        was.ids
                            .values()
                            .flat_map(|ids| ids.entries.iter())
                            .map(|placed| placed.id),
                    );
                for id in ids {
                    let number = docs.index.find(&id).map_err(crate::fields::engine)?;
                    if docs.ids.get(&number).and_then(|ids| ids.get(&id)).is_none() {
                        self.parted.insert((at, id));
                    }
                }
            }
            landing.keep((at, content), was, (docs, &touched), whole);
        }
        self.retained.insert(self.sequence, landing);
        self.unsaved_landings.insert(self.sequence);
        self.unrouted(reseeded)?;
        self.collect();
        Ok(())
    }
}

fn standing(router: &Router, inc: Inc) -> Option<Entry> {
    if !router.holds(inc) {
        return None;
    }
    let rank = router.rank(inc).ok()?;
    router.entries().get(rank).copied()
}

/// docs/spec/fields/log.yaml, Refused
#[derive(Debug)]
pub struct Unkeyed {
    pub counter: i64,
    pub mutation: Mutation,
    pub shown: Value,
    pub refusal: StorageError,
}

fn folded(fold: Result<Option<StorageError>, StorageError>) -> Result<(), StorageError> {
    match fold {
        Ok(None) => Ok(()),
        Ok(Some(refusal)) | Err(refusal) => Err(refusal),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn again(refusal: &StorageError) -> StorageError {
    match refusal {
        StorageError::Inadmissible(code, message) => {
            StorageError::Inadmissible(*code, message.clone())
        }
        StorageError::Invariant(message) => StorageError::Invariant(message.clone()),
        other => StorageError::Unsatisfiable(other.to_string()),
    }
}

/// docs/spec/fields/kinds.yaml, Composed
fn each_item(kind: &Kind, value: &Value, each: &mut dyn FnMut(&Value)) {
    match (kind, value) {
        (Kind::Map(fields), _) => {
            for (key, inner) in fields {
                if let Some(value) = value.get(key) {
                    each_item(inner, value, each);
                }
            }
        }
        (Kind::List(kind) | Kind::Tree(kind), Value::Array(items)) => {
            for item in items {
                each(item);
                each_item(kind, item, each);
            }
        }
        _ => {}
    }
}

fn each_id_mut(kind: &Kind, value: &mut Value, each: &mut dyn FnMut(&mut String)) {
    each_item_mut(kind, value, &mut |item| {
        let Value::Object(fields) = item else {
            return;
        };
        for key in ["_id", "parent"] {
            if let Some(Value::String(text)) = fields.get_mut(key) {
                each(text);
            }
        }
    });
}

/// docs/spec/fields/kinds.yaml, Composed
fn each_item_mut(kind: &Kind, value: &mut Value, each: &mut dyn FnMut(&mut Value)) {
    match (kind, value) {
        (Kind::Map(fields), Value::Object(object)) => {
            for (key, inner) in fields {
                if let Some(value) = object.get_mut(key) {
                    each_item_mut(inner, value, each);
                }
            }
        }
        (Kind::List(kind) | Kind::Tree(kind), Value::Array(items)) => {
            for item in items {
                each(item);
                each_item_mut(kind, item, each);
            }
        }
        _ => {}
    }
}

fn unnamed_object(item: &Value) -> bool {
    matches!(item, Value::Object(_)) && item.get("_id").is_none()
}

/// docs/spec/fields/kinds.yaml, Composed
fn unnamed(kind: &Kind, item: &Value) -> Value {
    let strip = &mut |item: &mut Value| {
        if let Value::Object(fields) = item {
            fields.remove("_id");
        }
    };
    let mut out = item.clone();
    strip(&mut out);
    each_item_mut(kind, &mut out, strip);
    out
}

/// docs/spec/fields/kinds.yaml, Opaque, Composed
fn bare(kind: &Kind, read: &Value) -> bool {
    match (kind, read) {
        (Kind::Map(fields), _) => fields
            .iter()
            .any(|(key, inner)| read.get(key).is_some_and(|read| bare(inner, read))),
        (Kind::List(item), Value::Array(items)) => {
            (!items.is_empty() && items.iter().all(unnamed_object))
                || items.iter().any(|each| bare(item, each))
        }
        (Kind::Tree(item), Value::Array(items)) => items.iter().any(|each| bare(item, each)),
        _ => false,
    }
}

/// docs/spec/fields/kinds.yaml, Opaque, Values, Composed; docs/spec/fields/base.yaml, Device
fn adopt(kind: &Kind, written: &mut Value, read: &Value, held: &Value) -> bool {
    let mut any = false;
    match (kind, written) {
        (Kind::Map(fields), Value::Object(object)) => {
            for (key, inner) in fields {
                if let (Some(written), Some(read), Some(held)) =
                    (object.get_mut(key), read.get(key), held.get(key))
                {
                    any |= adopt(inner, written, read, held);
                }
            }
        }
        (Kind::List(item) | Kind::Tree(item), Value::Array(written)) => {
            let (Value::Array(read), Value::Array(held)) = (read, held) else {
                return false;
            };
            let bare = read.iter().all(unnamed_object);
            if bare
                && (held.len() != read.len()
                    || held
                        .iter()
                        .zip(read)
                        .any(|(held, read)| unnamed(item, held) != *read))
            {
                return false;
            }
            if bare && matches!(kind, Kind::List(_)) && written.iter().any(unnamed_object) {
                let mut at: FxHashMap<Vec<u8>, VecDeque<usize>> = FxHashMap::default();
                for (place, each) in read.iter().enumerate() {
                    at.entry(sequence::Key::of(each))
                        .or_default()
                        .push_back(place);
                }
                for each in written.iter_mut().filter(|each| unnamed_object(each)) {
                    let id = at
                        .get_mut(&sequence::Key::of(each))
                        .and_then(VecDeque::pop_front)
                        .and_then(|place| held.get(place)?.get("_id"));
                    if let (Value::Object(fields), Some(id)) = (each, id) {
                        fields.insert("_id", id.clone());
                        any = true;
                    }
                }
            }
            let ids = |items: &[Value]| -> FxHashMap<Vec<u8>, usize> {
                items
                    .iter()
                    .enumerate()
                    .filter_map(|(place, each)| Some((sequence::Key::of(each.get("_id")?), place)))
                    .collect()
            };
            let (held_at, read_at) = (ids(held), ids(read));
            for each in written {
                let Some(id) = each.get("_id").map(sequence::Key::of) else {
                    continue;
                };
                let Some(&place) = held_at.get(&id) else {
                    continue;
                };
                let read = if bare {
                    read.get(place)
                } else {
                    read_at.get(&id).and_then(|&place| read.get(place))
                };
                if let (Some(read), Some(held)) = (read, held.get(place)) {
                    any |= adopt(item, each, read, held);
                }
            }
        }
        _ => {}
    }
    any
}

/// docs/spec/sync/peers.yaml, Indexed
pub(super) fn spelled(id: ItemId, (from, index): (u32, u32)) -> Option<ItemId> {
    (id.author.who() == Who::Index(from)).then(|| ItemId {
        author: Author::new(Who::Index(index), id.author.minter()),
        counter: id.counter,
    })
}

pub(super) fn expected(op: &mut Op, id: &mut dyn FnMut(&mut ItemId) -> bool) -> bool {
    match op {
        Op::Drop { items } => {
            let mut any = false;
            items.each(&mut |item| any |= id(item));
            any
        }
        Op::Set { id: item, .. }
        | Op::Move { id: item, .. }
        | Op::Keyed {
            item: Some(item), ..
        } => id(item),
        Op::Hang {
            id: item, parent, ..
        } => {
            let moved = id(item);
            parent.as_mut().is_some_and(&mut *id) || moved
        }
        Op::Nest { parent, .. } => parent.as_mut().is_some_and(id),
        Op::Ahead(inner) => expected(inner, id),
        Op::Insert { .. }
        | Op::Delete { .. }
        | Op::Mark { .. }
        | Op::Put { .. }
        | Op::Keyed { item: None, .. } => false,
    }
}

/// docs/spec/mutations/admission.yaml, Reminted
fn placed(edits: &[&Edited]) -> (Vec<(Run, i64)>, Vec<ItemId>) {
    let mut keys = Vec::new();
    let mut ids = Vec::new();
    for op in edits.iter().flat_map(|edited| &edited.ops) {
        let (spans, items): (&[Span], &[Item]) = match op {
            Op::Insert { spans, .. } => (spans, &[]),
            Op::Put { spans, items } | Op::Nest { spans, items, .. } => (spans, items),
            Op::Move { span, .. } | Op::Hang { span, .. } => (std::slice::from_ref(span), &[]),
            _ => (&[], &[]),
        };
        for span in spans {
            for k in 0..span.len {
                keys.push((Run::clone(&span.run), span.off + count(k)));
            }
        }
        ids.extend(items.iter().map(|item| item.id));
    }
    (keys, ids)
}

/// docs/spec/mutations/admission.yaml, Reminted
type Placed<'a> = dyn Fn(&Run, i64) -> Option<(Run, i64)> + 'a;

/// docs/spec/mutations/admission.yaml, Reminted
fn renamed(op: &mut Op, key: &Placed, ids: &FxHashMap<ItemId, ItemId>) {
    if let Op::Ahead(inner) = op {
        return renamed(inner, key, ids);
    }
    expected(op, &mut |id| {
        if let Some(to) = ids.get(id) {
            *id = *to;
        }
        false
    });
    let (Op::Delete { spans } | Op::Mark { spans, .. }) = op else {
        return;
    };
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans.iter() {
        for k in 0..span.len {
            let at = span.off + count(k);
            let (run, off) = key(&span.run, at).unwrap_or_else(|| (Run::clone(&span.run), at));
            match out.last_mut() {
                Some(last) if *last.run == *run && last.off + count(last.len) == off => {
                    last.len += 1;
                }
                _ => out.push(Span { run, off, len: 1 }),
            }
        }
    }
    *spans = out;
}

/// docs/spec/mutations/admission.yaml, Reminted
pub(crate) fn respelled(rows: &mut [Edited], ours: &[Edited]) {
    let who = |edits: &[&Edited]| {
        placed(edits)
            .0
            .first()
            .and_then(|(run, _)| sequence::chunk::key::author(run))
            .map(|author| author.who())
    };
    let (Some(from), Some(to)) = (
        who(&rows.iter().collect::<Vec<_>>()),
        who(&ours.iter().collect::<Vec<_>>()),
    ) else {
        return;
    };
    if from == to {
        return;
    }
    let Some(tie) = placed(&rows.iter().collect::<Vec<_>>())
        .0
        .first()
        .and_then(|(run, _)| sequence::chunk::key::tie(run))
    else {
        return;
    };
    let run = |run: &mut Run| {
        if run.iter().any(|element| element.tie() == Some(tie)) {
            *run = run
                .iter()
                .map(|element| {
                    if element.tie() == Some(tie) {
                        element.named(to)
                    } else {
                        element.clone()
                    }
                })
                .collect();
        }
    };
    let id = |id: &mut ItemId| {
        if id.author.who() == from {
            id.author = Author::new(to, id.author.minter());
        }
    };
    for op in rows.iter_mut().flat_map(|edited| &mut edited.ops) {
        respell(op, &run, &id);
    }
}

fn respell(op: &mut Op, run: &dyn Fn(&mut Run), id: &dyn Fn(&mut ItemId)) {
    for span in op.spans_mut() {
        run(&mut span.run);
    }
    op.ids(&mut |item| id(item));
}

/// docs/spec/fields/log.yaml, Reseeded; docs/spec/fields/held.yaml, Released
fn unminted(mut record: Draft) -> Draft {
    if record.stage.phase() == Phase::Minted {
        record.stage.release();
        record.pair = Pair::default();
    }
    record
}
