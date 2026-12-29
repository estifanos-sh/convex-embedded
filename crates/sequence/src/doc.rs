//! docs/spec/fields/kinds.yaml, Composed

use std::cmp::Ordering;
use std::rc::Rc;

use value::{Reader, Writer as Bytes};

use crate::chunk::{
    codec::Chunk,
    fold::{Content, segment},
    items::{Ids, Index, ItemId},
    key::Inc,
    keyed::{Directory, Slots},
    map::Map,
    router::Router,
    values::{Valued, Values},
};
use crate::component::state::Birth;
use crate::error::Error;

/// docs/spec/fields/kinds.yaml, Composed
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Step {
    Key(String),
    Item(ItemId),
}

impl Ord for Step {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Key(a), Self::Key(b)) => a.cmp(b),
            (Self::Key(_), Self::Item(_)) => Ordering::Less,
            (Self::Item(_), Self::Key(_)) => Ordering::Greater,
            (Self::Item(a), Self::Item(b)) => a.order(b),
        }
    }
}

impl PartialOrd for Step {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// docs/spec/fields/kinds.yaml, Composed
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Address(Box<[Step]>);

#[cold]
#[optimize(size)]
#[inline(never)]
fn unitemed() -> Error {
    Error::mismatch("an address naming an _id no item holds")
}

impl Address {
    #[must_use]
    pub(crate) fn root() -> Self {
        Self::default()
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(crate) fn decode(spelled: &[String]) -> Result<Self, Error> {
        spelled
            .iter()
            .map(|key| match key.strip_prefix('$') {
                Some(id) => ItemId::decode(id).map(Step::Item).ok_or_else(unitemed),
                None => Ok(Step::Key(key.clone())),
            })
            .collect::<Result<Vec<_>, Error>>()
            .map(|steps| Self(steps.into_boxed_slice()))
    }

    #[must_use]
    pub(crate) fn spelled(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|step| match step {
                Step::Key(key) => key.clone(),
                Step::Item(id) => segment(*id),
            })
            .collect()
    }

    #[must_use]
    pub(crate) fn steps(&self) -> &[Step] {
        &self.0
    }

    #[must_use]
    pub(crate) fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// docs/spec/fields/kinds.yaml, Composed
    #[must_use]
    pub(crate) fn housed(&self) -> bool {
        self.0.iter().any(|step| matches!(step, Step::Item(_)))
    }

    /// docs/spec/fields/kinds.yaml, Composed
    #[must_use]
    pub(crate) fn housing(&self) -> Self {
        if self.housed() {
            self.clone()
        } else {
            Self::root()
        }
    }

    #[must_use]
    pub(crate) fn prefix(&self, len: usize) -> Self {
        Self(self.0.iter().take(len).cloned().collect())
    }

    #[must_use]
    pub(crate) fn joined(&self, steps: &[Step]) -> Self {
        Self(self.0.iter().chain(steps).cloned().collect())
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(crate) fn holders(&self) -> impl Iterator<Item = (Self, ItemId)> + '_ {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(at, step)| match step {
                Step::Item(id) => Some((self.prefix(at), *id)),
                Step::Key(_) => None,
            })
    }
}

/// docs/spec/fields/log.yaml, Parted
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum DocId {
    Router,
    Index,
    Directory,
    Valued,
    Chunk(Inc),
    Ids(Inc),
    Slots(Inc),
    Values(Inc),
    Map(Inc),
}

/// docs/spec/fields/log.yaml, Parted
#[derive(Clone, Debug)]
pub(crate) enum Doc {
    Router(Router),
    Index(Index),
    Directory(Directory),
    Valued(Valued),
    Chunk(Chunk),
    Ids(Ids),
    Slots(Slots),
    Values(Values),
    Map(Map),
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn misread() -> Error {
    Error::mismatch("a document read as another")
}

impl Doc {
    /// docs/spec/fields/log.yaml, Parted
    pub(crate) fn decode(id: DocId, content: Content, bytes: &[u8]) -> Result<Self, Error> {
        Ok(match id {
            DocId::Router => Self::Router(Reader::whole(bytes, Router::read)?),
            DocId::Index => Self::Index(Reader::whole(bytes, Index::read)?),
            DocId::Directory => Self::Directory(Reader::whole(bytes, Directory::read)?),
            DocId::Valued => Self::Valued(Reader::whole(bytes, Valued::read)?),
            DocId::Chunk(inc) => Self::Chunk(content.chunk(bytes, inc)?),
            DocId::Ids(number) => Self::Ids(Ids::decode(bytes, number)?),
            DocId::Slots(number) => Self::Slots(Slots::decode(bytes, number)?),
            DocId::Values(number) => Self::Values(Values::decode(bytes, number)?),
            DocId::Map(inc) => {
                let map = Reader::whole(bytes, Map::read)?;
                if map.inc != inc {
                    return Err(misread());
                }
                Self::Map(map)
            }
        })
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) -> Result<(), Error> {
        let mut bytes = Bytes::new();
        match self {
            Self::Router(router) => router.write(&mut bytes),
            Self::Index(index) => index.write(&mut bytes)?,
            Self::Directory(directory) => directory.write(&mut bytes)?,
            Self::Valued(valued) => valued.write(&mut bytes),
            Self::Chunk(chunk) => chunk.write(&mut bytes)?,
            Self::Ids(ids) => ids.write(&mut bytes)?,
            Self::Slots(slots) => slots.write(&mut bytes),
            Self::Values(values) => values.write(&mut bytes),
            Self::Map(map) => map.write(&mut bytes)?,
        }
        out.extend_from_slice(&bytes.finish());
        Ok(())
    }

    pub(crate) fn encoded(&self) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        self.encode(&mut out)?;
        Ok(out)
    }
}

/// docs/spec/principles.yaml, `OnePath`
pub(crate) enum Found<T = Rc<Doc>> {
    Held(T),
    /// docs/spec/fields/log.yaml, Named
    Absent,
    Unlent,
}

/// docs/spec/principles.yaml, Cost
pub(crate) trait Docs {
    fn get(&mut self, at: &Address, id: DocId) -> Result<Found, Error>;

    /// docs/spec/fields/merge.yaml, Born
    fn birth(&mut self) -> Result<Found<Birth>, Error>;

    /// docs/spec/fields/kinds.yaml, Composed
    fn under(&mut self, item: &Address) -> Result<Found<Vec<Address>>, Error>;
}
