//! The held field in its store (`keyspace/held.rs`): what changed since the last flush, written
//! as it changed, so a flush costs what it touched. The head's chunks are kept as the answer
//! carried them, a chunk a fold changed on the device written again from the view, and a reopen
//! reads them as they are (build.md, Lane 7: it folds nothing).

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;
use sequence::chunk::codec::Chunk;
use sequence::chunk::items::Index;
use sequence::chunk::key::Inc;
use sequence::chunk::keyed::{Directory, Shelf};
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::router::Router;
use value::{Reader, Refusal, Value, Writer as Bytes};

use super::Chars;
use super::owners::Owners;
use super::record::{Dot, Version};
use super::saved::{Kept, Remnant, Saved};
use super::session::Members;
use super::view::lost;
use crate::error::StorageError;

/// A document of a held field the store keeps by its number.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Ord, PartialOrd)]
pub enum Doc {
    Chunk = 0,
    Map = 1,
    Ids = 2,
    Slots = 3,
    /// A container's router and id index, at number 0.
    Container = 4,
    /// A page of a list chunk or an index chunk, at the id its header names.
    Page = 5,
    /// A container's directory as it lays its chunks out, at number 0.
    Directory = 6,
    /// The row's value while the deployment holds the field raw, at container 0 and number 0
    /// (docs/spec/fields/log.yaml, Raw).
    Raw = 7,
    /// A rich text's value chunk at its number, and its value directory at number 0
    /// (docs/spec/fields/log.yaml, Valued).
    Values = 8,
    /// A landing kept while an own record written before it is pending, at its sequence
    /// (docs/spec/mutations/revisions.yaml, Shown).
    Landed = 9,
    /// The sequence its document shows while its view waits filed unrendered, at container 0 and
    /// number 0, written as it changes, apart from the head every flush writes
    /// (docs/spec/fields/base.yaml, Restart).
    Shown = 10,
    /// docs/spec/fields/base.yaml, Restart; docs/spec/fields/log.yaml, Reseeded
    Token = 11,
    /// docs/spec/fields/kinds.yaml, Composed
    Address = 12,
}

impl Doc {
    #[must_use]
    pub const fn decode(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Chunk),
            1 => Some(Self::Map),
            2 => Some(Self::Ids),
            3 => Some(Self::Slots),
            4 => Some(Self::Container),
            5 => Some(Self::Page),
            6 => Some(Self::Directory),
            7 => Some(Self::Raw),
            8 => Some(Self::Values),
            9 => Some(Self::Landed),
            10 => Some(Self::Shown),
            11 => Some(Self::Token),
            12 => Some(Self::Address),
            _ => None,
        }
    }
}

/// [`Doc::Shown`]'s entry: the sequence its document shows, none to take it out.
pub(super) fn shown_doc(shown: Option<u64>) -> (u32, Doc, Inc, Option<Vec<u8>>) {
    (
        0,
        Doc::Shown,
        0,
        shown.map(|shown| shown.to_be_bytes().to_vec()),
    )
}

/// The sequence [`Doc::Shown`]'s entry holds.
pub(super) fn shown_of(bytes: &[u8]) -> Result<u64, StorageError> {
    <[u8; 8]>::try_from(bytes)
        .map(u64::from_be_bytes)
        .map_err(|_| lost("the sequence a held document shows"))
}

/// docs/spec/fields/log.yaml, Reseeded
pub(super) fn token_doc(token: u64, control: Option<Version>) -> (u32, Doc, Inc, Option<Vec<u8>>) {
    let mut out = Bytes::new();
    out.u64(token);
    out.option(control.as_ref(), &mut |out, control| {
        out.u64(control.counter);
        out.u64(control.nonce);
    });
    (0, Doc::Token, 0, Some(out.finish()))
}

/// docs/spec/fields/log.yaml, Reseeded
pub(super) fn token_of(bytes: &[u8]) -> Result<(u64, Option<Version>), StorageError> {
    let mut reader = Reader::new(bytes);
    let read = |reader: &mut Reader<'_>| -> Result<(u64, Option<Version>), Refusal> {
        let token = reader.u64()?;
        let control = reader.option(&mut |reader| {
            Ok(Version {
                counter: reader.u64()?,
                nonce: reader.u64()?,
            })
        })?;
        reader.finish()?;
        Ok((token, control))
    };
    read(&mut reader).map_err(|refusal| {
        StorageError::unread("the token of a held field's last landing", &refusal)
    })
}

/// A kept landing's number among a field's documents: its sequence.
pub(super) fn landing_number(sequence: u64) -> Result<Inc, StorageError> {
    Inc::try_from(sequence).map_err(|_| lost("a landing's sequence"))
}

/// What a held field's head holds: which representation, the writer's index and counters, its
/// landing sequence,
/// whether the head is still the device's own seed no chunk answer confirmed, the digest of the
/// value it was seeded from while no started answer laid it, and whether that value named its
/// items by `_id` (docs/spec/fields/log.yaml, Unlanded).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tip {
    pub containers: bool,
    pub own: Option<u32>,
    /// The writer `own` is, and each it succeeded whose records the field holds
    /// (docs/spec/sync/reclaim.yaml, Owners).
    pub owners: Owners,
    /// The session writers the field holds items of, by slot (docs/spec/sync/peers.yaml,
    /// Indexed).
    pub members: Members,
    pub counter: i64,
    pub offs: i64,
    pub seeded: bool,
    pub origin: Option<u128>,
    pub named: bool,
    pub sequence: u64,
}

impl Tip {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.byte(u8::from(self.containers));
        out.option(self.own.as_ref(), &mut |out, own| out.u32(*own));
        self.owners.encode(&mut out);
        self.members.encode(&mut out);
        out.i64(self.counter);
        out.i64(self.offs);
        out.byte(u8::from(self.seeded));
        out.option(self.origin.as_ref(), &mut |out, origin| {
            out.raw(&origin.to_be_bytes());
        });
        out.byte(u8::from(self.named));
        out.u64(self.sequence);
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut reader = Reader::new(bytes);
        let read = |reader: &mut Reader<'_>| -> Result<Self, Refusal> {
            let containers = reader.bool()?;
            let own = reader.option(&mut |reader| reader.u32())?;
            let owners = Owners::decode(reader)?;
            let members = Members::decode(reader)?;
            let counter = reader.i64()?;
            let offs = reader.i64()?;
            let seeded = reader.bool()?;
            let origin = reader.option(&mut |reader| reader.array().map(u128::from_be_bytes))?;
            let named = reader.bool()?;
            let sequence = reader.u64()?;
            reader.finish()?;
            Ok(Self {
                containers,
                own,
                owners,
                members,
                counter,
                offs,
                seeded,
                origin,
                named,
                sequence,
            })
        };
        read(&mut reader).map_err(|refusal| StorageError::unread("a held field's head", &refusal))
    }
}

/// A container's router and id index as its store holds them.
pub fn shape(router: &Router, index: &Index) -> Result<Vec<u8>, StorageError> {
    let mut out = Bytes::new();
    router.write(&mut out);
    index.write(&mut out).map_err(crate::fields::engine)?;
    Ok(out.finish())
}

/// docs/spec/fields/kinds.yaml, Composed
#[must_use]
pub(super) fn addressed(address: &[String]) -> Vec<u8> {
    let mut out = Bytes::new();
    out.count(address.len());
    for segment in address {
        out.str(segment);
    }
    out.finish()
}

/// docs/spec/fields/kinds.yaml, Composed
pub(super) fn unaddressed(bytes: &[u8]) -> Result<Vec<String>, StorageError> {
    let mut reader = Reader::new(bytes);
    let read = |reader: &mut Reader<'_>| -> Result<_, Refusal> {
        let mut out = Vec::new();
        for _ in 0..reader.count()? {
            out.push(reader.text()?.to_owned());
        }
        reader.finish()?;
        Ok(out)
    };
    read(&mut reader).map_err(|refusal| StorageError::unread("a held address", &refusal))
}

/// [`shape`]'s bytes read back.
pub fn unshape(bytes: &[u8]) -> Result<(Router, Index), StorageError> {
    let mut reader = Reader::new(bytes);
    let read = |reader: &mut Reader<'_>| -> Result<_, Refusal> {
        let router = Router::read(reader)?;
        let index = Index::read(reader)?;
        reader.finish()?;
        Ok((router, index))
    };
    read(&mut reader).map_err(|refusal| StorageError::unread("a held container", &refusal))
}

/// A container's directory as its store holds it: each chunk's number and least name, in order.
/// A chunk's version and entries are the fold's own, which the device never reads, so the store
/// writes the directory only when a fold lays its chunks out anew, never for a write inside one.
#[must_use]
pub fn laid(directory: &Directory) -> Vec<u8> {
    let mut out = Bytes::new();
    out.count(directory.shelves().len());
    for shelf in directory.shelves() {
        out.u32(shelf.number);
        out.bytes(&shelf.first);
    }
    out.finish()
}

/// [`laid`]'s bytes read back, each chunk's version and entries 0.
pub fn unlaid(bytes: &[u8]) -> Result<Directory, StorageError> {
    let mut reader = Reader::new(bytes);
    let read = |reader: &mut Reader<'_>| -> Result<_, Refusal> {
        let n = reader.count()?;
        let mut shelves = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            shelves.push(Shelf {
                number: reader.u32()?,
                first: reader.bytes()?,
                version: 0,
                entries: 0,
            });
        }
        reader.finish()?;
        Ok(Directory::new(shelves))
    };
    read(&mut reader).map_err(|refusal| StorageError::unread("a held directory", &refusal))
}

/// Whether `now` lays its chunks out as `was` does: the same chunks, in order, each from the
/// same least name.
#[must_use]
pub fn relaid(was: &Directory, now: &Directory) -> bool {
    was.shelves().len() != now.shelves().len()
        || was
            .shelves()
            .iter()
            .zip(now.shelves())
            .any(|(was, now)| was.number != now.number || was.first != now.first)
}

/// A map's bytes.
pub fn mapped(map: &Map) -> Result<Vec<u8>, StorageError> {
    let mut out = Bytes::new();
    map.write(&mut out).map_err(crate::fields::engine)?;
    Ok(out.finish())
}

/// [`mapped`]'s bytes read back.
pub fn unmapped(bytes: &[u8]) -> Result<Map, StorageError> {
    let mut reader = Reader::new(bytes);
    Map::read(&mut reader)
        .and_then(|map| reader.finish().map(|()| map))
        .map_err(|refusal| StorageError::unread("a held map", &refusal))
}

/// What one flush writes: the head, each doc put or taken out, each pending record put or taken
/// out.
#[derive(Clone, Debug, Default)]
pub struct Flush {
    pub head: Vec<u8>,
    pub docs: Vec<(u32, Doc, Inc, Option<Vec<u8>>)>,
    pub records: Vec<(Dot, Option<Vec<u8>>)>,
}

/// A held field's entries as its store read them.
#[derive(Clone, Debug, Default)]
pub struct Stored {
    pub head: Vec<u8>,
    pub docs: Vec<(u32, Doc, Inc, Vec<u8>)>,
    pub records: Vec<(Dot, Vec<u8>)>,
}

/// What the field changed that its store does not hold yet, and what finds the records a change
/// reaches.
#[derive(Clone, Debug, Default)]
pub struct Unsaved {
    /// Each chunk to write: as an answer carried it, or none to write again from the view.
    chunks: BTreeMap<Inc, Option<Chunk>>,
    maps: Vec<Map>,
    /// Whether the router changed: a flush of records alone writes no container document.
    routed: bool,
    /// Whether the field's raw value changed.
    raw: bool,
    /// Records changed below `saved`, and those that left the field.
    records: BTreeSet<i64>,
    /// The last counter its store holds: every record above it was committed since, so a commit
    /// enters no set.
    saved: i64,
    /// The records whose stored row names a local char of each record.
    refs: FxHashMap<i64, Vec<i64>>,
    /// The kept landings put or taken out, by sequence.
    arrived: BTreeSet<u64>,
    /// Whether the field's writers changed (docs/spec/sync/reclaim.yaml, Owners).
    owned: bool,
    /// docs/spec/fields/log.yaml, Reseeded
    stood: Option<Version>,
    /// The sequence its store holds as the one its document shows, and the token of its last
    /// landing (docs/spec/fields/base.yaml, Restart).
    shown: Option<u64>,
    token: u64,
}

impl Unsaved {
    pub(super) const fn routed(&mut self) {
        self.routed = true;
    }

    pub(super) fn received(&mut self, chunk: &Chunk) {
        self.chunks.insert(chunk.inc, Some(chunk.clone()));
    }

    pub(super) fn changed(&mut self, inc: Inc) {
        self.chunks.insert(inc, None);
    }

    pub(super) fn mapped(&mut self, map: &Map) {
        self.maps.push(map.clone());
    }

    pub(super) const fn owned(&mut self) {
        self.owned = true;
    }

    pub(super) fn record(&mut self, counter: i64) {
        if counter <= self.saved {
            self.records.insert(counter);
        }
    }

    pub(super) fn records_from(&mut self, counters: impl Iterator<Item = i64>) {
        self.records.extend(counters);
    }

    /// `counter` left the field: its own row goes, and every row naming its local chars is
    /// written again.
    pub(super) fn left(&mut self, counter: i64) {
        self.records.insert(counter);
        if let Some(refs) = self.refs.remove(&counter) {
            self.records.extend(refs);
        }
    }

    pub(super) fn arrived(&mut self, sequence: u64) {
        self.arrived.insert(sequence);
    }

    /// The landing at `sequence` is kept no more: its store's copy goes, and one put since the
    /// last flush, which its store never held, is written not at all.
    pub(super) fn unarrived(&mut self, sequence: u64) {
        if !self.arrived.remove(&sequence) {
            self.arrived.insert(sequence);
        }
    }

    pub(super) fn named(&mut self, kept: &Kept) {
        for local in kept.locals() {
            if local != kept.counter {
                self.refs.entry(local).or_default().push(kept.counter);
            }
        }
    }

    /// Whether nothing changed since the last flush or open, `counter` the field's last record.
    pub(super) fn clean(
        &self,
        counter: i64,
        (shown, token, stood): (Option<u64>, u64, Option<Version>),
    ) -> bool {
        self.chunks.is_empty()
            && self.maps.is_empty()
            && self.records.is_empty()
            && self.arrived.is_empty()
            && !self.routed
            && !self.raw
            && !self.owned
            && self.stood == stood
            && self.shown == shown
            && self.token == token
            && counter <= self.saved
    }

    /// Everything stands as stored, its last record `counter`: what an open from the store leaves.
    pub(super) fn stored(
        &mut self,
        counter: i64,
        (shown, token, stood): (Option<u64>, u64, Option<Version>),
    ) {
        self.chunks.clear();
        self.maps.clear();
        self.routed = false;
        self.raw = false;
        self.records.clear();
        self.arrived.clear();
        self.owned = false;
        self.stood = stood;
        self.shown = shown;
        self.token = token;
        self.saved = counter;
    }
}

impl Chars {
    /// The field held raw at `raw`, or no longer: its next flush writes the change.
    pub fn raw_as(&mut self, raw: Option<Box<Value>>) {
        if self.raw != raw {
            self.unsaved.raw = true;
            self.view.stale();
        }
        self.raw = raw;
    }

    fn head_bytes(&self) -> Vec<u8> {
        Tip {
            containers: false,
            own: self.own,
            owners: self.owners.clone(),
            members: Members::default(),
            counter: self.counter,
            offs: self.offs,
            seeded: false,
            origin: self.origin,
            named: false,
            sequence: self.sequence,
        }
        .encode()
    }

    /// Whether its store holds it as it stands.
    #[must_use]
    pub fn flushed(&self) -> bool {
        self.unsaved
            .clean(self.counter, (self.shown_at, self.token, self.control))
    }

    /// What changed since the last flush, for its store to write; the field holds it as stored
    /// after.
    pub fn flush(&mut self) -> Result<Flush, StorageError> {
        self.retire_spent();
        let mut flush = Flush {
            head: self.head_bytes(),
            ..Flush::default()
        };
        self.unsaved.owned = false;
        if (
            std::mem::replace(&mut self.unsaved.token, self.token),
            std::mem::replace(&mut self.unsaved.stood, self.control),
        ) != (self.token, self.control)
        {
            flush.docs.push(token_doc(self.token, self.control));
        }
        if std::mem::replace(&mut self.unsaved.shown, self.shown_at) != self.shown_at {
            flush.docs.push(shown_doc(self.shown_at));
        }
        if std::mem::take(&mut self.unsaved.routed) {
            flush.docs.push((
                0,
                Doc::Container,
                0,
                Some(shape(&self.view.router, &Index::default())?),
            ));
        }
        if std::mem::take(&mut self.unsaved.raw) {
            flush
                .docs
                .push((0, Doc::Raw, 0, self.raw.as_deref().map(Value::encode)));
        }
        let chunks = std::mem::take(&mut self.unsaved.chunks);
        for (inc, chunk) in chunks {
            let bytes = if self.view.router.holds(inc) {
                let chunk = match chunk {
                    Some(chunk) => chunk,
                    None => self.view.chunk(inc)?,
                };
                Some(chunk.store().map_err(crate::fields::engine)?)
            } else {
                None
            };
            flush.docs.push((0, Doc::Chunk, inc, bytes));
        }
        for map in std::mem::take(&mut self.unsaved.maps) {
            flush.docs.push((0, Doc::Map, map.inc, Some(mapped(&map)?)));
        }
        for sequence in std::mem::take(&mut self.unsaved.arrived) {
            let bytes = match self.arrived.get(sequence) {
                Some(arrived) => Some(self.landing(sequence, arrived).encode()?),
                None => None,
            };
            flush
                .docs
                .push((0, Doc::Landed, landing_number(sequence)?, bytes));
        }
        let mut counters: Vec<i64> = std::mem::take(&mut self.unsaved.records)
            .into_iter()
            .collect();
        counters.extend(
            self.records
                .range(self.unsaved.saved + 1..)
                .map(|(counter, _)| counter),
        );
        counters.sort_unstable();
        counters.dedup();
        self.unsaved.saved = self.counter;
        for counter in counters {
            let bytes = match self.records.get(&counter) {
                Some(record) => {
                    let kept = self.kept(counter, record)?;
                    self.unsaved.named(&kept);
                    Some(kept.encode()?)
                }
                None => None,
            };
            flush.records.push((Dot::own(counter), bytes));
        }
        Ok(flush)
    }
}

impl Saved {
    /// The field its store's entries hold.
    pub fn decode(stored: &Stored) -> Result<Self, StorageError> {
        let writing = Tip::decode(&stored.head)?;
        let mut router = Router::default();
        let mut maps = Maps::default();
        let mut by_inc: FxHashMap<Inc, Chunk> = FxHashMap::default();
        let mut raw = None;
        let mut landings = Vec::new();
        let mut shown = None;
        let mut token = 0;
        let mut control = None;
        for (_, doc, number, bytes) in &stored.docs {
            match doc {
                Doc::Shown => shown = Some(shown_of(bytes)?),
                Doc::Token => (token, control) = token_of(bytes)?,
                Doc::Landed => landings.push(
                    Remnant::decode(bytes)
                        .map_err(|refusal| StorageError::unread("a held landing", &refusal))?,
                ),
                Doc::Raw => {
                    raw =
                        Some(Value::decode(bytes).map_err(|refusal| {
                            StorageError::unread("a held raw value", &refusal)
                        })?);
                }
                Doc::Container => router = unshape(bytes)?.0,
                Doc::Chunk => {
                    let chunk = Chunk::stored(bytes, *number)
                        .map_err(|refusal| StorageError::unread("a held chunk", &refusal))?;
                    by_inc.insert(*number, chunk);
                }
                Doc::Map => maps.insert(unmapped(bytes)?),
                Doc::Ids | Doc::Slots | Doc::Page | Doc::Directory | Doc::Values | Doc::Address => {
                    return Err(lost("text field's index"));
                }
            }
        }
        let mut chunks = Vec::new();
        for entry in router.entries() {
            if let Some(chunk) = by_inc.remove(&entry.inc) {
                chunks.push(chunk);
            }
        }
        let mut records = Vec::with_capacity(stored.records.len());
        for (_, bytes) in &stored.records {
            records.push(
                Kept::decode(bytes)
                    .map_err(|refusal| StorageError::unread("a held record", &refusal))?,
            );
        }
        Ok(Self {
            router,
            chunks,
            maps,
            records,
            offs: writing.offs,
            counter: writing.counter,
            own: writing.own,
            owners: writing.owners,
            raw,
            origin: writing.origin,
            control,
            sequence: writing.sequence,
            token,
            shown,
            landings,
        })
    }
}
