//! A container's overrides or own-authored-delete marks (docs/spec/fields/conflicts.yaml, Branches),
//! by writer and then by the seq each was placed at: a branch reads only its writer's placed past
//! its floor, and expiry takes a writer's oldest, so neither costs what the other writers hold. A
//! clone shares the chunks (`Sorted`).
//!
//! A branch's floor is the fixpoint of lowering a pin to the least floor among the entries placed
//! past it (`floor`). Beside the entries it keeps each writer's suffix minima: the entries whose
//! floor is below every later one's, so the least floor past any seq is the first of them past
//! it, and each step of the fixpoint is one search, whatever the writer holds above the floor.

use crate::id::{Id, Writer};
use crate::shared::{Map as _, Sorted};

/// What a container holds per writer: its writer and the seq it was placed at.
pub trait Track: Copy {
    fn writer(&self) -> Writer;
    fn seq(&self) -> u64;
    /// The floor of the record that placed it.
    fn pin(&self) -> u64;
    /// The ids it carries or names, which no purge takes while it stands
    /// (docs/spec/fields/drops.yaml, Named).
    fn names(&self) -> [Option<Id>; 2];
    /// The same entry, its writer `writer`.
    #[must_use]
    fn with(self, writer: Writer) -> Self;
}

/// A writer, a seq, and the order the entry came in among that writer's at that seq.
type Key = (Writer, u64, u64);

#[derive(Clone, Debug)]
pub struct Held<T> {
    entries: Sorted<Key, T>,
    /// Each writer's suffix minima by `pin`: their pins rise with their keys.
    minima: Sorted<Key, T>,
    /// The ids the entries carry or name, each with how many do.
    named: Sorted<Id, u32>,
    len: usize,
    next: u64,
}

impl<T> Default for Held<T> {
    fn default() -> Self {
        Self {
            entries: Sorted::default(),
            minima: Sorted::default(),
            named: Sorted::default(),
            len: 0,
            next: 0,
        }
    }
}

impl<T: Track> Held<T> {
    /// The heap the entries hold beside the container's own size.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn heap(&self) -> usize {
        self.entries.heap() + self.minima.heap() + self.named.heap()
    }

    pub fn push(&mut self, held: T) {
        let writer = held.writer();
        let key = (writer, held.seq(), self.next);
        let newest = self
            .entries
            .range(Self::low(writer), Self::high(writer))
            .next_back();
        let last = newest.is_none_or(|entry| entry.0 < key);
        self.entries.insert(key, held);
        self.next += 1;
        self.len += 1;
        self.name(&held, 1);
        if last {
            loop {
                let top = self
                    .minima
                    .range(Self::low(writer), Self::high(writer))
                    .next_back()
                    .filter(|top| top.1.pin() >= held.pin())
                    .map(|top| top.0);
                let Some(top) = top else { break };
                self.minima.remove(&top, &top);
            }
            self.minima.insert(key, held);
        } else {
            self.minimize(writer);
        }
    }

    /// Count `held`'s names `by` more (`1`) or fewer (`-1`).
    fn name(&mut self, held: &T, by: i32) {
        for id in held.names().into_iter().flatten() {
            let count = self
                .named
                .below(&id)
                .filter(|(at, _)| *at == id)
                .map_or_default(|(_, count)| count);
            match count.checked_add_signed(by) {
                Some(0) | None => self.named.remove(&id, &id),
                Some(count) => self.named.insert(id, count),
            }
        }
    }

    /// Whether an entry carries or names any of the ids `first..first + len`.
    #[must_use]
    pub fn names(&self, first: &Id, len: u32) -> bool {
        len > 0
            && self
                .named
                .below(&first.add(len - 1))
                .is_some_and(|(at, _)| at >= *first)
    }

    const fn low(writer: Writer) -> Key {
        (writer, 0, 0)
    }

    const fn high(writer: Writer) -> Key {
        (writer, u64::MAX, u64::MAX)
    }

    /// Rebuild `writer`'s suffix minima from its entries.
    fn minimize(&mut self, writer: Writer) {
        self.minima.remove(&Self::low(writer), &Self::high(writer));
        let mut least = u64::MAX;
        let mut kept = Vec::new();
        for entry in self
            .entries
            .range(Self::low(writer), Self::high(writer))
            .rev()
        {
            if entry.1.pin() < least {
                least = entry.1.pin();
                kept.push(*entry);
            }
        }
        for (key, held) in kept.into_iter().rev() {
            self.minima.insert(key, held);
        }
    }

    /// The floor `writer`'s branch stands on for a record of floor `pin`: `pin` lowered to the
    /// least floor among its entries placed past it, until none placed past it is lower.
    #[must_use]
    pub fn floor(&self, writer: Writer, pin: u64) -> u64 {
        let mut floor = pin;
        while let Some(least) = self
            .minima
            .range((writer, floor.saturating_add(1), 0), Self::high(writer))
            .find(|entry| entry.0.1 > floor)
        {
            if least.1.pin() >= floor {
                break;
            }
            floor = least.1.pin();
        }
        floor
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Every entry, writer by writer, each writer's oldest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &T> + '_ {
        self.entries.all().map(|entry| &entry.1)
    }

    /// `writer`'s, oldest first.
    pub fn of(&self, writer: Writer) -> impl DoubleEndedIterator<Item = &T> + '_ {
        self.entries
            .range((writer, 0, 0), (writer, u64::MAX, u64::MAX))
            .map(|entry| &entry.1)
    }

    /// `writer`'s placed past `seq`, oldest first.
    pub fn after(&self, writer: Writer, seq: u64) -> impl DoubleEndedIterator<Item = &T> + '_ {
        self.entries
            .range(
                (writer, seq.saturating_add(1), 0),
                (writer, u64::MAX, u64::MAX),
            )
            .filter(move |entry| entry.0.1 > seq)
            .map(|entry| &entry.1)
    }

    /// Take out `writer`'s placed at or below `seq`, oldest first.
    pub fn take(&mut self, writer: Writer, seq: u64) -> Vec<T> {
        let (low, high) = (Self::low(writer), (writer, seq, u64::MAX));
        let out: Vec<T> = self.entries.range(low, high).map(|entry| entry.1).collect();
        if !out.is_empty() {
            self.entries.remove(&low, &high);
            self.minima.remove(&low, &high);
            self.len -= out.len();
            for held in &out {
                self.name(held, -1);
            }
        }
        out
    }

    /// Take out `writer`'s placed at exactly `seq`, in the order they came.
    pub fn take_at(&mut self, writer: Writer, seq: u64) -> Vec<T> {
        let (low, high) = ((writer, seq, 0), (writer, seq, u64::MAX));
        let out: Vec<T> = self.entries.range(low, high).map(|entry| entry.1).collect();
        if !out.is_empty() {
            self.entries.remove(&low, &high);
            self.len -= out.len();
            for held in &out {
                self.name(held, -1);
            }
            self.minimize(writer);
        }
        out
    }

    /// Every entry of `from` becomes `to`'s, in the order they held.
    pub fn rename(&mut self, from: Writer, to: Writer) {
        let moved = self.take(from, u64::MAX);
        if moved.is_empty() {
            return;
        }
        for held in moved {
            let held = held.with(to);
            self.entries.insert((to, held.seq(), self.next), held);
            self.next += 1;
            self.len += 1;
            self.name(&held, 1);
        }
        self.minimize(to);
    }
}

impl<T: Track> FromIterator<T> for Held<T> {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        let mut out = Self::default();
        let mut writers = std::collections::BTreeSet::new();
        for held in values {
            writers.insert(held.writer());
            out.entries
                .insert((held.writer(), held.seq(), out.next), held);
            out.next += 1;
            out.len += 1;
            out.name(&held, 1);
        }
        for writer in writers {
            out.minimize(writer);
        }
        out
    }
}

impl<'a, T: Track> IntoIterator for &'a Held<T> {
    type Item = &'a T;
    type IntoIter = Box<dyn Iterator<Item = &'a T> + 'a>;

    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}
