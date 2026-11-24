//! The documents each pending record's fold read, by container, and the records that read each
//! one in the order of their ranks: the first reader of a document above a rank is the head of an
//! ordered set, so a landing that touches a document many pending records read does not walk them
//! (docs/spec/principles.yaml, Cost).

use std::cell::Cell;
use std::collections::BTreeSet;

use rustc_hash::FxHashMap;
use sequence::chunk::fold::Doc;

use super::containers::Rank;
use super::record::Dot;

type Read = (usize, Doc);

#[derive(Default)]
pub(super) struct Readers {
    docs: FxHashMap<Read, BTreeSet<(Rank, Dot)>>,
    placed: FxHashMap<Read, BTreeSet<(u64, Dot)>>,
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

    /// Record `dot`, ranked `rank`, read `doc`; `placed` is the sequence of a record another
    /// member's frame placed.
    pub(super) fn note(&mut self, rank: Rank, dot: Dot, doc: Read, placed: Option<u64>) {
        self.held
            .entry(dot)
            .or_insert((rank, Vec::new()))
            .1
            .push(doc);
        self.docs.entry(doc).or_default().insert((rank, dot));
        if let Some(sequence) = placed {
            self.sequences.insert(dot, sequence);
            self.placed.entry(doc).or_default().insert((sequence, dot));
        }
    }

    /// What `dot` read, no longer kept.
    pub(super) fn unnote(&mut self, dot: Dot) -> Vec<Read> {
        let Some((rank, reads)) = self.held.remove(&dot) else {
            return Vec::new();
        };
        let sequence = self.sequences.remove(&dot);
        for doc in &reads {
            if let Some(readers) = self.docs.get_mut(doc) {
                readers.remove(&(rank, dot));
                if readers.is_empty() {
                    self.docs.remove(doc);
                }
            }
            if let Some(sequence) = sequence
                && let Some(readers) = self.placed.get_mut(doc)
            {
                readers.remove(&(sequence, dot));
                if readers.is_empty() {
                    self.placed.remove(doc);
                }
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
            if let Some(readers) = self.docs.get_mut(doc) {
                readers.remove(&(from, dot));
                readers.insert((rank, dot));
            }
        }
    }

    pub(super) fn dots(&self) -> Vec<Dot> {
        self.held.keys().copied().collect()
    }

    /// Whether any record read `doc`.
    pub(super) fn read(&self, doc: &Read) -> bool {
        self.docs.contains_key(doc)
    }

    /// The records that read `doc`.
    pub(super) fn of<'a>(&'a self, doc: &Read) -> impl Iterator<Item = Dot> + 'a {
        self.docs
            .get(doc)
            .into_iter()
            .flat_map(|readers| readers.iter().map(|(_, dot)| *dot))
    }

    /// The records another member's frame placed that read `doc`, below sequence `seen`, in the
    /// order of their sequences: a false answer looks at none.
    pub(super) fn placed_below<'a>(
        &'a self,
        doc: &Read,
        seen: u64,
    ) -> impl Iterator<Item = Dot> + 'a {
        self.placed.get(doc).into_iter().flat_map(move |readers| {
            readers
                .range(..(seen, Dot::own(i64::MIN)))
                .map(|(_, dot)| *dot)
        })
    }

    /// The least rank among the records that read `doc`.
    pub(super) fn first(&self, doc: &Read) -> Option<Rank> {
        self.widest.set(self.widest.get().max(1));
        self.docs
            .get(doc)
            .and_then(BTreeSet::first)
            .map(|(rank, _)| *rank)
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
        if let Some(readers) = self.docs.get_mut(&was) {
            readers.remove(&(self.held.get(&dot).map_or(rank, |(held, _)| *held), dot));
            if readers.is_empty() {
                self.docs.remove(&was);
            }
        }
        let sequence = self.sequences.get(&dot).copied().or(placed);
        if let Some(sequence) = sequence {
            if let Some(readers) = self.placed.get_mut(&was) {
                readers.remove(&(sequence, dot));
                if readers.is_empty() {
                    self.placed.remove(&was);
                }
            }
            self.sequences.insert(dot, sequence);
        }
        let (rank, reads) = self.held.entry(dot).or_insert((rank, Vec::new()));
        reads.retain(|read| *read != was);
        for read in now {
            if !reads.contains(&read) {
                reads.push(read);
            }
            self.docs.entry(read).or_default().insert((*rank, dot));
            if let Some(sequence) = sequence {
                self.placed.entry(read).or_default().insert((sequence, dot));
            }
        }
    }

    /// Every record that read `doc` reads `read` in its place.
    pub(super) fn rename(&mut self, doc: &Read, read: Read) {
        let Some(readers) = self.docs.remove(doc) else {
            return;
        };
        for (_, dot) in &readers {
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
        self.docs.entry(read).or_default().extend(readers);
        if let Some(moved) = self.placed.remove(doc) {
            self.placed.entry(read).or_default().extend(moved);
        }
    }

    /// The records that read `doc`, no longer kept as its readers.
    pub(super) fn take(&mut self, doc: &Read) -> Vec<Dot> {
        self.placed.remove(doc);
        self.docs.remove(doc).map_or_else(Vec::new, |readers| {
            readers.into_iter().map(|(_, dot)| dot).collect()
        })
    }
}
