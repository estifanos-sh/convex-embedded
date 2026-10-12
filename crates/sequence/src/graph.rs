//! The causal graph held in memory: every event's parents, stored as runs of events each standing
//! on the one before it. `History` walks it, or any other `Entries`, such as a store's.

use std::borrow::Cow;

use crate::history::Entries;

/// A local version: an event's index in the log, which is also its sequence.
pub type Lv = u32;

/// Events `start..end`, each standing on the one before it; the first on `parents`.
#[derive(Clone, Debug)]
pub struct Entry {
    pub start: Lv,
    pub end: Lv,
    pub parents: Vec<Lv>,
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    entries: Vec<Entry>,
    heads: Vec<Lv>,
}

impl Graph {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The next event's version.
    #[must_use]
    pub fn next(&self) -> Lv {
        self.entries.last().map_or(0, |entry| entry.end)
    }

    /// The frontier of every event.
    #[must_use]
    pub fn heads(&self) -> &[Lv] {
        &self.heads
    }

    /// Add `len` events, the first standing on `parents`; answers the first's version.
    pub fn add(&mut self, len: Lv, parents: &[Lv]) -> Lv {
        let start = self.next();
        let end = start + len;
        match self.entries.last_mut() {
            Some(last) if parents.len() == 1 && parents[0] + 1 == start && last.end == start => {
                last.end = end;
            }
            _ => self.entries.push(Entry {
                start,
                end,
                parents: parents.to_vec(),
            }),
        }
        self.heads.retain(|head| !parents.contains(head));
        self.heads.push(end - 1);
        self.heads.sort_unstable();
        self.debug_parents(parents, start);
        start
    }

    fn debug_parents(&self, parents: &[Lv], start: Lv) {
        debug_assert!(parents.iter().all(|parent| *parent < start));
        let _ = self;
    }
}

impl Entries for Graph {
    fn entry(&self, version: Lv) -> Cow<'_, Entry> {
        let at = self
            .entries
            .partition_point(|entry| entry.end <= version)
            .min(self.entries.len() - 1);
        Cow::Borrowed(&self.entries[at])
    }

    fn next(&self) -> Lv {
        Self::next(self)
    }
}
