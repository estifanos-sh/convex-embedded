use std::cmp::Ordering;

use crate::cache::Cache;
use crate::frame::{Item, Source};
use crate::range::Ranges;
use crate::Error;

/// Sorted sources merged into one, the earliest source winning a key several hold, and a key
/// an earlier source's range deletes left out. The sources' heads sit in a binary heap, so each
/// entry costs a logarithm of the sources in comparisons, never a pass over them.
pub(crate) struct Merge<'a> {
    sources: Vec<Source<'a>>,
    /// Each source's next entry, once read: `None` before the first read and past the last.
    heads: Vec<Option<Item<'a>>>,
    /// The sources holding a head, ordered by it: the top is the next entry.
    heap: Vec<usize>,
    /// Whether every source's first head was read.
    started: bool,
    /// The source whose head was handed out last, read again only when the next entry is asked
    /// for, so a scan that stops reads nothing past its last entry.
    taken: Option<usize>,
    /// Each source's range deletions, which hide what later sources hold.
    shadows: Vec<&'a Ranges>,
    descending: bool,
    cache: &'a Cache,
}

impl<'a> Merge<'a> {
    pub(crate) fn new(
        sources: Vec<Source<'a>>,
        shadows: Vec<&'a Ranges>,
        descending: bool,
        cache: &'a Cache,
    ) -> Self {
        let count = sources.len();
        Self {
            sources,
            heads: (0..count).map(|_| None).collect(),
            heap: Vec::with_capacity(count),
            started: false,
            taken: None,
            shadows,
            descending,
            cache,
        }
    }

    /// Whether source `a`'s head comes before source `b`'s: the nearer key in the merge's
    /// direction, and for one key the earlier source.
    fn before(&self, a: usize, b: usize) -> bool {
        self.cache.compared();
        let key = |index: usize| self.heads[index].as_ref().map_or(&[][..], Item::key);
        match key(a).cmp(key(b)) {
            Ordering::Equal => a < b,
            Ordering::Less => !self.descending,
            Ordering::Greater => self.descending,
        }
    }

    /// Reads the next entry of source `index` and puts it in the heap when there is one.
    fn advance(&mut self, index: usize) -> Result<(), Error> {
        self.heads[index] = self.sources[index].next().transpose()?;
        if self.heads[index].is_some() {
            self.heap.push(index);
            self.up(self.heap.len() - 1);
        }
        Ok(())
    }

    fn up(&mut self, mut at: usize) {
        while at > 0 {
            let parent = (at - 1) / 2;
            if !self.before(self.heap[at], self.heap[parent]) {
                break;
            }
            self.heap.swap(at, parent);
            at = parent;
        }
    }

    fn down(&mut self, mut at: usize) {
        loop {
            let (left, right) = (2 * at + 1, 2 * at + 2);
            let mut first = at;
            if left < self.heap.len() && self.before(self.heap[left], self.heap[first]) {
                first = left;
            }
            if right < self.heap.len() && self.before(self.heap[right], self.heap[first]) {
                first = right;
            }
            if first == at {
                return;
            }
            self.heap.swap(at, first);
            at = first;
        }
    }

    /// Takes the top source out of the heap.
    fn pop(&mut self) -> Option<usize> {
        let top = *self.heap.first()?;
        let last = self.heap.pop()?;
        if !self.heap.is_empty() {
            self.heap[0] = last;
            self.down(0);
        }
        Some(top)
    }

    fn step(&mut self) -> Result<Option<Item<'a>>, Error> {
        if !self.started {
            self.started = true;
            for index in 0..self.sources.len() {
                self.advance(index)?;
            }
        }
        loop {
            if let Some(index) = self.taken.take() {
                self.advance(index)?;
            }
            let Some(winner) = self.pop() else {
                return Ok(None);
            };
            let Some(item) = self.heads[winner].take() else {
                return Ok(None);
            };
            self.taken = Some(winner);
            // Later sources holding the same key lose it: each reads on past it.
            while let Some(&next) = self.heap.first() {
                let same = self.heads[next]
                    .as_ref()
                    .is_some_and(|other| other.key() == item.key());
                if !same {
                    break;
                }
                self.cache.compared();
                self.pop();
                self.advance(next)?;
            }
            if !self.shadows[..winner]
                .iter()
                .any(|ranges| ranges.covers(item.key()))
            {
                return Ok(Some(item));
            }
        }
    }
}

impl<'a> Iterator for Merge<'a> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.step().transpose()
    }
}
