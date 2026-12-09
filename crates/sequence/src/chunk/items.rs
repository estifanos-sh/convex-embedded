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
//! An object item whose kind declares keys (a count, a set, a cell, a map of those) holds them as
//! its own keyed entries (`keyed.rs`), folded by the ops that name the item by id, so a write of
//! one item's count reads and writes that item's chunk alone (docs/spec/fields/merge.yaml, Holds).
//!
//! ```text
//! items     = (slot zig(counter) uv(2 len + keyed) value slots?)*  -- one a position, in key
//!             order: `len` the value's bytes, `keyed` 1 where its declared keys' entries follow
//! ids       = bool(tree) uv(n) (slot zig(counter) uv(shared) uv(more) element* zig(offset) node?
//!             floor)* uv(kept) (slot zig(counter) then floor)* uv(sets) (slot zig(counter)
//!             str(key) rank)*
//! node      = opt(slot zig(counter))              -- a tree's: its parent
//! floor     = opt(rank)                           -- a framed move's (rank.rs)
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
use super::keyed::Slots;
use super::pages::{Fill, Pages, Sink, Weighed};
use super::rank::Rank;
use crate::error::Error;

/// An item's id: its author and the counter its insert took.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ItemId {
    pub author: Author,
    pub counter: i64,
}

const _: () = assert!(size_of::<ItemId>() == 16);

/// 2^53 - 1, the greatest counter a JavaScript number holds exactly.
const SAFE: u64 = (1 << 53) - 1;

impl ItemId {
    /// The id as a read gives it, an item's `_id`: `d` for a device's mint or `p` for the
    /// deployment's, the writer's index, and the counter (docs/spec/fields/kinds.yaml, Opaque).
    #[must_use]
    pub fn text(&self) -> String {
        let minter = match self.author.minter() {
            Minter::Device => 'd',
            Minter::Deployment => 'p',
        };
        match self.author.who() {
            Who::Index(index) => format!("{minter}{index}.{}", self.counter),
            Who::Named(place) => format!("{minter}n{place}.{}", self.counter),
        }
    }

    /// The id [`Self::text`] spells as `text`, none for any other spelling: a counter within the
    /// safe integers, as `packages/embedded/src/sequence/chunk/items.ts` (`ItemId.decode`) reads
    /// it, so both ports keep or refuse one `_id` alike (docs/spec/fields/merge.yaml, Born).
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
        if counter.unsigned_abs() > SAFE {
            return None;
        }
        Some(Self {
            author: Author::new(who, minter),
            counter,
        })
    }

    #[must_use]
    pub fn order(&self, other: &Self) -> Ordering {
        self.author
            .order(other.author)
            .then(self.counter.cmp(&other.counter))
    }

    /// The id with a name read as the index `names` gives its place ([`Author::resolved`]).
    pub fn resolved(self, names: &[u32]) -> Result<Self, Error> {
        Ok(Self {
            author: self.author.resolved(names)?,
            counter: self.counter,
        })
    }

    pub fn write(&self, out: &mut Bytes, names: &Names) -> Result<(), Error> {
        slot(out, self.author, names)?;
        out.i64(self.counter);
        Ok(())
    }

    pub(super) fn read(reader: &mut Reader<'_>, names: &Names) -> Result<Self, Refusal> {
        Ok(Self {
            author: read_slot(reader, names)?,
            counter: reader.i64()?,
        })
    }
}

/// An item: its id, its plain keys' value, and the entries of the keys its kind declares, none
/// where it holds none. A put's item holds none: the ops after it in its record fill them.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: ItemId,
    pub value: Value,
    pub keyed: Option<Box<Slots>>,
}

impl Item {
    #[must_use]
    pub const fn new(id: ItemId, value: Value) -> Self {
        Self {
            id,
            value,
            keyed: None,
        }
    }

    /// Its declared keys' entries, made empty where it held none.
    pub fn slots(&mut self) -> &mut Slots {
        self.keyed
            .get_or_insert_with(|| Box::new(Slots::new(0, Vec::new())))
    }

    /// The item as a put spells it: its id and value, never its entries.
    pub fn write(&self, out: &mut Bytes, names: &Names) -> Result<(), Error> {
        self.id.write(out, names)?;
        self.value.write(out);
        Ok(())
    }

    pub(super) fn read(reader: &mut Reader<'_>, names: &Names) -> Result<Self, Refusal> {
        Ok(Self::new(
            ItemId::read(reader, names)?,
            Value::read(reader)?,
        ))
    }
}

/// A list chunk's items, one a position of its keys.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Items {
    pub list: Pages<Item>,
}

impl Items {
    pub fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        items(out, self.list.iter())
    }

    /// The items of a chunk whose segments hold `n` keys.
    pub fn read(reader: &mut Reader<'_>, n: usize) -> Result<Self, Refusal> {
        let mut list = Fill::new(n.min(reader.rest().len()));
        read_items_into(reader, n, &mut list)?;
        Ok(Self {
            list: list.finish(),
        })
    }
}

/// One entry of the id index: an item's id and the key it stood at when the entry was written,
/// a tree's node, and the floor the last framed move of it left (docs/spec/fields/merge.yaml,
/// Last). The floor is boxed, held by a framed move's item alone, so a page copy copies a pointer
/// of it; a node, which every entry of a tree holds, stays inline, so the copy allocates none.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Placed {
    pub id: ItemId,
    pub run: Run,
    pub off: i64,
    pub node: Option<Node>,
    pub floor: Option<Box<Rank>>,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Placed>() == 64);
#[cfg(all(target_pointer_width = "32", not(target_arch = "x86")))]
const _: () = assert!(size_of::<Placed>() == 56);
#[cfg(target_arch = "x86")]
const _: () = assert!(size_of::<Placed>() == 52);

/// A tree node's place in its tree: its parent, none for a root.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Node {
    pub parent: Option<ItemId>,
}

impl Node {
    fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        out.bool(self.parent.is_some());
        if let Some(parent) = &self.parent {
            parent.write(out, &Names::indexed())?;
        }
        Ok(())
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let parent = if reader.bool()? {
            Some(ItemId::read(reader, &Names::indexed())?)
        } else {
            None
        };
        Ok(Self { parent })
    }
}

impl Placed {
    /// The entry spelled against the one before it in its index chunk, under the spelling of the
    /// entries before it.
    pub fn write(
        &self,
        out: &mut Bytes,
        prev: Option<&Self>,
        names: &mut Names,
    ) -> Result<(), Error> {
        self.id.write(out, names)?;
        run(out, &self.run, prev.map(|prev| &*prev.run), 0, names)?;
        out.i64(self.off);
        if let Some(node) = &self.node {
            node.write(out)?;
        }
        floor(out, self.floor.as_deref());
        Ok(())
    }

    #[must_use]
    pub fn key(&self) -> Key<'_> {
        Key::char(&self.run, self.off)
    }
}

/// What a move named of a tree's parent: nothing for a list's item, a root, or a node.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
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

/// A drop or a move kept for its item's put, in the index chunk the item's id routes to, a framed
/// move's with its rank.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Kept {
    pub id: ItemId,
    pub then: Then,
    pub rank: Option<Rank>,
}

impl Kept {
    /// The kept op spelled under the spelling of the ones before it in its index chunk.
    fn write(&self, out: &mut Bytes, names: &mut Names) -> Result<(), Error> {
        self.id.write(out, &Names::indexed())?;
        match &self.then {
            Then::Drop => out.u32(0),
            Then::Move {
                run: to,
                off,
                parent,
            } => {
                out.u32(if *parent == Hung::List { 1 } else { 2 });
                run(out, to, None, 0, names)?;
                out.i64(*off);
                match parent {
                    Hung::List => {}
                    Hung::Root => out.bool(false),
                    Hung::Under(parent) => {
                        out.bool(true);
                        parent.write(out, &Names::indexed())?;
                    }
                }
            }
        }
        floor(out, self.rank.as_ref());
        Ok(())
    }
}

/// The floor a framed set left at one key of an object item (docs/spec/fields/merge.yaml, Last).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Assigned {
    pub id: ItemId,
    pub key: String,
    pub rank: Rank,
}

impl Assigned {
    fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        self.id.write(out, &Names::indexed())?;
        out.str(&self.key);
        self.rank.write(out);
        Ok(())
    }
}

/// An index chunk: its entries in id order, what it keeps for items not put yet, in id order, and
/// the floors framed sets left on its items, by id and key; each held as pages, so a copy of the
/// chunk shares them until it writes one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Ids {
    pub number: Inc,
    pub entries: Pages<Placed>,
    pub kept: Pages<Kept>,
    pub sets: Pages<Assigned>,
}

impl Ids {
    #[must_use]
    pub fn new(number: Inc, entries: Vec<Placed>) -> Self {
        Self {
            number,
            entries: Pages::from(entries),
            kept: Pages::default(),
            sets: Pages::default(),
        }
    }

    fn assigned_at(&self, id: &ItemId, key: &str) -> Result<usize, usize> {
        self.sets
            .binary_search_by(|set| set.id.order(id).then_with(|| set.key.as_str().cmp(key)))
    }

    /// The floor a framed set left at `key` of `id`'s item.
    #[must_use]
    pub fn assigned(&self, id: &ItemId, key: &str) -> Option<&Rank> {
        self.assigned_at(id, key)
            .ok()
            .and_then(|index| self.sets.get(index))
            .map(|set| &set.rank)
    }

    /// Leaves `rank` as the floor at `key` of `id`'s item.
    pub fn assign(&mut self, id: ItemId, key: &str, rank: Rank) {
        match self.assigned_at(&id, key) {
            Ok(index) => drop(self.sets.update(index, |set| set.rank = rank)),
            Err(index) => self.sets.insert(
                index,
                Assigned {
                    id,
                    key: key.to_owned(),
                    rank,
                },
            ),
        }
    }

    /// The floors framed sets left on `id`'s item put back to those `from` holds, none where it
    /// holds none.
    pub fn refloor(&mut self, id: &ItemId, from: Option<&Self>) {
        let span = |sets: &Pages<Assigned>| {
            let start = sets.partition_point(|set| set.id.order(id) == Ordering::Less);
            let end = sets.partition_point(|set| set.id.order(id) != Ordering::Greater);
            start..end
        };
        let at = span(&self.sets);
        match from {
            Some(from) => self
                .sets
                .splice(at, from.sets.range(span(&from.sets)).cloned()),
            None => self.sets.splice(at, std::iter::empty()),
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
            Ok(index) => drop(self.kept.update(index, |each| *each = kept)),
            Err(index) => self.kept.insert(index, kept),
        }
    }

    /// What it kept for `id`'s put, taken out.
    pub fn met(&mut self, id: &ItemId) -> Option<Kept> {
        self.sought(id)
            .ok()
            .and_then(|index| self.kept.remove(index))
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

    /// `id`'s entry changed by `change`, if it holds one.
    pub fn update<R>(&mut self, id: &ItemId, change: impl FnOnce(&mut Placed) -> R) -> Option<R> {
        let index = self.search(id).ok()?;
        self.entries.update(index, change)
    }

    /// Writes `id`'s entry, adding it where its id sorts.
    pub fn set(&mut self, placed: Placed) {
        match self.search(&placed.id) {
            Ok(index) => drop(self.entries.update(index, |entry| *entry = placed)),
            Err(index) => self.entries.insert(index, placed),
        }
    }

    /// Takes `id`'s entry out, and the floors its sets left: a dropped item takes no set.
    pub fn remove(&mut self, id: &ItemId) {
        if let Ok(index) = self.search(id) {
            self.entries.remove(index);
        }
        let lo = self
            .sets
            .partition_point(|set| set.id.order(id) == Ordering::Less);
        let hi = self
            .sets
            .partition_point(|set| set.id.order(id) != Ordering::Greater);
        self.sets.splice(lo..hi, std::iter::empty());
    }

    pub fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        out.bool(self.tree());
        out.count(self.entries.len());
        entries(out, self.entries.iter())?;
        self.write_kept(out)?;
        out.count(self.sets.len());
        for set in &self.sets {
            set.write(out)?;
        }
        Ok(())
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
        let names = &mut Names::indexed();
        for kept in &self.kept {
            kept.write(out, names)?;
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let mut out = Bytes::new();
        self.write(&mut out)?;
        Ok(out.finish())
    }

    /// The length [`Self::encode`] answers, counted with nothing written.
    pub fn measured(&self) -> Result<usize, Error> {
        let mut out = Bytes::measure();
        self.write(&mut out)?;
        Ok(out.size())
    }

    pub fn read(reader: &mut Reader<'_>, number: Inc) -> Result<Self, Refusal> {
        let tree = reader.bool()?;
        let n = reader.count()?;
        let mut entries = Fill::new(n.min(reader.rest().len()));
        read_entries_into(reader, n, tree, &mut entries)?;
        let kept = Self::read_kept(reader)?;
        let n = reader.count()?;
        let mut sets = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            sets.push(Assigned {
                id: ItemId::read(reader, &Names::indexed())?,
                key: reader.str()?,
                rank: Rank::read(reader)?,
            });
        }
        Ok(Self {
            number,
            entries: entries.finish(),
            kept: kept.into(),
            sets: sets.into(),
        })
    }

    /// What [`Ids::write_kept`] wrote.
    pub fn read_kept(reader: &mut Reader<'_>) -> Result<Vec<Kept>, Refusal> {
        let n = reader.count()?;
        let mut kept: Vec<Kept> = Vec::with_capacity(n.min(reader.rest().len()));
        let names = &mut Names::indexed();
        for _ in 0..n {
            let id = ItemId::read(reader, &Names::indexed())?;
            let then = match reader.tag(3)? {
                0 => Then::Drop,
                tag => {
                    let (run, _) = read_run(reader, None, &[], names)?;
                    let off = reader.i64()?;
                    let parent = if tag != 2 {
                        Hung::List
                    } else if reader.bool()? {
                        Hung::Under(ItemId::read(reader, &Names::indexed())?)
                    } else {
                        Hung::Root
                    };
                    Then::Move { run, off, parent }
                }
            };
            let rank = read_floor(reader)?;
            kept.push(Kept { id, then, rank });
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
        Self::write(self, out, &Names::indexed())
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Self::read(reader, &Names::indexed())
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
    const CHAINED: bool = false;

    fn bytes(&self, _: Option<&Self>) -> usize {
        let mut out = Bytes::measure();
        if let Some(keyed) = &self.keyed {
            keyed.write(&mut out);
        }
        self.write(&mut out, &Names::indexed())
            .map_or_default(|()| out.size())
    }
}

impl Weighed for Kept {
    const CHAINED: bool = false;

    fn bytes(&self, _: Option<&Self>) -> usize {
        let mut out = Bytes::measure();
        self.write(&mut out, &mut Names::weighed())
            .map_or_default(|()| out.size())
    }
}

impl Weighed for Assigned {
    const CHAINED: bool = false;

    fn bytes(&self, _: Option<&Self>) -> usize {
        let mut out = Bytes::measure();
        self.write(&mut out).map_or_default(|()| out.size())
    }
}

impl Weighed for Placed {
    fn bytes(&self, prev: Option<&Self>) -> usize {
        let mut out = Bytes::measure();
        self.write(&mut out, prev, &mut Names::weighed())
            .map_or_default(|()| out.size())
    }
}

/// Index entries in id order, each spelled against the one before it.
pub fn entries<'a>(
    out: &mut Bytes,
    entries: impl Iterator<Item = &'a Placed>,
) -> Result<(), Error> {
    let mut prev: Option<&Placed> = None;
    let names = &mut Names::indexed();
    for entry in entries {
        entry.write(out, prev, names)?;
        prev = Some(entry);
    }
    Ok(())
}

/// `n` entries [`entries`] wrote, a tree's with their nodes.
pub fn read_entries(reader: &mut Reader<'_>, n: usize, tree: bool) -> Result<Vec<Placed>, Refusal> {
    let mut entries: Vec<Placed> = Vec::with_capacity(n.min(reader.rest().len()));
    read_entries_into(reader, n, tree, &mut entries)?;
    Ok(entries)
}

/// [`read_entries`] into `entries`.
fn read_entries_into(
    reader: &mut Reader<'_>,
    n: usize,
    tree: bool,
    entries: &mut dyn Sink<Placed>,
) -> Result<(), Refusal> {
    let names = &mut Names::indexed();
    for _ in 0..n {
        let id = ItemId::read(reader, names)?;
        let (run, _) = read_run(reader, entries.last().map(|prev| &prev.run), &[], names)?;
        let off = reader.i64()?;
        let node = if tree {
            Some(Node::read(reader)?)
        } else {
            None
        };
        let floor = read_floor(reader)?.map(Box::new);
        entries.put(Placed {
            id,
            run,
            off,
            node,
            floor,
        });
    }
    Ok(())
}

fn floor(out: &mut Bytes, floor: Option<&Rank>) {
    out.bool(floor.is_some());
    if let Some(floor) = floor {
        floor.write(out);
    }
}

fn read_floor(reader: &mut Reader<'_>) -> Result<Option<Rank>, Refusal> {
    if reader.bool()? {
        Rank::read(reader).map(Some)
    } else {
        Ok(None)
    }
}

/// Items in order, as a list chunk spells them: each value framed by its length, so a reader
/// takes an item's value bytes without decoding them, then its declared keys' entries where it
/// holds any.
pub fn items<'a>(out: &mut Bytes, items: impl Iterator<Item = &'a Item>) -> Result<(), Error> {
    let names = Names::indexed();
    for item in items {
        item.id.write(out, &names)?;
        let mut measured = Bytes::measure();
        item.value.write(&mut measured);
        let keyed = item.keyed.as_deref();
        out.count(measured.size() * 2 + usize::from(keyed.is_some()));
        item.value.write(out);
        if let Some(keyed) = keyed {
            keyed.write(out);
        }
    }
    Ok(())
}

/// `n` items [`items`] wrote.
pub fn read_items(reader: &mut Reader<'_>, n: usize) -> Result<Vec<Item>, Refusal> {
    let mut list = Vec::with_capacity(n.min(reader.rest().len()));
    read_items_into(reader, n, &mut list)?;
    Ok(list)
}

/// [`read_items`] into `list`, the names of their objects' fields shared where they repeat.
fn read_items_into(
    reader: &mut Reader<'_>,
    n: usize,
    list: &mut dyn Sink<Item>,
) -> Result<(), Refusal> {
    let names = Names::indexed();
    let mut fields = value::Names::default();
    for _ in 0..n {
        let id = ItemId::read(reader, &names)?;
        let framed = reader.u32()?;
        let len = usize::try_from(framed / 2).unwrap_or(usize::MAX);
        let value = Value::decode_with(reader.take(len)?, &mut fields)?;
        let keyed = if framed % 2 == 1 {
            Some(Box::new(Slots::read(reader, 0)?))
        } else {
            None
        };
        list.put(Item { id, value, keyed });
    }
    Ok(())
}
