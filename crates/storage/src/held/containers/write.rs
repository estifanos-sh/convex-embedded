//! A client's write and jump, and the re-key of records a seed held.

use crate::error::StorageError;
use crate::held::fine::Reading;
use crate::held::flush::{Doc, relaid};
use crate::held::record::{Mutation, Phase};
use crate::held::view::lost;
use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::fold::{self, Content, Doc as Read, Edited};
use sequence::chunk::items::ItemId;
use sequence::chunk::key::{Author, Inc, Tie};
use sequence::chunk::map::Map;
use sequence::chunk::op::Op;
use sequence::chunk::values::Valued;
use std::collections::VecDeque;
use value::Value;

use super::rekey::{Rekey, Theirs};
use super::{Containers, Docs, Draft, Head, Landed, Seed, Shown, Traces, undeclared};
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
        let stamp = self.frames.stamp;
        if let Some(refused) = self.lay(self.counter, mutation, client, stamp, edits)? {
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
        stamp: u64,
        edits: Vec<Edited>,
    ) -> Result<Option<StorageError>, StorageError> {
        self.sequence += 1;
        let mut record = Draft::new(counter, mutation, client, self.sequence, edits);
        record.stamp = stamp;
        self.fresh()?;
        let mut view = std::mem::take(&mut self.view);
        let mut traced = self.traces.take().unwrap_or_default();
        let folded = self.fold_into(&[], &[], &mut view, &[&record], &mut traced);
        self.view = view;
        self.stale |= folded.is_err();
        if let Some(refused) = folded? {
            self.sequence -= 1;
            self.dirty.extend(
                traced
                    .docs
                    .into_iter()
                    .filter(|(_, _, doc)| Reading::decode(doc).is_none())
                    .map(|(_, at, doc)| (at, doc)),
            );
            return Ok(Some(refused));
        }
        self.ranks.insert(self.rank(&record), record.dot());
        self.folds.records += 1;
        self.unsaved_records.push(record.dot());
        self.records.insert(record.counter, record);
        self.note(&traced);
        self.recycle(traced);
        Ok(None)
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
    /// ids: an item stands for its own on the log only where the two values hold it alike, a
    /// record writing onto one they do not, or dropping one the log holds an item alike of, is
    /// refused, and its drop of one the log holds nothing alike of drops nothing. A record the re-key refuses, by its map, by the
    /// fold or past a record's commands (docs/spec/fields/kinds.yaml, Commands), leaves the field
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
        let unsent: Vec<i64> = self
            .records
            .values()
            .filter(|record| record.phase == Phase::Local)
            .map(|record| record.counter)
            .collect();
        if unsent.is_empty() {
            self.jump(heads, own)?;
            self.stale |= foreign;
            return Ok(Vec::new());
        }
        if self.own.is_none()
            && let Some(own) = own
        {
            self.owned(own);
        }
        let records = unsent
            .iter()
            .map(|counter| self.records.get(counter).ok_or_else(|| lost("record")))
            .collect::<Result<Vec<&Draft>, StorageError>>()?;
        let mut snakes = Snakes::default();
        let theirs = Theirs {
            heads: &heads,
            foreign,
        };
        #[cfg(feature = "counters")]
        let mapping = crate::Phase::enter("reseed: map");
        let rekey = Rekey::new(self, &theirs, &records, &mut snakes);
        #[cfg(feature = "counters")]
        drop(mapping);
        let Snakes { counted, .. } = snakes;
        let mut rekey = rekey?;
        #[cfg(feature = "counters")]
        let rewriting = crate::Phase::enter("reseed: rewrite");
        let (author, mut offs) = (self.author(), self.offs);
        let mut rewritten = Vec::with_capacity(records.len());
        let mut refused = Vec::new();
        for (at, record) in records.iter().enumerate() {
            match rekey.record(record, author, &mut offs) {
                Ok(edits) => rewritten.push((at, edits)),
                Err(refusal) => refused.push((at, refusal)),
            }
        }
        drop(rekey);
        self.offs = offs;
        self.folds.aligned += counted.aligned;
        self.folds.keyed += counted.keyed;
        self.folds.span += counted.span;
        self.folds.edits += counted.edits;
        self.folds.steps += counted.steps;
        let seed = self.head.clone();
        let mut taken = Vec::with_capacity(unsent.len());
        for counter in &unsent {
            let record = self.records.remove(counter).ok_or_else(|| lost("record"))?;
            let dot = record.dot();
            self.unnote(dot);
            self.ranks.remove(&self.rank(&record));
            self.unsaved_records.push(dot);
            taken.push(record);
        }
        #[cfg(feature = "counters")]
        drop(rewriting);
        self.stale = true;
        #[cfg(feature = "counters")]
        let _jumping = crate::Phase::enter("reseed: jump");
        self.jump(heads, own)?;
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
                    record.stamp,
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
        before.head = seed;
        before.own = self.own;
        before.session = self.session;
        before.tie = self.tie;
        before.unkeyed(&taken.iter().collect::<Vec<&Draft>>(), refused)
    }

    /// docs/spec/fields/log.yaml, Unlanded: an answer that the field is unstarted names the digest
    /// of `value`, which a plain write moved the row to after the value this device seeded from,
    /// and the field holds no record: the deployment's first state is the seed of `value`
    /// (fields/merge.yaml, Born), which the head becomes, so a later write is keyed on it. A
    /// `value` its kind does not take leaves the field as it stands.
    pub fn rebirth(
        &mut self,
        value: &Value,
        field: &str,
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        let first = Self::seed(self.kind.clone(), value, field)?;
        if first.raw.is_some() {
            return Ok(());
        }
        let origin = first.origin;
        let addresses = first.addresses.clone();
        let maps = vec![Vec::new(); addresses.len()];
        let heads = first.answered(addresses, maps)?;
        self.stand();
        self.jump(heads, own)?;
        self.origin = origin;
        Ok(())
    }

    /// Whether `value` names an item of one of the lists and trees by `_id`.
    pub(super) fn names(&self, value: &Value) -> bool {
        self.sequences().any(|(address, _)| {
            items(value, address)
                .iter()
                .any(|item| matches!(item.get("_id"), Some(Value::String(_))))
        })
    }

    /// docs/spec/fields/log.yaml, Unlanded: the ops that take the head to `value` as one outside
    /// write under `author`, minted from `counter`, every item it names by an `_id` the head does
    /// not hold placed under that id ([`Containers::placing`]).
    pub(super) fn adopting(
        &self,
        value: &Value,
        author: (Author, Tie),
        counter: &mut i64,
    ) -> Result<Vec<Edited>, StorageError> {
        let seed = self.shown(&[]);
        let Some((written, placed)) = self.unplacing(&seed, value)? else {
            return fold::diff(&self.kind, &seed, value, author, counter)
                .map_err(crate::fields::engine);
        };
        let edits = fold::diff(&self.kind, &seed, &written, author, counter)
            .map_err(crate::fields::engine)?;
        self.placing(&[], edits, placed, value)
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
                    fold::render(&self.kind, &self.shown(&[])).map_err(crate::fields::engine)?,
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

    /// `value` with each item `shown` does not hold by the `_id` it names written new, and each
    /// such id by container in the order the items render; none when it names no such item.
    fn unplacing(&self, shown: &Shown<'_>, value: &Value) -> Result<Unplaced, StorageError> {
        let named = |item: &Value| matches!(item.get("_id"), Some(Value::String(_)));
        if !self
            .sequences()
            .any(|(address, _)| items(value, address).iter().any(named))
        {
            return Ok(None);
        }
        let rendered = fold::render(&self.kind, shown).map_err(crate::fields::engine)?;
        let mut held = FxHashSet::default();
        for (address, _) in self.sequences() {
            for item in items(&rendered, address) {
                if let Some(Value::String(id)) = item.get("_id") {
                    held.insert(id.clone());
                }
            }
        }
        let unheld =
            |item: &Value| matches!(item.get("_id"), Some(Value::String(id)) if !held.contains(id));
        if !self
            .sequences()
            .any(|(address, _)| items(value, address).iter().any(unheld))
        {
            return Ok(None);
        }
        let mut written = value.clone();
        let mut placed = Vec::new();
        for (address, tree) in self.sequences() {
            let mut ids = Vec::new();
            if let Some(Value::Array(items)) = reached_mut(&mut written, address) {
                *items = unplaced(items, tree, &held, &mut ids)?;
            }
            placed.push(ids);
        }
        Ok(Some((written, placed)))
    }

    /// docs/spec/fields/log.yaml, Unlanded: `edits`, which take `ground` over the head to what
    /// [`Containers::unplacing`] wrote of `value`, each item they minted renamed in every op to the
    /// id `placed` holds for the item where it renders, so they take it to `value` itself. A value
    /// that then renders otherwise is refused as an argument's form (docs/spec/fields/kinds.yaml,
    /// Opaque).
    fn placing(
        &self,
        ground: &[Docs],
        edits: Vec<Edited>,
        placed: Vec<Vec<Option<String>>>,
        value: &Value,
    ) -> Result<Vec<Edited>, StorageError> {
        let mut draft = Draft::new(0, Mutation::default(), 0, 0, edits);
        let minted = self.rendered(ground, &draft)?;
        let mut names: FxHashMap<ItemId, ItemId> = FxHashMap::default();
        let mut taken = FxHashSet::default();
        for ((address, _), ids) in self.sequences().zip(placed) {
            let shown = items(&minted, address);
            if shown.len() != ids.len() {
                return Err(unlaid());
            }
            for (item, id) in shown.iter().zip(ids) {
                let Some(id) = id else {
                    continue;
                };
                let to = ItemId::decode(&id).ok_or_else(unlaid)?;
                let from = match item.get("_id") {
                    Some(Value::String(from)) => ItemId::decode(from).ok_or_else(unlaid)?,
                    _ => return Err(unlaid()),
                };
                if !taken.insert(to) {
                    return Err(unlaid());
                }
                names.insert(from, to);
            }
        }
        let name = |id: &mut ItemId| {
            if let Some(named) = names.get(id) {
                *id = *named;
            }
        };
        for edited in &mut draft.edits {
            for op in &mut edited.ops {
                renaming(op, &name);
            }
        }
        if self.rendered(ground, &draft)? != *value {
            return Err(unlaid());
        }
        Ok(draft.edits)
    }

    /// The lists and trees among the containers, by address, each whether it is a tree.
    fn sequences(&self) -> impl Iterator<Item = (&[String], bool)> {
        self.addresses
            .iter()
            .zip(&self.contents)
            .filter_map(|(address, content)| match content {
                Content::List => Some((address.as_slice(), false)),
                Content::Tree => Some((address.as_slice(), true)),
                Content::Text | Content::Marks | Content::Keyed => None,
            })
    }

    /// What `ground` over the head renders once `draft` folds over it.
    fn rendered(&self, ground: &[Docs], draft: &Draft) -> Result<Value, StorageError> {
        let mut over = vec![Docs::default(); self.head.len()];
        folded(self.fold_into(&[], ground, &mut over, &[draft], &mut Traces::default()))?;
        fold::render(&self.kind, &self.layered(ground, &over)).map_err(crate::fields::engine)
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
        let mut over = vec![Docs::default(); self.head.len()];
        let mut traced = Traces::default();
        let mut shown = Vec::with_capacity(records.len());
        for record in records {
            folded(self.fold_into(&[], &[], &mut over, &[*record], &mut traced))?;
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
                let at = self
                    .addresses
                    .iter()
                    .position(|held| *held == address)
                    .ok_or_else(undeclared)?;
                let docs = std::mem::take(self.head.get_mut(at).ok_or_else(|| lost("container"))?);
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
    #[expect(
        clippy::too_many_lines,
        reason = "one pass over the four kinds of document a head carries, each kept beside its twin"
    )]
    pub fn jump(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        if self.own.is_none()
            && let Some(own) = own
        {
            self.owned(own);
        }
        self.sequence += 1;
        self.unkeep();
        self.frames.absorb(&heads);
        let mut landing = Landed::default();
        for (address, head) in heads {
            let at = self
                .addresses
                .iter()
                .position(|held| *held == address)
                .ok_or_else(undeclared)?;
            let docs = self.head.get_mut(at).ok_or_else(|| lost("container"))?;
            let mut was = Docs {
                router: docs.router.clone(),
                index: docs.index.clone(),
                directory: docs.directory.clone(),
                ..Docs::default()
            };
            let before = self
                .was
                .get_mut(at)
                .ok_or_else(|| lost("container"))?
                .get_or_insert_with(|| Docs {
                    router: docs.router.clone(),
                    index: docs.index.clone(),
                    directory: docs.directory.clone(),
                    maps: docs.maps.clone(),
                    ..Docs::default()
                });
            self.unsaved_shapes.insert(at);
            self.reshaped.insert(at);
            let touched: Vec<Inc> = head.chunks.iter().map(|chunk| chunk.inc).collect();
            for chunk in head.chunks {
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
            for ids in head.ids {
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
            for slots in head.slots {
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
            let content = *self.contents.get(at).ok_or_else(|| lost("container"))?;
            if content == Content::Marks {
                was.values = docs.named(was.chunks.values());
                was.valued = docs.valued.clone();
                let last = |valued: &Valued| valued.shelves.last().map(|shelf| shelf.number);
                self.stale |= head.valued.given != docs.valued.given
                    || last(&head.valued) != last(&docs.valued);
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
            landing.keep(at, content, was, docs, &touched);
        }
        self.retained.insert(self.sequence, landing);
        self.unsaved_landings.insert(self.sequence);
        self.collect();
        Ok(())
    }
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

/// A value with the items a view does not hold written new, and their ids by container.
type Unplaced = Option<(Value, Vec<Vec<Option<String>>>)>;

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
fn again(refusal: &StorageError) -> StorageError {
    match refusal {
        StorageError::Inadmissible(code, message) => {
            StorageError::Inadmissible(*code, message.clone())
        }
        StorageError::Invariant(message) => StorageError::Invariant(message.clone()),
        other => StorageError::Unsatisfiable(other.to_string()),
    }
}

/// docs/spec/fields/kinds.yaml, Commands
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn crowded() -> StorageError {
    StorageError::Inadmissible(
        crate::types::Refusal::LimitExceeded,
        format!(
            "a record holds more than {} commands",
            value::Limits::RECORD_COMMANDS
        ),
    )
}

/// docs/spec/fields/kinds.yaml, Opaque
#[cold]
#[optimize(size)]
#[inline(never)]
fn unlaid() -> StorageError {
    StorageError::InvalidArgument(
        "a value whose _ids do not lay over the field as one write".to_owned(),
    )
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

fn reached_mut<'a>(value: &'a mut Value, address: &[String]) -> Option<&'a mut Value> {
    address.iter().try_fold(value, |at, key| match at {
        Value::Object(fields) => fields.get_mut(key),
        _ => None,
    })
}

/// `items` written new where `held` does not hold an item's `_id`, each such id onto `placed` at
/// its item's place, `None` beside every other: a tree's in pre-order, each node under a parent
/// written new naming it by its place.
fn unplaced(
    items: &[Value],
    tree: bool,
    held: &FxHashSet<String>,
    placed: &mut Vec<Option<String>>,
) -> Result<Vec<Value>, StorageError> {
    let order = if tree {
        sequence::flat::preorder(items).map_err(crate::fields::engine)?
    } else {
        items.iter().map(|item| (item, None)).collect()
    };
    let kept = |node: &Value| match node.get("_id") {
        Some(Value::String(id)) if held.contains(id) => Some(Value::String(id.clone())),
        _ => None,
    };
    let mut out = Vec::with_capacity(order.len());
    for (item, parent) in &order {
        let Value::Object(fields) = item else {
            placed.push(None);
            out.push((*item).clone());
            continue;
        };
        let mut fields = fields.clone();
        let id = match fields.get("_id") {
            Some(Value::String(id)) if !held.contains(id) => Some(id.clone()),
            _ => None,
        };
        if id.is_some() {
            fields.remove("_id");
        }
        if let Some(parent) = parent {
            let place = u32::try_from(*parent).map_err(|_| unlaid())?;
            let named = order.get(*parent).and_then(|(node, _)| kept(node));
            fields.insert(
                "parent",
                named.unwrap_or_else(|| Value::Float64(f64::from(place))),
            );
        }
        placed.push(id);
        out.push(Value::Object(fields));
    }
    Ok(out)
}

fn renaming(op: &mut Op, name: &dyn Fn(&mut ItemId)) {
    match op {
        Op::Put { items, .. } => {
            for item in items {
                name(&mut item.id);
            }
        }
        Op::Nest { parent, items, .. } => {
            if let Some(parent) = parent {
                name(parent);
            }
            for item in items {
                name(&mut item.id);
            }
        }
        Op::Drop { id } | Op::Move { id, .. } | Op::Set { id, .. } => name(id),
        Op::Hang { id, parent, .. } => {
            name(id);
            if let Some(parent) = parent {
                name(parent);
            }
        }
        Op::Ahead(inner) => renaming(inner, name),
        Op::Insert { .. } | Op::Delete { .. } | Op::Mark { .. } | Op::Keyed { .. } => {}
    }
}
