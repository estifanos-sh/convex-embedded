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
use sequence::chunk::key::{Minter, Who};

use super::containers::Rank;
use super::record::Dot;

type Read = (usize, Doc);

/// A read as the ordered sets key it: its container, its document's kind, and the document's
/// number or its item's id, each kind in one order.
type Key = (usize, u8, u64, i64);

fn key((at, doc): &Read) -> Key {
    let item = |tag: u8, id: &ItemId| {
        let (named, who) = match id.author.who {
            Who::Index(index) => (0, index),
            Who::Named(place) => (1, place),
        };
        let minter = u64::from(id.author.minter == Minter::Deployment);
        (
            *at,
            tag,
            (minter << 33) | (named << 32) | u64::from(who),
            id.counter,
        )
    };
    match doc {
        Doc::Chunk(inc) => (*at, 0, u64::from(*inc), 0),
        Doc::Ids(inc) => (*at, 1, u64::from(*inc), 0),
        Doc::Map(inc) => (*at, 2, u64::from(*inc), 0),
        Doc::Slots(inc) => (*at, 3, u64::from(*inc), 0),
        Doc::Entry(id) => item(4, id),
        Doc::Item(id) => item(5, id),
        Doc::Scan => (*at, 6, 0, 0),
    }
}

const FIRST_RANK: Rank = (0, 0, i64::MIN);
const FIRST_DOT: Dot = Dot::own(i64::MIN);

#[derive(Default)]
pub(super) struct Readers {
    docs: BTreeSet<(Key, Rank, Dot)>,
    placed: BTreeSet<(Key, u64, Dot)>,
    held: FxHashMap<Dot, (Rank, Vec<Read>)>,
    sequences: FxHashMap<Dot, u64>,
    widest: Cell<u64>,
}

impl Readers {
    pub(super) fn clear(&mut self) {
        self.docs.clear();
        self.placed.clear();
        self.held.clear();
        self.sequences.clear();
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

    /// Room for `reads` more reads of record `dot`, ranked `rank` when it read nothing yet, so its
    /// reads take one exact allocation.
    pub(super) fn reserve(&mut self, rank: Rank, dot: Dot, reads: usize) {
        if reads > 0 {
            self.held
                .entry(dot)
                .or_insert_with(|| (rank, Vec::new()))
                .1
                .reserve_exact(reads);
        }
    }

    /// Record `dot`, ranked `rank`, read `doc`; `placed` is the sequence of a record another
    /// member's frame placed.
    pub(super) fn note(&mut self, rank: Rank, dot: Dot, doc: Read, placed: Option<u64>) {
        let at = key(&doc);
        self.held
            .entry(dot)
            .or_insert_with(|| (rank, Vec::new()))
            .1
            .push(doc);
        self.docs.insert((at, rank, dot));
        if let Some(sequence) = placed {
            self.sequences.insert(dot, sequence);
            self.placed.insert((at, sequence, dot));
        }
    }

    /// What `dot` read, no longer kept.
    pub(super) fn unnote(&mut self, dot: Dot) -> Vec<Read> {
        let Some((rank, reads)) = self.held.remove(&dot) else {
            return Vec::new();
        };
        let sequence = self.sequences.remove(&dot);
        for doc in &reads {
            let at = key(doc);
            self.docs.remove(&(at, rank, dot));
            if let Some(sequence) = sequence {
                self.placed.remove(&(at, sequence, dot));
            }
        }
        reads
    }

    /// `dot` ranks `rank` from now on.
    pub(super) fn refile(&mut self, dot: Dot, rank: Rank) {
        let Some((was, reads)) = self.held.get_mut(&dot) else {
            return;
        };
        if *was == rank {
            return;
        }
        let from = std::mem::replace(was, rank);
        for doc in reads.iter() {
            let at = key(doc);
            if self.docs.remove(&(at, from, dot)) {
                self.docs.insert((at, rank, dot));
            }
        }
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

    /// The records another member's frame placed that read `doc`, below sequence `seen`, in the
    /// order of their sequences: a false answer looks at none.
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
        self.held.get(&dot).map(|(_, reads)| reads.as_slice())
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
        let from = key(&was);
        self.docs.remove(&(
            from,
            self.held.get(&dot).map_or(rank, |(held, _)| *held),
            dot,
        ));
        let sequence = self.sequences.get(&dot).copied().or(placed);
        if let Some(sequence) = sequence {
            self.placed.remove(&(from, sequence, dot));
            self.sequences.insert(dot, sequence);
        }
        let (rank, reads) = self.held.entry(dot).or_insert((rank, Vec::new()));
        reads.retain(|read| *read != was);
        for read in now {
            let at = key(&read);
            if !reads.contains(&read) {
                reads.push(read);
            }
            self.docs.insert((at, *rank, dot));
            if let Some(sequence) = sequence {
                self.placed.insert((at, sequence, dot));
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
            let Some((_, reads)) = self.held.get_mut(dot) else {
                continue;
            };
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
            self.placed.insert((to, sequence, dot));
        }
    }

    /// Every read of an item `id` renames put as the item it renames (docs/spec/sync/peers.yaml,
    /// Indexed); answers the reads it walked.
    pub(super) fn renamed(&mut self, id: &dyn Fn(ItemId) -> Option<ItemId>) -> usize {
        let Self {
            docs,
            placed,
            held,
            sequences,
            ..
        } = self;
        let mut walked = 0;
        for (dot, (rank, reads)) in held.iter_mut() {
            walked += reads.len();
            for read in reads.iter_mut() {
                let now = match read.1 {
                    Doc::Entry(item) => id(item).map(Doc::Entry),
                    Doc::Item(item) => id(item).map(Doc::Item),
                    _ => None,
                };
                let Some(now) = now else {
                    continue;
                };
                let (from, to) = (key(read), key(&(read.0, now)));
                if docs.remove(&(from, *rank, *dot)) {
                    docs.insert((to, *rank, *dot));
                }
                if let Some(sequence) = sequences.get(dot)
                    && placed.remove(&(from, *sequence, *dot))
                {
                    placed.insert((to, *sequence, *dot));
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
            let Some((_, reads)) = self.held.get_mut(&dot) else {
                continue;
            };
            if reads.contains(&read) {
                continue;
            }
            reads.push(read);
            self.docs.insert((to, rank, dot));
            if let Some(sequence) = self.sequences.get(&dot) {
                self.placed.insert((to, *sequence, dot));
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
