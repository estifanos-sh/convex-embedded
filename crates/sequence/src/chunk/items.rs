//! A list's items (build2.md §5, build3.md §8): an item stands at one key of its container's key
//! order, as a char does, so its chunk's segments are its keys and its chunk holds no text; the
//! items section holds each position's id and value. An id is minted at the item's insert, its
//! author's under that author's counter, and kept for life; a move gives the item a new key.
//!
//! The id index finds an item wherever it stands: index chunks of `id → key` entries in id order,
//! found through the index's directory, which the container's head holds beside its router. The
//! index maps id to key, never to chunk, so a re-key need not rewrite every index chunk: a stale
//! key is translated through the re-key's map where an op reads it and written again there, and a
//! fold moves the entries it holds through the re-keys it made.
//!
//! ```text
//! items     = (slot zig(counter) value)*        -- one a position, in key order
//! ids       = bool(tree) uv(n) (slot zig(counter) uv(shared) uv(more) element* zig(offset) node?)*
//! node      = opt(slot zig(counter)) uv(k) u32(children)*  -- a tree's: its parent, its heights
//! directory = uv(n) (u32(chunk) slot zig(counter) u32(version) u32(entries))*
//! ```
//!
//! A slot spells an author as a key's place does (`codec.rs`); a chunk or an index names no
//! `Own`, a record's ops may. An entry's key is spelled against the entry before it. A tree's
//! index chunk holds a node beside each entry (arch/writers/wtree.md): its parent and how many of
//! its live children stand at each height, which its ancestor walks and Depth read.

use std::cmp::Ordering;

use rustc_hash::FxHashMap;
use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::error::Error;

use super::codec::{read_run, read_slot, run, slot, Names};
use super::key::{Author, Inc, Key, Run};

/// An item's id: its author and the counter its insert took.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ItemId {
    pub author: Author,
    pub counter: i64,
}

impl ItemId {
    #[must_use]
    pub fn order(&self, other: &Self) -> Ordering {
        self.author
            .order(&other.author)
            .then(self.counter.cmp(&other.counter))
    }

    /// The id with `Own` read as the writer's index.
    #[must_use]
    pub const fn resolved(self, own: u32) -> Self {
        Self {
            author: self.author.resolved(own),
            counter: self.counter,
        }
    }

    pub fn write(&self, out: &mut Bytes) {
        slot(out, &self.author);
        out.i64(self.counter);
    }

    pub(super) fn read(reader: &mut Reader<'_>, names: Names) -> Result<Self, Refusal> {
        Ok(Self {
            author: read_slot(reader, names)?,
            counter: reader.i64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: ItemId,
    pub value: Value,
}

impl Item {
    pub fn write(&self, out: &mut Bytes) {
        self.id.write(out);
        self.value.write(out);
    }

    pub(super) fn read(reader: &mut Reader<'_>, names: Names) -> Result<Self, Refusal> {
        Ok(Self {
            id: ItemId::read(reader, names)?,
            value: Value::read(reader)?,
        })
    }
}

/// A list chunk's items, one a position of its keys.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Items {
    pub list: Vec<Item>,
}

impl Items {
    pub fn write(&self, out: &mut Bytes) {
        for item in &self.list {
            item.write(out);
        }
    }

    /// The items of a chunk whose segments hold `n` keys.
    pub fn read(reader: &mut Reader<'_>, n: usize) -> Result<Self, Refusal> {
        let mut list = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            list.push(Item::read(reader, Names::Indexed)?);
        }
        Ok(Self { list })
    }
}

/// One entry of the id index: an item's id and the key it stood at when the entry was written,
/// and a tree's node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Placed {
    pub id: ItemId,
    pub run: Run,
    pub off: i64,
    pub node: Option<Node>,
}

/// A tree node's place in its tree: its parent, none for a root, and how many of its live
/// children stand at each height, a leaf's first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Node {
    pub parent: Option<ItemId>,
    pub heights: Vec<u32>,
}

impl Node {
    /// One for a leaf, else one more than its tallest live child.
    #[must_use]
    pub fn height(&self) -> usize {
        self.heights
            .iter()
            .rposition(|n| *n > 0)
            .map_or(1, |at| at + 2)
    }

    /// A live child's height counted again, from `was` to `now`, zero meaning none.
    pub fn regrown(&mut self, was: usize, now: usize) {
        if let Some(n) = was.checked_sub(1).and_then(|at| self.heights.get_mut(at)) {
            *n = n.saturating_sub(1);
        }
        if let Some(at) = now.checked_sub(1) {
            if self.heights.len() <= at {
                self.heights.resize(at + 1, 0);
            }
            if let Some(n) = self.heights.get_mut(at) {
                *n += 1;
            }
        }
        while self.heights.last() == Some(&0) {
            self.heights.pop();
        }
    }

    fn write(&self, out: &mut Bytes) {
        out.bool(self.parent.is_some());
        if let Some(parent) = &self.parent {
            parent.write(out);
        }
        out.count(self.heights.len());
        for n in &self.heights {
            out.u32(*n);
        }
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let parent = if reader.bool()? {
            Some(ItemId::read(reader, Names::Indexed)?)
        } else {
            None
        };
        let n = reader.count()?;
        let mut heights = Vec::with_capacity(n);
        for _ in 0..n {
            heights.push(reader.u32()?);
        }
        Ok(Self { parent, heights })
    }
}

impl Placed {
    /// The entry spelled against the one before it in its index chunk.
    pub fn write(&self, out: &mut Bytes, prev: Option<&Self>) {
        self.id.write(out);
        run(out, &self.run, prev.map(|prev| &*prev.run), 0);
        out.i64(self.off);
        if let Some(node) = &self.node {
            node.write(out);
        }
    }

    #[must_use]
    pub fn key(&self) -> Key<'_> {
        Key::char(&self.run, self.off)
    }
}

/// An index chunk: its entries in id order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Ids {
    pub number: Inc,
    pub entries: Vec<Placed>,
}

impl Ids {
    #[must_use]
    pub const fn new(number: Inc, entries: Vec<Placed>) -> Self {
        Self { number, entries }
    }

    fn search(&self, id: &ItemId) -> Result<usize, usize> {
        self.entries.binary_search_by(|entry| entry.id.order(id))
    }

    #[must_use]
    pub fn get(&self, id: &ItemId) -> Option<&Placed> {
        self.search(id)
            .ok()
            .and_then(|index| self.entries.get(index))
    }

    pub fn get_mut(&mut self, id: &ItemId) -> Option<&mut Placed> {
        self.search(id)
            .ok()
            .and_then(|index| self.entries.get_mut(index))
    }

    /// Writes `id`'s entry, adding it where its id sorts.
    pub fn set(&mut self, placed: Placed) {
        match self.search(&placed.id) {
            Ok(index) => {
                if let Some(entry) = self.entries.get_mut(index) {
                    *entry = placed;
                }
            }
            Err(index) => self.entries.insert(index, placed),
        }
    }

    pub fn remove(&mut self, id: &ItemId) {
        if let Ok(index) = self.search(id) {
            self.entries.remove(index);
        }
    }

    pub fn write(&self, out: &mut Bytes) {
        out.bool(
            self.entries
                .first()
                .is_some_and(|entry| entry.node.is_some()),
        );
        out.count(self.entries.len());
        let mut prev: Option<&Placed> = None;
        for entry in &self.entries {
            entry.write(out, prev);
            prev = Some(entry);
        }
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        self.write(&mut out);
        out.finish()
    }

    pub fn read(reader: &mut Reader<'_>, number: Inc) -> Result<Self, Refusal> {
        let tree = reader.bool()?;
        let n = reader.count()?;
        let mut entries: Vec<Placed> = Vec::with_capacity(n);
        for _ in 0..n {
            let id = ItemId::read(reader, Names::Indexed)?;
            let (run, _) = read_run(
                reader,
                entries.last().map(|prev| &prev.run),
                &[],
                Names::Indexed,
            )?;
            let off = reader.i64()?;
            let node = if tree {
                Some(Node::read(reader)?)
            } else {
                None
            };
            entries.push(Placed { id, run, off, node });
        }
        Ok(Self { number, entries })
    }

    pub fn decode(bytes: &[u8], number: Inc) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let ids = Self::read(&mut reader, number)?;
        reader.finish()?;
        Ok(ids)
    }
}

/// One index chunk as the directory names it: its number, the least id it may hold, the fold that
/// last wrote it and its entries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shelf {
    pub number: Inc,
    pub first: ItemId,
    pub version: u32,
    pub entries: u32,
}

/// The id index's directory: its chunks in id order, the first holding every id below the
/// second's first, and each chunk's place in that order by its number.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Index {
    shelves: Vec<Shelf>,
    ranks: FxHashMap<Inc, usize>,
}

impl Index {
    #[must_use]
    pub fn new(shelves: Vec<Shelf>) -> Self {
        let ranks = shelves
            .iter()
            .enumerate()
            .map(|(rank, shelf)| (shelf.number, rank))
            .collect();
        Self { shelves, ranks }
    }

    #[must_use]
    pub fn shelves(&self) -> &[Shelf] {
        &self.shelves
    }

    /// The index chunk that holds `id` if any does.
    pub fn find(&self, id: &ItemId) -> Result<Inc, Error> {
        let at = self
            .shelves
            .partition_point(|shelf| shelf.first.order(id) != Ordering::Greater);
        self.shelves
            .get(at.saturating_sub(1))
            .map(|shelf| shelf.number)
            .ok_or_else(unshelved)
    }

    pub fn shelf(&mut self, number: Inc) -> Result<&mut Shelf, Error> {
        let rank = self.ranks.get(&number).copied().ok_or_else(unshelved)?;
        self.shelves.get_mut(rank).ok_or_else(unshelved)
    }

    /// An index chunk split after `number`, the new one holding ids from `first`.
    pub fn seat(&mut self, number: Inc, made: Shelf) -> Result<(), Error> {
        let at = self.ranks.get(&number).copied().ok_or_else(unshelved)? + 1;
        self.shelves.insert(at, made);
        for (rank, shelf) in self.shelves.iter().enumerate().skip(at) {
            self.ranks.insert(shelf.number, rank);
        }
        Ok(())
    }

    pub fn write(&self, out: &mut Bytes) {
        out.count(self.shelves.len());
        for shelf in &self.shelves {
            out.u32(shelf.number);
            shelf.first.write(out);
            out.u32(shelf.version);
            out.u32(shelf.entries);
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let n = reader.count()?;
        let mut shelves = Vec::with_capacity(n);
        for _ in 0..n {
            shelves.push(Shelf {
                number: reader.u32()?,
                first: ItemId::read(reader, Names::Indexed)?,
                version: reader.u32()?,
                entries: reader.u32()?,
            });
        }
        Ok(Self::new(shelves))
    }
}

#[cold]
#[inline(never)]
fn unshelved() -> Error {
    Error::mismatch("the id index's directory holds no chunk")
}
