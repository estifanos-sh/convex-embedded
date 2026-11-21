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
//!             uv(kept) (slot zig(counter) then)*
//! node      = opt(slot zig(counter)) uv(k) u32(children)*  -- a tree's: its parent, its heights
//! then      = 0 | 1 run zig(offset) | 2 run zig(offset) opt(slot zig(counter))  -- a kept drop,
//!             a list's kept move, a tree's with its parent
//! directory = uv(n) (u32(chunk) slot zig(counter) u32(version) u32(entries))*
//! ```
//!
//! A slot spells an author as a key's place does (`codec.rs`); a chunk or an index names no
//! writer by name, a record's ops may. An entry's key is spelled against the entry before it. A tree's
//! index chunk holds a node beside each entry (arch/writers/wtree.md): its parent and how many of
//! its live children stand at each height, which its ancestor walks and Depth read.

use std::cmp::Ordering;

use value::{Reader, Refusal, Value, Writer as Bytes};

use super::codec::{Names, read_run, read_slot, run, slot};
use super::directory::{Directory, Edge, Shelf as Chunk};
use super::key::{Author, Inc, Key, Minter, Run, Who};
use super::pages::{Pages, Weighed};
use crate::error::Error;

/// An item's id: its author and the counter its insert took.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ItemId {
    pub author: Author,
    pub counter: i64,
}

impl ItemId {
    /// The id as a read gives it, an item's `_id`: `d` for a device's mint or `p` for the
    /// deployment's, the writer's index, and the counter (docs/spec/fields/kinds.yaml, Opaque).
    #[must_use]
    pub fn text(&self) -> String {
        let minter = match self.author.minter {
            Minter::Device => 'd',
            Minter::Deployment => 'p',
        };
        match self.author.who {
            Who::Index(index) => format!("{minter}{index}.{}", self.counter),
            Who::Named(place) => format!("{minter}n{place}.{}", self.counter),
        }
    }

    /// The id [`Self::text`] spells as `text`, none for any other spelling.
    #[must_use]
    pub fn decode(text: &str) -> Option<Self> {
        let (minter, rest) = match text.split_at_checked(1)? {
            ("d", rest) => (Minter::Device, rest),
            ("p", rest) => (Minter::Deployment, rest),
            _ => return None,
        };
        let (who, counter) = rest.split_once('.')?;
        let who = match who.strip_prefix('n') {
            Some(place) => Who::Named(u32::try_from(decimal(place)?).ok()?),
            None => Who::Index(u32::try_from(decimal(who)?).ok()?),
        };
        let counter = match counter.strip_prefix('-') {
            Some(magnitude) => {
                0i64.checked_sub_unsigned(decimal(magnitude).filter(|magnitude| *magnitude > 0)?)?
            }
            None => i64::try_from(decimal(counter)?).ok()?,
        };
        Some(Self {
            author: Author { who, minter },
            counter,
        })
    }

    #[must_use]
    pub fn order(&self, other: &Self) -> Ordering {
        self.author
            .order(&other.author)
            .then(self.counter.cmp(&other.counter))
    }

    /// The id with a name read as the index `names` gives its place ([`Author::resolved`]).
    pub fn resolved(self, names: &[u32]) -> Result<Self, Error> {
        Ok(Self {
            author: self.author.resolved(names)?,
            counter: self.counter,
        })
    }

    pub fn write(&self, out: &mut Bytes, names: Names) -> Result<(), Error> {
        slot(out, &self.author, names)?;
        out.i64(self.counter);
        Ok(())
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
    pub fn write(&self, out: &mut Bytes, names: Names) -> Result<(), Error> {
        self.id.write(out, names)?;
        self.value.write(out);
        Ok(())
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
    pub list: Pages<Item>,
}

impl Items {
    pub fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        for item in &self.list {
            item.write(out, Names::Indexed)?;
        }
        Ok(())
    }

    /// The items of a chunk whose segments hold `n` keys.
    pub fn read(reader: &mut Reader<'_>, n: usize) -> Result<Self, Refusal> {
        Ok(Self {
            list: read_items(reader, n)?.into(),
        })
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

    fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        out.bool(self.parent.is_some());
        if let Some(parent) = &self.parent {
            parent.write(out, Names::Indexed)?;
        }
        out.count(self.heights.len());
        for n in &self.heights {
            out.u32(*n);
        }
        Ok(())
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
    pub fn write(&self, out: &mut Bytes, prev: Option<&Self>) -> Result<(), Error> {
        self.id.write(out, Names::Indexed)?;
        run(
            out,
            &self.run,
            prev.map(|prev| &*prev.run),
            0,
            Names::Indexed,
        )?;
        out.i64(self.off);
        if let Some(node) = &self.node {
            node.write(out)?;
        }
        Ok(())
    }

    #[must_use]
    pub fn key(&self) -> Key<'_> {
        Key::char(&self.run, self.off)
    }
}

/// What a move named of a tree's parent: nothing for a list's item, a root, or a node.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hung {
    List,
    Root,
    Under(ItemId),
}

/// What a drop or a move left for an item whose put has not folded (docs/spec/sync/peers.yaml,
/// Ahead): no place, or the key the move named, a tree's with the parent it named.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Then {
    Drop,
    Move { run: Run, off: i64, parent: Hung },
}

/// A drop or a move kept for its item's put, in the index chunk the item's id routes to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Kept {
    pub id: ItemId,
    pub then: Then,
}

/// An index chunk: its entries in id order, and what it keeps for items not put yet, in id order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Ids {
    pub number: Inc,
    pub entries: Pages<Placed>,
    pub kept: Vec<Kept>,
}

impl Ids {
    #[must_use]
    pub fn new(number: Inc, entries: Vec<Placed>) -> Self {
        Self {
            number,
            entries: Pages::from(entries),
            kept: Vec::new(),
        }
    }

    fn sought(&self, id: &ItemId) -> Result<usize, usize> {
        self.kept.binary_search_by(|kept| kept.id.order(id))
    }

    /// What it keeps for `id`'s put.
    #[must_use]
    pub fn awaits(&self, id: &ItemId) -> Option<&Kept> {
        self.sought(id).ok().and_then(|index| self.kept.get(index))
    }

    /// Keeps `kept` for its item's put, over what it kept of it.
    pub fn keep(&mut self, kept: Kept) {
        match self.sought(&kept.id) {
            Ok(index) => {
                if let Some(each) = self.kept.get_mut(index) {
                    *each = kept;
                }
            }
            Err(index) => self.kept.insert(index, kept),
        }
    }

    /// What it kept for `id`'s put, taken out.
    pub fn met(&mut self, id: &ItemId) -> Option<Kept> {
        self.sought(id).ok().map(|index| self.kept.remove(index))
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

    pub fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        out.bool(self.tree());
        out.count(self.entries.len());
        entries(out, self.entries.iter())?;
        self.write_kept(out)
    }

    /// Whether its entries hold a tree's nodes.
    #[must_use]
    pub fn tree(&self) -> bool {
        self.entries
            .first()
            .is_some_and(|entry| entry.node.is_some())
    }

    /// What it keeps for items not put yet.
    pub fn write_kept(&self, out: &mut Bytes) -> Result<(), Error> {
        out.count(self.kept.len());
        for kept in &self.kept {
            kept.id.write(out, Names::Indexed)?;
            match &kept.then {
                Then::Drop => out.u32(0),
                Then::Move {
                    run: to,
                    off,
                    parent,
                } => {
                    out.u32(if *parent == Hung::List { 1 } else { 2 });
                    run(out, to, None, 0, Names::Indexed)?;
                    out.i64(*off);
                    match parent {
                        Hung::List => {}
                        Hung::Root => out.bool(false),
                        Hung::Under(parent) => {
                            out.bool(true);
                            parent.write(out, Names::Indexed)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let mut out = Bytes::new();
        self.write(&mut out)?;
        Ok(out.finish())
    }

    pub fn read(reader: &mut Reader<'_>, number: Inc) -> Result<Self, Refusal> {
        let tree = reader.bool()?;
        let n = reader.count()?;
        let entries = read_entries(reader, n, tree)?;
        let kept = Self::read_kept(reader)?;
        Ok(Self {
            number,
            entries: entries.into(),
            kept,
        })
    }

    /// What [`Ids::write_kept`] wrote.
    pub fn read_kept(reader: &mut Reader<'_>) -> Result<Vec<Kept>, Refusal> {
        let n = reader.count()?;
        let mut kept: Vec<Kept> = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            let id = ItemId::read(reader, Names::Indexed)?;
            let then = match reader.tag(3)? {
                0 => Then::Drop,
                tag => {
                    let (run, _) = read_run(reader, None, &[], Names::Indexed)?;
                    let off = reader.i64()?;
                    let parent = if tag != 2 {
                        Hung::List
                    } else if reader.bool()? {
                        Hung::Under(ItemId::read(reader, Names::Indexed)?)
                    } else {
                        Hung::Root
                    };
                    Then::Move { run, off, parent }
                }
            };
            kept.push(Kept { id, then });
        }
        Ok(kept)
    }

    pub fn decode(bytes: &[u8], number: Inc) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let ids = Self::read(&mut reader, number)?;
        reader.finish()?;
        Ok(ids)
    }
}

impl Edge for ItemId {
    type Name = Self;

    fn order(&self, name: &Self) -> Ordering {
        Self::order(self, name)
    }

    fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        Self::write(self, out, Names::Indexed)
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Self::read(reader, Names::Indexed)
    }
}

pub type Shelf = Chunk<ItemId>;

/// The id index's directory: its chunks in id order, the first holding every id below the
/// second's first.
pub type Index = Directory<ItemId>;

/// The number `text` spells in decimal as `format!` does: digits, none leading with a zero but
/// zero itself.
fn decimal(text: &str) -> Option<u64> {
    let canonical = !text.is_empty()
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    canonical.then(|| text.parse().ok()).flatten()
}

impl Weighed for Item {
    fn bytes(&self, _: Option<&Self>) -> usize {
        let mut out = Bytes::measure();
        self.write(&mut out, Names::Indexed)
            .map_or_default(|()| out.size())
    }
}

impl Weighed for Placed {
    fn bytes(&self, prev: Option<&Self>) -> usize {
        let mut out = Bytes::measure();
        self.write(&mut out, prev).map_or_default(|()| out.size())
    }
}

/// Index entries in id order, each spelled against the one before it.
pub fn entries<'a>(
    out: &mut Bytes,
    entries: impl Iterator<Item = &'a Placed>,
) -> Result<(), Error> {
    let mut prev: Option<&Placed> = None;
    for entry in entries {
        entry.write(out, prev)?;
        prev = Some(entry);
    }
    Ok(())
}

/// `n` entries [`entries`] wrote, a tree's with their nodes.
pub fn read_entries(reader: &mut Reader<'_>, n: usize, tree: bool) -> Result<Vec<Placed>, Refusal> {
    let mut entries: Vec<Placed> = Vec::with_capacity(n.min(reader.rest().len()));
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
    Ok(entries)
}

/// Items in order, as a list chunk spells them.
pub fn items<'a>(out: &mut Bytes, items: impl Iterator<Item = &'a Item>) -> Result<(), Error> {
    for item in items {
        item.write(out, Names::Indexed)?;
    }
    Ok(())
}

/// `n` items [`items`] wrote.
pub fn read_items(reader: &mut Reader<'_>, n: usize) -> Result<Vec<Item>, Refusal> {
    let mut list = Vec::with_capacity(n.min(reader.rest().len()));
    for _ in 0..n {
        list.push(Item::read(reader, Names::Indexed)?);
    }
    Ok(list)
}
