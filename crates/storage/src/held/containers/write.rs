//! A client's write and jump, and the re-key of records a seed held.

use crate::error::StorageError;
use crate::held::fine::Reading;
use crate::held::flush::{Doc, relaid};
use crate::held::record::{Mutation, Phase};
use crate::held::view::lost;
use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Writer;
use sequence::chunk::fold::{self, Content, Doc as Read, Edited};
use sequence::chunk::items::ItemId;
use sequence::chunk::key::{Author, Inc, Who};
use sequence::chunk::map::Map;
use sequence::chunk::op::Op;
use sequence::chunk::values::Valued;
use value::{Domain, Hasher, Hex, Object, Value};

use super::{Containers, Docs, Draft, Head, Landed, Seed, Traces, undeclared};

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
        self.counter += 1;
        let stamp = self.frames.stamp;
        if let Some(refused) = self.lay(self.counter, mutation, client, stamp, edits)? {
            self.counter -= 1;
            return Err(refused);
        }
        Ok(Some(self.counter))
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
        self.unsaved_records.insert(record.dot());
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
    /// counter order, keeping its counter, which its queued push names: its write becomes the one
    /// it would have been on the landed log, the value that log renders taken as one write over
    /// the seed before every record, so what others wrote since the value the device seeded from
    /// stands beside what it wrote. A record the re-key refuses, by the fold or past a record's
    /// commands (docs/spec/fields/kinds.yaml, Commands), leaves the field and is answered, the
    /// others keyed without it; one refused once the answer stands as the head takes each later
    /// record with it, every one of them keyed over what it wrote.
    pub fn reseed(
        &mut self,
        mut heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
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
            return Ok(Vec::new());
        }
        let answered: Vec<Vec<String>> = heads.iter().map(|(address, _)| address.clone()).collect();
        let maps: Vec<Vec<Map>> = heads
            .iter_mut()
            .map(|(_, head)| std::mem::take(&mut head.maps))
            .collect();
        let mut landed = Self::empty(self.kind.clone())?;
        landed.jump(heads, own)?;
        let (images, mut unkeyed) = self.rebased(&landed.read()?, &unsent)?;
        let heads = landed.answered(answered, maps)?;
        let mut taken = Vec::with_capacity(unsent.len());
        for counter in &unsent {
            let record = self.records.remove(counter).ok_or_else(|| lost("record"))?;
            let dot = record.dot();
            self.unnote(dot);
            self.ranks.remove(&self.rank(&record));
            self.unsaved_records.insert(dot);
            taken.push(record);
        }
        self.stale = true;
        self.jump(heads, own)?;
        let mut images = images.into_iter().peekable();
        let mut broke: Option<StorageError> = None;
        for record in taken {
            let Some((_, image)) = images.next_if(|(counter, _)| *counter == record.counter) else {
                continue;
            };
            let refusal = match &broke {
                Some(first) => Some(again(first)),
                None => self.rekey(&record, &image).err(),
            };
            if let Some(refusal) = refusal {
                broke.get_or_insert_with(|| again(&refusal));
                unkeyed.push(Unkeyed {
                    counter: record.counter,
                    mutation: record.mutation,
                    shown: image,
                    refusal,
                });
            }
        }
        unkeyed.sort_by_key(|unkeyed| unkeyed.counter);
        Ok(unkeyed)
    }

    /// The record keyed again on the head as the write of `image`, or its refusal.
    fn rekey(&mut self, record: &Draft, image: &Value) -> Result<(), StorageError> {
        let edits = self.edits(image, self.sequence, record.client)?;
        let commands: usize = edits.iter().map(|edited| edited.ops.len()).sum();
        if commands > value::Limits::RECORD_COMMANDS {
            return Err(crowded());
        }
        let laid = self.lay(
            record.counter,
            record.mutation.clone(),
            record.client,
            record.stamp,
            edits,
        )?;
        laid.map_or(Ok(()), Err)
    }

    /// The value the seed shows once each of the records `unsent` folds over it after `theirs`,
    /// the landed log's value, taken as one outside write over the seed (merge.yaml, Born): the
    /// fold's own merge of what others wrote since the value the device seeded from and what this
    /// device wrote on it. A record the fold refuses is answered with what the seed showed once
    /// it held it, the rest folded without it; every record is, when the outside write is.
    fn rebased(&self, theirs: &Value, unsent: &[i64]) -> Result<Rebased, StorageError> {
        let records = unsent
            .iter()
            .map(|counter| self.records.get(counter).ok_or_else(|| lost("record")))
            .collect::<Result<Vec<&Draft>, StorageError>>()?;
        let mut over = vec![Docs::default(); self.head.len()];
        let mut traced = Traces::default();
        let outside = match self.outside(theirs, &mut over, &mut traced) {
            Ok(outside) => outside,
            Err(refusal) => {
                let refused = (0..records.len()).map(|at| (at, again(&refusal))).collect();
                return Ok((Vec::new(), self.unkeyed(&records, refused)?));
            }
        };
        let mut accepted: Vec<&Draft> = vec![&outside];
        let mut images = Vec::with_capacity(records.len());
        let mut refused = Vec::new();
        for (at, record) in records.iter().enumerate() {
            let image = folded(self.fold_into(&[], &[], &mut over, &[*record], &mut traced))
                .and_then(|()| {
                    fold::render(&self.kind, &self.shown(&over)).map_err(crate::fields::engine)
                });
            match image {
                Ok(image) => {
                    accepted.push(record);
                    images.push((record.counter, image));
                }
                Err(refusal) => {
                    refused.push((at, refusal));
                    over = vec![Docs::default(); self.head.len()];
                    traced = Traces::default();
                    folded(self.fold_into(&[], &[], &mut over, &accepted, &mut traced))?;
                }
            }
        }
        Ok((images, self.unkeyed(&records, refused)?))
    }

    /// `theirs` as one write over the seed, folded into `over`. An item `theirs` holds that the
    /// seed does not, which another writer placed since, goes under the id it holds there, the
    /// outside write minting none; a write that does not then show `theirs` is refused.
    fn outside(
        &self,
        theirs: &Value,
        over: &mut [Docs],
        traced: &mut Traces,
    ) -> Result<Draft, StorageError> {
        let mut hasher = Hasher::new(Domain::PLAIN);
        hasher.value(theirs);
        let digest = Hex::encode(&hasher.finish());
        let writer = Writer::adopt("", (0, ""), digest.get(..32).unwrap_or(&digest));
        let seed = self.shown(&[]);
        let mut held = FxHashSet::default();
        ids(
            &fold::render(&self.kind, &seed).map_err(crate::fields::engine)?,
            &mut held,
        );
        let mut placed = Vec::new();
        let written = unplaced(theirs, &held, &mut placed);
        let mut minted = 0;
        let mut edits = fold::diff(
            &self.kind,
            &seed,
            &written,
            (Author::device(Who::Index(0)), writer.tie()),
            &mut minted,
        )
        .map_err(crate::fields::engine)?;
        let renaming = !placed.is_empty();
        if renaming {
            renamed(&mut edits, placed)?;
        }
        let outside = Draft::new(0, Mutation::default(), 0, 0, edits);
        folded(self.fold_into(&[], &[], over, &[&outside], traced))?;
        if renaming
            && fold::render(&self.kind, &self.shown(over)).map_err(crate::fields::engine)?
                != *theirs
        {
            return Err(unlaid());
        }
        Ok(outside)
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

/// Each record's image over the seed, by its counter, and each record the fold refused.
type Rebased = (Vec<(i64, Value)>, Vec<Unkeyed>);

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
fn crowded() -> StorageError {
    StorageError::Inadmissible(
        crate::types::Refusal::LimitExceeded,
        format!(
            "a record holds more than {} commands",
            value::Limits::RECORD_COMMANDS
        ),
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unlaid() -> StorageError {
    StorageError::Invariant("the landed value does not lay over the seed as one write".to_owned())
}

/// Every item id `value` names.
fn ids(value: &Value, out: &mut FxHashSet<String>) {
    match value {
        Value::Array(items) => {
            for item in items {
                ids(item, out);
            }
        }
        Value::Object(fields) => {
            for (key, field) in fields.iter() {
                match field {
                    Value::String(id) if key == "_id" => {
                        out.insert(id.clone());
                    }
                    field => ids(field, out),
                }
            }
        }
        _ => {}
    }
}

/// `value` with the id of each item `held` does not name set aside, in value order onto
/// `placed`.
fn unplaced(value: &Value, held: &FxHashSet<String>, placed: &mut Vec<String>) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| unplaced(item, held, placed))
                .collect(),
        ),
        Value::Object(fields) => {
            let mut out = Object::with_capacity(fields.len());
            if let Some(Value::String(id)) = fields.get("_id")
                && !held.contains(id)
            {
                placed.push(id.clone());
            }
            for (key, field) in fields.iter() {
                match field {
                    Value::String(id) if key == "_id" && !held.contains(id) => {}
                    field => {
                        out.insert(key, unplaced(field, held, placed));
                    }
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Each item the outside write minted takes the id `placed` holds for it, in the write's order,
/// and every op naming it names that id.
fn renamed(edits: &mut [Edited], placed: Vec<String>) -> Result<(), StorageError> {
    let mut placed = placed.into_iter();
    let mut names: FxHashMap<ItemId, ItemId> = FxHashMap::default();
    for edited in edits.iter_mut() {
        for op in &mut edited.ops {
            if let Op::Put { items, .. } | Op::Nest { items, .. } = op {
                for item in items {
                    let id = placed
                        .next()
                        .as_deref()
                        .and_then(ItemId::decode)
                        .ok_or_else(unlaid)?;
                    names.insert(item.id, id);
                    item.id = id;
                }
            }
        }
    }
    if placed.next().is_some() {
        return Err(unlaid());
    }
    let name = |id: &mut ItemId| {
        if let Some(named) = names.get(id) {
            *id = *named;
        }
    };
    for edited in edits.iter_mut() {
        for op in &mut edited.ops {
            renaming(op, &name);
        }
    }
    Ok(())
}

fn renaming(op: &mut Op, name: &dyn Fn(&mut ItemId)) {
    match op {
        Op::Drop { id } | Op::Move { id, .. } | Op::Set { id, .. } => name(id),
        Op::Nest {
            parent: Some(parent),
            ..
        } => name(parent),
        Op::Hang { id, parent, .. } => {
            name(id);
            if let Some(parent) = parent {
                name(parent);
            }
        }
        Op::Ahead(inner) => renaming(inner, name),
        _ => {}
    }
}
