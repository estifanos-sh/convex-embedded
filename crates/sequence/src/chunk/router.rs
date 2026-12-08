//! A container's router: its standing incarnations in key order, one entry a chunk. Keys carry
//! only their incarnation, and the router alone holds the order between incarnations
//! (k4fix.md, fix 4). A re-key seats the incarnations it made where the one it replaced stood, so
//! every version of a router is a subsequence of every later one's lineage in order.
//!
//! Entries are replaced in place and never removed, so the first entry stands for good: a view
//! that holds no keyed char mints there (wmint.md, rule 4; spikes-review F7).

use std::cmp::Ordering;
use std::rc::Rc;

use super::Chosen;
use value::{Reader, Refusal, Writer as Bytes};

use crate::error::Error;

use super::key::{Inc, Key};
use super::pages::{Pages, Weighed};

/// One chunk as its router names it: its incarnation, the fold that last wrote it, and the chars
/// it holds, so a reader finds a position without reading chunks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
    pub inc: Inc,
    pub version: u32,
    pub chars: u32,
}

impl Weighed for Entry {
    const CHAINED: bool = false;

    fn bytes(&self, _: Option<&Self>) -> usize {
        let mut out = Bytes::measure();
        self.write(&mut out);
        out.size()
    }
}

impl Entry {
    pub fn write(&self, out: &mut Bytes) {
        out.u32(self.inc);
        out.u32(self.version);
        out.u32(self.chars);
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            inc: reader.u32()?,
            version: reader.u32()?,
            chars: reader.u32()?,
        })
    }
}

/// Each incarnation's place in an order, one map shared between copies until a seat moves them.
/// An empty one holds no map, so a router or directory taken or made empty allocates nothing.
#[derive(Clone, Debug, Default)]
pub struct Ranks {
    map: Option<Rc<Chosen<Inc, usize>>>,
}

impl PartialEq for Ranks {
    fn eq(&self, other: &Self) -> bool {
        match (&self.map, &other.map) {
            (Some(a), Some(b)) => a == b,
            (Some(held), None) | (None, Some(held)) => held.is_empty(),
            (None, None) => true,
        }
    }
}

impl Eq for Ranks {}

impl FromIterator<(Inc, usize)> for Ranks {
    fn from_iter<I: IntoIterator<Item = (Inc, usize)>>(iter: I) -> Self {
        let map: Chosen<Inc, usize> = iter.into_iter().collect();
        Self {
            map: (!map.is_empty()).then(|| Rc::new(map)),
        }
    }
}

impl Ranks {
    #[must_use]
    pub fn get(&self, inc: &Inc) -> Option<&usize> {
        self.map.as_ref()?.get(inc)
    }

    #[must_use]
    pub fn contains_key(&self, inc: &Inc) -> bool {
        self.get(inc).is_some()
    }

    /// The map to change, copied first when another copy shares it.
    pub fn changed(&mut self) -> &mut Chosen<Inc, usize> {
        Rc::make_mut(self.map.get_or_insert_default())
    }
}

/// Its entries are pages shared between copies until one writes them, and its ranks one map
/// shared until a seat moves them, so a view's copy of the head's costs no entry, and a fold's
/// count on one chunk copies one page.
#[derive(Clone, Debug, Default)]
pub struct Router {
    entries: Pages<Entry>,
    ranks: Ranks,
}

impl Router {
    #[must_use]
    pub fn new(entries: Vec<Entry>) -> Self {
        let ranks = entries
            .iter()
            .enumerate()
            .map(|(rank, entry)| (entry.inc, rank))
            .collect();
        Self {
            entries: Pages::from(entries),
            ranks,
        }
    }

    #[must_use]
    pub const fn entries(&self) -> &Pages<Entry> {
        &self.entries
    }

    /// The incarnation a view holding no keyed char mints in.
    #[must_use]
    pub fn first(&self) -> Option<Inc> {
        self.entries.first().map(|entry| entry.inc)
    }

    #[must_use]
    pub fn holds(&self, inc: Inc) -> bool {
        self.ranks.contains_key(&inc)
    }

    pub fn rank(&self, inc: Inc) -> Result<usize, Error> {
        self.ranks.get(&inc).copied().ok_or_else(|| unknown(inc))
    }

    /// The entry of `inc` changed by `change`.
    pub fn entry(&mut self, inc: Inc, change: impl FnOnce(&mut Entry)) -> Result<(), Error> {
        let rank = self.rank(inc)?;
        self.entries
            .update(rank, change)
            .ok_or_else(|| unknown(inc))
    }

    /// Every re-key a fold's finish made, in one pass: each incarnation `made` names replaced
    /// where it stood by the ones made from it, a made one replaced again in turn. Seating once a
    /// finish costs the entries from the first it replaced once, however many chunks it cut.
    /// Answers the ranks it wrote.
    pub fn seat(&mut self, made: &Chosen<Inc, Vec<Entry>>) -> Result<usize, Error> {
        let mut first = usize::MAX;
        for inc in made.keys() {
            if let Some(rank) = self.ranks.get(inc) {
                first = first.min(*rank);
            }
        }
        if first == usize::MAX {
            return match made.keys().next() {
                Some(inc) => Err(unknown(*inc)),
                None => Ok(0),
            };
        }
        let rest = self.entries.split_off(first);
        let ranks = self.ranks.changed();
        let mut replaced = 0;
        let mut stack = Vec::new();
        for entry in &rest {
            stack.push(*entry);
            while let Some(entry) = stack.pop() {
                if let Some(parts) = made.get(&entry.inc) {
                    replaced += 1;
                    ranks.remove(&entry.inc);
                    stack.extend(parts.iter().rev().copied());
                } else {
                    self.entries.push(entry);
                }
            }
        }
        if replaced != made.len() {
            return Err(Error::mismatch(
                "a re-key of an incarnation the router never held",
            ));
        }
        for (rank, entry) in self.entries.range(first..self.entries.len()).enumerate() {
            ranks.insert(entry.inc, first + rank);
        }
        Ok(self.entries.len() - first)
    }

    /// Two whole keys: by their incarnations' places here, then element by element.
    pub fn cmp(&self, a: &Key<'_>, b: &Key<'_>) -> Result<Ordering, Error> {
        match (a.inc(), b.inc()) {
            (Some(x), Some(y)) if x != y => Ok(self.rank(x)?.cmp(&self.rank(y)?)),
            _ => Ok(a.raw(b)),
        }
    }

    pub fn write(&self, out: &mut Bytes) {
        out.count(self.entries.len());
        for entry in &self.entries {
            entry.write(out);
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let count = reader.count()?;
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            entries.push(Entry::read(reader)?);
        }
        Ok(Self::new(entries))
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unknown(inc: Inc) -> Error {
    Error::mismatch(format!("the router holds no incarnation {inc}"))
}
