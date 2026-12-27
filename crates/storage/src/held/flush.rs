//! docs/spec/fields/held.yaml, Flushed

use std::collections::BTreeMap;

use sequence::chunk::items::Index;
use sequence::chunk::key::Inc;
use sequence::chunk::keyed::{Directory, Shelf};
use sequence::chunk::map::Map;
use sequence::chunk::router::Router;
use value::{Reader, Refusal, Writer as Bytes};

use super::Shows;
use super::owners::Owners;
use super::record::{Dot, Version};
use super::session::Members;
use super::view::lost;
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
