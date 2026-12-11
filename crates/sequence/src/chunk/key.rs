use std::cmp::Ordering;
use std::rc::Rc;

use crate::error::Error;

pub type Inc = u32;

#[derive(Clone, Copy, Debug, Eq, PartialEq, PartialOrd, Ord, Hash)]
pub enum Minter {
    Device,
    Deployment,
}

/// docs/spec/fields/ids.yaml, Named
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Who {
    Index(u32),
    Named(u32),
}

impl Who {
    pub const OWN: Self = Self::Named(0);

    pub(crate) fn order(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Index(a), Self::Index(b)) | (Self::Named(a), Self::Named(b)) => a.cmp(&b),
            (Self::Index(_), Self::Named(_)) => Ordering::Less,
            (Self::Named(_), Self::Index(_)) => Ordering::Greater,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Author {
    minter: Minter,
    named: bool,
    name: u32,
}

const _: () = assert!(size_of::<Author>() == 8);

impl Author {
    #[must_use]
    pub const fn new(who: Who, minter: Minter) -> Self {
        let (named, name) = match who {
            Who::Index(index) => (false, index),
            Who::Named(place) => (true, place),
        };
        Self {
            minter,
            named,
            name,
        }
    }

    #[must_use]
    pub const fn device(who: Who) -> Self {
        Self::new(who, Minter::Device)
    }

    #[must_use]
    pub const fn deployment(who: Who) -> Self {
        Self::new(who, Minter::Deployment)
    }

    #[must_use]
    pub const fn who(&self) -> Who {
        if self.named {
            Who::Named(self.name)
        } else {
            Who::Index(self.name)
        }
    }

    #[must_use]
    pub const fn minter(&self) -> Minter {
        self.minter
    }

    pub(crate) fn order(self, other: Self) -> Ordering {
        self.who()
            .order(other.who())
            .then(self.minter.cmp(&other.minter))
    }

    pub fn resolved(self, names: &[u32]) -> Result<Self, Error> {
        match self.who() {
            Who::Index(_) => Ok(self),
            Who::Named(place) => {
                let index = usize::try_from(place)
                    .ok()
                    .and_then(|place| names.get(place))
                    .ok_or_else(|| unnamed(place))?;
                Ok(Self::new(Who::Index(*index), self.minter))
            }
        }
    }
}

/// docs/spec/sync/peers.yaml, Indexed
pub type Tie = u64;

pub const POSITIONS: u32 = 1 << 28;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Part {
    Inc(Inc),
    Off(i64),
    At(u32, Author, Tie),
    Escape(Inc),
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct El {
    word: u32,
    name: u32,
    wide: u64,
}

const INC: u32 = 0;
const OFF: u32 = 1;
const ESCAPE: u32 = 2;
const AT: u32 = 3;

const _: () = assert!(size_of::<El>() == 16);

impl El {
    #[must_use]
    pub const fn inc(inc: Inc) -> Self {
        Self {
            word: INC,
            name: inc,
            wide: 0,
        }
    }

    #[must_use]
    pub const fn off(off: i64) -> Self {
        Self {
            word: OFF,
            name: 0,
            wide: off.cast_unsigned(),
        }
    }

    #[must_use]
    pub const fn escape(inc: Inc) -> Self {
        Self {
            word: ESCAPE,
            name: inc,
            wide: 0,
        }
    }

    #[must_use]
    pub const fn at(position: u32, author: Author, tie: Tie) -> Self {
        let (named, name) = match author.who() {
            Who::Index(index) => (0, index),
            Who::Named(place) => (1, place),
        };
        let deployed = match author.minter() {
            Minter::Device => 0,
            Minter::Deployment => 1,
        };
        Self {
            word: AT | deployed << 2 | named << 3 | (position & (POSITIONS - 1)) << 4,
            name,
            wide: tie,
        }
    }

    #[must_use]
    pub const fn part(&self) -> Part {
        match self.word & 3 {
            INC => Part::Inc(self.name),
            OFF => Part::Off(self.wide.cast_signed()),
            ESCAPE => Part::Escape(self.name),
            _ => {
                let who = if self.word & 8 == 0 {
                    Who::Index(self.name)
                } else {
                    Who::Named(self.name)
                };
                let minter = if self.word & 4 == 0 {
                    Minter::Device
                } else {
                    Minter::Deployment
                };
                Part::At(self.word >> 4, Author::new(who, minter), self.wide)
            }
        }
    }

    #[must_use]
    pub const fn incarnation(&self) -> Option<Inc> {
        match self.word & 3 {
            INC => Some(self.name),
            _ => None,
        }
    }

    #[must_use]
    pub const fn author(&self) -> Option<Author> {
        match self.part() {
            Part::At(_, author, _) => Some(author),
            Part::Inc(_) | Part::Off(_) | Part::Escape(_) => None,
        }
    }

    #[must_use]
    pub const fn tie(&self) -> Option<Tie> {
        match self.word & 3 {
            AT => Some(self.wide),
            _ => None,
        }
    }

    #[must_use]
    pub const fn named(&self, who: Who) -> Self {
        match self.part() {
            Part::At(position, author, tie) => {
                Self::at(position, Author::new(who, author.minter()), tie)
            }
            Part::Inc(_) | Part::Off(_) | Part::Escape(_) => Self {
                word: self.word,
                name: self.name,
                wide: self.wide,
            },
        }
    }

    pub(crate) const fn position(&self) -> Option<i64> {
        match self.word & 3 {
            AT => Some((self.word >> 4) as i64),
            ESCAPE => Some(-1),
            _ => None,
        }
    }

    const fn kind(&self) -> u32 {
        match self.word & 3 {
            ESCAPE => 2,
            AT => 3,
            kind => kind,
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub(crate) fn order(&self, other: &Self) -> Ordering {
        match (self.part(), other.part()) {
            (Part::Off(a), Part::Off(b)) => a.cmp(&b),
            (Part::Escape(a), Part::Escape(b)) | (Part::Inc(a), Part::Inc(b)) => a.cmp(&b),
            (Part::At(position, author, tie), Part::At(other, theirs, their)) => position
                .cmp(&other)
                .then(tie.cmp(&their))
                .then(author.minter().cmp(&theirs.minter())),
            _ => self.kind().cmp(&other.kind()),
        }
    }

    pub(crate) fn names(&self, other: &Self) -> Ordering {
        match (self.part(), other.part()) {
            (Part::At(_, x, _), Part::At(_, y, _)) => x.who().order(y.who()),
            _ => Ordering::Equal,
        }
    }
}

pub(crate) fn raw<'a>(
    a: impl Iterator<Item = &'a El> + Clone,
    b: impl Iterator<Item = &'a El> + Clone,
    lengths: Ordering,
) -> Ordering {
    for (x, y) in a.clone().zip(b.clone()) {
        let order = x.order(y);
        if order != Ordering::Equal {
            return order;
        }
    }
    if lengths != Ordering::Equal {
        return lengths;
    }
    for (x, y) in a.zip(b) {
        let order = x.names(y);
        if order != Ordering::Equal {
            return order;
        }
    }
    Ordering::Equal
}

pub type Run = Rc<[El]>;

#[derive(Clone, Copy, Debug)]
pub struct Key<'a> {
    pub run: &'a [El],
    pub off: Option<i64>,
}

impl<'a> Key<'a> {
    #[must_use]
    pub const fn char(run: &'a [El], off: i64) -> Self {
        Self {
            run,
            off: Some(off),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.run.len() + usize::from(self.off.is_some())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[must_use]
    pub fn at(&self, index: usize) -> Option<El> {
        self.run
            .get(index)
            .cloned()
            .or_else(|| self.off.filter(|_| index == self.run.len()).map(El::off))
    }

    #[must_use]
    pub fn inc(&self) -> Option<Inc> {
        self.run.first().and_then(El::incarnation)
    }

    #[must_use]
    pub fn raw(&self, other: &Self) -> Ordering {
        let n = self.len().min(other.len());
        for index in 1..n {
            let (Some(a), Some(b)) = (self.at(index), other.at(index)) else {
                break;
            };
            let order = a.order(&b);
            if order != Ordering::Equal {
                return order;
            }
        }
        let lengths = self.len().cmp(&other.len());
        if lengths != Ordering::Equal {
            return lengths;
        }
        for index in 1..n {
            let (Some(a), Some(b)) = (self.at(index), other.at(index)) else {
                break;
            };
            let order = a.names(&b);
            if order != Ordering::Equal {
                return order;
            }
        }
        Ordering::Equal
    }
}

#[must_use]
pub fn author(run: &[El]) -> Option<Author> {
    run.last().filter(|_| run.len() >= 3).and_then(El::author)
}

#[must_use]
pub fn tie(run: &[El]) -> Option<Tie> {
    run.last().filter(|_| run.len() >= 3).and_then(El::tie)
}

#[must_use]
pub const fn levels(run: &[El]) -> usize {
    1 + run.len() / 2
}

#[must_use]
pub fn within(key: &Key<'_>, run: &[El]) -> bool {
    key.len() > run.len() && key.run.get(..run.len()).is_some_and(|head| head == run)
}

pub fn resolve(run: &Run, names: &[u32]) -> Result<Run, Error> {
    if !run.iter().any(|element| {
        element
            .author()
            .is_some_and(|author| matches!(author.who(), Who::Named(_)))
    }) {
        return Ok(Run::clone(run));
    }
    run.iter()
        .map(|element| match element.author() {
            Some(author) => Ok(element.named(author.resolved(names)?.who())),
            None => Ok(element.clone()),
        })
        .collect()
}

#[must_use]
pub fn places(run: &[El]) -> u32 {
    run.iter()
        .filter_map(|element| match element.author()?.who() {
            Who::Named(place) => Some(place.saturating_add(1)),
            Who::Index(_) => None,
        })
        .max()
        .unwrap_or(0)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnamed(place: u32) -> Error {
    Error::mismatch(format!("a name at place {place}, past its call's table"))
}
