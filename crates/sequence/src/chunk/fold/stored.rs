//! docs/engineering/shape.yaml, Engines

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use value::{Reader, Refusal, Value, Writer as Bytes};

use super::correct::Documents;
use super::{Bound, Chunks, Content, Fold, Folded, Split, inc_of, length, sized};
use crate::chunk::codec::Chunk;
use crate::chunk::items::{Ids, Index, ItemId, Placed};
use crate::chunk::key::Inc;
use crate::chunk::keyed::{Directory, Edit, Slots};
use crate::chunk::map::Maps;
use crate::chunk::op::{Op, Row};
use crate::chunk::rank::Rank;
use crate::chunk::router::Router;
use crate::chunk::text::Span;
use crate::chunk::values::{Applied, Counts, Valued, Values};
use crate::chunk::{Chosen, ChosenSet};
use crate::error::Error;
use crate::schema::Kind;

const DONE: u8 = 0;
const MISSING: u8 = 1;

const CHUNK: u8 = 0;
const IDS: u8 = 1;
const SLOTS: u8 = 2;
const VALUES: u8 = 3;

const UNJUDGED: u8 = 0;
const REFUSING: u8 = 2;

/// docs/engineering/shape.yaml, Engines
#[derive(Default)]
struct Residue {
    chunks: Vec<Inc>,
    ids: Vec<Inc>,
    changed: BTreeSet<Inc>,
    slots: Vec<Inc>,
    restocked: BTreeSet<Inc>,
    values: BTreeSet<Inc>,
    counts: BTreeMap<u32, i64>,
    given: BTreeSet<u32>,
}

impl Residue {
    fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let chunks = numbers(reader)?;
        let ids = numbers(reader)?;
        let changed = numbers(reader)?.into_iter().collect();
        let slots = numbers(reader)?;
        let restocked = numbers(reader)?.into_iter().collect();
        let values = numbers(reader)?.into_iter().collect();
        let mut counts = BTreeMap::new();
        for _ in 0..reader.count()? {
            counts.insert(reader.u32()?, reader.i64()?);
        }
        let given = numbers(reader)?.into_iter().collect();
        Ok(Self {
            chunks,
            ids,
            changed,
            slots,
            restocked,
            values,
            counts,
            given,
        })
    }

    fn write(&self, out: &mut Bytes) {
        number(out, self.chunks.iter());
        number(out, self.ids.iter());
        number(out, self.changed.iter());
        number(out, self.slots.iter());
        number(out, self.restocked.iter());
        number(out, self.values.iter());
        out.count(self.counts.len());
        for (id, count) in &self.counts {
            out.u32(*id);
            out.i64(*count);
        }
        number(out, self.given.iter());
    }

    fn counted(&self) -> Counts {
        Counts {
            counts: self.counts.clone(),
            given: self.given.iter().copied().collect(),
        }
    }
}

fn numbers(reader: &mut Reader<'_>) -> Result<Vec<u32>, Refusal> {
    let count = reader.count()?;
    let mut out = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        out.push(reader.u32()?);
    }
    Ok(out)
}

fn number<'a>(out: &mut Bytes, numbers: impl ExactSizeIterator<Item = &'a u32>) {
    out.count(numbers.len());
    for each in numbers {
        out.u32(*each);
    }
}

/// docs/engineering/shape.yaml, Engines
#[derive(Default)]
struct Held {
    chunks: Chosen<Inc, Chunk>,
    ids: Chosen<Inc, Ids>,
    slots: Chosen<Inc, Slots>,
    values: Chosen<Inc, Values>,
}

/// docs/engineering/shape.yaml, Engines
struct Provided {
    held: Rc<Held>,
    missing: Vec<(u8, Inc)>,
}

impl Provided {
    fn new(documents: Documents) -> Self {
        let mut held = Held::default();
        for each in documents.chunks {
            held.chunks.insert(each.inc, each);
        }
        for each in documents.ids {
            held.ids.insert(each.number, each);
        }
        for each in documents.slots {
            held.slots.insert(each.number, each);
        }
        for each in documents.values {
            held.values.insert(each.number, each);
        }
        Self {
            held: Rc::new(held),
            missing: Vec::new(),
        }
    }

    fn share(&self) -> Self {
        Self {
            held: Rc::clone(&self.held),
            missing: Vec::new(),
        }
    }

    fn lent<T: Clone>(
        found: Option<&T>,
        missing: &mut Vec<(u8, Inc)>,
        holding: u8,
        number: Inc,
    ) -> Result<T, Error> {
        found.cloned().ok_or_else(|| {
            missing.push((holding, number));
            unlent()
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unlent() -> Error {
    Error::missing("a document the call did not lend")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn absent() -> Error {
    Error::mismatch("a part or document the call names")
}

impl Chunks for Provided {
    fn read(&mut self, inc: Inc) -> Result<Chunk, Error> {
        Self::lent(self.held.chunks.get(&inc), &mut self.missing, CHUNK, inc)
    }

    fn ids(&mut self, number: Inc) -> Result<Ids, Error> {
        Self::lent(self.held.ids.get(&number), &mut self.missing, IDS, number)
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, Error> {
        Self::lent(
            self.held.slots.get(&number),
            &mut self.missing,
            SLOTS,
            number,
        )
    }

    fn values(&mut self, number: Inc) -> Result<Values, Error> {
        Self::lent(
            self.held.values.get(&number),
            &mut self.missing,
            VALUES,
            number,
        )
    }
}

struct Container {
    content: Content,
    router: Router,
    index: Index,
    directory: Directory,
    valued: Valued,
    residue: Residue,
}

impl Container {
    fn read(kind: &Kind, reader: &mut Reader<'_>) -> Result<(Self, Provided), Error> {
        let content = Content::of(kind)?;
        let router = Reader::whole(reader.slice()?, Router::read)?;
        let mut index = Index::default();
        let mut directory = Directory::default();
        let mut valued = Valued::default();
        if reader.bool()? {
            let shelves = reader.slice()?;
            match content {
                Content::List | Content::Tree => index = Reader::whole(shelves, Index::read)?,
                Content::Keyed => directory = Reader::whole(shelves, Directory::read)?,
                Content::Marks => valued = Reader::whole(shelves, Valued::read)?,
                Content::Text => {}
            }
        }
        let residue = Residue::read(reader)?;
        let listed = matches!(content, Content::List | Content::Tree);
        let documents = Documents::read(reader, listed)?;
        let container = Self {
            content,
            router,
            index,
            directory,
            valued,
            residue,
        };
        Ok((container, Provided::new(documents)))
    }

    fn fold<'a>(&'a self, kind: &'a Kind, maps: &'a Maps, provided: &'a mut Provided) -> Fold<'a> {
        let fold = Fold::new(self.content, self.router.clone(), maps, provided);
        let fold = match self.content {
            Content::Keyed => fold.keyed(self.directory.clone(), kind),
            _ => fold.holding(kind),
        };
        fold.indexed(self.index.clone()).valued(self.valued.clone())
    }

    fn shelves(
        content: Content,
        index: &Index,
        directory: &Directory,
        valued: &Valued,
        out: &mut Bytes,
    ) -> Result<(), Error> {
        let mut shelves = Bytes::new();
        match content {
            Content::List | Content::Tree => index.write(&mut shelves)?,
            Content::Keyed => directory.write(&mut shelves)?,
            Content::Marks => valued.write(&mut shelves),
            Content::Text => {}
        }
        out.bytes(&shelves.finish());
        Ok(())
    }
}

struct Taken {
    value: Value,
    dropped: bool,
    keys: BTreeSet<String>,
}

fn added(op: &Op) -> i64 {
    match op {
        Op::Insert { text, .. } => length(text.len()),
        Op::Put { items, .. } | Op::Nest { items, .. } => {
            items.iter().map(|item| sized(&item.value)).sum()
        }
        Op::Mark { value, .. } | Op::Set { value, .. } => value.as_ref().map_or_default(sized),
        Op::Keyed {
            edit: Edit::Assign(value) | Edit::Add(value),
            ..
        } => sized(value),
        _ => 0,
    }
}

impl Fold<'_> {
    /// docs/engineering/shape.yaml, Engines; docs/spec/fields/log.yaml, Valued
    fn resume(&mut self, residue: &Residue) {
        self.resumed = residue.chunks.iter().copied().collect();
        self.changed = residue.changed.iter().copied().collect();
        self.restocked = residue.restocked.iter().copied().collect();
        self.counts = residue.counted();
    }

    fn reload(&mut self, residue: &Residue) -> Result<(), Error> {
        self.resume(residue);
        for &inc in &residue.chunks {
            self.load(inc)?;
        }
        for &number in &residue.ids {
            self.ids
                .take(number, &mut self.reads, &mut || self.reader.ids(number))?;
        }
        for &number in &residue.slots {
            self.slots
                .take(number, &mut self.reads, &mut || self.reader.slots(number))?;
        }
        for &number in &residue.values {
            self.values
                .take(number, &mut self.reads, &mut || self.reader.values(number))?;
        }
        Ok(())
    }

    /// docs/engineering/shape.yaml, Engines
    fn recorded(&self, before: &Residue, moved: bool, out: &mut Bytes) -> Result<(), Error> {
        let appended = |before: &[Inc], taken: &[Inc]| {
            let known: ChosenSet<Inc> = before.iter().copied().collect();
            let mut out = before.to_vec();
            out.extend(taken.iter().copied().filter(|each| !known.contains(each)));
            out
        };
        let residue = Residue {
            chunks: appended(&before.chunks, &self.held.order),
            ids: appended(&before.ids, &self.ids.order),
            changed: self.changed.iter().copied().collect(),
            slots: appended(&before.slots, &self.slots.order),
            restocked: self.restocked.iter().copied().collect(),
            values: before
                .values
                .iter()
                .chain(self.values.held.keys())
                .copied()
                .collect(),
            counts: self.counts.counts.clone(),
            given: self.counts.given.iter().copied().collect(),
        };
        residue.write(out);
        out.bytes(&self.valued.encode());
        if !moved {
            out.count(0);
            return Ok(());
        }
        out.count(
            self.held.order.len()
                + self.ids.order.len()
                + self.slots.order.len()
                + self.values.held.len(),
        );
        for &inc in &self.held.order {
            document(
                out,
                CHUNK,
                inc,
                &self.held.get(inc).ok_or_else(absent)?.encode()?,
            );
        }
        for &number in &self.ids.order {
            document(
                out,
                IDS,
                number,
                &self.ids.get(number).ok_or_else(absent)?.encode()?,
            );
        }
        for &number in &self.slots.order {
            document(
                out,
                SLOTS,
                number,
                &self.slots.get(number).ok_or_else(absent)?.encode(),
            );
        }
        for (&number, values) in &self.values.held {
            document(out, VALUES, number, &values.encode());
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Bounded
    fn judge(&mut self, ops: &[Op], names: &[u32], text: bool) -> Result<(bool, i64), Error> {
        let mut held = false;
        let mut bytes = 0;
        let mut pieces: Vec<Span> = Vec::new();
        let mut taken: Chosen<ItemId, Taken> = Chosen::default();
        for op in ops {
            let (spans, places) = match op {
                Op::Insert { spans, .. } | Op::Put { spans, .. } | Op::Nest { spans, .. } => {
                    (spans.as_slice(), true)
                }
                Op::Delete { spans } if text => (spans.as_slice(), false),
                _ => (&[][..], false),
            };
            for span in spans {
                pieces.clear();
                self.current(span, names, &mut pieces)?;
                for piece in &pieces {
                    let inc = self.held(&piece.run)?.inc;
                    let chunk = self.held.get(inc).ok_or_else(absent)?;
                    let found = chunk.text.held(&self.router, piece)?;
                    if places {
                        held |= !found.pieces.is_empty();
                        continue;
                    }
                    for each in found.pieces.iter() {
                        let seg = chunk.text.segs.get(each.index).ok_or_else(absent)?;
                        bytes -= length(seg.part(each.from, each.from + each.len).text.len());
                    }
                }
            }
            match op {
                Op::Drop { items } => {
                    for id in items.ids() {
                        self.taking(id.resolved(names)?, None, &mut taken)?;
                    }
                }
                Op::Set { id, key, .. } => {
                    self.taking(id.resolved(names)?, Some(key), &mut taken)?;
                }
                _ => {}
            }
            bytes += added(op);
        }
        for each in taken.into_values() {
            if each.dropped {
                bytes -= sized(&each.value);
                continue;
            }
            let Value::Object(fields) = &each.value else {
                continue;
            };
            for key in &each.keys {
                bytes -= fields.get(key).map_or_default(sized);
            }
        }
        Ok((held, bytes))
    }

    fn taking(
        &mut self,
        id: ItemId,
        key: Option<&String>,
        taken: &mut Chosen<ItemId, Taken>,
    ) -> Result<(), Error> {
        let noted = match taken.entry(id) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(free) => {
                let Some(value) = self.item(id)? else {
                    return Ok(());
                };
                free.insert(Taken {
                    value,
                    dropped: false,
                    keys: BTreeSet::new(),
                })
            }
        };
        match key {
            None => noted.dropped = true,
            Some(key) => {
                noted.keys.insert(key.clone());
            }
        }
        Ok(())
    }

    fn indexed_entry(&mut self, id: ItemId) -> Result<Option<Placed>, Error> {
        let number = self.index.find(&id)?;
        let ids = self
            .ids
            .peek(number, &mut self.reads, &mut || self.reader.ids(number))?;
        Ok(ids.get(&id).cloned())
    }

    fn item(&mut self, id: ItemId) -> Result<Option<Value>, Error> {
        let Some(placed) = self.indexed_entry(id)? else {
            return Ok(None);
        };
        let span = Span {
            run: placed.run,
            off: placed.off,
            len: 1,
        };
        let mut pieces = Vec::new();
        self.current(&span, &[], &mut pieces)?;
        let (Some(key), true) = (pieces.pop(), pieces.is_empty()) else {
            return Err(unkeyed());
        };
        let inc = inc_of(&key.run)?;
        let mut chunk = self
            .held
            .peek(inc, &mut self.reads, &mut || self.reader.read(inc))?
            .clone();
        chunk.item(&self.router, &key, |item| item.value.clone())
    }

    /// docs/spec/fields/log.yaml, Keeps
    fn stands(&mut self, id: ItemId) -> Result<bool, Error> {
        Ok(self.indexed_entry(id)?.is_some())
    }
}

fn document(out: &mut Bytes, holding: u8, number: Inc, bytes: &[u8]) {
    out.byte(holding);
    out.u32(number);
    out.bytes(bytes);
}

/// docs/spec/fields/kinds.yaml, Composed
struct Lent {
    kind: Kind,
    /// docs/spec/fields/kinds.yaml, Composed
    own: Option<Inc>,
    /// docs/spec/sync/peers.yaml, Folded
    maps: Maps,
    container: Container,
    provided: Provided,
    spare: Provided,
}

struct Change {
    part: Option<usize>,
    /// docs/spec/fields/kinds.yaml, Composed
    holders: Vec<(usize, ItemId)>,
    ops: Vec<Op>,
}

impl Change {
    fn parts(&self) -> impl Iterator<Item = usize> {
        self.holders.iter().map(|&(at, _)| at).chain(self.part)
    }
}

struct Record {
    names: [u32; 1],
    rank: Option<Rank>,
    /// docs/spec/fields/log.yaml, Bounded
    judged: u8,
    limit: Option<i64>,
    changes: Vec<Change>,
}

/// docs/spec/fields/log.yaml, Bounded
#[derive(Clone, Copy)]
enum Refused {
    Held = 1,
    Over = 2,
}

struct Ran {
    refused: Option<Refused>,
    bytes: i64,
    whole: bool,
    floored: bool,
    applied: Vec<Outcome>,
}

struct Outcome {
    change: usize,
    ops: Vec<Op>,
    under: Vec<(ItemId, i64)>,
}

struct Finish {
    bound: Bound,
    version: u32,
    next: Inc,
}

struct Write {
    finishing: Option<Finish>,
    text: bool,
    /// docs/spec/fields/log.yaml, Bounded
    bytes: i64,
    records: Vec<Record>,
}

type Kinds = fn(&mut Reader<'_>) -> Result<Kind, Error>;

impl Write {
    fn read(reader: &mut Reader<'_>, kinds: Kinds) -> Result<(Self, Vec<Lent>), Error> {
        let size = |reader: &mut Reader<'_>| {
            reader
                .u32()
                .map(|size| usize::try_from(size).unwrap_or(usize::MAX))
        };
        let finishing = if reader.bool()? {
            Some(Finish {
                bound: Bound {
                    bytes: size(reader)?,
                    chars: size(reader)?,
                    runs: size(reader)?,
                },
                version: reader.u32()?,
                next: reader.u32()?,
            })
        } else {
            None
        };
        let text = reader.bool()?;
        let bytes = reader.i64()?;
        let count = reader.count()?;
        let mut lent = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            let kind = kinds(reader)?;
            let own = reader.bool()?.then(|| reader.u32()).transpose()?;
            let maps = Maps::read(reader)?;
            let (container, provided) = Container::read(&kind, reader)?;
            lent.push(Lent {
                kind,
                own,
                maps,
                container,
                spare: provided.share(),
                provided,
            });
        }
        let count = reader.count()?;
        let mut records = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            records.push(Record::read(reader, lent.len())?);
        }
        Ok((
            Self {
                finishing,
                text,
                bytes,
                records,
            },
            lent,
        ))
    }

    /// docs/spec/fields/log.yaml, Bounded
    fn run(&self, parts: &mut Parts<'_>, out: &mut Vec<Ran>) -> Result<(), Error> {
        let mut bytes = self.bytes;
        let mut failed: Option<Error> = None;
        let mut left = vec![false; parts.held.len()];
        let mut uses = vec![0_usize; parts.held.len()];
        for change in self.records.iter().flat_map(|record| &record.changes) {
            for at in change.parts() {
                *uses.get_mut(at).ok_or_else(absent)? += 1;
            }
        }
        for record in &self.records {
            let mut ran = Ran {
                refused: None,
                bytes,
                whole: true,
                floored: false,
                applied: Vec::new(),
            };
            let mut held = false;
            if record.judged != UNJUDGED {
                for change in &record.changes {
                    let Some(part) = change.part else { continue };
                    if left.get(part) != Some(&false) {
                        continue;
                    }
                    let fold = parts.open(part)?;
                    match fold.judge(&change.ops, &record.names, self.text) {
                        Ok((found, added)) => {
                            held |= found;
                            ran.bytes += added;
                        }
                        Err(error) => leave(&mut left, part, &mut failed, error),
                    }
                }
            }
            ran.refused = if held && record.judged == REFUSING {
                Some(Refused::Held)
            } else {
                record
                    .limit
                    .is_some_and(|limit| ran.bytes > limit)
                    .then_some(Refused::Over)
            };
            if ran.refused.is_some() {
                out.push(ran);
                return Ok(());
            }
            bytes = ran.bytes;
            for (at, change) in record.changes.iter().enumerate() {
                'change: {
                    let mut standing = true;
                    for &(holder, id) in &change.holders {
                        match parts.open(holder)?.stands(id) {
                            Ok(stands) => standing &= stands,
                            Err(error) => drop(failed.get_or_insert(error)),
                        }
                    }
                    ran.whole &= standing;
                    let Some(part) = change.part.filter(|_| standing) else {
                        ran.applied.push(Outcome {
                            change: at,
                            ops: Vec::new(),
                            under: Vec::new(),
                        });
                        break 'change;
                    };
                    if left.get(part) != Some(&false) {
                        break 'change;
                    }
                    let fold = parts.open(part)?;
                    fold.ranked(record.rank);
                    match fold.record(&change.ops, &record.names) {
                        Ok(None) => {
                            let applied = fold.applied().ok_or_else(absent)?;
                            ran.whole &= applied.whole;
                            ran.floored |= applied.floored;
                            ran.applied.push(Outcome {
                                change: at,
                                ops: applied.ops.clone(),
                                under: applied.under.clone(),
                            });
                        }
                        Ok(Some(error)) | Err(error) => leave(&mut left, part, &mut failed, error),
                    }
                }
                for part in change.parts() {
                    let uses = uses.get_mut(part).ok_or_else(absent)?;
                    *uses -= 1;
                    if *uses == 0 && failed.is_none() {
                        parts.close(part, true)?;
                    }
                }
            }
            if record.judged != UNJUDGED {
                ran.bytes -= record.unjudged(&ran.applied)?;
                bytes = ran.bytes;
            }
            out.push(ran);
        }
        failed.map_or(Ok(()), Err)
    }
}

impl Record {
    /// docs/spec/fields/log.yaml, Bounded
    fn unjudged(&self, applied: &[Outcome]) -> Result<i64, Error> {
        if applied.iter().all(|each| each.under.is_empty()) {
            return Ok(0);
        }
        let mut named = ChosenSet::default();
        for op in self.changes.iter().flat_map(|change| &change.ops) {
            if let Op::Drop { items } = op {
                for id in items.ids() {
                    named.insert(id.resolved(&self.names)?);
                }
            }
        }
        Ok(applied
            .iter()
            .flat_map(|each| &each.under)
            .filter(|(id, _)| !named.contains(id))
            .map(|(_, bytes)| bytes)
            .sum())
    }

    fn read(reader: &mut Reader<'_>, parts: usize) -> Result<Self, Error> {
        let names = [reader.u32()?];
        let rank = reader.bool()?.then(|| Rank::read(reader)).transpose()?;
        let judged = reader.byte()?;
        let limit = reader.bool()?.then(|| reader.i64()).transpose()?;
        let count = reader.count()?;
        let mut changes = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            let part = reader.bool()?.then(|| index(reader, parts)).transpose()?;
            let depth = reader.count()?;
            let mut holders = Vec::with_capacity(depth.min(16));
            for _ in 0..depth {
                let at = index(reader, parts)?;
                let id = ItemId::decode(&reader.str()?).ok_or_else(unnamed)?;
                holders.push((at, id));
            }
            let ops = match part {
                Some(_) => Row::decode(reader.slice()?, Row::OWN, None)?.ops,
                None => Vec::new(),
            };
            changes.push(Change { part, holders, ops });
        }
        Ok(Self {
            names,
            rank,
            judged,
            limit,
            changes,
        })
    }
}

/// docs/spec/principles.yaml, Cost
fn leave(left: &mut [bool], part: usize, failed: &mut Option<Error>, error: Error) {
    if !matches!(error, Error::Absent(_))
        && let Some(left) = left.get_mut(part)
    {
        *left = true;
    }
    failed.get_or_insert(error);
}

fn index(reader: &mut Reader<'_>, len: usize) -> Result<usize, Error> {
    let at = usize::try_from(reader.u32()?).unwrap_or(usize::MAX);
    if at >= len {
        return Err(absent());
    }
    Ok(at)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnamed() -> Error {
    Error::invalid("an _id is the string a read gave")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unkeyed() -> Error {
    Error::mismatch("an item's key that is not one key of the standing incarnations")
}

struct Finished {
    content: Content,
    folded: Folded,
    applied: Applied,
}

impl Finished {
    /// docs/engineering/shape.yaml, Engines
    fn split(&self, before: &Valued) -> bool {
        !self.folded.maps.is_empty()
            || self.folded.splits > 0
            || !self.applied.dropped.is_empty()
            || self.folded.valued.shelves.len() != before.shelves.len()
    }

    fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        let folded = &self.folded;
        let mut router = Bytes::new();
        folded.router.write(&mut router);
        out.bytes(&router.finish());
        Container::shelves(
            self.content,
            &folded.index,
            &folded.directory,
            &folded.valued,
            out,
        )?;
        out.count(folded.maps.len());
        for map in &folded.maps {
            let mut bytes = Bytes::new();
            map.write(&mut bytes)?;
            out.bytes(&bytes.finish());
        }
        out.count(
            folded.chunks.len()
                + folded.ids.len()
                + folded.slots.len()
                + self.applied.written.len(),
        );
        for chunk in &folded.chunks {
            document(out, CHUNK, chunk.inc, &chunk.encode()?);
        }
        for ids in &folded.ids {
            document(out, IDS, ids.number, &ids.encode()?);
        }
        for slots in &folded.slots {
            document(out, SLOTS, slots.number, &slots.encode());
        }
        for values in &self.applied.written {
            document(out, VALUES, values.number, &values.encode());
        }
        number(out, self.applied.dropped.iter());
        Ok(())
    }
}

/// docs/spec/principles.yaml, Cost
enum Part<'a> {
    Lent(&'a mut Lent),
    Open(Box<Open<'a>>),
    Closed(Closed),
}

struct Open<'a> {
    fold: Fold<'a>,
    own: Option<Inc>,
    container: &'a Container,
    spare: &'a mut Provided,
}

#[derive(Default)]
struct Closed {
    recorded: Vec<u8>,
    finished: Option<Written>,
}

struct Written {
    documents: Vec<u8>,
    split: bool,
}

/// docs/spec/principles.yaml, Cost
struct Parts<'a> {
    held: Vec<Part<'a>>,
    finishing: Option<&'a Finish>,
    moved: bool,
    next: Inc,
    unloaded: Option<Error>,
    failed: Option<Error>,
}

impl<'a> Parts<'a> {
    fn open(&mut self, at: usize) -> Result<&mut Fold<'a>, Error> {
        let part = self.held.get_mut(at).ok_or_else(absent)?;
        if matches!(part, Part::Lent(_))
            && let Part::Lent(lent) = std::mem::replace(part, Part::Closed(Closed::default()))
        {
            let Lent {
                kind,
                own,
                maps,
                container,
                provided,
                spare,
            } = lent;
            let mut fold = container.fold(kind, maps, provided);
            if self.finishing.is_some() {
                if let Err(error) = fold.reload(&container.residue) {
                    self.unloaded.get_or_insert(error);
                }
            } else {
                fold.resume(&container.residue);
            }
            fold.following();
            *part = Part::Open(Box::new(Open {
                fold,
                own: *own,
                container,
                spare,
            }));
        }
        match part {
            Part::Open(open) => Ok(&mut open.fold),
            Part::Lent(_) | Part::Closed(_) => Err(absent()),
        }
    }

    /// docs/spec/principles.yaml, Cost
    fn close(&mut self, at: usize, finish: bool) -> Result<(), Error> {
        if matches!(self.held.get(at), Some(Part::Closed(_))) {
            return Ok(());
        }
        self.open(at)?;
        let part = self.held.get_mut(at).ok_or_else(absent)?;
        let Part::Open(open) = std::mem::replace(part, Part::Closed(Closed::default())) else {
            return Err(absent());
        };
        let Open {
            fold,
            own,
            container,
            spare,
        } = *open;
        let mut recorded = Bytes::new();
        fold.recorded(&container.residue, self.moved, &mut recorded)?;
        let finished = match self.finishing.filter(|_| finish) {
            None => None,
            Some(finishing) => {
                let mut counter = own.unwrap_or(self.next);
                let folded = fold
                    .finish(&finishing.bound, &mut counter, finishing.version)
                    .and_then(|mut folded| {
                        let applied = valued(&mut folded, spare, finishing, &mut counter)?;
                        let finished = Finished {
                            content: container.content,
                            folded,
                            applied,
                        };
                        let mut out = Bytes::new();
                        finished.write(&mut out)?;
                        Ok(Written {
                            documents: out.finish(),
                            split: finished.split(&container.valued),
                        })
                    });
                if own.is_none() {
                    self.next = counter;
                }
                folded
                    .map_err(|error| {
                        self.failed.get_or_insert(error);
                    })
                    .ok()
            }
        };
        *part = Part::Closed(Closed {
            recorded: recorded.finish(),
            finished,
        });
        Ok(())
    }
}

/// docs/engineering/shape.yaml, Engines
struct Pass {
    ran: Vec<Ran>,
    recorded: Vec<Vec<u8>>,
    finished: Option<(Inc, Vec<Written>)>,
}

fn pass(write: &Write, lent: &mut [Lent], finish: bool, moved: bool) -> Result<Pass, Error> {
    let finishing = write.finishing.as_ref().filter(|_| finish);
    let mut parts = Parts {
        held: lent.iter_mut().map(Part::Lent).collect(),
        finishing,
        moved,
        next: finishing.map_or_default(|finishing| finishing.next),
        unloaded: None,
        failed: None,
    };
    let mut ran = Vec::with_capacity(write.records.len());
    let applied = write.run(&mut parts, &mut ran);
    let refused = ran.last().is_some_and(|ran| ran.refused.is_some());
    // docs/spec/principles.yaml, Cost
    for at in 0..parts.held.len() {
        let closed = parts.close(at, applied.is_ok() && !refused && parts.unloaded.is_none());
        if applied.is_ok() {
            closed?;
        }
    }
    applied?;
    if let Some(error) = parts.unloaded {
        return Err(error);
    }
    if !refused && let Some(error) = parts.failed {
        return Err(error);
    }
    let (mut recorded, mut finished) = (Vec::new(), Vec::new());
    for part in parts.held {
        let Part::Closed(closed) = part else {
            return Err(absent());
        };
        recorded.push(closed.recorded);
        finished.extend(closed.finished);
    }
    Ok(Pass {
        ran,
        recorded,
        finished: finishing
            .filter(|_| !refused)
            .map(|_| (parts.next, finished)),
    })
}

fn valued(
    folded: &mut Folded,
    provided: &mut Provided,
    finishing: &Finish,
    next: &mut Inc,
) -> Result<Applied, Error> {
    if folded.counts.is_empty() {
        return Ok(Applied::default());
    }
    let held = &folded.values;
    folded.valued.apply(
        &folded.counts,
        &mut |number| {
            held.iter()
                .find(|values| values.number == number)
                .cloned()
                .map_or_else(|| provided.values(number), Ok)
        },
        &mut Split::Past {
            bound: &finishing.bound,
            next,
        },
        finishing.version,
    )
}

/// docs/spec/fields/log.yaml, Keeps, Paged, Bounded, Valued
pub(crate) fn write(kinds: Kinds, reader: &mut Reader<'_>, out: &mut Bytes) -> Result<(), Error> {
    let (write, mut lent) = Write::read(reader, kinds)?;
    let mut passed = pass(&write, &mut lent, true, write.finishing.is_none());
    let split = matches!(&passed, Ok(Pass { finished: Some((_, finished)), .. })
        if finished.iter().any(|each| each.split));
    if split && let Ok(passed) = &mut passed {
        passed.recorded = pass(&write, &mut lent, false, true)?.recorded;
    }
    let missing: BTreeSet<(usize, u8, Inc)> = lent
        .iter()
        .enumerate()
        .flat_map(|(part, each)| {
            each.provided
                .missing
                .iter()
                .chain(&each.spare.missing)
                .map(move |&(holding, number)| (part, holding, number))
        })
        .collect();
    if !missing.is_empty() {
        out.byte(MISSING);
        out.count(missing.len());
        for (part, holding, number) in missing {
            out.u32(u32::try_from(part).unwrap_or(u32::MAX));
            out.byte(holding);
            out.u32(number);
        }
        return Ok(());
    }
    let passed = passed?;
    out.byte(DONE);
    out.count(passed.ran.len());
    for ran in passed.ran {
        out.byte(ran.refused.map_or_default(|refused| refused as u8));
        out.i64(ran.bytes);
        out.bool(ran.whole);
        out.bool(ran.floored);
        out.count(ran.applied.len());
        for Outcome { change, ops, under } in ran.applied {
            out.u32(u32::try_from(change).unwrap_or(u32::MAX));
            out.bytes(&Row { ops }.encode(Row::OWN, None)?);
            out.count(under.len());
            for (id, _) in under {
                out.str(&id.text());
            }
        }
    }
    out.bool(passed.finished.is_some());
    out.bool(split);
    for recorded in passed.recorded {
        out.raw(&recorded);
    }
    if let Some((next, finished)) = passed.finished {
        out.u32(next);
        for each in finished {
            out.raw(&each.documents);
        }
    }
    Ok(())
}
