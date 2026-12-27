//! docs/engineering/shape.yaml, Engines

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use value::{Reader, Value, Writer as Bytes};

use super::state::{Birth, Want, Work};
use crate::chunk::fold::{Content, kind_at};
use crate::chunk::key::{Inc, Tie};
use crate::chunk::op::Row;
use crate::chunk::router::Router;
use crate::doc::{Address, Doc, DocId, Docs, Found};
use crate::error::Error;
use crate::fold::{Bound, Edited, Field, Stop};
use crate::schema::Kind;

const MOVED: u8 = 0;
const LACKING: u8 = 1;
const UNNAMED: u8 = 2;
const UNREAD: u8 = 3;

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unknown() -> Error {
    Error::invalid("a call the engine does not answer")
}

pub(super) fn list<'a, T>(
    reader: &mut Reader<'a>,
    read: impl Fn(&mut Reader<'a>) -> Result<T, Error>,
) -> Result<Vec<T>, Error> {
    (0..reader.count()?).map(|_| read(reader)).collect()
}

pub(super) fn option<'a, T>(
    reader: &mut Reader<'a>,
    read: impl FnOnce(&mut Reader<'a>) -> Result<T, Error>,
) -> Result<Option<T>, Error> {
    reader.bool()?.then(|| read(reader)).transpose()
}

pub(super) fn value(reader: &mut Reader<'_>) -> Result<Value, Error> {
    Ok(Value::read(reader)?)
}

pub(super) fn keys(reader: &mut Reader<'_>) -> Result<Vec<String>, Error> {
    list(reader, |reader| Ok(reader.str()?))
}

pub(super) fn address(reader: &mut Reader<'_>) -> Result<Address, Error> {
    Address::decode(&keys(reader)?)
}

pub(super) fn bound(reader: &mut Reader<'_>) -> Result<Bound, Error> {
    let mut size = || Ok::<_, Error>(usize::try_from(reader.u32()?).unwrap_or(usize::MAX));
    Ok(Bound {
        bytes: size()?,
        chars: size()?,
        runs: size()?,
    })
}

/// docs/spec/sync/peers.yaml, Indexed
pub(super) fn edits(reader: &mut Reader<'_>, tie: Tie) -> Result<Vec<Edited>, Error> {
    list(reader, |reader| {
        Ok(Edited {
            address: keys(reader)?,
            ops: Row::decode(reader.slice()?, Row::OWN, Some(tie))?.ops,
        })
    })
}

pub(super) fn kind(reader: &mut Reader<'_>) -> Result<Kind, Error> {
    Ok(match reader.byte()? {
        0 => Kind::Value,
        1 => Kind::Text,
        2 => Kind::Rich,
        3 => Kind::List(Box::new(kind(reader)?)),
        4 => Kind::Tree(Box::new(kind(reader)?)),
        5 => Kind::Map(list(reader, |reader| Ok((reader.str()?, kind(reader)?)))?),
        6 => Kind::Set,
        7 => Kind::Count,
        8 => Kind::Cell,
        _ => return Err(unknown()),
    })
}

pub(super) fn write_each<T>(out: &mut Bytes, items: &[T], write: impl Fn(&mut Bytes, &T)) {
    out.count(items.len());
    for item in items {
        write(out, item);
    }
}

pub(super) fn write_keys(out: &mut Bytes, keys: &[String]) {
    write_each(out, keys, |out, key| out.str(key));
}

pub(super) fn write_address(out: &mut Bytes, at: &Address) {
    write_keys(out, &at.spelled());
}

/// docs/spec/sync/peers.yaml, Indexed
pub(super) fn write_edits(out: &mut Bytes, edits: Vec<Edited>, tie: Tie) -> Result<(), Error> {
    out.count(edits.len());
    for edited in edits {
        write_keys(out, &edited.address);
        out.bytes(&Row { ops: edited.ops }.encode(Row::OWN, Some(tie))?);
    }
    Ok(())
}

pub(super) fn write_doc(out: &mut Bytes, id: DocId, doc: &Doc) -> Result<(), Error> {
    Tag::from(id).write(out);
    out.bytes(&doc.encoded()?);
    Ok(())
}

pub(super) fn write_held(out: &mut Bytes, held: &[(Address, DocId, Rc<Doc>)]) -> Result<(), Error> {
    out.count(held.len());
    for (at, id, doc) in held {
        write_address(out, at);
        write_doc(out, *id, doc)?;
    }
    Ok(())
}

/// docs/spec/fields/log.yaml, Parted
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Tag {
    Router,
    Shelves,
    Chunk(Inc),
    Ids(Inc),
    Slots(Inc),
    Values(Inc),
    Map(Inc),
    Born,
    Under,
    Head,
}

impl From<DocId> for Tag {
    fn from(id: DocId) -> Self {
        match id {
            DocId::Router => Self::Router,
            DocId::Index | DocId::Directory | DocId::Valued => Self::Shelves,
            DocId::Chunk(inc) => Self::Chunk(inc),
            DocId::Ids(number) => Self::Ids(number),
            DocId::Slots(number) => Self::Slots(number),
            DocId::Values(number) => Self::Values(number),
            DocId::Map(inc) => Self::Map(inc),
        }
    }
}

impl From<Want> for Tag {
    fn from(want: Want) -> Self {
        match want {
            Want::Doc(id) => id.into(),
            Want::Born => Self::Born,
            Want::Under => Self::Under,
        }
    }
}

impl Tag {
    pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        Ok(match reader.byte()? {
            0 => Self::Router,
            1 => Self::Shelves,
            4 => Self::Chunk(reader.u32()?),
            5 => Self::Ids(reader.u32()?),
            6 => Self::Slots(reader.u32()?),
            7 => Self::Values(reader.u32()?),
            8 => Self::Map(reader.u32()?),
            9 => Self::Born,
            10 => Self::Under,
            13 => Self::Head,
            _ => return Err(unknown()),
        })
    }

    pub(super) fn write(self, out: &mut Bytes) {
        let (byte, number) = match self {
            Self::Router => (0, None),
            Self::Shelves => (1, None),
            Self::Chunk(inc) => (4, Some(inc)),
            Self::Ids(number) => (5, Some(number)),
            Self::Slots(number) => (6, Some(number)),
            Self::Values(number) => (7, Some(number)),
            Self::Map(inc) => (8, Some(inc)),
            Self::Born => (9, None),
            Self::Under => (10, None),
            Self::Head => (13, None),
        };
        out.byte(byte);
        if let Some(number) = number {
            out.u32(number);
        }
    }
}

/// docs/spec/sync/peers.yaml, Indexed
#[derive(Clone, Copy)]
pub(super) enum Unhanded {
    Unlent,
    MapsAbsent,
}

/// docs/spec/principles.yaml, Cost
pub(super) struct Handed<'a> {
    docs: BTreeMap<(Address, Tag), Option<&'a [u8]>>,
    maps: Unhanded,
    /// docs/spec/fields/log.yaml, Parted
    headed: Option<Inc>,
}

impl<'a> Handed<'a> {
    /// docs/spec/fields/log.yaml, Parted
    pub(super) fn read(reader: &mut Reader<'a>) -> Result<Self, Error> {
        let maps = if reader.bool()? {
            Unhanded::MapsAbsent
        } else {
            Unhanded::Unlent
        };
        let mut docs: BTreeMap<_, _> = list(reader, |reader| {
            let key = (address(reader)?, Tag::read(reader)?);
            Ok((key, option(reader, |reader| Ok(reader.slice()?))?))
        })?
        .into_iter()
        .collect();
        let root = Address::root();
        let mut headed = None;
        if let Some(head) = docs.remove(&(root.clone(), Tag::Head))
            && let Some(Some(router)) = docs.get(&(root.clone(), Tag::Router))
            && let Some(first) = Reader::whole(router, Router::read)?.first()
        {
            docs.entry((root, Tag::Chunk(first))).or_insert(head);
            headed = Some(first);
        }
        Ok(Self { docs, maps, headed })
    }

    pub(super) const fn headed(&self) -> Option<Inc> {
        self.headed
    }

    /// docs/spec/fields/log.yaml, Named
    pub(super) fn chunked(&self) -> BTreeSet<Address> {
        self.docs
            .iter()
            .filter(|((_, tag), bytes)| matches!(tag, Tag::Chunk(_)) && bytes.is_some())
            .map(|((at, _), _)| at.clone())
            .collect()
    }

    pub(super) fn of<'k>(self, kind: &'k Kind) -> Documents<'k>
    where
        'a: 'k,
    {
        Documents { kind, handed: self }
    }
}

/// docs/spec/principles.yaml, Cost
pub(super) struct Documents<'a> {
    kind: &'a Kind,
    handed: Handed<'a>,
}

impl Documents<'_> {
    fn found<T>(
        &self,
        at: &Address,
        tag: Tag,
        read: impl FnOnce(&[u8]) -> Result<T, Error>,
    ) -> Result<Found<T>, Error> {
        Ok(match self.handed.docs.get(&(at.clone(), tag)) {
            None => match (self.handed.maps, tag) {
                (Unhanded::MapsAbsent, Tag::Map(_)) => Found::Absent,
                (Unhanded::Unlent | Unhanded::MapsAbsent, _) => Found::Unlent,
            },
            Some(None) => Found::Absent,
            Some(Some(bytes)) => Found::Held(read(bytes)?),
        })
    }
}

impl Docs for Documents<'_> {
    fn get(&mut self, at: &Address, id: DocId) -> Result<Found, Error> {
        self.found(at, id.into(), |bytes| {
            let content = Content::of(kind_at(self.kind, &at.spelled())?)?;
            Ok(Rc::new(Doc::decode(id, content, bytes)?))
        })
    }

    fn birth(&mut self) -> Result<Found<Birth>, Error> {
        self.found(&Address::root(), Tag::Born, |bytes| {
            let mut reader = Reader::new(bytes);
            Ok(Birth {
                adopted: reader.u32()?,
                version: reader.u32()?,
                value: value(&mut reader)?,
            })
        })
    }

    fn under(&mut self, item: &Address) -> Result<Found<Vec<Address>>, Error> {
        self.found(item, Tag::Under, |bytes| {
            list(&mut Reader::new(bytes), address)
        })
    }
}

/// docs/spec/fields/log.yaml, Named
pub(super) struct Header {
    pub(super) kind: Kind,
    pub(super) named: Option<String>,
    /// docs/spec/fields/merge.yaml, Floor
    pub(super) floor: Inc,
}

impl Header {
    pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        Ok(Self {
            kind: kind(reader)?,
            named: option(reader, |reader| Ok(reader.str()?))?,
            floor: reader.u32()?,
        })
    }

    /// docs/spec/fields/kinds.yaml, Unwritten
    pub(super) fn field(&self, work: Work) -> Field<'_> {
        Field {
            kind: &self.kind,
            bound: Bound::PAGE,
            floor: self.floor,
            named: self.named.as_deref(),
            bytes: 0,
            work,
            ties: &[],
        }
    }
}

/// docs/engineering/shape.yaml, Engines
pub(super) enum Effect<T> {
    Moved(T),
    Lacked(Vec<(Address, Want)>),
    Unread(Vec<u32>),
    Unnamed,
}

impl<T> Effect<T> {
    /// docs/spec/principles.yaml, Typed
    pub(super) fn of(step: Result<Self, Stop>) -> Result<Self, Error> {
        match step {
            Ok(effect) => Ok(effect),
            Err(Stop::Failed(error)) => Err(error),
            Err(Stop::Unlent(wanted)) => Ok(Self::Lacked(wanted)),
            Err(Stop::Unnamed) => Ok(Self::Unnamed),
        }
    }

    pub(super) fn write(
        self,
        out: &mut Bytes,
        moved: impl FnOnce(&mut Bytes, T) -> Result<(), Error>,
    ) -> Result<(), Error> {
        match self {
            Self::Moved(answer) => {
                out.byte(MOVED);
                moved(out, answer)?;
            }
            Self::Lacked(wanted) => {
                out.byte(LACKING);
                write_each(out, &wanted, |out, (at, want)| {
                    write_address(out, at);
                    Tag::from(*want).write(out);
                });
            }
            Self::Unread(indexes) => {
                out.byte(UNREAD);
                write_each(out, &indexes, |out, index| out.u32(*index));
            }
            Self::Unnamed => out.byte(UNNAMED),
        }
        Ok(())
    }
}
