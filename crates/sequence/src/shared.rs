//! Where a run tree keeps its slots and its index (`Layout`): plainly, for a tree no version
//! shares (the walker's, built and dropped by one replay), or in containers a clone shares, for a
//! field's trees: a clone costs one count, and a write copies only the chunk and the element it
//! changes while another clone still holds them, changing them in place otherwise
//! (`Arc::make_mut` all the way down).

use std::collections::BTreeMap;
use std::ops::{Index, IndexMut};
use std::sync::Arc;

/// A tree's slots, by handle.
pub trait Slab<T>: Clone + Default + Index<usize, Output = T> + IndexMut<usize> {
    /// A slab of `value` alone, holding room for no more.
    fn one(value: T) -> Self;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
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

/// A tree no clone shares.
#[derive(Clone, Copy, Debug)]
pub struct Plain;

/// A tree its clones share.
#[derive(Clone, Copy, Debug)]
pub struct Shared;

impl Layout for Plain {
    type Slab<T: Clone> = Vec<T>;
    type Map<K: Ord + Copy, V: Copy> = BTreeMap<K, V>;
}

impl Layout for Shared {
    type Slab<T: Clone> = Slots<T>;
    type Map<K: Ord + Copy, V: Copy> = Sorted<K, V>;
}

impl<T: Clone> Slab<T> for Vec<T> {
    fn one(value: T) -> Self {
        vec![value]
    }

    fn len(&self) -> usize {
        Self::len(self)
    }

    fn set(&mut self, index: usize, value: T) {
        self[index] = value;
    }

    fn push(&mut self, value: T) -> usize {
        Self::push(self, value);
        Self::len(self) - 1
    }

    fn all<'a>(&'a self) -> impl Iterator<Item = &'a T>
    where
        T: 'a,
    {
        self.as_slice().iter()
    }
}

impl<K: Ord + Copy, V: Copy> Map<K, V> for BTreeMap<K, V> {
    fn below(&self, key: &K) -> Option<(K, V)> {
        self.range(..=*key)
            .next_back()
            .map(|(key, value)| (*key, *value))
    }

    fn insert(&mut self, key: K, value: V) {
        Self::insert(self, key, value);
    }

    fn assign(&mut self, low: &K, high: &K, value: V) {
        for (_, held) in self.range_mut(*low..=*high) {
            *held = value;
        }
    }

    fn remove(&mut self, low: &K, high: &K) {
        let gone: Vec<K> = self.range(*low..=*high).map(|(key, _)| *key).collect();
        for key in gone {
            Self::remove(self, &key);
        }
    }
}

/// Elements a chunk holds.
const CHUNK: usize = 64;

/// A chunk of elements a clone shares.
type Chunk<T> = Arc<Vec<T>>;

/// A vector of slots, each element behind its own count, in chunks behind theirs.
#[derive(Clone, Debug)]
pub struct Slots<T> {
    #[expect(
        clippy::rc_buffer,
        reason = "the chunks grow in place while one version holds them, and a clone shares them"
    )]
    chunks: Arc<Vec<Chunk<Arc<T>>>>,
    len: usize,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self {
            chunks: Arc::new(Vec::new()),
            len: 0,
        }
    }
}

impl<T: Clone> Slots<T> {
    fn get(&self, index: usize) -> &T {
        &self.chunks[index / CHUNK][index % CHUNK]
    }

    fn get_mut(&mut self, index: usize) -> &mut T {
        let chunks = Arc::make_mut(&mut self.chunks);
        let chunk = Arc::make_mut(&mut chunks[index / CHUNK]);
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

    fn set(&mut self, index: usize, value: T) {
        let chunks = Arc::make_mut(&mut self.chunks);
        let chunk = Arc::make_mut(&mut chunks[index / CHUNK]);
        chunk[index % CHUNK] = Arc::new(value);
    }

    fn push(&mut self, value: T) -> usize {
        let chunks = Arc::make_mut(&mut self.chunks);
        if self.len.is_multiple_of(CHUNK) {
            chunks.push(Arc::new(Vec::with_capacity(CHUNK)));
        }
        if let Some(chunk) = chunks.last_mut() {
            Arc::make_mut(chunk).push(Arc::new(value));
        }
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

/// A sorted map, its entries in sorted chunks behind their counts, the chunks in key order.
#[derive(Clone, Debug)]
pub struct Sorted<K, V> {
    #[expect(
        clippy::rc_buffer,
        reason = "the chunks grow in place while one version holds them, and a clone shares them"
    )]
    chunks: Arc<Vec<Chunk<(K, V)>>>,
}

impl<K, V> Default for Sorted<K, V> {
    fn default() -> Self {
        Self {
            chunks: Arc::new(Vec::new()),
        }
    }
}

impl<K: Ord + Copy, V: Copy> Sorted<K, V> {
    /// The chunk an entry for `key` belongs in: the last whose first key is at or below it, the
    /// first when none is.
    fn chunk(&self, key: &K) -> usize {
        self.chunks
            .partition_point(|chunk| chunk.first().is_some_and(|entry| entry.0 <= *key))
            .saturating_sub(1)
    }
}

impl<K: Ord + Copy, V: Copy> Map<K, V> for Sorted<K, V> {
    fn below(&self, key: &K) -> Option<(K, V)> {
        let at = self
            .chunks
            .partition_point(|chunk| chunk.first().is_some_and(|entry| entry.0 <= *key))
            .checked_sub(1)?;
        let chunk = &self.chunks[at];
        let index = chunk
            .partition_point(|entry| entry.0 <= *key)
            .checked_sub(1)?;
        Some(chunk[index])
    }

    fn insert(&mut self, key: K, value: V) {
        if self.chunks.is_empty() {
            Arc::make_mut(&mut self.chunks).push(Arc::new(vec![(key, value)]));
            return;
        }
        let at = self.chunk(&key);
        let chunks = Arc::make_mut(&mut self.chunks);
        let chunk = Arc::make_mut(&mut chunks[at]);
        match chunk.binary_search_by(|entry| entry.0.cmp(&key)) {
            Ok(index) => chunk[index].1 = value,
            Err(index) => chunk.insert(index, (key, value)),
        }
        if chunk.len() > 2 * CHUNK {
            let tail = chunk.split_off(CHUNK);
            chunks.insert(at + 1, Arc::new(tail));
        }
    }

    fn assign(&mut self, low: &K, high: &K, value: V) {
        let first = self.chunk(low);
        for at in first..self.chunks.len() {
            let chunk = &self.chunks[at];
            if chunk.first().is_some_and(|entry| entry.0 > *high) {
                break;
            }
            if !chunk
                .iter()
                .any(|entry| entry.0 >= *low && entry.0 <= *high)
            {
                continue;
            }
            let chunks = Arc::make_mut(&mut self.chunks);
            for entry in Arc::make_mut(&mut chunks[at]) {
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
            let chunk = &self.chunks[at];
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
            let chunks = Arc::make_mut(&mut self.chunks);
            let chunk = Arc::make_mut(&mut chunks[at]);
            chunk.retain(|entry| entry.0 < *low || entry.0 > *high);
            if chunk.is_empty() {
                chunks.remove(at);
            } else {
                at += 1;
            }
        }
    }
}
