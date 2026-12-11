use std::cmp::Ordering;
use std::collections::BTreeSet;

use crate::Error;
use crate::frame::{Item, Source};
use crate::range::Shadow;
use crate::version::Buffers;

/// Sorted sources merged into one, the earliest source winning a key several hold, and a key
/// an earlier source's range deletes left out. The sources' heads sit in a binary heap, so each
/// entry costs a logarithm of the sources in comparisons, never a pass over them. Range
/// deletions are swept alongside: each source's next boundary waits in an ordered set and is
/// crossed once, so they cost a logarithm of the sources per boundary the walk passes, never a
/// probe of every earlier source per entry; a source a range hides is moved past it by its index
/// (`RocksDB`'s `table/merging_iterator.cc`, which seeks a child past a covering range tombstone).
/// docs/spec/storage/reads.md
#[derive(Clone, Copy)]
enum Heads {
    Unread,
    Read { taken: Option<usize> },
}

pub(crate) struct Merge<'a> {
    members: Vec<Member<'a>>,
    /// The sources holding a head, ordered by it: the top is the next entry.
    heap: Vec<usize>,
    heads: Heads,
    /// Each source's next range boundary in the walk's direction, past which whether its ranges
    /// hold the walk's key changes.
    edges: BTreeSet<(&'a [u8], usize)>,
    /// The sources whose ranges hold the walk's key.
    shaded: BTreeSet<usize>,
    /// Whether every source's ranges were placed at the walk's first key.
    swept: bool,
    descending: bool,
    /// Entries range deletions hid from the walk so far.
    hidden: u64,
}

/// One source of a merge: its entries, its range deletions, which hide what later sources hold,
/// and its head.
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

    /// Hands its source's buffers back to `spare`, once its head lets go of the one it holds.
    pub(crate) fn spare(self, spare: &mut Buffers) {
        let Self { source, head, .. } = self;
        drop(head);
        if let Source::Mem(copies) = source {
            copies.spare(spare);
        }
    }
}

impl<'a> Merge<'a> {
    /// The merge of `members`, its heap built in `heap`, which [`Self::heap`] hands back.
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

    /// Its members and its heap's buffer, for the next merge.
    pub(crate) fn into_parts(self) -> (Vec<Member<'a>>, Vec<usize>) {
        (self.members, self.heap)
    }

    /// Whether source `a`'s head comes before source `b`'s: the nearer key in the merge's
    /// direction, and for one key the earlier source.
    fn before(&self, a: usize, b: usize) -> bool {
        let key = |index: usize| self.members[index].head.key();
        match key(a).cmp(key(b)) {
            Ordering::Equal => a < b,
            Ordering::Less => !self.descending,
            Ordering::Greater => self.descending,
        }
    }

    /// Reads the next entry of source `index` and puts it in the heap when there is one.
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

    /// Places source `index`'s ranges at `key`: whether they hold it, and their next boundary.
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

    /// Whether a source before `winner` deletes `key`, each key asked for further in the walk's
    /// direction than the last.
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

    /// Moves source `winner` past the newest range hiding `key` from it, which holds every key between.
    fn skip(&mut self, key: &[u8], winner: usize) {
        let Some(&first) = self.shaded.first() else {
            return;
        };
        let ranges: &'a dyn Shadow = self.members[first].shadow;
        if let (true, Some(edge)) = ranges.edge(key, self.descending) {
            self.members[winner].source.seek(edge);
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
            // Later sources holding the same key lose it: each reads on past it.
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

impl<'a> Iterator for Merge<'a> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.step().transpose()
    }
}
