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
use super::fine::{Reading, WRITER_BITS, item_key};
use super::record::Dot;

type Read = (usize, Doc);

/// A read as the ordered sets key it: its container; its document's kind in the top byte over the
/// document's number or its item's writer, which an item key holds below [`WRITER_BITS`] and a
/// number below bit 32; and its item's counter. Each kind is one range in one order.
type Key = (usize, u64, i64);

/// The bit a [`Key`]'s kind starts at.
const KIND: u32 = 56;

const _: () = assert!(WRITER_BITS <= KIND && SCAN < 1 << (u64::BITS - KIND));

const fn kinded(kind: u64, number: u64) -> u64 {
    (kind << KIND) | number
}

fn numbered(at: usize, kind: u64, number: u32) -> Key {
    (at, kinded(kind, u64::from(number)), 0)
}

fn key((at, doc): &Read) -> Key {
    let item = |kind: u64, id: &ItemId| {
        let (who, counter) = item_key(id);
        (*at, kinded(kind, who), counter)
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

/// The kind of an item's entry read in a [`Key`]: the one read a placed record's sequence is
/// looked up by ([`Readers::placed_below`]).
const ENTRY: u64 = 4;

/// The kind of a [`Key`] for a scan, the last kind.
const SCAN: u64 = 6;

/// Whether `key` is an item's entry's.
const fn entry(key: &Key) -> bool {
    key.1 >> KIND == ENTRY
}

pub(super) const FIRST_RANK: Rank = (0, 0, i64::MIN);
pub(super) const FIRST_DOT: Dot = Dot::own(i64::MIN);

/// One record's reads: the rank it holds, the sequence another member's frame placed it at, the
/// documents it read, and the reads of its keyed names and items the fine index files.
struct Held {
    rank: Rank,
    placed: Option<u64>,
    reads: Vec<Read>,
    readings: Vec<(usize, Reading)>,
}

impl Held {
    const fn new(rank: Rank) -> Self {
        Self {
            rank,
            placed: None,
            reads: Vec::new(),
            readings: Vec::new(),
        }
    }
}

/// What a record read, no longer kept: the rank its reads were filed at, its documents, and its
/// fine index's reads.
pub(super) type Unnoted = (Rank, Vec<Read>, Vec<(usize, Reading)>);

/// `placed` keys only item entries: the one read [`Readers::placed_below`] answers for.
#[derive(Default)]
pub(super) struct Readers {
    docs: BTreeSet<(Key, Rank, Dot)>,
    placed: BTreeSet<(Key, u64, Dot)>,
    held: FxHashMap<Dot, Held>,
    widest: Cell<u64>,
}

impl Readers {
    pub(super) fn clear(&mut self) {
        self.docs.clear();
        self.placed.clear();
        self.held.clear();
    }

    fn readers(&self, at: Key) -> impl Iterator<Item = &(Key, Rank, Dot)> + '_ {
        self.docs
            .range((at, FIRST_RANK, FIRST_DOT)..)
            .take_while(move |(of, _, _)| *of == at)
    }

    fn placings(&self, at: Key) -> impl Iterator<Item = &(Key, u64, Dot)> + '_ {
        self.placed
            .range((at, 0, FIRST_DOT)..)
            .take_while(move |(of, _, _)| *of == at)
    }

    /// Room for `reads` more documents and `readings` more fine reads of record `dot`, ranked
    /// `rank` when it read nothing yet, so its reads take one exact allocation each.
    pub(super) fn reserve(&mut self, rank: Rank, dot: Dot, reads: usize, readings: usize) {
        if reads + readings > 0 {
            let held = self.held.entry(dot).or_insert_with(|| Held::new(rank));
            held.reads.reserve_exact(reads);
            held.readings.reserve_exact(readings);
        }
    }

    /// Record `dot`, ranked `rank` when it read nothing yet, read `reading` of container `at`;
    /// answers the rank the fine index files it at.
    pub(super) fn note_reading(
        &mut self,
        rank: Rank,
        dot: Dot,
        at: usize,
        reading: Reading,
    ) -> Option<(Rank, &(usize, Reading))> {
        let held = self.held.entry(dot).or_insert_with(|| Held::new(rank));
        held.readings.push((at, reading));
        let rank = held.rank;
        held.readings.last().map(|read| (rank, read))
    }

    /// Record `dot`, ranked `rank`, read `doc`; `placed` is the sequence of a record another
    /// member's frame placed.
    pub(super) fn note(&mut self, rank: Rank, dot: Dot, doc: Read, placed: Option<u64>) {
        let at = key(&doc);
        let held = self.held.entry(dot).or_insert_with(|| Held::new(rank));
        held.reads.push(doc);
        self.docs.insert((at, rank, dot));
        if let Some(sequence) = placed {
            held.placed = Some(sequence);
            if entry(&at) {
                self.placed.insert((at, sequence, dot));
            }
        }
    }

    /// What `dot` read, no longer kept.
    pub(super) fn unnote(&mut self, dot: Dot) -> Option<Unnoted> {
        let Held {
            rank,
            placed,
            reads,
            readings,
        } = self.held.remove(&dot)?;
        for doc in &reads {
            let at = key(doc);
            self.docs.remove(&(at, rank, dot));
            if let Some(sequence) = placed {
                self.placed.remove(&(at, sequence, dot));
            }
        }
        Some((rank, reads, readings))
    }

    /// `dot` ranks `rank` from now on; answers the rank it held and its fine reads, which the fine
    /// index files again, when it moved.
    pub(super) fn refile(&mut self, dot: Dot, rank: Rank) -> Option<(Rank, &[(usize, Reading)])> {
        let held = self.held.get_mut(&dot)?;
        if held.rank == rank {
            return None;
        }
        let from = std::mem::replace(&mut held.rank, rank);
        for doc in &held.reads {
            let at = key(doc);
            if self.docs.remove(&(at, from, dot)) {
                self.docs.insert((at, rank, dot));
            }
        }
        Some((from, held.readings.as_slice()))
    }

    pub(super) fn dots(&self) -> Vec<Dot> {
        self.held.keys().copied().collect()
    }

    /// Whether any record read `doc`.
    pub(super) fn read(&self, doc: &Read) -> bool {
        self.readers(key(doc)).next().is_some()
    }

    /// The records that read `doc`.
    pub(super) fn of<'a>(&'a self, doc: &Read) -> impl Iterator<Item = Dot> + 'a {
        self.readers(key(doc)).map(|(_, _, dot)| *dot)
    }

    /// The records that read `doc` ranked from `low`, below `high` when one is given.
    pub(super) fn above<'a>(
        &'a self,
        doc: &Read,
        low: Rank,
        high: Option<Rank>,
    ) -> impl Iterator<Item = Dot> + 'a {
        let at = key(doc);
        self.docs
            .range((at, low, FIRST_DOT)..)
            .take_while(move |(of, rank, _)| *of == at && high.is_none_or(|high| *rank < high))
            .map(|(_, _, dot)| *dot)
    }

    /// The records another member's frame placed that read item entry `doc`, below sequence
    /// `seen`, in the order of their sequences: a false answer looks at none.
    pub(super) fn placed_below<'a>(
        &'a self,
        doc: &Read,
        seen: u64,
    ) -> impl Iterator<Item = Dot> + 'a {
        self.placings(key(doc))
            .take_while(move |(_, sequence, _)| *sequence < seen)
            .map(|(_, _, dot)| *dot)
    }

    /// The least rank among the records that read `doc`.
    pub(super) fn first(&self, doc: &Read) -> Option<Rank> {
        self.widest.set(self.widest.get().max(1));
        self.readers(key(doc)).next().map(|(_, rank, _)| *rank)
    }

    /// The most readers one lookup of a first reader looked at since the last call: one, the head
    /// of the ordered set.
    pub(super) fn widest(&self) -> u64 {
        self.widest.take()
    }

    /// What `dot` read.
    pub(super) fn reads(&self, dot: Dot) -> Option<&[Read]> {
        self.held.get(&dot).map(|held| held.reads.as_slice())
    }

    /// The item entries record `dot`'s fold wrote, by container, at the rank it holds.
    pub(super) fn wrote(&self, dot: Dot) -> impl Iterator<Item = (Rank, usize, ItemId)> + '_ {
        self.held.get(&dot).into_iter().flat_map(|held| {
            held.readings
                .iter()
                .filter_map(move |(at, reading)| match reading {
                    Reading::Item(id) => Some((held.rank, *at, *id)),
                    Reading::Name(..) | Reading::Scan => None,
                })
        })
    }

    /// `dot`, which `rank` ranks when it read nothing yet, reads each of `now` in place of `was`.
    pub(super) fn replace(
        &mut self,
        rank: Rank,
        dot: Dot,
        placed: Option<u64>,
        was: Read,
        now: impl IntoIterator<Item = Read>,
    ) {
        let Self {
            docs,
            placed: placings,
            held,
            ..
        } = self;
        let from = key(&was);
        let held = held.entry(dot).or_insert_with(|| Held::new(rank));
        docs.remove(&(from, held.rank, dot));
        let sequence = held.placed.or(placed);
        held.placed = sequence;
        if let Some(sequence) = sequence {
            placings.remove(&(from, sequence, dot));
        }
        held.reads.retain(|read| *read != was);
        for read in now {
            let at = key(&read);
            if !held.reads.contains(&read) {
                held.reads.push(read);
            }
            docs.insert((at, held.rank, dot));
            if let Some(sequence) = sequence
                && entry(&at)
            {
                placings.insert((at, sequence, dot));
            }
        }
    }

    /// Every record that read `doc` reads `read` in its place.
    pub(super) fn rename(&mut self, doc: &Read, read: Read) {
        let (from, to) = (key(doc), key(&read));
        let readers: Vec<(Rank, Dot)> = self
            .readers(from)
            .map(|(_, rank, dot)| (*rank, *dot))
            .collect();
        if readers.is_empty() {
            return;
        }
        for (rank, dot) in &readers {
            self.docs.remove(&(from, *rank, *dot));
            let Some(held) = self.held.get_mut(dot) else {
                continue;
            };
            let reads = &mut held.reads;
            let present = reads.contains(&read);
            if let Some(i) = reads.iter().position(|each| each == doc) {
                if present {
                    reads.swap_remove(i);
                } else if let Some(each) = reads.get_mut(i) {
                    *each = read;
                }
            } else if !present {
                reads.push(read);
            }
        }
        self.docs
            .extend(readers.into_iter().map(|(rank, dot)| (to, rank, dot)));
        let placed: Vec<(u64, Dot)> = self
            .placings(from)
            .map(|(_, sequence, dot)| (*sequence, *dot))
            .collect();
        for (sequence, dot) in placed {
            self.placed.remove(&(from, sequence, dot));
            if entry(&to) {
                self.placed.insert((to, sequence, dot));
            }
        }
    }

    /// Every read of an item `id` renames put as the item it renames (docs/spec/sync/peers.yaml,
    /// Indexed); answers the reads it walked.
    pub(super) fn renamed(&mut self, id: &dyn Fn(ItemId) -> Option<ItemId>) -> usize {
        let Self {
            docs, placed, held, ..
        } = self;
        let mut walked = 0;
        for (dot, held) in held.iter_mut() {
            walked += held.reads.len() + held.readings.len();
            for (_, reading) in &mut held.readings {
                if let Reading::Item(item) = reading
                    && let Some(now) = id(*item)
                {
                    *item = now;
                }
            }
            for read in &mut held.reads {
                let now = match read.1 {
                    Doc::Entry(item) => id(item).map(Doc::Entry),
                    Doc::Item(item) => id(item).map(Doc::Item),
                    _ => None,
                };
                let Some(now) = now else {
                    continue;
                };
                let (from, to) = (key(read), key(&(read.0, now)));
                if docs.remove(&(from, held.rank, *dot)) {
                    docs.insert((to, held.rank, *dot));
                }
                if let Some(sequence) = held.placed
                    && placed.remove(&(from, sequence, *dot))
                {
                    placed.insert((to, sequence, *dot));
                }
                read.1 = now;
            }
        }
        walked
    }

    /// Every record that read `doc` reads `read` too.
    pub(super) fn also(&mut self, doc: &Read, read: Read) {
        let to = key(&read);
        let readers: Vec<(Rank, Dot)> = self
            .readers(key(doc))
            .map(|(_, rank, dot)| (*rank, *dot))
            .collect();
        for (rank, dot) in readers {
            let Some(held) = self.held.get_mut(&dot) else {
                continue;
            };
            if held.reads.contains(&read) {
                continue;
            }
            held.reads.push(read);
            self.docs.insert((to, rank, dot));
            if let Some(sequence) = held.placed
                && entry(&to)
            {
                self.placed.insert((to, sequence, dot));
            }
        }
    }

    /// The records that read `doc`, no longer kept as its readers.
    pub(super) fn take(&mut self, doc: &Read) -> Vec<Dot> {
        let at = key(doc);
        let placed: Vec<(u64, Dot)> = self
            .placings(at)
            .map(|(_, sequence, dot)| (*sequence, *dot))
            .collect();
        for (sequence, dot) in placed {
            self.placed.remove(&(at, sequence, dot));
        }
        let readers: Vec<(Rank, Dot)> = self
            .readers(at)
            .map(|(_, rank, dot)| (*rank, *dot))
            .collect();
        for (rank, dot) in &readers {
            self.docs.remove(&(at, *rank, *dot));
        }
        readers.into_iter().map(|(_, dot)| dot).collect()
    }
}
