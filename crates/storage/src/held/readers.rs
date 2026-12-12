//! The documents each pending record's fold read, by container, and the records that read each
//! one in the order of their ranks: one ordered set of `(document, rank, record)`, so the first
//! reader of a document is the head of its range and a landing that touches a document many
//! pending records read does not walk them (docs/spec/principles.yaml, Cost), and a reader costs
//! one entry, not a set of its own.

use std::cell::Cell;
use std::collections::BTreeSet;

use rustc_hash::FxHashMap;
use sequence::chunk::fold::Doc;
use sequence::chunk::items::ItemId;

use super::containers::Rank;
#[cfg(feature = "counters")]
use super::containers::Room;
use super::fine::{Lookup, WRITER_BITS, item_id, item_key};
use super::record::{Dot, Place};

type Read = (usize, Doc);

type Key = (u64, i64);

const KIND: u32 = WRITER_BITS;

/// The bit a [`Key`]'s container starts at: a field's containers number below the 2^27 this
/// leaves, for each is a part of one Convex document and takes a byte of it at least
/// (docs/spec/runtime/limits/documents.yaml).
const AT: u32 = KIND + 3;

const _: () = assert!(SCAN < 1 << (AT - KIND));
const _: () = assert!(value::Limits::DOCUMENT_BYTES < 1 << (u64::BITS - AT));

fn kinded(at: usize, kind: u64, number: u64) -> u64 {
    (u64::try_from(at).unwrap_or(u64::MAX) << AT) | (kind << KIND) | number
}

fn numbered(at: usize, kind: u64, number: u32) -> Key {
    (kinded(at, kind, u64::from(number)), 0)
}

fn key((at, doc): &Read) -> Key {
    let item = |kind: u64, id: &ItemId| {
        let (who, counter) = item_key(id);
        (kinded(*at, kind, who), counter)
    };
    match doc {
        Doc::Chunk(inc) => numbered(*at, 0, *inc),
        Doc::Ids(inc) => numbered(*at, 1, *inc),
        Doc::Map(inc) => numbered(*at, 2, *inc),
        Doc::Slots(inc) => numbered(*at, 3, *inc),
        Doc::Entry(id) => item(ENTRY, id),
        Doc::Item(id) => item(5, id),
        Doc::Scan => numbered(*at, SCAN, 0),
    }
}

fn read((word, item): Key) -> Read {
    let at = usize::try_from(word >> AT).unwrap_or_default();
    let number = word & ((1 << KIND) - 1);
    let inc = u32::try_from(number).unwrap_or_default();
    let doc = match (word >> KIND) & ((1 << (AT - KIND)) - 1) {
        0 => Doc::Chunk(inc),
        1 => Doc::Ids(inc),
        2 => Doc::Map(inc),
        3 => Doc::Slots(inc),
        ENTRY => Doc::Entry(item_id((number, item))),
        5 => Doc::Item(item_id((number, item))),
        _ => Doc::Scan,
    };
    (at, doc)
}

const ENTRY: u64 = 4;

const SCAN: u64 = 6;

pub(super) const fn placed(place: Place) -> u32 {
    match place {
        Place::Own => 0,
        Place::Member(slot) => slot.saturating_add(1),
    }
}

pub(super) const fn place(placed: u32) -> Place {
    match placed.checked_sub(1) {
        None => Place::Own,
        Some(slot) => Place::Member(slot),
    }
}

const _: () = assert!(super::session::TOP < u32::MAX - 1);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Filed {
    key: u64,
    item: i64,
    stamp: u64,
    author: u32,
    tie: u64,
    rank: i64,
    place: u32,
    counter: i64,
}

const _: () = assert!(size_of::<Filed>() == 56);

impl Filed {
    const fn new((key, item): Key, (stamp, author, tie, rank): Rank, dot: Dot) -> Self {
        Self {
            key,
            item,
            stamp,
            author,
            tie,
            rank,
            place: placed(dot.place),
            counter: dot.counter,
        }
    }

    const fn key(&self) -> Key {
        (self.key, self.item)
    }

    const fn rank(&self) -> Rank {
        (self.stamp, self.author, self.tie, self.rank)
    }

    const fn dot(&self) -> Dot {
        Dot {
            place: place(self.place),
            counter: self.counter,
        }
    }
}

pub(super) const FIRST_RANK: Rank = (0, 0, 0, i64::MIN);
pub(super) const FIRST_DOT: Dot = Dot::own(i64::MIN);

struct Held {
    rank: Rank,
    reads: Vec<Key>,
    readings: Vec<(usize, Lookup)>,
}

impl Held {
    const fn new(rank: Rank) -> Self {
        Self {
            rank,
            reads: Vec::new(),
            readings: Vec::new(),
        }
    }
}

pub(super) type Unnoted = (Rank, Vec<(usize, Lookup)>);

#[derive(Default)]
pub(super) struct Readers {
    docs: BTreeSet<Filed>,
    held: FxHashMap<Dot, Held>,
    widest: Cell<u64>,
}

impl Readers {
    pub(super) fn clear(&mut self) {
        self.docs.clear();
        self.held.clear();
    }

    fn readers(&self, at: Key) -> impl Iterator<Item = (Rank, Dot)> + '_ {
        self.docs
            .range(Filed::new(at, FIRST_RANK, FIRST_DOT)..)
            .take_while(move |filed| filed.key() == at)
            .map(|filed| (filed.rank(), filed.dot()))
    }

    pub(super) fn reserve(&mut self, rank: Rank, dot: Dot, reads: usize, readings: usize) {
        if reads + readings > 0 {
            let held = self.held.entry(dot).or_insert_with(|| Held::new(rank));
            held.reads.reserve_exact(reads);
            held.readings.reserve_exact(readings);
        }
    }

    pub(super) fn note_reading(
        &mut self,
        rank: Rank,
        dot: Dot,
        at: usize,
        reading: Lookup,
    ) -> Option<(Rank, &(usize, Lookup))> {
        let held = self.held.entry(dot).or_insert_with(|| Held::new(rank));
        held.readings.push((at, reading));
        let rank = held.rank;
        held.readings.last().map(|read| (rank, read))
    }

    pub(super) fn note(&mut self, rank: Rank, dot: Dot, doc: Read) {
        let at = key(&doc);
        #[cfg(feature = "counters")]
        let holding = crate::Phase::enter("note: held");
        let held = self.held.entry(dot).or_insert_with(|| Held::new(rank));
        held.reads.push(at);
        #[cfg(feature = "counters")]
        drop(holding);
        #[cfg(feature = "counters")]
        let setting = crate::Phase::enter("note: docs set");
        self.docs.insert(Filed::new(at, rank, dot));
        #[cfg(feature = "counters")]
        drop(setting);
    }

    pub(super) fn unnote(&mut self, dot: Dot, out: &mut Vec<Read>) -> Option<Unnoted> {
        let Held {
            rank,
            reads,
            readings,
        } = self.held.remove(&dot)?;
        for &at in &reads {
            self.docs.remove(&Filed::new(at, rank, dot));
        }
        out.extend(reads.into_iter().map(read));
        Some((rank, readings))
    }

    pub(super) fn refile(&mut self, dot: Dot, rank: Rank) -> Option<(Rank, &[(usize, Lookup)])> {
        let held = self.held.get_mut(&dot)?;
        if held.rank == rank {
            return None;
        }
        let from = std::mem::replace(&mut held.rank, rank);
        for &at in &held.reads {
            if self.docs.remove(&Filed::new(at, from, dot)) {
                self.docs.insert(Filed::new(at, rank, dot));
            }
        }
        Some((from, held.readings.as_slice()))
    }

    #[cfg(feature = "counters")]
    pub(super) fn room(&self) -> Room {
        Room {
            capacity: self.held.capacity(),
            slot: size_of::<(Dot, Held)>(),
        }
    }

    pub(super) fn read(&self, doc: &Read) -> bool {
        self.readers(key(doc)).next().is_some()
    }

    pub(super) fn of<'a>(&'a self, doc: &Read) -> impl Iterator<Item = Dot> + 'a {
        self.readers(key(doc)).map(|(_, dot)| dot)
    }

    pub(super) fn above<'a>(
        &'a self,
        doc: &Read,
        low: Rank,
        high: Option<Rank>,
    ) -> impl Iterator<Item = Dot> + 'a {
        let at = key(doc);
        self.docs
            .range(Filed::new(at, low, FIRST_DOT)..)
            .take_while(move |filed| {
                filed.key() == at && high.is_none_or(|high| filed.rank() < high)
            })
            .map(Filed::dot)
    }

    pub(super) fn first(&self, doc: &Read) -> Option<Rank> {
        self.widest.set(self.widest.get().max(1));
        self.readers(key(doc)).next().map(|(rank, _)| rank)
    }

    pub(super) fn widest(&self) -> u64 {
        self.widest.take()
    }

    pub(super) fn reads(&self, dot: Dot) -> impl Iterator<Item = Read> + '_ {
        self.held
            .get(&dot)
            .into_iter()
            .flat_map(|held| held.reads.iter().copied().map(read))
    }

    pub(super) fn wrote(&self, dot: Dot) -> impl Iterator<Item = (Rank, usize, ItemId)> + '_ {
        self.held.get(&dot).into_iter().flat_map(|held| {
            held.readings
                .iter()
                .filter_map(move |(at, reading)| match reading {
                    Lookup::Item(id) => Some((held.rank, *at, *id)),
                    Lookup::Name(..) | Lookup::Scan => None,
                })
        })
    }

    pub(super) fn replace(
        &mut self,
        rank: Rank,
        dot: Dot,
        was: Read,
        now: impl IntoIterator<Item = Read>,
    ) {
        let Self { docs, held, .. } = self;
        let from = key(&was);
        let held = held.entry(dot).or_insert_with(|| Held::new(rank));
        docs.remove(&Filed::new(from, held.rank, dot));
        held.reads.retain(|read| *read != from);
        for read in now {
            let at = key(&read);
            if !held.reads.contains(&at) {
                held.reads.push(at);
            }
            docs.insert(Filed::new(at, held.rank, dot));
        }
    }

    pub(super) fn rename(&mut self, doc: &Read, read: Read) {
        let (from, to) = (key(doc), key(&read));
        let readers: Vec<(Rank, Dot)> = self.readers(from).collect();
        if readers.is_empty() {
            return;
        }
        for (rank, dot) in &readers {
            self.docs.remove(&Filed::new(from, *rank, *dot));
            let Some(held) = self.held.get_mut(dot) else {
                continue;
            };
            let reads = &mut held.reads;
            let present = reads.contains(&to);
            if let Some(i) = reads.iter().position(|each| *each == from) {
                if present {
                    reads.swap_remove(i);
                } else if let Some(each) = reads.get_mut(i) {
                    *each = to;
                }
            } else if !present {
                reads.push(to);
            }
        }
        self.docs.extend(
            readers
                .into_iter()
                .map(|(rank, dot)| Filed::new(to, rank, dot)),
        );
    }

    /// Every read of an item `id` renames put as the item it renames (docs/spec/sync/peers.yaml,
    /// Indexed); answers the reads it walked.
    pub(super) fn renamed(&mut self, id: &dyn Fn(ItemId) -> Option<ItemId>) -> usize {
        let Self { docs, held, .. } = self;
        let mut walked = 0;
        for (dot, held) in held.iter_mut() {
            walked += held.reads.len() + held.readings.len();
            for (_, reading) in &mut held.readings {
                if let Lookup::Item(item) = reading
                    && let Some(now) = id(*item)
                {
                    *item = now;
                }
            }
            for each in &mut held.reads {
                let (at, doc) = read(*each);
                let now = match doc {
                    Doc::Entry(item) => id(item).map(Doc::Entry),
                    Doc::Item(item) => id(item).map(Doc::Item),
                    _ => None,
                };
                let Some(now) = now else {
                    continue;
                };
                let (from, to) = (*each, key(&(at, now)));
                if docs.remove(&Filed::new(from, held.rank, *dot)) {
                    docs.insert(Filed::new(to, held.rank, *dot));
                }
                *each = to;
            }
        }
        walked
    }

    pub(super) fn also(&mut self, doc: &Read, read: Read) {
        let to = key(&read);
        let readers: Vec<(Rank, Dot)> = self.readers(key(doc)).collect();
        for (rank, dot) in readers {
            let Some(held) = self.held.get_mut(&dot) else {
                continue;
            };
            if held.reads.contains(&to) {
                continue;
            }
            held.reads.push(to);
            self.docs.insert(Filed::new(to, rank, dot));
        }
    }

    pub(super) fn take(&mut self, doc: &Read) -> Vec<Dot> {
        let at = key(doc);
        let readers: Vec<(Rank, Dot)> = self.readers(at).collect();
        for (rank, dot) in &readers {
            self.docs.remove(&Filed::new(at, *rank, *dot));
        }
        readers.into_iter().map(|(_, dot)| dot).collect()
    }
}
