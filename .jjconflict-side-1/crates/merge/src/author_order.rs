//! Every identity an ordered container has ever placed, in order, held in the engine's persistent
//! chunked order with a label index, so an author finds an identity's rank and the identity at a
//! rank without walking the container. Text scalars and sequence and tree placements share it.

use std::hash::Hash;

use imbl::HashMap as PersistentMap;

use crate::author::visit;
use crate::engine::order::{Chunk, Item, Order, CHUNK_MAX};

impl<const N: usize> Item for [u8; N] {
    fn weight(&self) -> usize {
        1
    }

    fn depth(&self) -> usize {
        0
    }
}

/// An insertion splices at most this many identities into one chunk, so the chunk splits at
/// most once and every chunk stays within [`CHUNK_MAX`].
const SPLICE: usize = CHUNK_MAX / 2;

#[derive(Clone)]
pub(crate) struct AuthorOrder<K: Copy + Eq + Hash> {
    order: Order<K>,
    /// The label of the chunk holding each identity, rewritten for every chunk the order writes.
    locations: PersistentMap<K, u128>,
}

impl<K: Copy + Eq + Hash> Default for AuthorOrder<K> {
    fn default() -> Self {
        Self {
            order: Order::default(),
            locations: PersistentMap::new(),
        }
    }
}

impl<K: Copy + Eq + Hash + Item> AuthorOrder<K> {
    #[must_use]
    pub(crate) fn length(&self) -> usize {
        self.order.length()
    }

    #[must_use]
    pub(crate) fn holds(&self, key: &K) -> bool {
        self.locations.contains_key(key)
    }

    #[must_use]
    pub(crate) fn rank(&self, key: &K) -> Option<usize> {
        let (label, at) = self.locate(key)?;
        Some(self.order.prefix(label) + at)
    }

    #[must_use]
    pub(crate) fn get(&self, index: usize) -> Option<K> {
        let mut cursor = self.order.position(index);
        visit(1);
        self.order.next(&mut cursor).copied()
    }

    #[must_use]
    pub(crate) fn last(&self) -> Option<K> {
        self.length()
            .checked_sub(1)
            .and_then(|index| self.get(index))
    }

    /// Whether any identity strictly between ranks `from` and `to` satisfies `test`; the walk
    /// covers only the identities between them.
    pub(crate) fn any_between(&self, from: usize, to: usize, test: impl Fn(&K) -> bool) -> bool {
        let Some(between) = to.checked_sub(from + 1).filter(|between| *between > 0) else {
            return false;
        };
        let mut cursor = self.order.position(from + 1);
        (0..between).any(|_| {
            visit(1);
            self.order.next(&mut cursor).is_some_and(&test)
        })
    }

    /// Place `keys` in order right after `after`, or first when `after` is `None` or an identity
    /// this order does not hold. An identity already held keeps its place.
    pub(crate) fn insert(&mut self, after: Option<&K>, keys: impl IntoIterator<Item = K>) {
        let mut anchor = after.and_then(|key| self.locate(key));
        let keys: Vec<K> = keys.into_iter().filter(|key| !self.holds(key)).collect();
        for splice in keys.chunks(SPLICE) {
            let Some(&last) = splice.last() else {
                continue;
            };
            let Self { order, locations } = self;
            let mut index = |chunk: &Chunk<K>| {
                visit(chunk.entries.len());
                for key in &chunk.entries {
                    locations.insert(*key, chunk.label);
                }
            };
            match (anchor, order.first().map(|chunk| chunk.label)) {
                (Some((label, at)), _) => {
                    let after = at + 1;
                    order.edit(
                        label,
                        |entries| {
                            entries.splice(after..after, splice.iter().copied());
                        },
                        &mut index,
                    );
                }
                (None, Some(label)) => {
                    order.edit(
                        label,
                        |entries| {
                            entries.splice(0..0, splice.iter().copied());
                        },
                        &mut index,
                    );
                }
                (None, None) => {
                    order.replace(splice, &mut index);
                }
            }
            anchor = self.locate(&last);
        }
    }

    fn locate(&self, key: &K) -> Option<(u128, usize)> {
        let label = *self.locations.get(key)?;
        let chunk = self.order.find(label)?;
        let at = chunk.entries.iter().position(|held| held == key)?;
        visit(at + 1);
        Some((label, at))
    }
}
