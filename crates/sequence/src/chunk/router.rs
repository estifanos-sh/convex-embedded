//! A container's router: its standing incarnations in key order, one entry a chunk. Keys carry
//! only their incarnation, and the router alone holds the order between incarnations
//! (k4fix.md, fix 4). A re-key seats the incarnations it made where the one it replaced stood, so
//! every version of a router is a subsequence of every later one's lineage in order.
//!
//! Entries are replaced in place and never removed, so the first entry stands for good: a view
//! that holds no keyed char mints there (wmint.md, rule 4; spikes-review F7).

use std::cmp::Ordering;

use rustc_hash::FxHashMap;
use value::{Reader, Refusal, Writer as Bytes};

use crate::error::Error;

use super::key::{Inc, Key};

/// One chunk as its router names it: its incarnation, the fold that last wrote it, and the chars
/// it holds, so a reader finds a position without reading chunks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
    pub inc: Inc,
    pub version: u32,
    pub chars: u32,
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

#[derive(Clone, Debug, Default)]
pub struct Router {
    entries: Vec<Entry>,
    ranks: FxHashMap<Inc, usize>,
}

impl Router {
    #[must_use]
    pub fn new(entries: Vec<Entry>) -> Self {
        let ranks = entries
            .iter()
            .enumerate()
            .map(|(rank, entry)| (entry.inc, rank))
            .collect();
        Self { entries, ranks }
    }

    #[must_use]
    pub fn entries(&self) -> &[Entry] {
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

    pub fn entry(&mut self, inc: Inc) -> Result<&mut Entry, Error> {
        let rank = self.rank(inc)?;
        self.entries.get_mut(rank).ok_or_else(|| unknown(inc))
    }

    /// The incarnations a re-key of `old` made, where `old` stood.
    pub fn seat(&mut self, old: Inc, made: &[Entry]) -> Result<(), Error> {
        let rank = self.rank(old)?;
        self.entries.splice(rank..=rank, made.iter().copied());
        self.ranks.remove(&old);
        for (index, entry) in self.entries.iter().enumerate().skip(rank) {
            self.ranks.insert(entry.inc, index);
        }
        Ok(())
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
