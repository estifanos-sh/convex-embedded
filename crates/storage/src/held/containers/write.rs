//! A client's write and jump, and the re-key of records a seed held.

use std::rc::Rc;

use crate::error::StorageError;
use crate::held::fine::Reading;
use crate::held::flush::{Doc, relaid};
use crate::held::record::{Mutation, Phase};
use crate::held::view::lost;
use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Writer;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{self, Content, Doc as Read, Edited};
use sequence::chunk::items::ItemId;
use sequence::chunk::key::{Author, El, Inc, Key, Run, Tie, Who};
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::mint::{Minted, mint};
use sequence::chunk::op::Op;
use sequence::chunk::pages::Pages;
use sequence::chunk::router::Router;
use sequence::chunk::text::{Seg, Span, Text, count};
use sequence::chunk::values::Valued;
use value::{Domain, Hasher, Hex, Value};

use super::{Containers, Docs, Draft, Head, Landed, Seed, Shown, Traces, undeclared};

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
        let theirs = Theirs {
            value: landed.read()?,
            field: &landed,
            addresses: &answered,
            maps: &maps,
        };
        let mut snakes = Snakes::default();
        let rebased = self.rebased(&theirs, &unsent, &mut snakes);
        let Snakes { counted, .. } = snakes;
        self.folds.aligned += counted.aligned;
        self.folds.keyed += counted.keyed;
        self.folds.span += counted.span;
        self.folds.edits += counted.edits;
        self.folds.steps += counted.steps;
        let (images, mut unkeyed) = rebased?;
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

    /// docs/spec/fields/log.yaml, Unlanded: whether the seed's items are named by the positions
    /// of the value it was taken from, not by ids the log placed: a list or tree of the seed holds
    /// an object, whose identity is its `_id` (fields/kinds.yaml, Diff), and that value named none
    /// by `_id`. A list of plain values is its own identity (fields/kinds.yaml, Values), which
    /// the re-key keeps by value.
    pub fn positional(&self) -> Result<bool, StorageError> {
        if self.origin.is_none_or(|origin| origin.named) || self.sequences().next().is_none() {
            return Ok(false);
        }
        let seeded = fold::render(&self.kind, &self.shown(&[])).map_err(crate::fields::engine)?;
        Ok(self.sequences().any(|(address, _)| {
            items(&seeded, address)
                .iter()
                .any(|item| matches!(item, Value::Object(_)))
        }))
    }

    /// The record keyed again on the head as the write of `image`, or its refusal. An item of
    /// `image` the view does not hold, which a record of the device placed over the seed, keeps
    /// the id it rendered under ([`Containers::placing`]).
    fn rekey(&mut self, record: &Draft, image: &Value) -> Result<(), StorageError> {
        self.fresh()?;
        let unplaced = self.unplacing(&self.shown(&self.view), image)?;
        let written = unplaced.as_ref().map_or(image, |(written, _)| written);
        let mut edits = self.edits(written, self.sequence, record.client)?;
        if let Some((_, placed)) = unplaced {
            let (own, unindexed) = (Who::Index(self.own_index()), self.own.is_none());
            let swap = |edits: &mut [Edited], from: Who, to: Who| {
                for edited in edits {
                    for op in &mut edited.ops {
                        crate::held::session::rename(op, &mut |who| {
                            if who == from { to } else { who }
                        });
                    }
                }
            };
            if unindexed {
                swap(&mut edits, Who::OWN, own);
            }
            edits = self.placing(&self.view, edits, placed, image)?;
            if unindexed {
                swap(&mut edits, own, Who::OWN);
            }
        }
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
    /// the landed log, taken as one outside write over the seed (merge.yaml, Born): the fold's own
    /// merge of what others wrote since the value the device seeded from and what this device
    /// wrote on it. A record the fold refuses is answered with what the seed showed once it held
    /// it, the rest folded without it; every record is, when the outside write is.
    fn rebased(
        &self,
        theirs: &Theirs<'_>,
        unsent: &[i64],
        snakes: &mut Snakes,
    ) -> Result<Rebased, StorageError> {
        let records = unsent
            .iter()
            .map(|counter| self.records.get(counter).ok_or_else(|| lost("record")))
            .collect::<Result<Vec<&Draft>, StorageError>>()?;
        let mut over = vec![Docs::default(); self.head.len()];
        let mut traced = Traces::default();
        let outside = match self.outside(theirs, &mut over, &mut traced, snakes) {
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

    /// What `theirs` renders as one write over the seed, folded into `over`
    /// ([`Containers::adopting`]), under the index the dictionary gives next past the seed's 0, as
    /// the deployment's adoption of an outside write takes it (`Field.adopted`): an id it mints
    /// never names one of the seed's items (fields/merge.yaml, Born) before
    /// [`Containers::placing`] renames it. A text keeps each char the log holds under the seed's
    /// own key ([`kept`]), as a list keeps each item it holds by `_id`, so a record keyed against
    /// the seed's chars names those the log does.
    fn outside(
        &self,
        theirs: &Theirs<'_>,
        over: &mut [Docs],
        traced: &mut Traces,
        snakes: &mut Snakes,
    ) -> Result<Draft, StorageError> {
        let mut hasher = Hasher::new(Domain::PLAIN);
        hasher.value(&theirs.value);
        let digest = Hex::encode(&hasher.finish());
        let writer = Writer::adopt("", (0, ""), digest.get(..32).unwrap_or(&digest));
        let author = (Author::device(Who::Index(1)), writer.tie());
        let mut counter = 0;
        let mut edits = self.adopting(&theirs.value, author, &mut counter)?;
        let retie = self.ties(theirs);
        for (at, (address, content)) in self.addresses.iter().zip(&self.contents).enumerate() {
            if *content != Content::Text {
                continue;
            }
            edits.retain(|edited| edited.address != *address);
            let (Some(seed), Some(now)) = (self.head.get(at), theirs.field.head.get(at)) else {
                return Err(lost("container"));
            };
            let ours = joined(seed);
            let keyed = retie
                .map(|(from, to)| retied(&ours, from, to))
                .transpose()?;
            let mut through = seed.maps.clone();
            for map in theirs
                .addresses
                .iter()
                .zip(theirs.maps)
                .filter(|(held, _)| *held == address)
                .flat_map(|(_, maps)| maps)
            {
                through.insert(map.clone());
            }
            let ops = kept(
                &ours,
                keyed.as_ref().unwrap_or(&ours),
                &joined(now),
                &through,
                &seed.router,
                author,
                &mut counter,
                snakes,
            )?;
            if !ops.is_empty() {
                edits.push(Edited {
                    address: address.clone(),
                    ops,
                });
            }
        }
        let outside = Draft::new(0, Mutation::default(), 0, 0, edits);
        folded(self.fold_into(&[], &[], over, &[&outside], traced))?;
        Ok(outside)
    }

    /// The seed's keys as the log's first state keys them (docs/spec/fields/merge.yaml, Born):
    /// the tie the seed's own adoption minted under and the tie of the writer at the dictionary's
    /// index 0, which the log's first state adopts the row under, where they differ; none where
    /// they agree or either holds no char of that index. A seed of a row the first state rendered
    /// digests that row, its items' `_id`s with it, not the value the deployment adopted, so only
    /// the log names that writer's tie. A first state is a pure function of its value and that
    /// tie, which only the place its adoption mints reads, so the same value born under the other
    /// tie cuts its chunks alike and keys each char as the seed does under that place minted
    /// again ([`retied`]).
    fn ties(&self, theirs: &Theirs<'_>) -> Option<(Tie, Tie)> {
        let (own, first) = (self.first_tie()?, theirs.field.first_tie()?);
        (own != first).then_some((own, first))
    }

    /// The tie of the writer at the dictionary's index 0, as a key of a text holds it.
    fn first_tie(&self) -> Option<Tie> {
        let first = Author::device(Who::Index(0));
        self.contents
            .iter()
            .zip(&self.head)
            .filter(|(content, _)| **content == Content::Text)
            .flat_map(|(_, docs)| docs.chunks.values())
            .flat_map(|chunk| chunk.text.segs.iter())
            .flat_map(|seg| seg.run.iter())
            .find(|el| el.author() == Some(first))
            .and_then(El::tie)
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

/// The landed log a re-key reads: its value, its containers, and the maps its answer carried by
/// address.
struct Theirs<'a> {
    value: Value,
    field: &'a Containers,
    addresses: &'a [Vec<String>],
    maps: &'a [Vec<Map>],
}

/// A value with the items a view does not hold written new, and their ids by container.
type Unplaced = Option<(Value, Vec<Vec<Option<String>>>)>;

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

/// A container's text in its router's order.
fn joined(docs: &Docs) -> Text {
    let chunks: Vec<&Chunk> = docs
        .router
        .entries()
        .iter()
        .filter_map(|entry| docs.chunks.get(&entry.inc))
        .collect();
    Text {
        segs: Pages::joined(chunks.iter().map(|chunk| &chunk.text.segs)),
    }
}

/// docs/spec/fields/log.yaml, Unlanded: the ops that take the seed's text `seed` to the landed
/// text `now` as one outside write minted under `author`'s `counter`. Each char `now` holds under
/// the key `keyed`, the seed as the log's first state keys it, holds the char at its place by,
/// through `maps`, stands where it is the same character; between two that stand, the fewest
/// chars deleted and inserted take the seed's to `now`'s ([`Snakes`]), across the whole text where
/// the log holds none of those keys. The write law's one window (docs/spec/fields/kinds.yaml,
/// Diff) would write anew every char between two edits others made apart, and a record keyed on
/// one of them would delete or anchor on a char the log no longer shows.
#[expect(
    clippy::too_many_arguments,
    reason = "one container's texts, its keys and the outside write's author, all read together"
)]
fn kept(
    seed: &Text,
    keyed: &Text,
    now: &Text,
    maps: &Maps,
    router: &Router,
    author: (Author, Tie),
    counter: &mut i64,
    snakes: &mut Snakes,
) -> Result<Vec<Op>, StorageError> {
    let engine = crate::fields::engine;
    let segs: Vec<&Seg> = seed.segs.iter().collect();
    let lookup: Vec<&Seg> = keyed.segs.iter().collect();
    let ours: Vec<char> = seed.render().chars().collect();
    let theirs: Vec<char> = now.render().chars().collect();
    let same = |from: usize, landed: usize| {
        ours.get(from)
            .is_some_and(|char| theirs.get(landed) == Some(char))
    };
    let mut shared = Vec::new();
    for (landed, from, len) in self::shared(&lookup, now, maps)? {
        let mut at = 0;
        while at < len {
            let start = at;
            while at < len && same(from + at, landed + at) {
                at += 1;
            }
            if at > start {
                shared.push((landed + start, from + start, at - start));
            }
            while at < len && !same(from + at, landed + at) {
                at += 1;
            }
        }
    }
    let mut matched = Vec::with_capacity(shared.len());
    snakes.counted.aligned += 1;
    let (mut s, mut n) = (0, 0);
    for (landed, from, len) in
        shared
            .into_iter()
            .chain(std::iter::once((theirs.len(), ours.len(), 0)))
    {
        if landed < n || from < s {
            continue;
        }
        snakes.align(
            (ours.get(s..from).unwrap_or_default(), s),
            (theirs.get(n..landed).unwrap_or_default(), n),
            &mut matched,
        );
        matched.push((from, landed, len));
        snakes.counted.keyed += len as u64;
        (s, n) = (from + len, landed + len);
    }
    matched.sort_unstable();
    let mut keys = Keys {
        segs: &segs,
        at: 0,
        start: 0,
    };
    let mut ops = Vec::new();
    let (mut s, mut n) = (0, 0);
    for (from, landed, len) in matched {
        if from > s {
            ops.push(Op::Delete {
                spans: keys.spans(s, from),
            });
        }
        if landed > n {
            let text: String = theirs.get(n..landed).unwrap_or_default().iter().collect();
            let left = s.checked_sub(1).and_then(|at| keys.at(at));
            let right = keys.at(from);
            let len = landed - n;
            let Minted { run, off } = mint(
                left.as_ref()
                    .map(|span| Key::char(&span.run, span.off))
                    .as_ref(),
                right
                    .as_ref()
                    .map(|span| Key::char(&span.run, span.off))
                    .as_ref(),
                len,
                author,
                counter,
                router,
            )
            .map_err(engine)?;
            ops.push(Op::Insert {
                spans: vec![Span { run, off, len }],
                text,
            });
        }
        (s, n) = (from + len, landed + len);
    }
    Ok(ops)
}

/// Each stretch of chars `now` holds under the keys the seed's `segs` hold them by, through
/// `maps`: the log's char, the seed's, and its length, in the log's order.
fn shared(
    segs: &[&Seg],
    now: &Text,
    maps: &Maps,
) -> Result<Vec<(usize, usize, usize)>, StorageError> {
    let mut held: FxHashMap<Run, Vec<(i64, usize, usize)>> = FxHashMap::default();
    let mut through = FxHashSet::default();
    let mut at = 0;
    for seg in segs {
        let span = Span {
            run: Run::clone(&seg.run),
            off: seg.off,
            len: seg.len,
        };
        let pieces = maps
            .current(&span, u32::MAX, &mut through)
            .map_err(crate::fields::engine)?;
        if pieces.iter().map(|piece| piece.len).sum::<usize>() == seg.len {
            let mut from = at;
            for piece in pieces {
                held.entry(piece.run)
                    .or_default()
                    .push((piece.off, piece.len, from));
                from += piece.len;
            }
        }
        at += seg.len;
    }
    for ranges in held.values_mut() {
        ranges.sort_unstable();
    }
    let mut shared = Vec::new();
    let mut at = 0;
    for seg in &now.segs {
        if let Some(ranges) = held.get(&seg.run) {
            let first = ranges.partition_point(|(off, len, _)| off + count(*len) <= seg.off);
            for (off, len, from) in ranges.get(first..).unwrap_or_default() {
                if *off >= seg.end() {
                    break;
                }
                let (lo, hi) = ((*off).max(seg.off), (off + count(*len)).min(seg.end()));
                let gap = |a: i64, b: i64| usize::try_from(b - a).map_err(|_| lost("a char key"));
                shared.push((at + gap(seg.off, lo)?, from + gap(*off, lo)?, gap(lo, hi)?));
            }
        }
        at += seg.len;
    }
    shared.sort_unstable();
    Ok(shared)
}

/// The fewest chars' deletes and inserts that take one text to another, by Myers' bisection in
/// linear space (Myers, "An O(ND) Difference Algorithm and Its Variations", 1986, §4b, as
/// diff-match-patch's `diff_bisect` runs it): its cost is the two texts' length times the chars
/// they differ by, and its memory their length.
#[derive(Default)]
struct Snakes {
    forward: Vec<isize>,
    backward: Vec<isize>,
    counted: Counted,
}

/// What a seeded re-key's alignment did, which [`Folds`](super::Folds) sums.
#[derive(Default)]
struct Counted {
    aligned: u64,
    keyed: u64,
    span: u64,
    edits: u64,
    steps: u64,
}

impl Snakes {
    /// Each stretch `ours` and `theirs` keep, from their offsets in the seed and in the log,
    /// pushed onto `matched` as the seed's char, the log's, and its length, in no order.
    fn align(
        &mut self,
        (ours, mine): (&[char], usize),
        (theirs, landed): (&[char], usize),
        matched: &mut Vec<(usize, usize, usize)>,
    ) {
        let whole = ours.len() + theirs.len();
        let mut kept = 0;
        let mut pending = vec![(0, ours.len(), 0, theirs.len())];
        while let Some((mut lo, mut hi, mut from, mut to)) = pending.pop() {
            let same =
                |at: usize, by: usize| ours.get(at).is_some() && ours.get(at) == theirs.get(by);
            let head = (0..(hi - lo).min(to - from))
                .take_while(|i| same(lo + i, from + i))
                .count();
            kept += head;
            if head > 0 {
                matched.push((mine + lo, landed + from, head));
                (lo, from) = (lo + head, from + head);
            }
            let tail = (0..(hi - lo).min(to - from))
                .take_while(|i| same(hi - 1 - i, to - 1 - i))
                .count();
            kept += tail;
            if tail > 0 {
                matched.push((mine + hi - tail, landed + to - tail, tail));
                (hi, to) = (hi - tail, to - tail);
            }
            if lo == hi || from == to {
                continue;
            }
            let Some((across, down)) = self.split(
                ours.get(lo..hi).unwrap_or_default(),
                theirs.get(from..to).unwrap_or_default(),
            ) else {
                continue;
            };
            pending.push((lo, lo + across, from, from + down));
            pending.push((lo + across, hi, from + down, to));
        }
        self.counted.span += whole as u64;
        self.counted.edits += (whole - 2 * kept) as u64;
    }

    /// Where a shortest edit of `ours` into `theirs`, which share no first and no last char,
    /// crosses its middle, as a place in each strictly inside them; none when they share no char.
    fn split(&mut self, ours: &[char], theirs: &[char]) -> Option<(usize, usize)> {
        let (wide, tall) = (ours.len().cast_signed(), theirs.len().cast_signed());
        let most = (wide + tall + 1) / 2;
        let width = (2 * most).cast_unsigned();
        let delta = wide - tall;
        let front = delta % 2 != 0;
        self.forward.clear();
        self.forward.resize(width, -1);
        self.backward.clear();
        self.backward.resize(width, -1);
        let at = |v: &[isize], k: isize| v.get((most + k).cast_unsigned()).copied().unwrap_or(-1);
        let set = |v: &mut [isize], k: isize, x: isize| {
            if let Some(slot) = v.get_mut((most + k).cast_unsigned()) {
                *slot = x;
            }
        };
        let char_of = |chars: &[char], at: isize| chars.get(at.cast_unsigned()).copied();
        let next = |v: &[isize], k: isize, step: isize| {
            if k == -step || (k != step && at(v, k - 1) < at(v, k + 1)) {
                at(v, k + 1)
            } else {
                at(v, k - 1) + 1
            }
        };
        set(&mut self.forward, 1, 0);
        set(&mut self.backward, 1, 0);
        let (mut start, mut end, mut back_start, mut back_end) = (0, 0, 0, 0);
        for step in 0..most {
            let mut diagonal = -step + start;
            while diagonal <= step - end {
                self.counted.steps += 1;
                let mut across = next(&self.forward, diagonal, step);
                let mut down = across - diagonal;
                while across < wide && down < tall && char_of(ours, across) == char_of(theirs, down)
                {
                    (across, down) = (across + 1, down + 1);
                }
                set(&mut self.forward, diagonal, across);
                if across > wide {
                    end += 2;
                } else if down > tall {
                    start += 2;
                } else if front {
                    let reached = at(&self.backward, delta - diagonal);
                    if reached != -1 && across >= wide - reached {
                        return inside((across, down), (wide, tall));
                    }
                }
                diagonal += 2;
            }
            let mut diagonal = -step + back_start;
            while diagonal <= step - back_end {
                self.counted.steps += 1;
                let mut across = next(&self.backward, diagonal, step);
                let mut down = across - diagonal;
                while across < wide
                    && down < tall
                    && char_of(ours, wide - across - 1) == char_of(theirs, tall - down - 1)
                {
                    (across, down) = (across + 1, down + 1);
                }
                set(&mut self.backward, diagonal, across);
                if across > wide {
                    back_end += 2;
                } else if down > tall {
                    back_start += 2;
                } else if !front {
                    let ahead = at(&self.forward, delta - diagonal);
                    if ahead != -1 && ahead >= wide - across {
                        return inside((ahead, ahead - (delta - diagonal)), (wide, tall));
                    }
                }
                diagonal += 2;
            }
        }
        None
    }
}

/// A split strictly inside both texts, so each half is shorter than the whole.
fn inside((across, down): (isize, isize), (wide, tall): (isize, isize)) -> Option<(usize, usize)> {
    let whole = (across <= 0 && down <= 0) || (across >= wide && down >= tall);
    let within = across >= 0 && down >= 0 && across <= wide && down <= tall;
    (!whole && within).then(|| (across.cast_unsigned(), down.cast_unsigned()))
}

/// The seed's char keys by visible position, read by a cursor that moves a segment at a time, so
/// the stretches of one text, read in order, walk its segments once.
struct Keys<'a> {
    segs: &'a [&'a Seg],
    at: usize,
    start: usize,
}

impl Keys<'_> {
    /// Moves the cursor to the segment holding position `index`, or past the last.
    fn seek(&mut self, index: usize) {
        while self.start > index && self.at > 0 {
            self.at -= 1;
            self.start -= self.segs.get(self.at).map_or_default(|seg| seg.len);
        }
        while let Some(seg) = self.segs.get(self.at)
            && self.start + seg.len <= index
        {
            self.start += seg.len;
            self.at += 1;
        }
    }

    /// The char at position `index`, as a span of one.
    fn at(&mut self, index: usize) -> Option<Span> {
        self.seek(index);
        let seg = self.segs.get(self.at)?;
        Some(Span {
            run: Run::clone(&seg.run),
            off: seg.off + count(index - self.start),
            len: 1,
        })
    }

    /// The chars at positions `from` to `to`, a span for each segment they cross.
    fn spans(&mut self, from: usize, to: usize) -> Vec<Span> {
        let mut out = Vec::new();
        if from >= to {
            return out;
        }
        self.seek(from);
        let (mut at, mut start) = (self.at, self.start);
        while let Some(seg) = self.segs.get(at)
            && start < to
        {
            let (lo, hi) = (from.max(start), to.min(start + seg.len));
            if lo < hi {
                out.push(Span {
                    run: Run::clone(&seg.run),
                    off: seg.off + count(lo - start),
                    len: hi - lo,
                });
            }
            start += seg.len;
            at += 1;
        }
        out
    }
}

/// `text` with the place its adoption minted under the tie `from` minted under `to` instead: the
/// keys of the same value born under `to` ([`Containers::ties`]). A first state adopts a text
/// into its empty container as one run minted between no chars, whose place is the only one of
/// the writer at the dictionary's index 0, so it is that place minted again under the other tie
/// that each run holding it takes. The segments that share a run share its copy.
fn retied(text: &Text, from: Tie, to: Tie) -> Result<Text, StorageError> {
    let author = Author::device(Who::Index(0));
    let router = Router::new(vec![sequence::chunk::router::Entry {
        inc: 1,
        version: 0,
        chars: 0,
    }]);
    let placed = |tie: Tie| -> Result<Option<El>, StorageError> {
        let minted =
            mint(None, None, 1, (author, tie), &mut 0, &router).map_err(crate::fields::engine)?;
        Ok(minted.run.last().cloned())
    };
    let (Some(was), Some(now)) = (placed(from)?, placed(to)?) else {
        return Err(lost("a minted place"));
    };
    let mut last: Option<(Run, Run)> = None;
    let segs = text
        .segs
        .iter()
        .map(|seg| {
            let run = match &last {
                Some((before, after)) if Rc::ptr_eq(before, &seg.run) => Run::clone(after),
                _ => {
                    let after: Run = seg
                        .run
                        .iter()
                        .map(|el| if *el == was { now.clone() } else { el.clone() })
                        .collect();
                    last = Some((Run::clone(&seg.run), Run::clone(&after)));
                    after
                }
            };
            Seg {
                run,
                off: seg.off,
                len: seg.len,
                text: seg.text.clone(),
            }
        })
        .collect();
    Ok(Text { segs })
}
