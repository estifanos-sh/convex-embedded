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
/// name, which a session's rows do (docs/spec/fields/ids.yaml, Named). A name sorts after every
/// index, the index a fold gives being past every index a head the writer minted against holds,
/// and names sort by place.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Who {
    Index(u32),
    Named(u32),
}

impl Who {
    /// The call's own writer before the field gave it an index.
    pub const OWN: Self = Self::Named(0);

    fn order(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Index(a), Self::Index(b)) | (Self::Named(a), Self::Named(b)) => a.cmp(&b),
            (Self::Index(_), Self::Named(_)) => Ordering::Less,
            (Self::Named(_), Self::Index(_)) => Ordering::Greater,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Author {
    pub who: Who,
    pub minter: Minter,
}

impl Author {
    #[must_use]
    pub const fn device(who: Who) -> Self {
        Self {
            who,
            minter: Minter::Device,
        }
    }

    #[must_use]
    pub const fn deployment(who: Who) -> Self {
        Self {
            who,
            minter: Minter::Deployment,
        }
    }

    /// The jitter a dense position takes from its writer.
    pub(crate) const fn seed(&self) -> u32 {
        match self.who {
            Who::Index(index) => index.wrapping_add(1),
            Who::Named(_) => 0,
        }
    }

    pub(crate) fn order(&self, other: &Self) -> Ordering {
        self.who
            .order(other.who)
            .then(self.minter.cmp(&other.minter))
    }

    /// The author with a name read as the index `names` gives its place: the index the fold
    /// gave each place of the call's table. A name past the table is refused.
    pub fn resolved(self, names: &[u32]) -> Result<Self, Error> {
        match self.who {
            Who::Index(_) => Ok(self),
            Who::Named(place) => {
                let index = usize::try_from(place)
                    .ok()
                    .and_then(|place| names.get(place))
                    .ok_or_else(|| unnamed(place))?;
                Ok(Self {
                    who: Who::Index(*index),
                    minter: self.minter,
                })
            }
        }
    }
}

/// One element of a key. Index 0 is an `Inc`, odd indices an `Off`, even ones a place: `At` a
/// position and its author, or `Escape`, the place under which a re-key keeps a key of the old
/// incarnation it replaced, sorting before every position.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum El {
    Inc(Inc),
    Off(i64),
    At(u32, Author),
    Escape(Inc),
}

impl El {
    /// A place as the position the allocation reads: an escape is -1, below every position.
    pub(crate) const fn position(&self) -> Option<i64> {
        match self {
            Self::At(position, _) => Some(*position as i64),
            Self::Escape(_) => Some(-1),
            Self::Inc(_) | Self::Off(_) => None,
        }
    }

    const fn kind(&self) -> u8 {
        match self {
            Self::Inc(_) => 0,
            Self::Off(_) => 1,
            Self::Escape(_) => 2,
            Self::At(..) => 3,
        }
    }

    /// Two elements at one index, the first excepted.
    pub(crate) fn order(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Off(a), Self::Off(b)) => a.cmp(b),
            (Self::Escape(a), Self::Escape(b)) | (Self::Inc(a), Self::Inc(b)) => a.cmp(b),
            (Self::At(a, x), Self::At(b, y)) => a.cmp(b).then_with(|| x.order(y)),
            _ => self.kind().cmp(&other.kind()),
        }
    }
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
            .or_else(|| self.off.filter(|_| index == self.run.len()).map(El::Off))
    }

    #[must_use]
    pub fn inc(&self) -> Option<Inc> {
        match self.run.first() {
            Some(El::Inc(inc)) => Some(*inc),
            _ => None,
        }
    }

    /// The two keys element by element past the first, a prefix before its extensions: their
    /// incarnations are equal, or the caller ranked them already.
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
        self.len().cmp(&other.len())
    }
}

/// The author of a run's last level: the writer whose run it is, none for a run of a re-key or an
/// escape.
#[must_use]
pub fn author(run: &[El]) -> Option<Author> {
    match run.last() {
        Some(El::At(_, author)) if run.len() >= 3 => Some(*author),
        _ => None,
    }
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
    if !run
        .iter()
        .any(|element| matches!(element, El::At(_, author) if matches!(author.who, Who::Named(_))))
    {
        return Ok(Run::clone(run));
    }
    run.iter()
        .map(|element| match element {
            El::At(position, author) => Ok(El::At(*position, author.resolved(names)?)),
            other => Ok(other.clone()),
        })
        .collect()
}

/// The places past the last one `run` names: what a call's table must hold to spell it.
#[must_use]
pub fn places(run: &[El]) -> u32 {
    run.iter()
        .filter_map(|element| match element {
            El::At(
                _,
                Author {
                    who: Who::Named(place),
                    ..
                },
            ) => Some(place.saturating_add(1)),
            _ => None,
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
