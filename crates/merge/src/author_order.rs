//! Every identity an ordered container has ever placed, in order, held in the engine's persistent
//! chunked order with a label index, so an author finds an identity's rank and the identity at a
//! rank without walking the container. Text scalars and sequence and tree placements share it.

use std::hash::Hash;

use imbl::{HashMap as PersistentMap, OrdMap as PersistentOrdMap};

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

/// An identity as the run it was written in and its offset there. The scalars one text insert
/// wrote share a run and count up from offset 0; a placement is a run of its own.
pub(crate) trait Located: Copy + Eq + Hash + Item {
    type Run: Copy + Eq + Hash;
    fn located(&self) -> (Self::Run, u16);
}

impl Located for [u8; 25] {
    type Run = Self;
    fn located(&self) -> (Self, u16) {
        (*self, 0)
    }
}

impl Located for [u8; 27] {
    type Run = [u8; 25];
    fn located(&self) -> ([u8; 25], u16) {
        let mut run = [0; 25];
        run.copy_from_slice(&self[..25]);
        (run, u16::from_be_bytes([self[25], self[26]]))
    }
}

/// An insertion splices at most this many identities into one chunk, so the chunk splits at
/// most once and every chunk stays within [`CHUNK_MAX`].
const SPLICE: usize = CHUNK_MAX / 2;

#[derive(Clone)]
pub(crate) struct AuthorOrder<K: Located> {
    order: Order<K>,
    /// For each run, the label of the chunk holding each stretch of it: an identity is in the
    /// chunk of the greatest stretch start at or below its offset. A chunk written is indexed by
    /// its stretches, not its identities, so appending a 16 KiB insert writes one entry per chunk
    /// into its own run and never copies the index of the text before it. Stretches only ever
    /// split, because chunks only split or relabel, so a start once written stays a start.
    locations: PersistentMap<K::Run, PersistentOrdMap<u16, u128>>,
}

impl<K: Located> Default for AuthorOrder<K> {
    fn default() -> Self {
        Self {
            order: Order::default(),
            locations: PersistentMap::new(),
        }
    }
}

impl<K: Located> AuthorOrder<K> {
    #[must_use]
    pub(crate) fn length(&self) -> usize {
        self.order.length()
    }

    #[must_use]
    pub(crate) fn holds(&self, key: &K) -> bool {
        self.locate(key).is_some()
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
        let keys: Vec<K> = keys
            .into_iter()
            .filter(|key| !self.locations.contains_key(&key.located().0) || !self.holds(key))
            .collect();
        for splice in keys.chunks(SPLICE) {
            let Some(&last) = splice.last() else {
                continue;
            };
            let Self { order, locations } = self;
            let mut index = |chunk: &Chunk<K>| {
                visit(chunk.entries.len());
                let mut previous: Option<(K::Run, u16)> = None;
                for key in &chunk.entries {
                    let (run, offset) = key.located();
                    let continues = previous
                        .is_some_and(|(held, at)| held == run && at.checked_add(1) == Some(offset));
                    if !continues {
                        locations
                            .entry(run)
                            .or_default()
                            .insert(offset, chunk.label);
                    }
                    previous = Some((run, offset));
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
        let (run, offset) = key.located();
        let (_, label) = self.locations.get(&run)?.get_prev(&offset)?;
        let label = *label;
        let chunk = self.order.find(label)?;
        let at = chunk.entries.iter().position(|held| held == key)?;
        visit(at + 1);
        Some((label, at))
    }
}
