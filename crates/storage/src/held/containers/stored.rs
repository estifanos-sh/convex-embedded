//! docs/spec/fields/held.yaml, Flushed

use crate::error::StorageError;
use crate::held::flush::{
    Doc, Flush, Stored, Tip, addressed, laid, landing_number, mapped, relaid, retired, shape,
    shown_doc, shown_of, token_doc, token_of, unaddressed, unlaid, unmapped, unshape,
};
use crate::held::record::{Answer, Dot, Mutation};
use crate::held::view::lost;
use crate::held::{BOUND, Shows};
use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Content, Fold};
use sequence::chunk::key::{El, Inc, Tie};
use sequence::chunk::keyed::Slots;
use sequence::chunk::map::Maps;
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Seg, Text};
use sequence::chunk::values::{Valued, Values};
use sequence::{Kind, Writer};
use std::collections::BTreeSet;
use std::rc::Rc;
use value::{Domain, Hasher, Hex, Reader, Refusal, Value};

use super::folds::Cut;
use super::own::Own;
use super::{
    Containers, Docs, Draft, Landed, Layer, Origin, Rank, Seed, Traces, itemized, ordinal,
};
use sequence::chunk::fold::Doc as Read;

impl Containers {
    /// docs/spec/fields/log.yaml, Raw
    pub fn seed(kind: Kind, value: &Value) -> Result<Self, StorageError> {
        let mut hasher = Hasher::new(Domain::PLAIN);
        hasher.value(value);
        let digest = hasher.finish();
        let origin = digest.first_chunk().copied().map(u128::from_be_bytes);
        let digest = Hex::encode(&digest);
        let adopter = Writer::adopt((0, ""), digest.get(..32).unwrap_or(&digest));
        let index = sequence::chunk::fold::reserve(&kind, value);
        let mut seeded = Self::laid(kind, value, (adopter.tie(), index), &mut 0)?;
        let named = seeded.names(value);
        seeded.origin = origin.map(|digest| Origin { digest, named });
        Ok(seeded)
    }

    /// docs/spec/fields/merge.yaml, Born; docs/spec/fields/log.yaml, Reseeded
    pub fn laid(
        kind: Kind,
        value: &Value,
        adopter: (Tie, u32),
        next: &mut Inc,
    ) -> Result<Self, StorageError> {
        let mut seeded = Self::first(kind, next)?;
        match (&seeded.kind, value) {
            (Kind::Text, Value::String(text)) => seeded.born(text, next)?,
            (Kind::Text, raw) => seeded.raw_as(Some(Box::new(raw.clone()))),
            _ => seeded.adopted(value, adopter, next)?,
        }
        seeded.unsaved_shapes = seeded.containers.keys().copied().collect();
        seeded.unsaved_directories = seeded.containers.keys().copied().collect();
        Ok(seeded)
    }

    /// docs/spec/fields/merge.yaml, Born
    fn born(&mut self, text: &str, next: &mut Inc) -> Result<(), StorageError> {
        let inc = *next;
        let segs = if text.is_empty() {
            Vec::new()
        } else {
            vec![Seg::new(
                Rc::from([El::inc(inc)].as_slice()),
                0,
                text.to_owned(),
            )]
        };
        let chunk = Chunk::new(inc, Text::new(segs));
        let chars = u32::try_from(chunk.text.chars()).map_err(|_| lost("length"))?;
        let router = Router::new(vec![Entry {
            inc,
            version: 0,
            chars,
        }]);
        let mut docs = Docs::default();
        docs.chunks.insert(inc, chunk);
        let maps = Maps::default();
        let mut fold = Fold::new(Content::Text, router, &maps, &mut docs);
        fold.chunk(inc).map_err(crate::fields::engine)?;
        let folded = fold
            .finish(&BOUND, next, 0)
            .map_err(crate::fields::engine)?;
        let head = &mut self
            .containers
            .get_mut(&0)
            .ok_or_else(|| lost("container"))?
            .head;
        head.router = folded.router;
        for chunk in folded
            .chunks
            .into_iter()
            .filter(|chunk| head.router.holds(chunk.inc))
        {
            self.unsaved_docs.insert((0, Doc::Chunk, chunk.inc));
            head.chunks.insert(chunk.inc, chunk);
        }
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Born
    fn adopted(
        &mut self,
        value: &Value,
        adopter: (Tie, u32),
        next: &mut Inc,
    ) -> Result<(), StorageError> {
        let mut counter = sequence::chunk::fold::APART;
        let edits = match self.adopting(value, adopter, &mut counter) {
            Ok(edits) => edits,
            Err(StorageError::InvalidArgument(_)) => {
                self.raw_as(Some(Box::new(value.clone())));
                Vec::new()
            }
            Err(error) => return Err(error),
        };
        if !edits.is_empty() {
            self.headed(&Draft::new(0, Mutation::default(), 0, 0, edits), Some(next))?;
        }
        self.seed = Seed::Own;
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Floor; docs/spec/fields/log.yaml, Repointed
    pub fn unmap(&mut self, floor: Option<Inc>) {
        let (Some(floor), true) = (floor, self.records.is_empty()) else {
            return;
        };
        for (at, held) in &mut self.containers {
            let docs = &mut held.head;
            let unheld: Vec<Inc> = docs
                .maps
                .below(floor)
                .into_iter()
                .filter(|inc| {
                    !docs.router.holds(*inc)
                        || docs
                            .chunks
                            .get(inc)
                            .is_none_or(|chunk| chunk.text.chars() == 0)
                })
                .collect();
            for inc in unheld {
                docs.maps.remove(inc);
                self.unsaved_docs.insert((*at, Doc::Map, inc));
            }
        }
    }

    /// docs/spec/fields/log.yaml, Raw
    pub fn raw_as(&mut self, raw: Option<Box<Value>>) {
        if self.raw != raw {
            self.unkeep();
            self.shifted.set(true);
            self.unsaved_raw = true;
        }
        self.raw = raw;
    }

    /// docs/spec/fields/log.yaml, Viewed
    pub(super) fn headed(
        &mut self,
        record: &Draft,
        next: Option<&mut Inc>,
    ) -> Result<Landed, StorageError> {
        if record.edits.len() <= 1
            && self.records.is_empty()
            && !self
                .acks
                .values()
                .copied()
                .chain(self.stands.at())
                .any(|ack| ack <= self.sequence)
        {
            self.headed_alone(record, next)?;
            return Ok(Landed::default());
        }
        let mut landing = Landed::default();
        let mut over = Layer::new();
        let cut = next.is_some();
        self.hold_edits(record)?;
        if let Some(refused) = self.fold_cut(
            &Layer::new(),
            &Layer::new(),
            &mut over,
            &[record],
            &mut Traces::default(),
            Cut::Head(next),
        )? {
            return Err(refused);
        }
        for (at, folded) in over {
            if folded.chunks.is_empty()
                && folded.ids.is_empty()
                && folded.slots.is_empty()
                && folded.router.entries().is_empty()
            {
                continue;
            }
            let head = &mut self
                .containers
                .get_mut(&at)
                .ok_or_else(|| lost("container"))?
                .head;
            let mut was = Docs {
                router: head.router.clone(),
                index: head.index.clone(),
                directory: head.directory.clone(),
                ..Docs::default()
            };
            let touched: Vec<Inc> = folded.chunks.keys().copied().collect();
            for (inc, chunk) in folded.chunks {
                self.unsaved_docs.insert((at, Doc::Chunk, inc));
                if let Some(old) = head.chunks.insert(inc, chunk) {
                    was.chunks.insert(inc, old);
                }
            }
            for (number, ids) in folded.ids {
                self.unsaved_docs.insert((at, Doc::Ids, number));
                if let Some(old) = head.ids.insert(number, ids) {
                    was.ids.insert(number, old);
                }
            }
            for (number, slots) in folded.slots {
                self.unsaved_docs.insert((at, Doc::Slots, number));
                if let Some(old) = head.slots.insert(number, slots) {
                    was.slots.insert(number, old);
                }
            }
            head.router = folded.router;
            head.index = folded.index;
            head.directory = folded.directory;
            if !folded.valued.shelves.is_empty() {
                was.values = head.named(was.chunks.values());
                was.valued = head.valued.clone();
                self.revalue(at, folded.valued, folded.values)?;
            }
            let container = self
                .containers
                .get_mut(&at)
                .ok_or_else(|| lost("container"))?;
            let content = container.content;
            let head = &mut container.head;
            if cut {
                let Docs { chunks, router, .. } = head;
                chunks.retain(|inc, _| router.holds(*inc));
            }
            self.unsaved_shapes.insert(at);
            if relaid(&was.directory, &head.directory) {
                self.unsaved_directories.insert(at);
            }
            landing.keep((at, content), was, (head, &touched), false);
        }
        self.refold.mark(true);
        Ok(landing)
    }

    /// docs/spec/fields/log.yaml, Viewed
    fn headed_alone(&mut self, record: &Draft, next: Option<&mut Inc>) -> Result<(), StorageError> {
        self.hold_edits(record)?;
        let mut over = Layer::new();
        for edited in &record.edits {
            let at = self
                .slot_in(record, edited)
                .ok_or_else(|| lost("container"))?;
            let head = &mut self
                .containers
                .get_mut(&at)
                .ok_or_else(|| lost("container"))?
                .head;
            over.insert(
                at,
                Docs {
                    chunks: std::mem::take(&mut head.chunks),
                    ids: std::mem::take(&mut head.ids),
                    slots: std::mem::take(&mut head.slots),
                    ..Docs::default()
                },
            );
        }
        let cut = next.is_some();
        let mut traced = self.traces.take().unwrap_or_default();
        let folded = self.fold_cut(
            &Layer::new(),
            &Layer::new(),
            &mut over,
            &[record],
            &mut traced,
            Cut::Head(next),
        );
        for (at, folded) in over {
            let head = &mut self
                .containers
                .get_mut(&at)
                .ok_or_else(|| lost("container"))?
                .head;
            head.chunks = folded.chunks;
            head.ids = folded.ids;
            head.slots = folded.slots;
            if !folded.router.entries().is_empty() {
                head.router = folded.router;
            }
            if !folded.index.shelves().is_empty() {
                head.index = folded.index;
            }
            if !folded.directory.shelves().is_empty() {
                head.directory = folded.directory;
            }
            if !folded.valued.shelves.is_empty() {
                self.revalue(at, folded.valued, folded.values)?;
            }
            let head = &mut self
                .containers
                .get_mut(&at)
                .ok_or_else(|| lost("container"))?
                .head;
            if cut {
                let Docs { chunks, router, .. } = head;
                chunks.retain(|inc, _| router.holds(*inc));
            }
        }
        if let Some(refused) = folded? {
            self.refold.mark(true);
            return Err(refused);
        }
        for (at, doc) in traced.written.drain(..) {
            match doc {
                Read::Chunk(inc) => self.unsaved_docs.insert((at, Doc::Chunk, inc)),
                Read::Ids(number) => self.unsaved_docs.insert((at, Doc::Ids, number)),
                Read::Slots(number) => self.unsaved_docs.insert((at, Doc::Slots, number)),
                Read::Map(_) | Read::Entry(_) | Read::Scan | Read::Item(_) => false,
            };
            self.unsaved_shapes.insert(at);
        }
        self.recycle(traced);
        self.refold.mark(true);
        Ok(())
    }

    /// docs/spec/mutations/scheduler.yaml, Unreplicated
    pub fn fold(&mut self, counter: i64) -> Result<(), StorageError> {
        let (record, rank, resolved) =
            self.records.remove(counter).ok_or_else(|| lost("record"))?;
        self.unsaved_records.push(Dot::own(counter));
        self.unnote(Dot::own(counter));
        self.ranks.remove(&(rank, record.dot()));
        self.relent(resolved, true);
        let landing = self.headed(&record, None)?;
        self.sequence += 1;
        self.unkeep();
        if self.sequence > self.floor() {
            self.retained.insert(self.sequence, landing);
            self.unsaved_landings.insert(self.sequence);
        }
        self.collect();
        Ok(())
    }

    /// docs/spec/mutations/revisions.yaml, Shown
    #[must_use]
    pub fn floor(&self) -> u64 {
        let pending = self.records.values().next().map(|record| record.sequence);
        self.acks
            .values()
            .copied()
            .chain(self.stands.at())
            .chain(pending)
            .min()
            .unwrap_or(self.sequence)
    }

    /// docs/spec/fields/base.yaml, Restart
    #[must_use]
    pub const fn stands(&self) -> Shows {
        self.stands
    }

    /// docs/spec/fields/base.yaml, Restart
    pub fn show(&mut self, stands: Shows) {
        if self.stands == stands {
            return;
        }
        self.stands = stands;
        self.unsaved_shown = true;
        self.collect();
    }

    /// docs/spec/fields/base.yaml, Restart
    #[must_use]
    pub const fn opened(&self) -> u64 {
        self.opened
    }

    /// docs/spec/fields/base.yaml, Restart
    #[must_use]
    pub const fn rekeyed_past(&self, version: u64) -> bool {
        version < self.rekeyed_carried
    }

    /// docs/spec/fields/base.yaml, Restart
    #[must_use]
    pub const fn carried(&self) -> u64 {
        self.carried
    }

    /// docs/spec/fields/base.yaml, Restart
    pub fn landed_at(&mut self, token: u64) {
        self.unsaved_token |= self.token != token;
        self.token = token;
    }

    /// docs/spec/fields/held.yaml, Floored
    #[must_use]
    pub fn trailing(&self) -> usize {
        self.retained.len()
    }

    /// docs/spec/fields/held.yaml, Floored
    pub fn ack(&mut self, client: u32, sequence: u64) {
        let held = self.acks.entry(client).or_insert(sequence);
        *held = (*held).max(sequence);
        self.collect();
    }

    /// docs/spec/fields/held.yaml, Floored
    pub fn leave(&mut self, client: u32) {
        self.acks.remove(&client);
        if self.kept.as_ref().is_some_and(|kept| kept.client == client) {
            self.kept = None;
        }
        self.collect();
    }

    /// docs/spec/fields/log.yaml, Prepared
    pub fn retracted(&mut self, counter: i64) {
        if let Some(record) = self.records.get_mut(counter) {
            record.stage.settle(Answer::Retracted);
            self.unsaved_records.push(record.dot());
        }
    }

    /// docs/spec/fields/held.yaml, Flushed
    #[must_use]
    pub fn flushed(&self) -> bool {
        self.unsaved_docs.is_empty()
            && self.unsaved_shapes.is_empty()
            && self.unsaved_directories.is_empty()
            && self.unsaved_records.is_empty()
            && self.unsaved_landings.is_empty()
            && !self.unsaved_raw
            && !self.unsaved_owners
            && self.owners.flushed()
            && !self.unsaved_shown
            && !self.unsaved_token
            && self.seed != Seed::Stood
    }

    /// docs/spec/fields/held.yaml, Flushed
    #[expect(
        clippy::too_many_lines,
        reason = "docs/spec/fields/kinds.yaml, Composed"
    )]
    pub fn flush(&mut self) -> Result<Flush, StorageError> {
        if self.seed == Seed::Stood {
            self.seed = Seed::Landed;
        }
        self.retire_spent();
        self.unsaved_owners = false;
        let mut flush = Flush {
            head: Tip {
                own: self.own,
                owners: self.owners.head(),
                members: self.members.clone(),
                counter: self.counter,
                offs: self.offs,
                seeded: self.seed == Seed::Own,
                origin: self.origin.map(|origin| origin.digest),
                named: self.origin.is_some_and(|origin| origin.named),
                sequence: self.sequence,
                fed: self.fed.clone(),
                copied: self.copied,
                floor: self.floor,
            }
            .encode(),
            ..Flush::default()
        };
        self.owners.flush(&mut flush.docs)?;
        while let Some(at) = self.unsaved_shapes.pop_first() {
            let Some(held) = self.containers.get(&at) else {
                for doc in [Doc::Container, Doc::Values, Doc::Address] {
                    flush.docs.push((ordinal(at)?, doc, 0, None));
                }
                continue;
            };
            let docs = &held.head;
            flush.docs.push((
                ordinal(at)?,
                Doc::Container,
                0,
                Some(shape(&docs.router, &docs.index)?),
            ));
            if held.content == Content::Marks {
                flush
                    .docs
                    .push((ordinal(at)?, Doc::Values, 0, Some(docs.valued.encode())));
            }
            if itemized(&held.address) {
                flush.docs.push((
                    ordinal(at)?,
                    Doc::Address,
                    0,
                    Some(addressed(&held.address)),
                ));
            }
        }
        while let Some(at) = self.unsaved_directories.pop_first() {
            let laid = self
                .containers
                .get(&at)
                .map(|held| laid(&held.head.directory));
            flush.docs.push((ordinal(at)?, Doc::Directory, 0, laid));
        }
        let gone = Docs::default();
        while let Some((at, doc, number)) = self.unsaved_docs.pop_first() {
            let (docs, content) = match self.containers.get(&at) {
                Some(held) => (&held.head, held.content),
                None => (&gone, Content::List),
            };
            let written = match doc {
                Doc::Chunk if matches!(content, Content::List | Content::Tree) => {
                    self.paged.chunk(at, number, docs.chunks.get(&number))?
                }
                Doc::Ids => self.paged.ids(at, number, docs.ids.get(&number))?,
                Doc::Chunk => vec![(
                    doc,
                    number,
                    docs.chunks
                        .get(&number)
                        .map(Chunk::encode)
                        .transpose()
                        .map_err(crate::fields::engine)?,
                )],
                Doc::Slots => vec![(doc, number, docs.slots.get(&number).map(Slots::encode))],
                Doc::Values => vec![(doc, number, docs.values.get(&number).map(Values::encode))],
                Doc::Map => vec![(doc, number, docs.maps.get(number).map(mapped).transpose()?)],
                Doc::Container
                | Doc::Page
                | Doc::Directory
                | Doc::Raw
                | Doc::Landed
                | Doc::Shown
                | Doc::Token
                | Doc::Address
                | Doc::Retired
                | Doc::Spent => {
                    vec![(doc, number, None)]
                }
            };
            let at = ordinal(at)?;
            flush.docs.extend(
                written
                    .into_iter()
                    .map(|(doc, number, bytes)| (at, doc, number, bytes)),
            );
        }
        if std::mem::take(&mut self.unsaved_raw) {
            flush
                .docs
                .push((0, Doc::Raw, 0, self.raw.as_deref().map(Value::encode)));
        }
        self.flush_landings(&mut flush)?;
        let mut dots = std::mem::take(&mut self.unsaved_records);
        dots.sort_unstable();
        dots.dedup();
        for dot in &dots {
            flush
                .records
                .push((*dot, self.pending(*dot).map(Draft::encode).transpose()?));
        }
        dots.clear();
        self.unsaved_records = dots;
        Ok(flush)
    }

    /// docs/spec/mutations/revisions.yaml, Shown; docs/spec/fields/base.yaml, Restart
    fn flush_landings(&mut self, flush: &mut Flush) -> Result<(), StorageError> {
        if std::mem::take(&mut self.unsaved_shown) {
            flush.docs.push(shown_doc(self.stands));
        }
        if std::mem::take(&mut self.unsaved_token) {
            flush.docs.push(token_doc(self.token, self.control));
        }
        let first = self
            .records
            .values()
            .next()
            .map(|record| record.sequence)
            .into_iter()
            .chain(self.stands.at())
            .min();
        let past = match first {
            Some(first) => self.stored_landings.split_off(&(first + 1)),
            None => BTreeSet::new(),
        };
        for sequence in std::mem::replace(&mut self.stored_landings, past) {
            flush
                .docs
                .push((0, Doc::Landed, landing_number(sequence)?, None));
        }
        for sequence in std::mem::take(&mut self.unsaved_landings) {
            let Some(landing) = self.retained.get(&sequence) else {
                if self.stored_landings.remove(&sequence) {
                    flush
                        .docs
                        .push((0, Doc::Landed, landing_number(sequence)?, None));
                }
                continue;
            };
            if first.is_some_and(|first| sequence > first) {
                flush.docs.push((
                    0,
                    Doc::Landed,
                    landing_number(sequence)?,
                    Some(landing.encode(&self.containers)?),
                ));
                self.stored_landings.insert(sequence);
            }
        }
        Ok(())
    }

    /// docs/spec/fields/held.yaml, Flushed
    #[expect(
        clippy::too_many_lines,
        reason = "docs/spec/fields/kinds.yaml, Composed"
    )]
    pub fn open(kind: Kind, stored: &Stored) -> Result<Self, StorageError> {
        let mut writing = Tip::decode(&stored.head)?;
        writing.owners.restore(retired(stored))?;
        let mut field = Self::empty(kind)?;
        field.own = writing.own;
        field.writes(&writing.owners, writing.members);
        (field.counter, field.offs) = (writing.counter, writing.offs);
        field.sequence = writing.sequence;
        field.fed = writing.fed;
        field.copied = writing.copied;
        field.floored(writing.floor)?;
        field.origin = writing.origin.map(|digest| Origin {
            digest,
            named: writing.named,
        });
        field.seed = if writing.seeded {
            Seed::Own
        } else {
            Seed::Landed
        };
        let mut pages: FxHashMap<usize, FxHashMap<u32, &[u8]>> = FxHashMap::default();
        for (at, doc, id, bytes) in &stored.docs {
            let at = usize::try_from(*at).map_err(|_| lost("container"))?;
            match doc {
                Doc::Page => {
                    pages.entry(at).or_default().insert(*id, bytes.as_slice());
                    field.paged.stored(*id);
                }
                Doc::Address => {
                    let address = unaddressed(bytes)?;
                    let declared = field.declared(&address).ok_or_else(|| {
                        StorageError::corrupt(
                            "a held address",
                            "an undeclared container".to_owned(),
                        )
                    })?;
                    field.held_at(at, address, declared)?;
                }
                _ => {}
            }
        }
        let unpaged = FxHashMap::default();
        for (at, doc, number, bytes) in &stored.docs {
            let at = usize::try_from(*at).map_err(|_| lost("container"))?;
            let unread = |refusal: Refusal| StorageError::unread("a held doc", &refusal);
            let held = pages.get(&at).unwrap_or(&unpaged);
            match doc {
                Doc::Page | Doc::Address | Doc::Retired | Doc::Spent => continue,
                Doc::Landed => {
                    let landing = Landed::decode(bytes, &field)?;
                    field.retained.insert(u64::from(*number), landing);
                    field.stored_landings.insert(u64::from(*number));
                    continue;
                }
                Doc::Shown => {
                    field.stands = shown_of(bytes)?;
                    continue;
                }
                Doc::Token => {
                    (field.token, field.control) = token_of(bytes)?;
                    field.opened = field.token;
                    continue;
                }
                Doc::Raw => {
                    field.raw = Some(Box::new(Value::decode(bytes).map_err(unread)?));
                    continue;
                }
                _ => {}
            }
            let container = field
                .containers
                .get_mut(&at)
                .ok_or_else(|| lost("container"))?;
            let content = container.content;
            let docs = &mut container.head;
            match doc {
                Doc::Container => (docs.router, docs.index) = unshape(bytes)?,
                Doc::Directory => docs.directory = unlaid(bytes)?,
                Doc::Chunk if matches!(content, Content::List | Content::Tree) => {
                    let chunk = field
                        .paged
                        .read_chunk(at, *number, bytes, held)
                        .map_err(unread)?;
                    docs.chunks.insert(*number, chunk);
                }
                Doc::Chunk => {
                    docs.chunks
                        .insert(*number, Chunk::decode(bytes, *number).map_err(unread)?);
                }
                Doc::Ids => {
                    let ids = field
                        .paged
                        .read_ids(at, *number, bytes, held)
                        .map_err(unread)?;
                    docs.ids.insert(*number, ids);
                }
                Doc::Page
                | Doc::Address
                | Doc::Landed
                | Doc::Shown
                | Doc::Token
                | Doc::Raw
                | Doc::Retired
                | Doc::Spent => {}
                Doc::Slots => {
                    docs.slots
                        .insert(*number, Slots::decode(bytes, *number).map_err(unread)?);
                }
                Doc::Map => docs.maps.insert(unmapped(bytes)?),
                Doc::Values if *number == 0 => {
                    let mut reader = Reader::new(bytes);
                    docs.valued = Valued::read(&mut reader).map_err(unread)?;
                    reader.finish().map_err(unread)?;
                }
                Doc::Values => {
                    docs.values
                        .insert(*number, Values::decode(bytes, *number).map_err(unread)?);
                }
            }
        }
        let mut own = Vec::new();
        for (_, bytes) in &stored.records {
            let record = Draft::decode(bytes)
                .map_err(|refusal| StorageError::unread("a held record", &refusal))?;
            field.hold_edits(&record)?;
            match record.author {
                Some(_) => {
                    field.ranks.insert((record.frame_rank(), record.dot()));
                    field.placed_at.insert((record.sequence, record.dot()));
                    drop(field.seat(record.dot(), record));
                }
                None => own.push(record),
            }
        }
        field.records = Own::load(own);
        let ranked: Vec<(Rank, Dot)> = field
            .records
            .values()
            .map(|record| (field.records.rank(record), record.dot()))
            .collect();
        field.ranks.extend(ranked);
        field.unsaved_shapes.clear();
        field.unsaved_directories.clear();
        field.refold.mark(true);
        Ok(field)
    }

    fn revalue(
        &mut self,
        at: usize,
        directory: Valued,
        written: FxHashMap<Inc, Values>,
    ) -> Result<(), StorageError> {
        let head = &mut self
            .containers
            .get_mut(&at)
            .ok_or_else(|| lost("container"))?
            .head;
        for (number, values) in written {
            self.unsaved_docs.insert((at, Doc::Values, number));
            head.values.insert(number, values);
        }
        let shelved: FxHashSet<Inc> = directory.shelves.iter().map(|shelf| shelf.number).collect();
        let unsaved = &mut self.unsaved_docs;
        head.values.retain(|number, _| {
            let kept = shelved.contains(number);
            if !kept {
                unsaved.insert((at, Doc::Values, *number));
            }
            kept
        });
        head.valued = directory;
        self.unsaved_shapes.insert(at);
        Ok(())
    }

    pub(super) fn collect(&mut self) {
        let floor = self.floor();
        if self
            .retained
            .first_key_value()
            .is_some_and(|(at, _)| *at <= floor)
        {
            self.unkeep();
        }
        while let Some(landing) = self.retained.first_entry()
            && *landing.key() <= floor
        {
            landing.remove();
        }
    }
}
