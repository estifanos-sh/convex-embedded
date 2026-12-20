use std::cmp::Ordering;
use std::collections::BTreeSet;

use crate::Error;
use crate::frame::{Item, Source};
use crate::range::Shadow;
use crate::segment::{Entries, Taken};
use crate::version::Buffers;

/// docs/spec/storage/lsm.yaml, Merged
#[derive(Clone, Copy)]
enum Heads {
    Unread,
    Read { taken: Option<usize> },
}

pub(crate) struct Merge<'a> {
    members: Vec<Member<'a>>,
    /// docs/spec/storage/lsm.yaml, Merged
    heap: Vec<usize>,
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
    head: Head<'a>,
}

/// docs/spec/storage/segments.md, Partitions
enum Head<'a> {
    Out,
    Floor(&'a [u8]),
    Entry(Item<'a>),
}

impl Head<'_> {
    fn key(&self) -> &[u8] {
        match self {
            Self::Out => &[],
            Self::Floor(key) => key,
            Self::Entry(item) => item.key(),
        }
    }
}

impl<'a> Member<'a> {
    pub(crate) const fn new(source: Source<'a>, shadow: &'a dyn Shadow) -> Self {
        Self {
            source,
            shadow,
            head: Head::Out,
        }
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn spare(self, spare: &mut Buffers) {
        let Self { source, head, .. } = self;
        drop(head);
        if let Source::Mem(copies) = source {
            copies.spare(spare);
        }
    }
}

impl<'a> Merge<'a> {
    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn new(members: Vec<Member<'a>>, mut heap: Vec<usize>, descending: bool) -> Self {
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

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn into_parts(self) -> (Vec<Member<'a>>, Vec<usize>) {
        (self.members, self.heap)
    }

    /// docs/spec/storage/lsm.yaml, Merged
    fn before(&self, a: usize, b: usize) -> bool {
        let key = |index: usize| self.members[index].head.key();
        match key(a).cmp(key(b)) {
            Ordering::Equal => a < b,
            Ordering::Less => !self.descending,
            Ordering::Greater => self.descending,
        }
    }

    /// docs/spec/storage/lsm.yaml, Merged
    fn advance(&mut self, index: usize) -> Result<(), Error> {
        let member = &mut self.members[index];
        member.head = match member.source.next().transpose()? {
            Some(item) => Head::Entry(item),
            None => Head::Out,
        };
        if let Head::Entry(_) = member.head {
            self.enter(index);
        }
        Ok(())
    }

    fn enter(&mut self, index: usize) {
        self.heap.push(index);
        self.up(self.heap.len() - 1);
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

    /// docs/spec/storage/lsm.yaml, Merged
    fn pop(&mut self) -> Option<usize> {
        let top = *self.heap.first()?;
        let last = self.heap.pop()?;
        if !self.heap.is_empty() {
            self.heap[0] = last;
            self.down(0);
        }
        Some(top)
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

    /// docs/spec/storage/lsm.yaml, Merged
    fn covered(&mut self, key: &[u8], winner: usize) -> bool {
        if !self.swept {
            self.swept = true;
            for index in 0..self.members.len() {
                self.shade(index, key);
            }
        }
        loop {
            let next = if self.descending {
                self.edges.last()
            } else {
                self.edges.first()
            };
            let Some(&(edge, index)) = next else {
                break;
            };
            let crossed = if self.descending {
                key < edge
            } else {
                key >= edge
            };
            if !crossed {
                break;
            }
            self.edges.remove(&(edge, index));
            self.shade(index, key);
        }
        self.shaded.first().is_some_and(|&first| first < winner)
    }

    /// docs/spec/storage/lsm.yaml, Merged
    fn skip(&mut self, key: &[u8], winner: usize) {
        let Some(&first) = self.shaded.first() else {
            return;
        };
        let ranges: &'a dyn Shadow = self.members[first].shadow;
        if let (true, Some(edge)) = ranges.edge(key, self.descending) {
            self.members[winner].source.seek(edge);
        }
    }

    /// docs/spec/storage/lsm.yaml, Merged, Scanned
    pub(crate) fn walk(&mut self, stop: &mut Vec<u8>, take: &mut Taken<'_>) -> Result<bool, Error> {
        while let Some(item) = self.step()? {
            if take(item.key(), item.value()).is_break() {
                return Ok(false);
            }
            if let Some((entries, bounded)) = self.serving(stop)
                && entries.serve(bounded.then_some(stop.as_slice()), take)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn serving(&mut self, stop: &mut Vec<u8>) -> Option<(&mut Entries<'a>, bool)> {
        let Heads::Read {
            taken: Some(winner),
        } = self.heads
        else {
            return None;
        };
        if self.descending || self.shaded.first().is_some_and(|&first| first < winner) {
            return None;
        }
        stop.clear();
        let next = self.heap.first().map(|&at| self.members[at].head.key());
        let edge = self.edges.first().map(|&(edge, _)| edge);
        let bounded = match (next, edge) {
            (Some(a), Some(b)) => {
                stop.extend_from_slice(a.min(b));
                true
            }
            (Some(a), None) | (None, Some(a)) => {
                stop.extend_from_slice(a);
                true
            }
            (None, None) => false,
        };
        match &mut self.members[winner].source {
            Source::Segment(entries) => Some((entries, bounded)),
            _ => None,
        }
    }

    fn step(&mut self) -> Result<Option<Item<'a>>, Error> {
        if let Heads::Unread = self.heads {
            self.heads = Heads::Read { taken: None };
            for index in 0..self.members.len() {
                let member = &mut self.members[index];
                match member.source.floor() {
                    Some(floor) => {
                        member.head = Head::Floor(floor);
                        self.enter(index);
                    }
                    None => self.advance(index)?,
                }
            }
        }
        loop {
            if let Heads::Read { taken: Some(index) } = self.heads {
                self.heads = Heads::Read { taken: None };
                self.advance(index)?;
            }
            let Some(winner) = self.pop() else {
                return Ok(None);
            };
            let item = match std::mem::replace(&mut self.members[winner].head, Head::Out) {
                Head::Entry(item) => item,
                Head::Floor(_) => {
                    self.advance(winner)?;
                    continue;
                }
                Head::Out => return Ok(None),
            };
            self.heads = Heads::Read {
                taken: Some(winner),
            };
            // docs/spec/storage/lsm.yaml, Merged
            while let Some(&next) = self.heap.first() {
                let same = self.members[next].head.key() == item.key();
                if !same {
                    break;
                }
                self.pop();
                self.advance(next)?;
            }
            if !self.covered(item.key(), winner) {
                return Ok(Some(item));
            }
            self.hidden += 1;
            self.skip(item.key(), winner);
        }
    }
}
