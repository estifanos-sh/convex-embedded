//! K2 keys with K4's incarnations (arch/writers keys.md, k4fix.md): a key is a list of elements
//! compared one by one, a prefix before its extensions. A run is `inc (off place)*`: its chunk's
//! incarnation, then for each level the offset of the char it hangs under and its place there. A
//! char is its run and its own offset. Only the first element is compared through the router
//! (fix 4); an escape's old incarnation is compared as a number.

use std::cmp::Ordering;
use std::rc::Rc;

use crate::error::Error;

/// A chunk's incarnation, a counter of its field. 0 is never minted: it names the floor a run
/// descends through where no position is left under a char.
pub type Inc = u32;

/// Who minted a run: its writer under its own counter, or the deployment for that writer
/// (spikes-review F2). A device's run and the deployment's run of one writer at one position sort
/// device first, and neither joins the other's run.
#[derive(Clone, Copy, Debug, Eq, PartialEq, PartialOrd, Ord, Hash)]
pub enum Minter {
    Device,
    Deployment,
}

/// A writer as a key names it: its index in the field's dictionary ([`super::writers`]), or
/// `Named(k)`, place `k` of the name table of the call that carries the key, a writer the field
/// had not indexed when the call's author minted it (arch/p2p-h/design.md §2). Place 0 is the
/// call's own writer ([`Who::OWN`]), the push's; the places past it are the other writers its rows
/// name, which a session's rows do (docs/spec/fields/ids.yaml, Named). A key reads its names
/// only once every other element of it is equal (`lean/Embedded/Named.lean`, `who_free`), which
/// is one writer under its two names: there an index sorts before a name, its landed chars before
/// its pending ones, and names sort by place.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Who {
    Index(u32),
    Named(u32),
}

impl Who {
    /// The call's own writer before the field gave it an index.
    pub const OWN: Self = Self::Named(0);

    pub(crate) fn order(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Index(a), Self::Index(b)) | (Self::Named(a), Self::Named(b)) => a.cmp(&b),
            (Self::Index(_), Self::Named(_)) => Ordering::Less,
            (Self::Named(_), Self::Index(_)) => Ordering::Greater,
        }
    }
}

/// A writer and its minter in 8 bytes, as a [`Who`] beside a [`Minter`] would not be: a [`Who`]
/// is a tag and a `u32` the minter cannot share, and an id-index entry holds two authors
/// (`items.rs`, `Placed`).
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

    /// The order of ids: by name, then minter. A key's place never reads it (`El::order`).
    pub(crate) fn order(self, other: Self) -> Ordering {
        self.who()
            .order(other.who())
            .then(self.minter.cmp(&other.minter))
    }

    /// The author with a name read as the index `names` gives its place: the index the fold
    /// gave each place of the call's table. A name past the table is refused.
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

/// A writer's tie: the first 8 bytes of its digest, big-endian ([`crate::id::Writer::tie`]). A
/// place at a position breaks the tie between two writers by it, so the order of two writers' keys
/// is the same whichever names they are known by (docs/spec/sync/peers.yaml, Indexed).
pub type Tie = u64;

/// The positions a place holds, below 2^28 (`mint.rs`), which leaves an element's word 4 bits.
pub const POSITIONS: u32 = 1 << 28;

/// One element of a key. Index 0 is an `Inc`, odd indices an `Off`, even ones a place: `At` a
/// position, its author and its writer's tie, or `Escape`, the place under which a re-key keeps a
/// key of the old incarnation it replaced, sorting before every position.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Part {
    Inc(Inc),
    Off(i64),
    At(u32, Author, Tie),
    Escape(Inc),
}

/// An element packed in 16 bytes, as [`Part`] would not be with a tie: `word` holds the kind (2
/// bits), the minter (1), whether the writer is named (1) and the position (28); `name` the
/// writer's index or place, or an incarnation; `wide` the tie, or an offset. Every unused field is
/// zero, so equality and hashing read the fields.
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

    /// A place; a position past [`POSITIONS`] keeps its low 28 bits, which no mint or decode
    /// makes.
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

    /// The incarnation an `Inc` names, none for any other element.
    #[must_use]
    pub const fn incarnation(&self) -> Option<Inc> {
        match self.word & 3 {
            INC => Some(self.name),
            _ => None,
        }
    }

    /// The place's author, none for any other element.
    #[must_use]
    pub const fn author(&self) -> Option<Author> {
        match self.part() {
            Part::At(_, author, _) => Some(author),
            Part::Inc(_) | Part::Off(_) | Part::Escape(_) => None,
        }
    }

    /// The place's writer's tie, none for any other element.
    #[must_use]
    pub const fn tie(&self) -> Option<Tie> {
        match self.word & 3 {
            AT => Some(self.wide),
            _ => None,
        }
    }

    /// The place with its writer named `who`, its position, minter and tie kept; any other
    /// element as it is.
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

    /// A place as the position the allocation reads: an escape is -1, below every position.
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

    /// Two elements at one index, the first excepted, without their names: a place by position,
    /// tie and minter (docs/spec/sync/peers.yaml, Indexed).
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

    /// Two places' names, read only once every element of two keys is equal without them.
    pub(crate) fn names(&self, other: &Self) -> Ordering {
        match (self.part(), other.part()) {
            (Part::At(_, x, _), Part::At(_, y, _)) => x.who().order(y.who()),
            _ => Ordering::Equal,
        }
    }
}

/// Two element sequences in key order: without names, then by length, a prefix before its
/// extensions, then by their names in order (`lean/Embedded/Named.lean`, `last_keeps`).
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

/// A run: shared by every segment and map entry that holds its chars.
pub type Run = Rc<[El]>;

/// A char's key, its run and offset, or a whole key spelled as elements; compared without
/// building either.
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

    /// The element at `index`, the offset after the run.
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

    /// The two keys element by element past the first, a prefix before its extensions, their
    /// names read only once the rest is equal ([`raw`]): their incarnations are equal, or the
    /// caller ranked them already.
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

/// The author of a run's last level: the writer whose run it is, none for a run of a re-key or an
/// escape.
#[must_use]
pub fn author(run: &[El]) -> Option<Author> {
    run.last().filter(|_| run.len() >= 3).and_then(El::author)
}

/// The tie of a run's last level's writer, as [`author`] names it.
#[must_use]
pub fn tie(run: &[El]) -> Option<Tie> {
    run.last().filter(|_| run.len() >= 3).and_then(El::tie)
}

/// A run's levels: 1 for an incarnation's own run, and one for each place under it.
#[must_use]
pub const fn levels(run: &[El]) -> usize {
    1 + run.len() / 2
}

/// Whether `key` is a char of `run` or under one.
#[must_use]
pub fn within(key: &Key<'_>, run: &[El]) -> bool {
    key.len() > run.len() && key.run.get(..run.len()).is_some_and(|head| head == run)
}

/// `run` with each name read as the index `names` gives its place ([`Author::resolved`]); the run
/// itself when it names none.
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

/// The places past the last one `run` names: what a call's table must hold to spell it.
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
