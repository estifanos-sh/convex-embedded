//! docs/spec/storage/segments.md, Staged

use std::cmp::Ordering;
use std::num::NonZeroU32;
use std::ops::Bound;

use crate::frame::{Item, Op, length};
use crate::range::{Bounds, Ranges};
use crate::segment::{past, short};
use crate::treap::drawn;

/// docs/spec/storage/segments.md, Staged
pub fn keep<T>(buffer: &mut Vec<T>) {
    buffer.clear();
    buffer.shrink_to(value::region::LARGEST / size_of::<T>().max(1));
}

/// A node's place in its arena, from one.
pub(crate) type Id = NonZeroU32;

pub(crate) const fn slot(id: Id) -> usize {
    id.get() as usize - 1
}

pub(crate) fn id(slot: usize) -> Id {
    Id::MIN.saturating_add(length(slot))
}

/// docs/spec/storage/segments.md, Staged
#[derive(Clone, Copy, Default)]
pub(crate) struct Links {
    /// The lower and the higher child.
    child: [Option<Id>; 2],
    parent: Option<Id>,
    /// The key before and the key after.
    near: [Option<Id>; 2],
}

/// The nodes a [`Tree`] orders: each owner's records, and where their keys lie.
pub(crate) trait Arena {
    fn key(&self, id: Id) -> &[u8];
    fn links(&self, id: Id) -> &Links;
    fn links_mut(&mut self, id: Id) -> &mut Links;
}

/// Where a key a [`Tree`] lacks hangs: below a node, on a side of it, or `None` at the root.
pub(crate) type Place = Option<(Id, usize)>;

/// A treap over an arena (Seidel and Aragon, 1996), its nodes linked to their neighbours in key
/// order.
#[derive(Default)]
pub(crate) struct Tree<A> {
    pub(crate) arena: A,
    root: Option<Id>,
    /// The first and the last key's node.
    ends: [Option<Id>; 2],
}

/// docs/spec/storage/segments.md, Staged
fn priority(id: Id) -> u64 {
    drawn(&mut u64::from(id.get()))
}

impl<A: Arena> Tree<A> {
    /// The node holding `key`, or else where it would hang.
    pub(crate) fn find(&self, key: &[u8]) -> Result<Id, Place> {
        let (mut at, mut place) = (self.root, None);
        while let Some(id) = at {
            let side = match self.arena.key(id).cmp(key) {
                Ordering::Equal => return Ok(id),
                Ordering::Greater => 0,
                Ordering::Less => 1,
            };
            (at, place) = (self.arena.links(id).child[side], Some((id, side)));
        }
        Err(place)
    }

    /// [`find`](Self::find), answered without a search where `key` follows `last` or is the key
    /// after it, as a sorted commit's next key does.
    ///
    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn find_from(&self, last: Option<Id>, key: &[u8]) -> Result<Id, Place> {
        if let Some(last) = last
            && self.arena.key(last) < key
        {
            let next = self.arena.links(last).near[1];
            match next.map(|next| (next, self.arena.key(next).cmp(key))) {
                Some((next, Ordering::Equal)) => return Ok(next),
                Some((_, Ordering::Less)) => {}
                // Of two neighbours, the lower has no higher child or the higher no lower one.
                after => {
                    return Err(match (self.arena.links(last).child[1], after) {
                        (Some(_), Some((next, _))) => Some((next, 0)),
                        _ => Some((last, 1)),
                    });
                }
            }
        }
        self.find(key)
    }

    /// Links the arena's node `id` where [`find`](Self::find) placed its key.
    pub(crate) fn link(&mut self, id: Id, place: Place) {
        *self.arena.links_mut(id) = Links {
            parent: place.map(|(parent, _)| parent),
            ..Links::default()
        };
        // A new leaf's neighbours are its parent and the parent's neighbour on its side.
        let [before, after] = place.map_or([None; 2], |(parent, side)| {
            let mut near = [Some(parent); 2];
            near[side] = self.arena.links(parent).near[side];
            near
        });
        *match place {
            Some((parent, side)) => &mut self.arena.links_mut(parent).child[side],
            None => &mut self.root,
        } = Some(id);
        self.tie(before, Some(id));
        self.tie(Some(id), after);
        let rank = priority(id);
        while let Some(parent) = self.arena.links(id).parent
            && priority(parent) < rank
        {
            self.rotate(id, parent);
        }
    }

    pub(crate) fn unlink(&mut self, id: Id) {
        while let [Some(low), Some(high)] = self.arena.links(id).child {
            let top = [high, low][usize::from(priority(low) > priority(high))];
            self.rotate(top, id);
        }
        let Links {
            child,
            parent,
            near: [before, after],
        } = *self.arena.links(id);
        self.hang(parent, id, child[0].or(child[1]));
        self.tie(before, after);
    }

    /// Makes `before` and `after` neighbours, `None` an end of the order.
    fn tie(&mut self, before: Option<Id>, after: Option<Id>) {
        *match before {
            Some(before) => &mut self.arena.links_mut(before).near[1],
            None => &mut self.ends[0],
        } = after;
        *match after {
            Some(after) => &mut self.arena.links_mut(after).near[0],
            None => &mut self.ends[1],
        } = before;
    }

    /// Lifts `id` over its parent.
    fn rotate(&mut self, id: Id, parent: Id) {
        let side = usize::from(self.arena.links(parent).child[1] == Some(id));
        let inner = self.arena.links(id).child[1 - side];
        let above = self.arena.links(parent).parent;
        self.arena.links_mut(parent).child[side] = inner;
        self.adopt(inner, Some(parent));
        self.arena.links_mut(id).child[1 - side] = Some(parent);
        self.hang(above, parent, Some(id));
        self.adopt(Some(parent), Some(id));
    }

    /// Puts `now` in `was`'s place below `above`.
    fn hang(&mut self, above: Option<Id>, was: Id, now: Option<Id>) {
        match above {
            Some(above) => {
                let child = &mut self.arena.links_mut(above).child;
                child[usize::from(child[1] == Some(was))] = now;
            }
            None => self.root = now,
        }
        self.adopt(now, above);
    }

    fn adopt(&mut self, id: Option<Id>, parent: Option<Id>) {
        if let Some(id) = id {
            self.arena.links_mut(id).parent = parent;
        }
    }

    /// Where a walk from `bound` starts: its first node, or its last when `descending`.
    fn edge(&self, bound: Bound<&[u8]>, descending: bool) -> Option<Id> {
        let (key, held) = match bound {
            Bound::Included(key) => (key, true),
            Bound::Excluded(key) => (key, false),
            Bound::Unbounded => return self.ends[usize::from(descending)],
        };
        let ahead = usize::from(!descending);
        match self.find(key) {
            Ok(id) if held => Some(id),
            Ok(id) => self.arena.links(id).near[ahead],
            Err(Some((at, side))) if side == ahead => self.arena.links(at).near[ahead],
            Err(place) => place.map(|(at, _)| at),
        }
    }

    /// The nodes within the bounds, in key order or its reverse.
    pub(crate) fn steps<'a>(
        &self,
        (lower, upper): (Bound<&'a [u8]>, Bound<&'a [u8]>),
        descending: bool,
    ) -> Steps<'a> {
        let (start, end) = if descending {
            (upper, lower)
        } else {
            (lower, upper)
        };
        Steps {
            at: self.edge(start, descending),
            end,
            descending,
        }
    }

    /// Moves a walk to start at `bound`, its end kept.
    pub(crate) fn seek(&self, steps: &mut Steps<'_>, bound: Bound<&[u8]>) {
        steps.at = self.edge(bound, steps.descending);
    }

    pub(crate) fn clear(&mut self) {
        self.root = None;
        self.ends = [None, None];
    }

    pub(crate) const fn first(&self) -> Option<Id> {
        self.ends[0]
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.root.is_none()
    }
}

/// A walk along a [`Tree`]'s neighbour links.
#[derive(Clone, Copy)]
pub(crate) struct Steps<'a> {
    at: Option<Id>,
    /// docs/spec/storage/segments.md, Staged
    end: Bound<&'a [u8]>,
    descending: bool,
}

impl Steps<'_> {
    /// Ascending from `at` to the last node.
    pub(crate) const fn from(at: Option<Id>) -> Self {
        Self {
            at,
            end: Bound::Unbounded,
            descending: false,
        }
    }

    pub(crate) fn next<'k, A: Arena>(&mut self, arena: &'k A) -> Option<(Id, &'k [u8])> {
        let id = self.at?;
        let key = arena.key(id);
        let beyond = if self.descending {
            short(key, self.end)
        } else {
            past(key, self.end)
        };
        if beyond {
            return None;
        }
        self.at = arena.links(id).near[usize::from(!self.descending)];
        Some((id, key))
    }
}

/// docs/spec/storage/segments.md, Staged
type Span = (usize, usize);

/// What a write stages.
enum Write<'a> {
    Value(&'a [u8]),
    /// A value its writer appended, from here to the buffer's end.
    Appended(usize),
    Deleted,
}

struct Node {
    key: Span,
    /// `None` is a deletion.
    value: Option<Span>,
    links: Links,
}

#[derive(Default)]
struct Points {
    /// docs/spec/storage/segments.md, Staged
    bytes: Vec<u8>,
    nodes: Vec<Node>,
}

impl Points {
    fn span(&self, (start, end): Span) -> &[u8] {
        &self.bytes[start..end]
    }

    fn value(&self, id: Id) -> Option<&[u8]> {
        self.nodes[slot(id)].value.map(|value| self.span(value))
    }

    /// docs/spec/storage/segments.md, Staged
    fn append(&mut self, bytes: &[u8]) -> Span {
        if bytes.is_empty() {
            return (0, 0);
        }
        let start = self.bytes.len();
        self.bytes.extend_from_slice(bytes);
        (start, self.bytes.len())
    }

    /// docs/spec/storage/segments.md, Staged
    fn overwrite(&mut self, held: Option<Span>, value: &[u8]) -> Span {
        match held {
            Some((start, end)) if end == self.bytes.len() => {
                self.bytes.truncate(start);
                self.append(value)
            }
            Some((start, end)) if value.len() <= end - start => {
                self.bytes[start..start + value.len()].copy_from_slice(value);
                (start, start + value.len())
            }
            _ => self.append(value),
        }
    }

    /// Settles the value appended at `start` into `held`'s room, where it ends the buffer or fits.
    ///
    /// docs/spec/storage/segments.md, Staged
    fn settle(&mut self, held: Option<Span>, start: usize) -> Span {
        let end = self.bytes.len();
        let length = end - start;
        if length == 0 {
            return (0, 0);
        }
        match held {
            Some((from, to)) if to == start || length <= to - from => {
                self.bytes.copy_within(start..end, from);
                self.bytes
                    .truncate(if to == start { from + length } else { start });
                (from, from + length)
            }
            _ => (start, end),
        }
    }
}

impl Arena for Points {
    fn key(&self, id: Id) -> &[u8] {
        let (start, end) = self.nodes[slot(id)].key;
        &self.bytes[start..end]
    }

    fn links(&self, id: Id) -> &Links {
        &self.nodes[slot(id)].links
    }

    fn links_mut(&mut self, id: Id) -> &mut Links {
        &mut self.nodes[slot(id)].links
    }
}

/// docs/spec/storage/segments.md, Staged
#[derive(Default)]
pub(crate) struct Layer {
    tree: Tree<Points>,
    pub(crate) ranges: Ranges,
    /// docs/spec/storage/durability.md, Savepoint
    undo: Vec<Undo>,
    /// docs/spec/storage/durability.md, Savepoint
    noting: bool,
}

/// docs/spec/storage/durability.md, Savepoint
#[derive(Debug, Clone, Copy)]
pub struct Savepoint(Opened);

#[derive(Debug, Clone, Copy)]
enum Opened {
    Bare,
    Noted { at: usize, outer: bool },
}

/// docs/spec/storage/durability.md, Savepoint
pub enum Staged<'a> {
    Value(&'a [u8]),
    Deleted,
}

/// docs/spec/storage/durability.md, Savepoint
enum Undo {
    /// docs/spec/storage/durability.md, Savepoint
    Absent(Id),
    /// docs/spec/storage/durability.md, Savepoint
    Point(Id, Option<Span>),
    /// A node a range deletion took out of the tree, its value kept.
    ///
    /// docs/spec/storage/durability.md, Savepoint
    Unlinked(Id),
    /// docs/spec/storage/durability.md, Savepoint
    Range(Span, Vec<Bounds>),
}

impl Layer {
    pub(crate) fn write(&mut self, key: &[u8], value: &[u8]) {
        // docs/spec/storage/segments.md, Staged
        self.tree.arena.bytes.reserve(value.len() + key.len());
        self.stage(key, &Write::Value(value));
    }

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn write_with(&mut self, key: &[u8], encode: &mut dyn FnMut(&mut Vec<u8>)) -> &[u8] {
        let start = self.tree.arena.bytes.len();
        encode(&mut self.tree.arena.bytes);
        let value = self.stage(key, &Write::Appended(start));
        value.map_or_default(|value| self.tree.arena.span(value))
    }

    pub(crate) fn delete(&mut self, key: &[u8]) {
        self.stage(key, &Write::Deleted);
    }

    /// Stages `write` at `key`, answering where its value lies.
    fn stage(&mut self, key: &[u8], write: &Write<'_>) -> Option<Span> {
        let found = self.tree.find(key);
        let held = match found {
            Ok(id) if !self.noting => self.tree.arena.nodes[slot(id)].value,
            _ => None,
        };
        let value = match *write {
            Write::Value(value) => Some(self.tree.arena.overwrite(held, value)),
            Write::Appended(start) => Some(self.tree.arena.settle(held, start)),
            Write::Deleted => None,
        };
        match found {
            Ok(id) => self.put(id, value),
            Err(place) => self.link(key, value, place),
        }
        value
    }

    /// docs/spec/storage/durability.md, Savepoint
    fn put(&mut self, id: Id, value: Option<Span>) {
        let held = std::mem::replace(&mut self.tree.arena.nodes[slot(id)].value, value);
        self.note(Undo::Point(id, held));
    }

    /// docs/spec/storage/durability.md, Savepoint
    fn note(&mut self, undo: Undo) {
        if self.noting {
            self.undo.push(undo);
        }
    }

    /// docs/spec/storage/segments.md, Staged
    fn link(&mut self, key: &[u8], value: Option<Span>, place: Place) {
        let key = self.tree.arena.append(key);
        let id = id(self.tree.arena.nodes.len());
        self.tree.arena.nodes.push(Node {
            key,
            value,
            links: Links::default(),
        });
        self.tree.link(id, place);
        self.note(Undo::Absent(id));
    }

    pub(crate) fn delete_range(&mut self, lower: &[u8], upper: &[u8]) {
        if lower >= upper {
            return;
        }
        let mut covered = self
            .tree
            .steps((Bound::Included(lower), Bound::Excluded(upper)), false);
        while let Some((id, _)) = covered.next(&self.tree.arena) {
            self.tree.unlink(id);
            self.note(Undo::Unlinked(id));
        }
        if !self.noting {
            self.ranges.insert(lower.into(), upper.into());
            return;
        }
        let mut joined = Vec::new();
        let span = self.tree.arena.append(lower);
        self.ranges
            .join(lower.into(), upper.into(), Some(&mut joined));
        self.undo.push(Undo::Range(span, joined));
    }

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn get(&self, key: &[u8]) -> Option<Staged<'_>> {
        let id = self.tree.find(key).ok()?;
        Some(
            self.tree
                .arena
                .value(id)
                .map_or(Staged::Deleted, Staged::Value),
        )
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub(crate) fn savepoint(&mut self) -> Savepoint {
        // docs/spec/storage/durability.md, Savepoint
        if !self.noting && self.is_empty() {
            return Savepoint(Opened::Bare);
        }
        let savepoint = Savepoint(Opened::Noted {
            at: self.undo.len(),
            outer: self.noting,
        });
        self.noting = true;
        savepoint
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub(crate) fn rollback_to(&mut self, savepoint: Savepoint) {
        let Savepoint(Opened::Noted { at: mark, .. }) = savepoint else {
            self.tree.arena.bytes.clear();
            self.tree.arena.nodes.clear();
            self.tree.clear();
            self.ranges.clear();
            return self.close(savepoint);
        };
        while self.undo.len() > mark
            && let Some(undo) = self.undo.pop()
        {
            // Undone newest first, a node noted `Absent` is linked again by the time it is met.
            match undo {
                Undo::Point(id, value) => self.tree.arena.nodes[slot(id)].value = value,
                Undo::Unlinked(id) => {
                    if let Err(place) = self.tree.find(self.tree.arena.key(id)) {
                        self.tree.link(id, place);
                    }
                }
                Undo::Absent(id) => self.tree.unlink(id),
                Undo::Range((start, end), joined) => {
                    self.ranges
                        .unjoin(&self.tree.arena.bytes[start..end], joined);
                }
            }
        }
        self.close(savepoint);
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub(crate) fn release(&mut self, savepoint: Savepoint) {
        self.close(savepoint);
    }

    /// docs/spec/storage/durability.md, Savepoint
    fn close(&mut self, savepoint: Savepoint) {
        self.noting = matches!(savepoint.0, Opened::Noted { outer: true, .. });
        if !self.noting {
            self.undo.clear();
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.tree.is_empty() && self.ranges.is_empty()
    }

    /// docs/spec/storage/segments.md, Staged
    #[cfg(feature = "counters")]
    pub(crate) const fn staged_bytes(&self) -> usize {
        self.tree.arena.bytes.len()
    }

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn empty(&mut self) {
        self.tree.clear();
        self.ranges.clear();
        self.noting = false;
        keep(&mut self.tree.arena.bytes);
        keep(&mut self.tree.arena.nodes);
        keep(&mut self.undo);
    }

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn roomy(&self) -> bool {
        self.tree.arena.bytes.capacity() > 0 || self.tree.arena.nodes.capacity() > 0
    }

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn points(&self) -> impl Iterator<Item = (&[u8], Option<&[u8]>)> + Clone {
        let mut steps = Steps::from(self.tree.first());
        std::iter::from_fn(move || {
            let (id, key) = steps.next(&self.tree.arena)?;
            Some((key, self.tree.arena.value(id)))
        })
    }

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn ops(&self) -> impl Iterator<Item = Op<'_>> {
        self.ranges
            .iter()
            .map(|(lower, upper)| Op::Range(lower, upper))
            .chain(self.points().map(|(key, value)| match value {
                Some(value) => Op::Write(key, value),
                None => Op::Delete(key),
            }))
    }

    /// docs/spec/storage/lsm.yaml, Buried
    pub(crate) fn staged_from<'a>(&'a self, key: &'a [u8]) -> Option<&'a [u8]> {
        let point = self.tree.edge(Bound::Included(key), false);
        [
            point.map(|id| self.tree.arena.key(id)),
            self.ranges.from(key),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn within<'a>(
        &'a self,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
    ) -> Overlay<'a> {
        Overlay {
            layer: self,
            steps: self.tree.steps((lower, upper), descending),
        }
    }
}

/// docs/spec/storage/segments.md, Staged
pub(crate) struct Overlay<'a> {
    layer: &'a Layer,
    steps: Steps<'a>,
}

impl<'a> Iterator for Overlay<'a> {
    type Item = Result<Item<'a>, crate::Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let points = &self.layer.tree.arena;
        let (id, key) = self.steps.next(points)?;
        Some(Ok(Item::Borrowed(key, points.value(id))))
    }
}
