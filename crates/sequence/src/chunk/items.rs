//! docs/spec/fields/merge.yaml, Holds

use std::cmp::Ordering;

use value::{Reader, Refusal, Value, Writer as Bytes};

use super::codec::{Names, read_run, read_slot, run, slot};
use super::directory::{Directory, Edge, Shelf as Chunk};
use super::key::{Author, Inc, Key, Minter, Run, Who};
use super::keyed::Slots;
use super::pages::{Fill, Pages, Sink, Weighed};
use super::rank::Rank;
use crate::error::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ItemId {
    pub author: Author,
    pub counter: i64,
}

const _: () = assert!(size_of::<ItemId>() == 16);

const SAFE: u64 = (1 << 53) - 1;

impl ItemId {
    /// docs/spec/fields/kinds.yaml, Opaque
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

    /// docs/spec/fields/merge.yaml, Born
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

    pub fn slots(&mut self) -> &mut Slots {
        self.keyed
            .get_or_insert_with(|| Box::new(Slots::new(0, Vec::new())))
    }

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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Items {
    pub list: Pages<Item>,
}

impl Items {
    pub fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        items(out, self.list.iter())
    }

    pub fn read(reader: &mut Reader<'_>, n: usize) -> Result<Self, Refusal> {
        let mut list = Fill::new(n.min(reader.rest().len()));
        read_items_into(reader, n, &mut list)?;
        Ok(Self {
            list: list.finish(),
        })
    }
}

/// docs/spec/fields/merge.yaml, Last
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

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Hung {
    List,
    Root,
    Under(ItemId),
}

/// docs/spec/sync/peers.yaml, Ahead
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Then {
    Drop,
    Move { run: Run, off: i64, parent: Hung },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Kept {
    pub id: ItemId,
    pub then: Then,
    pub rank: Option<Rank>,
}

impl Kept {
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

/// docs/spec/fields/merge.yaml, Last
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

    #[must_use]
    pub fn assigned(&self, id: &ItemId, key: &str) -> Option<&Rank> {
        self.assigned_at(id, key)
            .ok()
            .and_then(|index| self.sets.get(index))
            .map(|set| &set.rank)
    }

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

    #[must_use]
    pub fn awaits(&self, id: &ItemId) -> Option<&Kept> {
        self.sought(id).ok().and_then(|index| self.kept.get(index))
    }

    pub fn keep(&mut self, kept: Kept) {
        match self.sought(&kept.id) {
            Ok(index) => drop(self.kept.update(index, |each| *each = kept)),
            Err(index) => self.kept.insert(index, kept),
        }
    }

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

    pub fn update<R>(&mut self, id: &ItemId, change: impl FnOnce(&mut Placed) -> R) -> Option<R> {
        let index = self.search(id).ok()?;
        self.entries.update(index, change)
    }

    pub fn set(&mut self, placed: Placed) {
        match self.search(&placed.id) {
            Ok(index) => drop(self.entries.update(index, |entry| *entry = placed)),
            Err(index) => self.entries.insert(index, placed),
        }
    }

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

    #[must_use]
    pub fn tree(&self) -> bool {
        self.entries
            .first()
            .is_some_and(|entry| entry.node.is_some())
    }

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

pub type Index = Directory<ItemId>;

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

pub fn read_entries(reader: &mut Reader<'_>, n: usize, tree: bool) -> Result<Vec<Placed>, Refusal> {
    let mut entries: Vec<Placed> = Vec::with_capacity(n.min(reader.rest().len()));
    read_entries_into(reader, n, tree, &mut entries)?;
    Ok(entries)
}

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

pub fn read_items(reader: &mut Reader<'_>, n: usize) -> Result<Vec<Item>, Refusal> {
    let mut list = Vec::with_capacity(n.min(reader.rest().len()));
    read_items_into(reader, n, &mut list)?;
    Ok(list)
}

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
