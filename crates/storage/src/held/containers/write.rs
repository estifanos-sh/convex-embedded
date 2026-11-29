//! A client's write and jump, and the re-key of records a seed held.

use crate::error::StorageError;
use crate::held::fine::Reading;
use crate::held::flush::{Doc, relaid};
use crate::held::record::{Mutation, Phase};
use crate::held::view::lost;
use rustc_hash::FxHashSet;
use sequence::Writer;
use sequence::chunk::fold::{self, Content, Doc as Read, Edited};
use sequence::chunk::key::{Author, Inc, Who};
use sequence::chunk::values::Valued;
use value::{Domain, Hasher, Hex, Value};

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
    /// stands beside what it wrote.
    pub fn reseed(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        self.stand();
        let unsent: Vec<i64> = self
            .records
            .values()
            .filter(|record| record.phase == Phase::Local)
            .map(|record| record.counter)
            .collect();
        if unsent.is_empty() {
            return self.jump(heads, own);
        }
        let mut landed = Self::empty(self.kind.clone())?;
        landed.jump(heads.clone(), own)?;
        let images = self.rebased(&landed.read()?, &unsent)?;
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
        for (record, image) in taken.into_iter().zip(images) {
            let edits = self.edits(&image, self.sequence, record.client)?;
            let (counter, client, stamp) = (record.counter, record.client, record.stamp);
            if let Some(refused) = self.lay(counter, record.mutation, client, stamp, edits)? {
                return Err(refused);
            }
        }
        Ok(())
    }

    /// The value the seed shows once each of the records `unsent` folds over it after `theirs`,
    /// the landed log's value, taken as one outside write over the seed (merge.yaml, Born): the
    /// fold's own merge of what others wrote since the value the device seeded from and what this
    /// device wrote on it.
    fn rebased(&self, theirs: &Value, unsent: &[i64]) -> Result<Vec<Value>, StorageError> {
        let mut hasher = Hasher::new(Domain::PLAIN);
        hasher.value(theirs);
        let digest = Hex::encode(&hasher.finish());
        let outside = Writer::adopt("", (0, ""), digest.get(..32).unwrap_or(&digest));
        let mut minted = 0;
        let edits = fold::diff(
            &self.kind,
            &self.shown(&[]),
            theirs,
            (Author::device(Who::Index(0)), outside.tie()),
            &mut minted,
        )
        .map_err(crate::fields::engine)?;
        let mut over = vec![Docs::default(); self.head.len()];
        let mut traced = Traces::default();
        let outside = Draft::new(0, Mutation::default(), 0, 0, edits);
        if let Some(refused) = self.fold_into(&[], &[], &mut over, &[&outside], &mut traced)? {
            return Err(refused);
        }
        let mut images = Vec::with_capacity(unsent.len());
        for counter in unsent {
            let record = self.records.get(counter).ok_or_else(|| lost("record"))?;
            if let Some(refused) = self.fold_into(&[], &[], &mut over, &[record], &mut traced)? {
                return Err(refused);
            }
            images
                .push(fold::render(&self.kind, &self.shown(&over)).map_err(crate::fields::engine)?);
        }
        Ok(images)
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
