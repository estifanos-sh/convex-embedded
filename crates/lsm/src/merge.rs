use std::cmp::Ordering;
use std::collections::{BTreeSet, BinaryHeap};

use crate::Error;
use crate::frame::{Item, Source};
use crate::range::Shadow;
use crate::segment::Taken;
use crate::version::Buffers;

/// The pair as a walk meets it, given in ascending order.
pub(crate) fn walked<T>(descending: bool, (first, second): (T, T)) -> (T, T) {
    if descending {
        (second, first)
    } else {
        (first, second)
    }
}

/// docs/spec/storage/lsm.yaml, Merged
#[derive(Clone, Copy)]
enum Heads {
    Unread,
    Read { taken: Option<usize> },
}

pub(crate) struct Merge<'a> {
    members: Vec<Member<'a>>,
    /// docs/spec/storage/lsm.yaml, Merged
    heap: BinaryHeap<Headed<'a>>,
    heads: Heads,
    /// docs/spec/storage/lsm.yaml, Merged
    edges: BTreeSet<(&'a [u8], usize)>,
    /// docs/spec/storage/lsm.yaml, Merged
    shaded: BTreeSet<usize>,
    /// docs/spec/storage/lsm.yaml, Merged
    swept: bool,
    descending: bool,
    /// docs/spec/storage/lsm.yaml, Merged
    hidden: u64,
}

/// docs/spec/storage/lsm.yaml, Merged
pub(crate) struct Member<'a> {
    source: Source<'a>,
    shadow: &'a dyn Shadow,
}

/// docs/spec/storage/segments.md, Partitions
enum Head<'a> {
    Floor(&'a [u8]),
    Entry(Item<'a>),
}

/// The next head of the member at `index`, ordered so the heap's greatest is the walk's next.
///
/// docs/spec/storage/lsm.yaml, Merged
pub(crate) struct Headed<'a> {
    head: Head<'a>,
    index: usize,
    descending: bool,
}

impl Headed<'_> {
    fn key(&self) -> &[u8] {
        match &self.head {
            Head::Floor(key) => key,
            Head::Entry(item) => item.key(),
        }
    }
}

impl Ord for Headed<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        let (left, right) = walked(self.descending, (other, self));
        left.key()
            .cmp(right.key())
            .then_with(|| other.index.cmp(&self.index))
    }
}

impl PartialOrd for Headed<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Headed<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Headed<'_> {}

impl<'a> Member<'a> {
    pub(crate) const fn new(source: Source<'a>, shadow: &'a dyn Shadow) -> Self {
        Self { source, shadow }
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn spare(self, spare: &mut Buffers) {
        if let Source::Mem(copies) = self.source {
            copies.spare(spare);
        }
    }
}

impl<'a> Merge<'a> {
    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn new(members: Vec<Member<'a>>, heap: Vec<Headed<'a>>, descending: bool) -> Self {
        let mut heap = BinaryHeap::from(heap);
        heap.clear();
        heap.reserve(members.len());
        Self {
            members,
            heap,
            heads: Heads::Unread,
            edges: BTreeSet::new(),
            shaded: BTreeSet::new(),
            swept: false,
            descending,
            hidden: 0,
        }
    }

    pub(crate) const fn hidden(&self) -> u64 {
        self.hidden
    }

    /// The members and the heap's heads, to lend their allocations to the next walk.
    ///
    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn into_parts(self) -> (Vec<Member<'a>>, Vec<Headed<'a>>) {
        (self.members, self.heap.into_vec())
    }

    fn enter(&mut self, head: Head<'a>, index: usize) {
        self.heap.push(Headed {
            head,
            index,
            descending: self.descending,
        });
    }

    /// docs/spec/storage/lsm.yaml, Merged
    fn advance(&mut self, index: usize) -> Result<(), Error> {
        if let Some(item) = self.members[index].source.next().transpose()? {
            self.enter(Head::Entry(item), index);
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Merged
    fn shade(&mut self, index: usize, key: &[u8]) {
        let ranges: &'a dyn Shadow = self.members[index].shadow;
        let (inside, edge) = ranges.edge(key, self.descending);
        if inside {
            self.shaded.insert(index);
        } else {
            self.shaded.remove(&index);
        }
        if let Some(edge) = edge {
            self.edges.insert((edge, index));
        }
    }

    fn nearest(&self) -> Option<&(&'a [u8], usize)> {
        if self.descending {
            self.edges.last()
        } else {
            self.edges.first()
        }
    }

    /// The first member whose ranges hide `winner`'s entry at `key`.
    ///
    /// docs/spec/storage/lsm.yaml, Merged
    fn covering(&mut self, key: &[u8], winner: usize) -> Option<usize> {
        if !self.swept {
            self.swept = true;
            for index in 0..self.members.len() {
                self.shade(index, key);
            }
        }
        // Ascending, an edge at the key is crossed; descending, only one above it is.
        while let Some(&(edge, index)) = self.nearest()
            && (key < edge) == self.descending
        {
            self.edges.remove(&(edge, index));
            self.shade(index, key);
        }
        self.shaded.first().copied().filter(|&first| first < winner)
    }

    /// docs/spec/storage/lsm.yaml, Merged
    fn skip(&mut self, first: usize, key: &[u8], winner: usize) {
        let ranges: &'a dyn Shadow = self.members[first].shadow;
        if let (true, Some(edge)) = ranges.edge(key, self.descending) {
            self.members[winner].source.seek(edge);
        }
    }

    /// docs/spec/storage/lsm.yaml, Merged, Scanned
    pub(crate) fn walk(&mut self, stop: &mut Vec<u8>, take: &mut Taken<'_>) -> Result<bool, Error> {
        while let Some(item) = self.step()? {
            if take(item.key(), item.value()).is_break() || self.serve(stop, take)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Lets the segment whose entry was just taken hand over its next ones in place; true once
    /// `take` broke.
    ///
    /// docs/spec/storage/lsm.yaml, Scanned
    fn serve(&mut self, stop: &mut Vec<u8>, take: &mut Taken<'_>) -> Result<bool, Error> {
        let Heads::Read {
            taken: Some(winner),
        } = self.heads
        else {
            return Ok(false);
        };
        if self.descending || self.shaded.first().is_some_and(|&first| first < winner) {
            return Ok(false);
        }
        let Source::Segment(entries) = &mut self.members[winner].source else {
            return Ok(false);
        };
        let next = self.heap.peek().map(Headed::key);
        let edge = self.edges.first().map(|&(edge, _)| edge);
        let bound = [next, edge].into_iter().flatten().min().map(|key| {
            stop.clear();
            stop.extend_from_slice(key);
            stop.as_slice()
        });
        entries.serve(bound, take)
    }

    fn step(&mut self) -> Result<Option<Item<'a>>, Error> {
        if let Heads::Unread = self.heads {
            self.heads = Heads::Read { taken: None };
            for index in 0..self.members.len() {
                match self.members[index].source.floor() {
                    Some(floor) => self.enter(Head::Floor(floor), index),
                    None => self.advance(index)?,
                }
            }
        }
        loop {
            if let Heads::Read { taken: Some(index) } = self.heads {
                self.heads = Heads::Read { taken: None };
                self.advance(index)?;
            }
            let Some(Headed { head, index, .. }) = self.heap.pop() else {
                return Ok(None);
            };
            self.heads = Heads::Read { taken: Some(index) };
            let Head::Entry(item) = head else {
                continue;
            };
            // docs/spec/storage/lsm.yaml, Merged
            while self
                .heap
                .peek()
                .is_some_and(|next| next.key() == item.key())
                && let Some(next) = self.heap.pop().map(|next| next.index)
            {
                self.advance(next)?;
            }
            let Some(first) = self.covering(item.key(), index) else {
                return Ok(Some(item));
            };
            self.hidden += 1;
            self.skip(first, item.key(), index);
        }
    }
}
