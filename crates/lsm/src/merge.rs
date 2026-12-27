use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use crate::Error;
use crate::frame::{Item, Source};
use crate::range::Shadow;
use crate::segment::Taken;
use crate::version::Buffers;

pub(crate) fn walked<T>(descending: bool, (first, second): (T, T)) -> (T, T) {
    if descending {
        (second, first)
    } else {
        (first, second)
    }
}

pub(crate) struct Merge<'a> {
    members: Vec<Member<'a>>,
    /// docs/spec/storage/lsm.yaml, Merged
    heap: BinaryHeap<Headed<'a>>,
    taken: Option<usize>,
    shades: Shades<'a>,
    /// docs/spec/storage/lsm.yaml, Merged
    hidden: u64,
}

/// docs/spec/storage/lsm.yaml, Merged
pub(crate) struct Member<'a> {
    source: Source<'a>,
    shadow: &'a dyn Shadow,
}

/// docs/spec/storage/lsm.yaml, Merged
struct Shades<'a> {
    /// docs/spec/storage/lsm.yaml, Merged
    edges: BTreeSet<(&'a [u8], usize)>,
    /// docs/spec/storage/lsm.yaml, Merged
    over: BTreeMap<usize, &'a [u8]>,
    descending: bool,
}

/// docs/spec/storage/segments.md, Partitions
enum Head<'a> {
    Floor(&'a [u8]),
    Entry(Item<'a>),
}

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

impl<'a> Shades<'a> {
    /// docs/spec/storage/lsm.yaml, Merged
    fn cross(&mut self, members: &[Member<'a>], index: usize, key: &[u8]) {
        let (inside, edge) = members[index].shadow.edge(key, self.descending);
        match edge.filter(|_| inside) {
            Some(edge) => self.over.insert(index, edge),
            None => self.over.remove(&index),
        };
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

    /// docs/spec/storage/lsm.yaml, Merged
    fn covering(&mut self, members: &[Member<'a>], key: &[u8], winner: usize) -> Option<&'a [u8]> {
        while let Some(&(edge, index)) = self.nearest()
            && (key < edge) == self.descending
        {
            self.edges.remove(&(edge, index));
            self.cross(members, index, key);
        }
        let (&first, &edge) = self.over.first_key_value()?;
        (first < winner).then_some(edge)
    }
}

impl<'a> Merge<'a> {
    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn new(
        members: Vec<Member<'a>>,
        heap: Vec<Headed<'a>>,
        descending: bool,
    ) -> Result<Self, Error> {
        let mut heap = BinaryHeap::from(heap);
        heap.clear();
        heap.reserve(members.len());
        let mut merge = Self {
            members,
            heap,
            taken: None,
            shades: Shades {
                edges: BTreeSet::new(),
                over: BTreeMap::new(),
                descending,
            },
            hidden: 0,
        };
        for index in 0..merge.members.len() {
            match merge.members[index].source.floor() {
                Some(floor) => merge.enter(Head::Floor(floor), index),
                None => merge.advance(index)?,
            }
        }
        // docs/spec/storage/lsm.yaml, Merged
        if let Some(first) = merge.heap.peek() {
            for index in 0..merge.members.len() {
                merge.shades.cross(&merge.members, index, first.key());
            }
        }
        Ok(merge)
    }

    pub(crate) const fn hidden(&self) -> u64 {
        self.hidden
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn into_parts(self) -> (Vec<Member<'a>>, Vec<Headed<'a>>) {
        (self.members, self.heap.into_vec())
    }

    fn enter(&mut self, head: Head<'a>, index: usize) {
        self.heap.push(Headed {
            head,
            index,
            descending: self.shades.descending,
        });
    }

    /// docs/spec/storage/lsm.yaml, Merged
    fn advance(&mut self, index: usize) -> Result<(), Error> {
        if let Some(item) = self.members[index].source.next().transpose()? {
            self.enter(Head::Entry(item), index);
        }
        Ok(())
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

    /// docs/spec/storage/lsm.yaml, Scanned
    fn serve(&mut self, stop: &mut Vec<u8>, take: &mut Taken<'_>) -> Result<bool, Error> {
        let Some(winner) = self.taken else {
            return Ok(false);
        };
        let over = self.shades.over.first_key_value();
        if self.shades.descending || over.is_some_and(|(&first, _)| first < winner) {
            return Ok(false);
        }
        let Source::Segment(entries) = &mut self.members[winner].source else {
            return Ok(false);
        };
        let next = self.heap.peek().map(Headed::key);
        let edge = self.shades.edges.first().map(|&(edge, _)| edge);
        let bound = [next, edge].into_iter().flatten().min().map(|key| {
            stop.clear();
            stop.extend_from_slice(key);
            stop.as_slice()
        });
        entries.serve(bound, take)
    }

    fn step(&mut self) -> Result<Option<Item<'a>>, Error> {
        loop {
            if let Some(index) = self.taken.take() {
                self.advance(index)?;
            }
            let Some(Headed { head, index, .. }) = self.heap.pop() else {
                return Ok(None);
            };
            self.taken = Some(index);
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
            let Some(edge) = self.shades.covering(&self.members, item.key(), index) else {
                return Ok(Some(item));
            };
            self.hidden += 1;
            self.members[index].source.seek(edge)?;
        }
    }
}
