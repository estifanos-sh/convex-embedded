//! docs/spec/storage/lsm.yaml, Listed; docs/spec/storage/segments.md, Memtable

use std::cell::{OnceCell, RefCell};
use std::num::NonZeroU32;
use std::ops::Bound;

use crate::Error;
use crate::frame::length;
use crate::pages::{Pages, Slabs};
use crate::sorted::Tally;
use crate::staged::{Arena, Id, Links, Steps, Tree, id, slot};

/// docs/spec/storage/segments.md, Memtable
const CHUNK: usize = 7 * 1024;
/// A key's address: its slab past these bits, its place in the slab within them.
const PLACE: u32 = 13;
const _: () = assert!(CHUNK <= 1 << PLACE);
/// docs/spec/storage/lsm.yaml, Listed
const RACKS: usize = 32;

/// docs/spec/storage/segments.md, Sorted
pub(crate) type Newest<'a> =
    dyn FnMut(&[u8], u64, Option<&[u8]>) -> Result<std::ops::ControlFlow<()>, Error> + 'a;
/// docs/spec/storage/segments.md, Memtable
type Shelf = OnceCell<Box<[u8]>>;

/// A value's place: its shelf, numbered from one, and its bytes there.
///
/// docs/spec/storage/segments.md, Memtable
#[derive(Clone, Copy)]
pub(crate) struct Placed {
    pub(crate) shelf: NonZeroU32,
    pub(crate) at: u32,
    pub(crate) len: u32,
}

/// docs/spec/storage/segments.md, Memtable
pub(crate) struct Along {
    shelf: NonZeroU32,
    at: u32,
}

impl Along {
    pub(crate) const fn new(shelf: NonZeroU32) -> Self {
        Self { shelf, at: 0 }
    }

    /// docs/spec/storage/segments.md, Memtable
    pub(crate) fn place(&mut self, len: usize) -> Placed {
        let len = length(len);
        let placed = Placed {
            shelf: self.shelf,
            at: self.at,
            len,
        };
        self.at = self.at.saturating_add(len);
        placed
    }
}

/// docs/spec/storage/segments.md, Memtable
pub(crate) fn packed<'a>(values: impl Iterator<Item = &'a [u8]> + Clone) -> Box<[u8]> {
    let mut packed = Vec::with_capacity(values.clone().map(<[u8]>::len).sum());
    for value in values {
        packed.extend_from_slice(value);
    }
    packed.into_boxed_slice()
}

/// The shelves, in racks that never move, so a value stays borrowed while later ones are shelved.
///
/// docs/spec/storage/segments.md, Memtable
#[derive(Default)]
struct Racks {
    racks: [OnceCell<Box<[Shelf]>>; RACKS],
}

/// docs/spec/storage/segments.md, Memtable
const fn place(at: usize) -> (usize, usize) {
    let next = at.saturating_add(1);
    let rack = next.ilog2() as usize;
    (rack, next - (1 << rack))
}

/// The slots of the racks made for `taken` shelves.
const fn made(taken: usize) -> usize {
    (1 << taken.bit_width()) - 1
}

impl Racks {
    fn get(&self, at: usize) -> Option<&[u8]> {
        let (rack, index) = place(at);
        Some(self.racks.get(rack)?.get()?.get(index)?.get()?)
    }

    /// docs/spec/storage/segments.md, Memtable
    fn set(&self, at: usize, bytes: Box<[u8]>) {
        let (rack, index) = place(at);
        if let Some(rack_of) = self.racks.get(rack) {
            let slots = rack_of.get_or_init(|| (0..1usize << rack).map(|_| Shelf::new()).collect());
            drop(slots[index].set(bytes));
        }
    }
}

/// A key's version, and the older one before it.
///
/// docs/spec/storage/lsm.yaml, Listed
#[derive(Clone, Copy)]
pub(crate) struct Spot {
    stamp: u64,
    /// `None` is a deletion.
    value: Option<Placed>,
    older: Option<NonZeroU32>,
}

impl Spot {
    fn len(self) -> Option<usize> {
        self.value.map(|value| value.len as usize)
    }
}

/// docs/spec/storage/lsm.yaml, Listed
struct Node {
    /// The key's address and length.
    key: (u32, u32),
    links: Links,
    newest: Spot,
}

/// docs/spec/storage/lsm.yaml, Listed
#[derive(Default)]
struct Keys {
    nodes: Pages<Node, CHUNK>,
    bytes: Slabs,
}

impl Arena for Keys {
    fn key(&self, id: Id) -> &[u8] {
        let (address, len) = self.nodes[slot(id)].key;
        let place = address as usize & ((1 << PLACE) - 1);
        self.bytes
            .get(address as usize >> PLACE, place, len as usize)
    }

    fn links(&self, id: Id) -> &Links {
        &self.nodes[slot(id)].links
    }

    fn links_mut(&mut self, id: Id) -> &mut Links {
        &mut self.nodes[slot(id)].links
    }
}

/// docs/spec/storage/lsm.yaml, Listed
#[derive(Default)]
struct Index {
    keys: Tree<Keys>,
    /// The node the last write met.
    ///
    /// docs/spec/storage/lsm.yaml, Listed
    last: Option<Id>,
    /// The versions their keys' newer ones replaced.
    older: Pages<Spot, CHUNK>,
    /// docs/spec/storage/lsm.yaml, Listed
    tally: Tally,
    /// docs/spec/storage/lsm.yaml, Listed
    shelves: usize,
    shelved: usize,
    /// docs/spec/storage/lsm.yaml, Backlog
    slack: usize,
}

impl Index {
    /// The newest version of `node`'s key stamped at or before `stamp`.
    ///
    /// docs/spec/storage/lsm.yaml, Listed
    fn at(&self, node: Id, stamp: u64) -> Option<Spot> {
        let mut spot = self.keys.arena.nodes[slot(node)].newest;
        while spot.stamp > stamp {
            spot = self.older[slot(spot.older?)];
        }
        Some(spot)
    }
}

/// docs/spec/storage/lsm.yaml, Listed
#[derive(Default)]
pub(crate) struct Memtable {
    index: RefCell<Index>,
    /// docs/spec/storage/lsm.yaml, Listed
    values: Racks,
}

impl Memtable {
    /// docs/spec/storage/segments.md, Memtable
    pub(crate) fn shelve(&self, values: Box<[u8]>) -> NonZeroU32 {
        // No rack holds the last shelf number: an empty value reads as empty from it.
        if values.is_empty() {
            return NonZeroU32::MAX;
        }
        let mut index = self.index.borrow_mut();
        let taken = id(index.shelves);
        index.shelves += 1;
        index.shelved += values.len();
        index.slack += value::region::reserved(values.len()) - values.len();
        self.values.set(slot(taken), values);
        taken
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn hold(&self, keys: impl Iterator<Item = usize>) {
        let (count, bytes) = keys.fold((0, 0), |(count, bytes), key| (count + 1, bytes + key));
        let arena = &mut self.index.borrow_mut().keys.arena;
        arena.nodes.hold(count * size_of::<Node>());
        let bytes = bytes.min(CHUNK);
        arena
            .bytes
            .hold(bytes, bytes.max(arena.bytes.laid.min(CHUNK)));
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn write(&self, key: &[u8], value: Option<Placed>, stamp: u64) {
        let index = &mut *self.index.borrow_mut();
        let mut newest = Spot {
            stamp,
            value,
            older: None,
        };
        let entry = Tally::of(key.len(), newest.len());
        let node = match index.keys.find_from(index.last, key) {
            Ok(node) => {
                let held = &mut index.keys.arena.nodes[slot(node)].newest;
                index.tally.take(Tally::of(key.len(), held.len()));
                newest.older = Some(id(index.older.len()));
                index.older.push(*held);
                *held = newest;
                node
            }
            Err(place) => {
                let arena = &mut index.keys.arena;
                let (slab, at) = arena.bytes.lay(key, arena.bytes.laid.min(CHUNK));
                let node = id(arena.nodes.len());
                arena.nodes.push(Node {
                    key: (length(slab << PLACE | at), length(key.len())),
                    links: Links::default(),
                    newest,
                });
                index.keys.link(node, place);
                node
            }
        };
        index.last = Some(node);
        index.tally.add(entry);
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn get(&self, key: &[u8], stamp: u64) -> Option<Spot> {
        let index = self.index.borrow();
        index.at(index.keys.find(key).ok()?, stamp)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    #[expect(clippy::unused_self, reason = "a version is read through its memtable")]
    pub(crate) const fn stamp(&self, spot: Spot) -> (u64, bool) {
        (spot.stamp, spot.value.is_some())
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn value(&self, spot: Spot) -> &[u8] {
        spot.value
            .and_then(|Placed { shelf, at, len }| {
                let held = self.values.get(slot(shelf))?;
                held.get(at as usize..)?.get(..len as usize)
            })
            .unwrap_or_default()
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn first(&self) -> Option<Id> {
        self.index.borrow().keys.first()
    }

    /// Visits each key's newest version from `from` on, answering the node a visit broke at.
    ///
    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn newest(
        &self,
        from: Option<Id>,
        visit: &mut Newest<'_>,
    ) -> Result<Option<Id>, Error> {
        let index = self.index.borrow();
        let mut steps = Steps::from(from);
        while let Some((node, key)) = steps.next(&index.keys.arena) {
            let spot = index.keys.arena.nodes[slot(node)].newest;
            let value = spot.value.map(|_| self.value(spot));
            if visit(key, spot.stamp, value)?.is_break() {
                return Ok(Some(node));
            }
        }
        Ok(None)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn range<'a>(
        &'a self,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
        stamp: u64,
    ) -> Entries<'a> {
        Entries {
            memtable: self,
            steps: self.index.borrow().keys.steps((lower, upper), descending),
            stamp,
        }
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn work(&self) -> u64 {
        self.index.borrow().tally.work
    }

    pub(crate) fn deleted(&self) -> u64 {
        self.index.borrow().tally.deleted
    }

    pub(crate) fn deleted_work(&self) -> u64 {
        self.index.borrow().tally.deleted_work
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn len(&self) -> usize {
        self.index.borrow().keys.arena.nodes.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    pub(crate) fn held(&self) -> usize {
        let index = self.index.borrow();
        index.keys.arena.nodes.room() * size_of::<Node>()
            + index.older.room() * size_of::<Spot>()
            + index.keys.arena.bytes.reserved
            + made(index.shelves) * size_of::<Shelf>()
            + index.shelved
            + index.slack
    }

    /// docs/spec/storage/lsm.yaml, Backlog
    pub(crate) fn slack(&self) -> usize {
        self.index.borrow().slack
    }
}

#[cfg(feature = "counters")]
impl Memtable {
    /// docs/spec/storage/lsm.yaml, Counted
    pub(crate) fn tally(&self) -> [u64; 2] {
        let [_, _, values] = self.census();
        let held = self.held();
        let index = self.index.borrow();
        let arena = &index.keys.arena;
        let filled = arena.nodes.len() * size_of::<Node>()
            + index.older.len() * size_of::<Spot>()
            + arena.bytes.laid
            + index.shelves * size_of::<Shelf>();
        let made = held - index.shelved - index.slack;
        [made, filled].map(|bytes| bytes as u64 + values)
    }

    /// docs/spec/storage/lsm.yaml, Counted
    ///
    /// The keys, their versions and the versions' value bytes.
    pub(crate) fn census(&self) -> [u64; 3] {
        let index = self.index.borrow();
        let keys = index.keys.arena.nodes.len();
        let older = index.older.len();
        let values = (0..keys)
            .map(|node| index.keys.arena.nodes[node].newest)
            .chain((0..older).map(|spot| index.older[spot]))
            .map(|spot| spot.len().unwrap_or(0) as u64)
            .sum();
        [keys as u64, (keys + older) as u64, values]
    }
}

/// docs/spec/storage/lsm.yaml, Listed
pub(crate) struct Entries<'a> {
    memtable: &'a Memtable,
    /// docs/spec/storage/lsm.yaml, Listed
    steps: Steps<'a>,
    stamp: u64,
}

impl<'a> Entries<'a> {
    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn seek(&mut self, edge: Bound<&'a [u8]>) {
        self.memtable
            .index
            .borrow()
            .keys
            .seek(&mut self.steps, edge);
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn next_into(&mut self, out: &mut Vec<u8>) -> Option<Spot> {
        let index = self.memtable.index.borrow();
        while let Some((node, key)) = self.steps.next(&index.keys.arena) {
            if let Some(spot) = index.at(node, self.stamp) {
                out.extend_from_slice(key);
                return Some(spot);
            }
        }
        None
    }
}
