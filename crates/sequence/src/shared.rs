//! Where a run tree keeps its slots and its index (`Layout`): in containers a clone shares, for a
//! field's trees: a clone costs one count, and a write copies only the path to the chunk, the
//! chunk and the element it changes while another clone still holds them, changing them in place
//! otherwise (`Arc::make_mut` all the way down). The chunks lie in a `Dir`, so the path is a
//! logarithm of the chunks, never every one.

use std::ops::{Index, IndexMut};
use std::sync::Arc;

use crate::dir::Dir;

/// The counts an `Arc` allocation holds beside its value.
#[cfg(feature = "counters")]
pub const ARC: usize = 2 * size_of::<usize>();

/// A tree's slots, by handle.
pub trait Slab<T>: Clone + Default + Index<usize, Output = T> + IndexMut<usize> {
    /// A slab of `value` alone, holding room for no more.
    fn one(value: T) -> Self;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The heap the slots hold beside what each owns.
    #[cfg(feature = "counters")]
    fn heap(&self) -> usize;
    fn set(&mut self, index: usize, value: T);
    /// Append `value`; answers its index.
    fn push(&mut self, value: T) -> usize;
    /// The elements in order.
    fn all<'a>(&'a self) -> impl Iterator<Item = &'a T>
    where
        T: 'a;
}

/// A tree's index: ordered keys to handles.
pub trait Map<K, V>: Clone + Default {
    /// The heap the map holds.
    #[cfg(feature = "counters")]
    fn heap(&self) -> usize;
    /// The entry with the greatest key at or below `key`.
    fn below(&self, key: &K) -> Option<(K, V)>;
    fn insert(&mut self, key: K, value: V);
    /// Set every entry with a key in `low..=high` to `value`.
    fn assign(&mut self, low: &K, high: &K, value: V);
    /// Remove every entry with a key in `low..=high`.
    fn remove(&mut self, low: &K, high: &K);
}

/// Where a tree keeps its slots and its index.
pub trait Layout {
    type Slab<T: Clone>: Slab<T>;
    type Map<K: Ord + Copy, V: Copy>: Map<K, V>;
}

/// A tree its clones share.
#[derive(Clone, Copy, Debug)]
pub struct Shared;

impl Layout for Shared {
    type Slab<T: Clone> = Slots<T>;
    type Map<K: Ord + Copy, V: Copy> = Sorted<K, V>;
}

/// Elements a chunk holds.
const CHUNK: usize = 64;

/// A chunk of elements a clone shares.
type Chunk<T> = Arc<Vec<T>>;

/// A vector of slots, each element behind its own count, in chunks behind theirs.
#[derive(Clone, Debug)]
pub struct Slots<T> {
    chunks: Dir<Chunk<Arc<T>>>,
    len: usize,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self {
            chunks: Dir::default(),
            len: 0,
        }
    }
}

impl<T: Clone> Slots<T> {
    fn get(&self, index: usize) -> &T {
        &self.chunks.at(index / CHUNK)[index % CHUNK]
    }

    fn get_mut(&mut self, index: usize) -> &mut T {
        let chunk = Arc::make_mut(self.chunks.at_mut(index / CHUNK));
        Arc::make_mut(&mut chunk[index % CHUNK])
    }
}

impl<T: Clone> Slab<T> for Slots<T> {
    fn one(value: T) -> Self {
        let mut out = Self::default();
        out.push(value);
        out
    }

    fn len(&self) -> usize {
        self.len
    }

    /// Every element behind its count, and the chunks that list them.
    #[cfg(feature = "counters")]
    fn heap(&self) -> usize {
        self.len * (ARC + size_of::<T>() + size_of::<Arc<T>>())
            + self.len.div_ceil(CHUNK) * (ARC + size_of::<Vec<Arc<T>>>())
            + self.chunks.heap()
    }

    /// In place where no clone holds the element, else behind a count of its own.
    fn set(&mut self, index: usize, value: T) {
        let slot = &mut Arc::make_mut(self.chunks.at_mut(index / CHUNK))[index % CHUNK];
        match Arc::get_mut(slot) {
            Some(held) => *held = value,
            None => *slot = Arc::new(value),
        }
    }

    fn push(&mut self, value: T) -> usize {
        if self.len.is_multiple_of(CHUNK) {
            self.chunks.push(Arc::new(Vec::new()));
        }
        Arc::make_mut(self.chunks.at_mut(self.len / CHUNK)).push(Arc::new(value));
        self.len += 1;
        self.len - 1
    }

    fn all<'a>(&'a self) -> impl Iterator<Item = &'a T>
    where
        T: 'a,
    {
        self.chunks
            .iter()
            .flat_map(|chunk| chunk.iter().map(AsRef::as_ref))
    }
}

impl<T: Clone> std::ops::Index<usize> for Slots<T> {
    type Output = T;

    fn index(&self, index: usize) -> &T {
        self.get(index)
    }
}

impl<T: Clone> std::ops::IndexMut<usize> for Slots<T> {
    fn index_mut(&mut self, index: usize) -> &mut T {
        self.get_mut(index)
    }
}

impl<T: Clone> FromIterator<T> for Slots<T> {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        let mut out = Self::default();
        for value in values {
            out.push(value);
        }
        out
    }
}

/// Room for one more entry in a chunk: grown as one vector does, but never past the one entry
/// more than twice [`CHUNK`] that splits it. The tail a split cuts keeps that room, for keys
/// minted in order land in the last chunk, and a tail cut exact would be copied at its next
/// insert.
fn room<E>(chunk: &mut Vec<E>) {
    if chunk.len() < chunk.capacity() {
        return;
    }
    if chunk.capacity() * 2 <= 2 * CHUNK + 1 {
        chunk.reserve(1);
    } else {
        chunk.reserve_exact((2 * CHUNK + 1).max(chunk.len() + 1) - chunk.len());
    }
}

/// A sorted map, its entries in sorted chunks behind their counts, the chunks in key order.
#[derive(Clone, Debug)]
pub struct Sorted<K, V> {
    chunks: Dir<Chunk<(K, V)>>,
    len: usize,
}

impl<K, V> Default for Sorted<K, V> {
    fn default() -> Self {
        Self {
            chunks: Dir::default(),
            len: 0,
        }
    }
}

impl<K: Ord + Copy, V: Copy> Sorted<K, V> {
    /// How many entries it holds.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The chunk an entry for `key` belongs in: the last whose first key is at or below it, the
    /// first when none is.
    fn chunk(&self, key: &K) -> usize {
        self.chunks
            .partition_point(&|chunk| chunk.first().is_some_and(|entry| entry.0 <= *key))
            .saturating_sub(1)
    }

    /// The entries with a key in `low..=high`, in key order: the chunks they lie in, each sliced
    /// by a binary search.
    pub fn range(&self, low: K, high: K) -> impl DoubleEndedIterator<Item = &(K, V)> + '_ {
        let (first, last) = (self.chunk(&low), self.chunk(&high));
        (first..=last)
            .filter_map(|at| self.chunks.get(at))
            .flat_map(move |chunk| {
                let from = chunk.partition_point(|entry| entry.0 < low);
                let to = chunk.partition_point(|entry| entry.0 <= high);
                chunk.get(from..to).unwrap_or_default()
            })
    }

    /// Every entry, in key order.
    pub fn all(&self) -> impl DoubleEndedIterator<Item = &(K, V)> + '_ {
        self.chunks.iter().flat_map(|chunk| chunk.iter())
    }
}

impl<K: Ord + Copy, V: Copy> Map<K, V> for Sorted<K, V> {
    /// Its entries, the chunks that hold them and the directory of the chunks.
    #[cfg(feature = "counters")]
    fn heap(&self) -> usize {
        self.len * size_of::<(K, V)>()
            + self.chunks.len() * (ARC + size_of::<Vec<(K, V)>>())
            + self.chunks.heap()
    }

    fn below(&self, key: &K) -> Option<(K, V)> {
        let at = self
            .chunks
            .partition_point(&|chunk| chunk.first().is_some_and(|entry| entry.0 <= *key))
            .checked_sub(1)?;
        let chunk = self.chunks.get(at)?;
        let index = chunk
            .partition_point(|entry| entry.0 <= *key)
            .checked_sub(1)?;
        Some(chunk[index])
    }

    fn insert(&mut self, key: K, value: V) {
        if self.chunks.is_empty() {
            self.chunks.push(Arc::new(vec![(key, value)]));
            self.len += 1;
            return;
        }
        let at = self.chunk(&key);
        let chunk = Arc::make_mut(self.chunks.at_mut(at));
        match chunk.binary_search_by(|entry| entry.0.cmp(&key)) {
            Ok(index) => chunk[index].1 = value,
            Err(index) => {
                room(chunk);
                chunk.insert(index, (key, value));
                self.len += 1;
            }
        }
        if chunk.len() > 2 * CHUNK {
            let mut tail = Vec::with_capacity(chunk.capacity().min(2 * CHUNK + 1));
            tail.extend(chunk.drain(CHUNK..));
            self.chunks.insert(at + 1, Arc::new(tail));
        }
    }

    fn assign(&mut self, low: &K, high: &K, value: V) {
        let first = self.chunk(low);
        for at in first..self.chunks.len() {
            let chunk = self.chunks.at(at);
            if chunk.first().is_some_and(|entry| entry.0 > *high) {
                break;
            }
            if !chunk
                .iter()
                .any(|entry| entry.0 >= *low && entry.0 <= *high)
            {
                continue;
            }
            for entry in Arc::make_mut(self.chunks.at_mut(at)) {
                if entry.0 >= *low && entry.0 <= *high {
                    entry.1 = value;
                }
            }
        }
    }

    fn remove(&mut self, low: &K, high: &K) {
        let first = self.chunk(low);
        let mut at = first;
        while at < self.chunks.len() {
            let chunk = self.chunks.at(at);
            if chunk.first().is_some_and(|entry| entry.0 > *high) {
                break;
            }
            if !chunk
                .iter()
                .any(|entry| entry.0 >= *low && entry.0 <= *high)
            {
                at += 1;
                continue;
            }
            let chunk = Arc::make_mut(self.chunks.at_mut(at));
            let before = chunk.len();
            chunk.retain(|entry| entry.0 < *low || entry.0 > *high);
            self.len -= before - chunk.len();
            if chunk.is_empty() {
                self.chunks.remove(at);
            } else {
                at += 1;
            }
        }
    }
}
