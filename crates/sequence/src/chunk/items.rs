//! A list's items (build2.md §5, build3.md §8): an item stands at one key of its container's key
//! order, as a char does, so its chunk's segments are its keys and its chunk holds no text; the
//! items section holds each position's id and value. An id is minted at the item's insert, its
//! author's under that author's counter, and kept for life; a move gives the item a new key.
//!
//! The id index finds an item wherever it stands: index chunks of `id → key` entries in id order,
//! found through the index's directory, which the container's head holds beside its router. The
//! index maps id to key, never to chunk, so a re-key rewrites no index chunk: a stale key is
//! translated through the re-key's map, and the entry is written again by the next op that
//! writes it anyway.
//!
//! ```text
//! items     = (slot zig(counter) value)*        -- one a position, in key order
//! ids       = uv(n) (slot zig(counter) uv(shared) uv(more) element* zig(offset))*
//! directory = uv(n) (u32(chunk) slot zig(counter) u32(version) u32(entries))*
//! ```
//!
//! A slot spells an author as a key's place does (`codec.rs`); a chunk or an index names no
//! `Own`, a record's ops may. An entry's key is spelled against the entry before it.

use std::cmp::Ordering;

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

/// One entry of the id index: an item's id and the key it stood at when the entry was written.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Placed {
    pub id: ItemId,
    pub run: Run,
    pub off: i64,
}

impl Placed {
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
        out.count(self.entries.len());
        let mut prev: Option<&Placed> = None;
        for entry in &self.entries {
            entry.id.write(out);
            run(out, &entry.run, prev.map(|prev| &*prev.run), 0);
            out.i64(entry.off);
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
            entries.push(Placed {
                id,
                run,
                off: reader.i64()?,
            });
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
/// second's first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Index {
    pub shelves: Vec<Shelf>,
}

impl Index {
    #[must_use]
    pub const fn new(shelves: Vec<Shelf>) -> Self {
        Self { shelves }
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
        self.shelves
            .iter_mut()
            .find(|shelf| shelf.number == number)
            .ok_or_else(unshelved)
    }

    /// An index chunk split after `number`, the new one holding ids from `first`.
    pub fn seat(&mut self, number: Inc, made: Shelf) -> Result<(), Error> {
        let at = self
            .shelves
            .iter()
            .position(|shelf| shelf.number == number)
            .ok_or_else(unshelved)?;
        self.shelves.insert(at + 1, made);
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
        Ok(Self { shelves })
    }
}

#[cold]
#[inline(never)]
fn unshelved() -> Error {
    Error::mismatch("the id index's directory holds no chunk")
}
