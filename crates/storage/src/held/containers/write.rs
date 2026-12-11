//! A client's write and jump, and the re-key of records a seed held.

use crate::error::StorageError;
use crate::held::fine::Lookup;
use crate::held::flush::{Doc, relaid};
use crate::held::record::{Mutation, Phase};
use crate::held::view::lost;
use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Writer;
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
use std::collections::VecDeque;
use value::Value;

use super::rekey::{Rekey, Theirs};
use super::{Containers, Docs, Draft, Head, Landed, Layer, Retired, Seed, Traces, undeclared};
use crate::held::align::Snakes;

impl Containers {
    /// Writes the whole value `written` as `client`'s call in `mutation`, against its base at
    /// `version`: a record of the diff, or none when it changes nothing. Its keys and ids are
    /// minted now.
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

    /// The record of `edits` as `client`'s call in `mutation`: none among them where the call
    /// moves only the field's presence (docs/spec/fields/log.yaml, Removed).
    pub fn commit(
        &mut self,
        edits: Vec<Edited>,
        client: u32,
        mutation: Mutation,
    ) -> Result<i64, StorageError> {
        self.counter += 1;
        if let Some(refused) = self.lay(self.counter, mutation, client, edits)? {
            self.counter -= 1;
            return Err(refused);
        }
        Ok(self.counter)
    }

    /// The own record `counter` of `edits` enters the view at the next sequence, or the fold
    /// refuses it and the view stands without it.
    fn lay(
        &mut self,
        counter: i64,
        mutation: Mutation,
        client: u32,
        edits: Vec<Edited>,
    ) -> Result<Option<StorageError>, StorageError> {
        self.sequence += 1;
        let mut edits = edits;
        self.spell_unindexed(&mut edits);
        let record = Draft::new(counter, mutation, client, self.sequence, edits);
        self.hold_edits(&record)?;
        self.fresh()?;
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
        self.ranks.insert(record.rank(), record.dot());
        self.folds.records += 1;
        self.unsaved_records.push(record.dot());
        self.records.insert(record.counter, record);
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
            let draft = self.records.get_mut(&later).ok_or_else(|| lost("record"))?;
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
            .get_mut(&counter)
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

    /// docs/spec/fields/log.yaml, Unlanded: the seed stands as the field's first state.
    pub(crate) fn stand(&mut self) {
        if self.seed == Seed::Own {
            self.seed = Seed::Stood;
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded: whether the head is the device's own seed of the row's
    /// value, which no chunk answer confirmed.
    #[must_use]
    pub const fn seeded(&self) -> bool {
        matches!(self.seed, Seed::Own)
    }

    /// docs/spec/fields/log.yaml, Unlanded: the first chunk answer of a field another device
    /// started lands on the seed this device keyed its records against, which the log never
    /// held. The answer lands as a clean jump and each unsent record is keyed again on it, in
    /// counter order, keeping its counter, which its queued push names: its ops are rewritten
    /// through one map from the seed to the landed log ([`Rekey`]), each key or id they name taken
    /// to its image on the log and each key they minted minted again where it lands, so what
    /// others wrote since the value the device seeded from stands beside what it wrote. A log
    /// `foreign`, born from another value than the seed's, holds none of the seed's keys and
    /// ids: an item stands for its own on the log only where the two values hold it alike, and a
    /// record writing onto or dropping one they do not is refused. A record the re-key refuses,
    /// by its map, by the fold or past a record's commands (docs/spec/fields/kinds.yaml,
    /// Commands), leaves the field
    /// and is answered, the others keyed without it; one refused once the answer stands as the
    /// head takes each later record with it, every one of them keyed over what it wrote. A
    /// foreign log's documents share the seed's incarnation numbers but none of their content, so
    /// the view folds again whole over it: a sent record keyed on the seed, which leaves with this
    /// answer run at head, never lands as a fold of its ops over the seed beside the log's.
    pub fn reseed(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
        foreign: bool,
    ) -> Result<Vec<Unkeyed>, StorageError> {
        self.stand();
        if foreign {
            self.whole();
        }
        let held = self.own_index();
        self.rekeyed(heads, own, (foreign, None), &|_| held)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: the own records go on under a fresh writer of tie
    /// `fresh`, each unsent record's keys minted again on the head under its name as a landing
    /// re-keys them, so each stands where it was written (fields/log.yaml, Unlanded), and each
    /// item id one minted under the retired writer's index put under the name. Over its own head
    /// the map is the identity; a record the re-key still refuses leaves the field and is
    /// answered, the others keyed without it, as a landing's re-key leaves one.
    ///
    /// The records its push answered stay the current writer's, which retires with them
    /// (docs/spec/sync/reclaim.yaml, Owners): their rows await their status under it.
    ///
    /// # Errors
    ///
    /// `EMBEDDED_INADMISSIBLE` `limitExceeded` where no index is left to hold the retired writer
    /// under, nothing moved.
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
        self.tie = fresh.tie();
        self.unsaved_owners = true;
        if !self
            .records
            .values()
            .any(|record| record.stage.phase() == Phase::Local)
        {
            return Ok(Vec::new());
        }
        self.rekeyed(Vec::new(), None, (false, None), &|_| held)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: the last retired writer's records past `through`, which
    /// no answer reached, go on under the current writer as a rotation moves them: a store that
    /// took the current writer over before its rotation moved them retired them with the writer
    /// they were written under, whose replica the deployment reclaimed. Each is keyed again from
    /// the index the head holds the retired writer's items under, each item id one minted under
    /// its dictionary index put under the current writer's name first.
    pub fn retake(&mut self, through: i64) -> Result<Vec<Unkeyed>, StorageError> {
        let Some(retired) = self.owners.retired.last_mut() else {
            return Ok(Vec::new());
        };
        let (last, from, index) = (retired.through, retired.holds(), retired.index);
        retired.through = through;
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
        self.rekeyed(Vec::new(), None, (false, None), &held)
    }

    /// The index the head holds own record `counter`'s writer's cells under: a retired writer's
    /// own, else `held`'s.
    fn holding(&self, counter: i64, held: &dyn Fn(i64) -> u32) -> u32 {
        self.owners
            .of(counter)
            .map_or_else(|| held(counter), Retired::holds)
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    fn kept(&self, held: &dyn Fn(i64) -> u32) -> Vec<(&Draft, u32)> {
        self.records
            .values()
            .filter(|record| record.stage.phase() != Phase::Local)
            .map(|record| (record, self.holding(record.counter, held)))
            .collect()
    }

    /// [`Containers::reseed`]; `bare`, the index the view holds this writer's items under and
    /// the one a bare hold named them under, which the log's ids spell; `held`, by a record's
    /// counter, the index the head holds its writer's cells under, which its keys name by its
    /// name.
    fn rekeyed(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
        (foreign, bare): (bool, Option<(u32, u32)>),
        held: &dyn Fn(i64) -> u32,
    ) -> Result<Vec<Unkeyed>, StorageError> {
        let unsent: Vec<i64> = self
            .records
            .values()
            .filter(|record| record.stage.phase() == Phase::Local)
            .map(|record| record.counter)
            .collect();
        if unsent.is_empty() {
            self.replace(heads, own, true)?;
            self.refold.mark(foreign);
            return Ok(Vec::new());
        }
        if self.own.is_none()
            && let Some(own) = own
        {
            self.owned(own);
        }
        let records = unsent
            .iter()
            .map(|counter| {
                let record = self.records.get(counter).ok_or_else(|| lost("record"))?;
                let held = self.holding(*counter, held);
                Ok((record, held, self.author_of(*counter)))
            })
            .collect::<Result<Vec<(&Draft, u32, (Author, Tie))>, StorageError>>()?;
        let kept = self.kept(held);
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
        let mut taken = Vec::with_capacity(unsent.len());
        for counter in &unsent {
            let record = self.records.remove(counter).ok_or_else(|| lost("record"))?;
            let dot = record.dot();
            self.unnote(dot);
            self.ranks.remove(&record.rank());
            self.unsaved_records.push(dot);
            taken.push(record);
        }
        #[cfg(feature = "counters")]
        drop(rewriting);
        self.refold.mark(true);
        #[cfg(feature = "counters")]
        let _jumping = crate::Phase::enter("reseed: jump");
        self.replace(heads, own, true)?;
        #[cfg(feature = "counters")]
        let _laying = crate::Phase::enter("reseed: lay");
        let mut broke: Option<StorageError> = None;
        for (at, edits) in rewritten {
            let record = taken.get(at).ok_or_else(|| lost("record"))?;
            let refusal = match &broke {
                Some(first) => Some(again(first)),
                None => self.lay(
                    record.counter,
                    record.mutation.clone(),
                    record.client,
                    edits,
                )?,
            };
            if let Some(refusal) = refusal {
                broke.get_or_insert_with(|| again(&refusal));
                refused.push((at, refusal));
            }
        }
        if refused.is_empty() {
            return Ok(Vec::new());
        }
        #[cfg(feature = "counters")]
        let _unkeying = crate::Phase::enter("reseed: unkeyed");
        refused.sort_by_key(|(at, _)| *at);
        let mut before = Self::empty(self.kind.clone())?;
        before.hold(seed);
        before.own = self.own;
        before.tie = self.tie;
        before.owners = self.owners.clone();
        before.unkeyed(&taken.iter().collect::<Vec<&Draft>>(), refused)
    }

    /// docs/spec/fields/log.yaml, Unlanded: an answer that the field is unstarted names the digest
    /// of `value`, which a plain write moved the row to after the value this device seeded from,
    /// and the field holds no record: the deployment's first state is the seed of `value`
    /// (fields/merge.yaml, Born), which the head becomes, so a later write is keyed on it; `bare`,
    /// the index the view held a bare push's items under and the one its answer named them under
    /// in `value`. A `value` its kind does not take leaves the field as it stands.
    pub fn rebirth(
        &mut self,
        value: &Value,
        field: &str,
        (own, bare): (Option<u32>, Option<(u32, u32)>),
    ) -> Result<(), StorageError> {
        let first = Self::seed(self.kind.clone(), value, field)?;
        if first.raw.is_some() {
            return Ok(());
        }
        let origin = first.origin;
        let addresses: Vec<Vec<String>> = first
            .containers
            .values()
            .map(|held| held.address.clone())
            .collect();
        let maps = vec![Vec::new(); addresses.len()];
        let heads = first.answered(addresses, maps)?;
        self.stand();
        self.replace(heads, own, true)?;
        if let Some(bare) = bare {
            self.respell(bare);
        }
        self.origin = origin;
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Unlanded: a push's answer that a field it held is bare names the
    /// digest of `value`, the head's render once the push's records folded, spelled as the row
    /// holds it ([`Containers::spell`]), while records the device wrote since stand unsent, keyed
    /// on the head. The deployment's first state is the seed of `value` (fields/merge.yaml, Born),
    /// keeping its `_id`s, which the head becomes, each unsent record keyed again onto it by item
    /// id, each of the head's items pairing with the seed's of its id as `bare` spells it
    /// ([`Containers::reseed`]), so its next push is keyed on the value its row holds and applies,
    /// never run at head. Answers the records the re-key refused.
    pub fn reborn(
        &mut self,
        value: &Value,
        field: &str,
        (own, bare): (Option<u32>, Option<(u32, u32)>),
    ) -> Result<Vec<Unkeyed>, StorageError> {
        let first = Self::seed(self.kind.clone(), value, field)?;
        if first.raw.is_some() {
            return Ok(Vec::new());
        }
        let origin = first.origin;
        let addresses: Vec<Vec<String>> = first
            .containers
            .values()
            .map(|held| held.address.clone())
            .collect();
        let maps = vec![Vec::new(); addresses.len()];
        let heads = first.answered(addresses, maps)?;
        let held = self.own_index();
        self.stand();
        let unkeyed = self.rekeyed(heads, own, (false, bare), &|_| held)?;
        if let Some(bare) = bare {
            self.respell(bare);
        }
        self.origin = origin;
        Ok(unkeyed)
    }

    /// docs/spec/fields/log.yaml, Born
    pub fn reborn_spelled(
        &mut self,
        field: &str,
        (own, bare): (Option<u32>, (u32, u32)),
    ) -> Result<Vec<Unkeyed>, StorageError> {
        let mut value =
            fold::render(&self.kind, &self.shown(&Layer::new())).map_err(crate::fields::engine)?;
        self.spell(&mut value, bare);
        self.reborn(&value, field, (own, Some(bare)))
    }

    /// docs/spec/fields/merge.yaml, Assigned: the push that inserted the row settled, filing each
    /// row it inserted under its hosted id, while the head is still this device's own seed. The
    /// deployment's row names those rows by their hosted ids (fields/lineage.yaml, Row), so its
    /// first state is the seed of that spelling: the head becomes it ([`Self::reborn`]), each
    /// unsent record keyed again onto it by item id, so its push names the seed the deployment
    /// keys on and never runs at head. Answers the records the re-key refused.
    pub fn respelled(
        &mut self,
        renamed: &dyn Fn(&str) -> Option<String>,
        field: &str,
    ) -> Result<Vec<Unkeyed>, StorageError> {
        if !self.seeded() || self.raw.is_some() || self.origin.is_none_or(|origin| origin.named) {
            return Ok(Vec::new());
        }
        let mut value =
            fold::render(&self.kind, &self.shown(&Layer::new())).map_err(crate::fields::engine)?;
        if !value.rename(renamed) {
            return Ok(Vec::new());
        }
        self.reborn(&value, field, (None, None))
    }

    /// docs/spec/fields/log.yaml, Unlanded: each record another member placed names this
    /// writer's items as the view held them, under `from`; the bare answer's seed holds those it
    /// carries under `index`, so each such record expects them by that id from then on, and the
    /// view folds again over them.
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

    /// docs/spec/fields/log.yaml, Born: `value`, a render of this field's view, the items its
    /// pusher minted before the field's dictionary gave it an index named under `index`, the one
    /// the deployment's judge gave it at a bare hold, as the row the hold wrote names them. The
    /// view holds them under `from`: `UNINDEXED`, its member index in a peer session
    /// (docs/spec/sync/peers.yaml, Placed), or a retired writer's held index
    /// (docs/spec/sync/reclaim.yaml, Resent).
    pub fn spell(&self, value: &mut Value, (from, index): (u32, u32)) {
        for (address, _) in self.sequences() {
            let Some(Value::Array(items)) = reached_mut(value, address) else {
                continue;
            };
            for item in items {
                let Value::Object(fields) = item else {
                    continue;
                };
                for key in ["_id", "parent"] {
                    if let Some(Value::String(text)) = fields.get_mut(key)
                        && let Some(id) = ItemId::decode(text)
                        && let Some(spelled) = spelled(id, (from, index))
                    {
                        *text = spelled.text();
                    }
                }
            }
        }
    }

    /// Whether `value` names an item of one of the lists and trees by `_id`.
    pub(super) fn names(&self, value: &Value) -> bool {
        self.sequences().any(|(address, _)| {
            items(value, address)
                .iter()
                .any(|item| matches!(item.get("_id"), Some(Value::String(_))))
        })
    }

    /// docs/spec/fields/merge.yaml, Born: the ops that take the empty head to `value` as one
    /// outside write under the writer of `tie` at the index [`fold::reserve`] gives, minted from
    /// `counter`, every item it names by an `_id` put under that id.
    pub(super) fn adopting(
        &self,
        value: &Value,
        tie: Tie,
        counter: &mut i64,
    ) -> Result<Vec<Edited>, StorageError> {
        let author = Author::device(Who::Index(fold::reserve(&self.kind, value)));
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

    /// docs/spec/fields/kinds.yaml, Opaque: while the field holds no pending record its read is its
    /// row's document `doc` (docs/spec/fields/base.yaml, Device), whose list items name no `_id`
    /// where the head's do not stand in it: `written` with each item that names none and is one
    /// `doc` holds, taken by occurrence (docs/spec/fields/kinds.yaml, Values), named by the `_id`
    /// the head holds at that item's place, so a value written back as it was read authors nothing
    /// of its items. None where it names none so.
    pub(in crate::held) fn named(
        &self,
        written: &Value,
        doc: &Value,
    ) -> Result<Option<Value>, StorageError> {
        if !self.records.is_empty() {
            return Ok(None);
        }
        let mut shown = None;
        let mut out: Option<Value> = None;
        for (address, tree) in self.sequences() {
            let read = items(doc, address);
            if tree
                || read.is_empty()
                || read.iter().any(|item| item.get("_id").is_some())
                || !items(written, address).iter().any(unnamed_object)
            {
                continue;
            }
            let rendered: &Value = match &mut shown {
                Some(rendered) => rendered,
                None => shown.insert(
                    fold::render(&self.kind, &self.shown(&Layer::new()))
                        .map_err(crate::fields::engine)?,
                ),
            };
            let held = items(rendered, address);
            if held.len() != read.len()
                || held
                    .iter()
                    .zip(read)
                    .any(|(held, read)| unnamed(held) != *read)
            {
                continue;
            }
            let mut at: FxHashMap<Vec<u8>, VecDeque<usize>> = FxHashMap::default();
            for (place, item) in read.iter().enumerate() {
                at.entry(sequence::Key::of(item))
                    .or_default()
                    .push_back(place);
            }
            let ids: Vec<Option<Value>> = items(written, address)
                .iter()
                .map(|item| {
                    if !unnamed_object(item) {
                        return None;
                    }
                    let place = at.get_mut(&sequence::Key::of(item))?.pop_front()?;
                    held.get(place)?.get("_id").cloned()
                })
                .collect();
            if ids.iter().all(Option::is_none) {
                continue;
            }
            let target = out.get_or_insert_with(|| written.clone());
            if let Some(Value::Array(placed)) = reached_mut(target, address) {
                for (item, id) in placed.iter_mut().zip(ids) {
                    if let (Value::Object(fields), Some(id)) = (item, id) {
                        fields.insert("_id", id);
                    }
                }
            }
        }
        Ok(out)
    }

    /// docs/spec/sync/peers.yaml, Indexed: `written` with each own item it names, by an `_id` or a
    /// node's `parent`, under an index this device's writers' items were held under (its
    /// unindexed one, a session slot of one of their ties, a retired writer's held or dictionary
    /// index), named as the view holds the own item of its counter, for one counter of the field
    /// mints every own writer's items. The writer that minted the counter names the index without
    /// reading the view; only a name under another index, which a rename or a landing's re-key
    /// leaves, has the view read. None where it renames none.
    pub(super) fn followed(&self, written: &Value) -> Result<Option<Value>, StorageError> {
        let retired = &self.owners.retired;
        let own = |held: u32| {
            held == super::UNINDEXED
                || held == self.own_index()
                || self.members.ties(held, self.tie)
                || retired.iter().any(|each| {
                    each.held == held
                        || each.index == Some(held)
                        || self.members.ties(held, each.writer.tie())
                })
        };
        let named = |text: &str| {
            ItemId::decode(text).filter(|id| {
                id.author.minter() == Minter::Device
                    && matches!(id.author.who(), Who::Index(held) if own(held))
            })
        };
        let mut moved = FxHashSet::default();
        for (address, _) in self.sequences() {
            for item in items(written, address) {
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
            }
        }
        if moved.is_empty() {
            return Ok(None);
        }
        let rendered =
            fold::render(&self.kind, &self.shown(&self.view)).map_err(crate::fields::engine)?;
        let mut held = FxHashMap::default();
        for (address, _) in self.sequences() {
            for item in items(&rendered, address) {
                if let Some(Value::String(text)) = item.get("_id")
                    && let Some(id) = named(text)
                    && moved.contains(&id.counter)
                {
                    held.insert(id.counter, text.clone());
                }
            }
        }
        let mut out = written.clone();
        for (address, _) in self.sequences() {
            let Some(Value::Array(placed)) = reached_mut(&mut out, address) else {
                continue;
            };
            for item in placed {
                let Value::Object(fields) = item else {
                    continue;
                };
                for key in ["_id", "parent"] {
                    if let Some(Value::String(text)) = fields.get_mut(key)
                        && let Some(id) = named(text)
                        && let Some(now) = held.get(&id.counter)
                    {
                        now.clone_into(text);
                    }
                }
            }
        }
        Ok(Some(out))
    }

    /// The lists and trees among the containers, by address, each whether it is a tree.
    fn sequences(&self) -> impl Iterator<Item = (&[String], bool)> {
        self.containers
            .values()
            .map(|held| (&held.address, held.content))
            .filter_map(|(address, content)| match content {
                Content::List => Some((address.as_slice(), false)),
                Content::Tree => Some((address.as_slice(), true)),
                Content::Text | Content::Marks | Content::Keyed => None,
            })
    }

    /// Each record `refused` names by its place in `records`, with what the seed showed once it
    /// held it.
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

    /// The heads a jump of the empty field laid at `addresses`, taken back out, beside the maps
    /// the answer carried for each.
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
                Ok((
                    address,
                    Head {
                        router: docs.router,
                        chunks: docs.chunks.into_values().collect(),
                        ids: docs.ids.into_values().collect(),
                        slots: docs.slots.into_values().collect(),
                        index: docs.index,
                        directory: docs.directory,
                        maps,
                        valued: docs.valued,
                        values: docs.values.into_values().collect(),
                    },
                ))
            })
            .collect()
    }

    /// A head lands as a clean jump: each container's docs the answer carries, by its address,
    /// replace the head's,
    /// its maps join the head's, the records stay pending. `own` is this writer's index once
    /// the field's dictionary gave it one; a key or id the pending records minted under `Who::OWN`
    /// names it from then on.
    pub fn jump(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        self.replace(heads, own, self.origin.is_some())
    }

    /// [`Containers::jump`]; `whole` replaces every document the heads carry: a seed's heads, and
    /// the first started answer over the device's own seed (`origin`), share incarnation numbers
    /// and entries with the head they replace but not its content. Otherwise a document carried at the entry or shelf the head already holds it at is the
    /// one the head holds, as the deployment's answer past the device's version leaves it out
    /// (`Answers.chunks`), and stays as it is.
    // docs/spec/fields/log.yaml, Carried
    #[expect(
        clippy::too_many_lines,
        reason = "one pass over the four kinds of document a head carries, each kept beside its twin"
    )]
    fn replace(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
        whole: bool,
    ) -> Result<(), StorageError> {
        if self.own.is_none()
            && let Some(own) = own
        {
            self.owned(own);
        }
        self.sequence += 1;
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
            for map in head.maps {
                self.retired.insert((at, map.inc));
                self.unsaved_docs.insert((at, Doc::Chunk, map.inc));
                self.unsaved_maps.push((at, map.clone()));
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
        self.collect();
        Ok(())
    }
}

/// The entry `router` names chunk `inc` by: the fold that last wrote it and its chars.
fn standing(router: &Router, inc: Inc) -> Option<Entry> {
    if !router.holds(inc) {
        return None;
    }
    let rank = router.rank(inc).ok()?;
    router.entries().get(rank).copied()
}

/// docs/spec/fields/log.yaml, Unlanded: a record its re-key refused. It left the field, and is
/// kept as a `rejected` revision of what the view showed once it held it.
#[derive(Debug)]
pub struct Unkeyed {
    pub counter: i64,
    pub mutation: Mutation,
    pub shown: Value,
    pub refusal: StorageError,
}

/// A fold's refusal and its failure alike.
fn folded(fold: Result<Option<StorageError>, StorageError>) -> Result<(), StorageError> {
    match fold {
        Ok(None) => Ok(()),
        Ok(Some(refusal)) | Err(refusal) => Err(refusal),
    }
}

/// `refusal` once more, for a record it refuses beside the one it refused.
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

/// The items of the list or tree at `address` of `value`, none where it holds none.
fn items<'a>(value: &'a Value, address: &[String]) -> &'a [Value] {
    match address.iter().try_fold(value, |at, key| at.get(key)) {
        Some(Value::Array(items)) => items,
        _ => &[],
    }
}

fn unnamed_object(item: &Value) -> bool {
    matches!(item, Value::Object(_)) && item.get("_id").is_none()
}

/// An item as its row's document holds it before an answer names it: without its `_id`.
fn unnamed(item: &Value) -> Value {
    let mut out = item.clone();
    if let Value::Object(fields) = &mut out {
        fields.remove("_id");
    }
    out
}

/// `id` under `index` where this writer minted it before the field's dictionary gave it an index,
/// the view holding it under `from`, none otherwise.
pub(super) fn spelled(id: ItemId, (from, index): (u32, u32)) -> Option<ItemId> {
    (id.author.who() == Who::Index(from)).then(|| ItemId {
        author: Author::new(Who::Index(index), id.author.minter()),
        counter: id.counter,
    })
}

/// Each item id `op` expects, or names as a parent, put through `id`; whether one moved.
pub(super) fn expected(op: &mut Op, id: &mut dyn FnMut(&mut ItemId) -> bool) -> bool {
    match op {
        Op::Drop { id: item }
        | Op::Set { id: item, .. }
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

fn reached_mut<'a>(value: &'a mut Value, address: &[String]) -> Option<&'a mut Value> {
    address.iter().try_fold(value, |at, key| match at {
        Value::Object(fields) => fields.get_mut(key),
        _ => None,
    })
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
    let id = |id: &mut ItemId| {
        if let Some(to) = ids.get(id) {
            *id = *to;
        }
    };
    match op {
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
        Op::Nest {
            parent: Some(parent),
            ..
        } => id(parent),
        Op::Ahead(inner) => {
            renamed(inner, key, ids);
            return;
        }
        _ => {}
    }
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
    match op {
        Op::Put { items, .. } => {
            for item in items.iter_mut() {
                id(&mut item.id);
            }
        }
        Op::Nest { parent, items, .. } => {
            for item in items.iter_mut() {
                id(&mut item.id);
            }
            if let Some(parent) = parent {
                id(parent);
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
        Op::Ahead(inner) => respell(inner, run, id),
        _ => {}
    }
}
