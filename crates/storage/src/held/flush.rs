//! docs/spec/fields/held.yaml, Flushed

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;
use sequence::chunk::codec::Chunk;
use sequence::chunk::items::Index;
use sequence::chunk::key::Inc;
use sequence::chunk::keyed::{Directory, Shelf};
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::router::Router;
use value::{Reader, Refusal, Value, Writer as Bytes};

use super::owners::Owners;
use super::record::{Dot, Version};
use super::saved::{Kept, Remnant, Saved};
use super::session::Members;
use super::view::lost;
use super::{Chars, Shows};
use crate::error::StorageError;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Ord, PartialOrd)]
pub enum Doc {
    Chunk = 0,
    Map = 1,
    Ids = 2,
    Slots = 3,
    Container = 4,
    Page = 5,
    Directory = 6,
    /// docs/spec/fields/log.yaml, Raw
    Raw = 7,
    /// docs/spec/fields/log.yaml, Valued
    Values = 8,
    /// docs/spec/mutations/revisions.yaml, Shown
    Landed = 9,
    /// docs/spec/fields/base.yaml, Restart
    Shown = 10,
    /// docs/spec/fields/base.yaml, Restart; docs/spec/fields/log.yaml, Reseeded
    Token = 11,
    /// docs/spec/fields/kinds.yaml, Composed
    Address = 12,
    /// docs/spec/fields/held.yaml, Flushed; docs/spec/sync/reclaim.yaml, Owners
    Retired = 13,
    /// docs/spec/fields/held.yaml, Flushed; docs/spec/sync/peers.yaml, Indexed
    Spent = 14,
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
            13 => Some(Self::Retired),
            14 => Some(Self::Spent),
            _ => None,
        }
    }
}

/// docs/spec/fields/held.yaml, Flushed
pub(super) fn retired(stored: &Stored) -> impl Iterator<Item = (Doc, u32, &[u8])> {
    stored
        .docs
        .iter()
        .filter(|doc| matches!(doc.1, Doc::Retired | Doc::Spent))
        .map(|doc| (doc.1, doc.2, doc.3.as_slice()))
}

pub(super) fn shown_doc(stands: Shows) -> (u32, Doc, Inc, Option<Vec<u8>>) {
    let bytes = (stands != Shows::Head).then(|| {
        let mut out = Bytes::new();
        out.option(stands.since().as_ref(), &mut |out, since| out.u64(*since));
        out.option(stands.at().as_ref(), &mut |out, at| out.u64(*at));
        out.finish()
    });
    (0, Doc::Shown, 0, bytes)
}

pub(super) fn shown_of(bytes: &[u8]) -> Result<Shows, StorageError> {
    let mut reader = Reader::new(bytes);
    let read = |reader: &mut Reader<'_>| -> Result<_, Refusal> {
        let since = reader.option(&mut Reader::u64)?;
        let at = reader.option(&mut Reader::u64)?;
        reader.finish()?;
        Ok((since, at))
    };
    match read(&mut reader)
        .map_err(|refusal| StorageError::unread("what a held document shows", &refusal))?
    {
        (Some(since), fold) => Ok(Shows::Ahead { since, fold }),
        (None, Some(at)) => Ok(Shows::Behind(at)),
        (None, None) => Err(lost("what a held document shows")),
    }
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

pub(super) fn landing_number(sequence: u64) -> Result<Inc, StorageError> {
    Inc::try_from(sequence).map_err(|_| lost("a landing's sequence"))
}

/// docs/spec/fields/log.yaml, Unlanded
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tip {
    pub containers: bool,
    pub own: Option<u32>,
    /// docs/spec/sync/reclaim.yaml, Owners
    pub owners: Owners,
    /// docs/spec/sync/peers.yaml, Indexed
    pub members: Members,
    pub counter: i64,
    pub offs: i64,
    pub seeded: bool,
    pub origin: Option<u128>,
    pub named: bool,
    pub sequence: u64,
    /// docs/spec/sync/peers.yaml, Placed
    pub fed: BTreeMap<sequence::Writer, i64>,
    /// docs/spec/sync/reclaim.yaml, Ahead
    pub copied: Option<u32>,
    /// docs/spec/fields/log.yaml, Reseeded
    pub floor: Inc,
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
        out.count(self.fed.len());
        for (writer, counter) in &self.fed {
            out.raw(&writer.0);
            out.i64(*counter);
        }
        out.option(self.copied.as_ref(), &mut |out, index| out.u32(*index));
        out.u32(self.floor);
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
            let mut fed = BTreeMap::new();
            for _ in 0..reader.count()? {
                let writer = sequence::Writer(reader.array()?);
                fed.insert(writer, reader.i64()?);
            }
            let copied = reader.option(&mut |reader| reader.u32())?;
            let floor = reader.u32()?;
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
                fed,
                copied,
                floor,
            })
        };
        read(&mut reader).map_err(|refusal| StorageError::unread("a held field's head", &refusal))
    }
}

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

/// docs/spec/fields/held.yaml, Flushed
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

#[must_use]
pub fn relaid(was: &Directory, now: &Directory) -> bool {
    was.shelves().len() != now.shelves().len()
        || was
            .shelves()
            .iter()
            .zip(now.shelves())
            .any(|(was, now)| was.number != now.number || was.first != now.first)
}

pub fn mapped(map: &Map) -> Result<Vec<u8>, StorageError> {
    let mut out = Bytes::new();
    map.write(&mut out).map_err(crate::fields::engine)?;
    Ok(out.finish())
}

pub fn unmapped(bytes: &[u8]) -> Result<Map, StorageError> {
    let mut reader = Reader::new(bytes);
    Map::read(&mut reader)
        .and_then(|map| reader.finish().map(|()| map))
        .map_err(|refusal| StorageError::unread("a held map", &refusal))
}

#[derive(Clone, Debug, Default)]
pub struct Flush {
    pub head: Vec<u8>,
    pub docs: Vec<(u32, Doc, Inc, Option<Vec<u8>>)>,
    pub records: Vec<(Dot, Option<Vec<u8>>)>,
}

#[derive(Clone, Debug, Default)]
pub struct Stored {
    pub head: Vec<u8>,
    pub docs: Vec<(u32, Doc, Inc, Vec<u8>)>,
    pub records: Vec<(Dot, Vec<u8>)>,
}

#[derive(Clone, Debug, Default)]
pub struct Unsaved {
    chunks: BTreeMap<Inc, Option<Chunk>>,
    maps: BTreeMap<Inc, Option<Map>>,
    routed: bool,
    raw: bool,
    records: BTreeSet<i64>,
    saved: i64,
    refs: FxHashMap<i64, Vec<i64>>,
    arrived: BTreeSet<u64>,
    /// docs/spec/sync/reclaim.yaml, Owners
    owned: bool,
    /// docs/spec/fields/log.yaml, Reseeded
    stood: Option<Version>,
    /// docs/spec/fields/base.yaml, Restart
    shown: Shows,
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
        self.maps.insert(map.inc, Some(map.clone()));
    }

    /// docs/spec/fields/merge.yaml, Floor
    pub(super) fn unmapped(&mut self, inc: Inc) {
        self.maps.insert(inc, None);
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

    /// docs/spec/fields/held.yaml, Flushed
    pub(super) fn left(&mut self, counter: i64) {
        self.records.insert(counter);
        if let Some(refs) = self.refs.remove(&counter) {
            self.records.extend(refs);
        }
    }

    pub(super) fn arrived(&mut self, sequence: u64) {
        self.arrived.insert(sequence);
    }

    /// docs/spec/fields/held.yaml, Flushed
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

    /// docs/spec/fields/held.yaml, Flushed
    pub(super) fn records(&self) -> impl Iterator<Item = i64> + '_ {
        self.records.iter().copied()
    }

    pub(super) fn clean(
        &self,
        counter: i64,
        (shown, token, stood): (Shows, u64, Option<Version>),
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

    pub(super) fn stored(
        &mut self,
        counter: i64,
        (shown, token, stood): (Shows, u64, Option<Version>),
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
    /// docs/spec/fields/log.yaml, Raw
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
            owners: self.owners.head(),
            members: Members::default(),
            counter: self.counter,
            offs: self.offs,
            seeded: false,
            origin: self.origin,
            named: false,
            sequence: self.sequence,
            fed: BTreeMap::new(),
            copied: None,
            floor: 0,
        }
        .encode()
    }

    /// docs/spec/fields/held.yaml, Flushed
    #[must_use]
    pub fn flushed(&self) -> bool {
        self.unsaved
            .clean(self.counter, (self.stands, self.token, self.control))
            && self.owners.flushed()
    }

    /// docs/spec/fields/held.yaml, Flushed
    pub fn flush(&mut self) -> Result<Flush, StorageError> {
        self.retire_spent();
        let mut flush = Flush {
            head: self.head_bytes(),
            ..Flush::default()
        };
        self.owners.flush(&mut flush.docs)?;
        self.unsaved.owned = false;
        if (
            std::mem::replace(&mut self.unsaved.token, self.token),
            std::mem::replace(&mut self.unsaved.stood, self.control),
        ) != (self.token, self.control)
        {
            flush.docs.push(token_doc(self.token, self.control));
        }
        if std::mem::replace(&mut self.unsaved.shown, self.stands) != self.stands {
            flush.docs.push(shown_doc(self.stands));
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
        for (inc, map) in std::mem::take(&mut self.unsaved.maps) {
            let bytes = map.as_ref().map(mapped).transpose()?;
            flush.docs.push((0, Doc::Map, inc, bytes));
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
    pub fn decode(stored: &Stored) -> Result<Self, StorageError> {
        let mut writing = Tip::decode(&stored.head)?;
        writing.owners.restore(retired(stored))?;
        let mut router = Router::default();
        let mut maps = Maps::default();
        let mut by_inc: FxHashMap<Inc, Chunk> = FxHashMap::default();
        let mut raw = None;
        let mut landings = Vec::new();
        let mut shown = Shows::Head;
        let mut token = 0;
        let mut control = None;
        for (_, doc, number, bytes) in &stored.docs {
            match doc {
                Doc::Shown => shown = shown_of(bytes)?,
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
                Doc::Retired | Doc::Spent => {}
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
