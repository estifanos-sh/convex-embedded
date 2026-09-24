//! A text container as an author sees it: every scalar ever placed, in order, retracted ones
//! included, held in the engine's persistent chunked order so an author finds a scalar's rank and
//! the scalar at a rank without walking the document.

use imbl::{HashMap as PersistentMap, HashSet as PersistentSet};

use crate::author::{visit, RawScalar};
use crate::engine::order::{Chunk, Item, Order, CHUNK_MAX};

impl Item for RawScalar {
    fn weight(&self) -> usize {
        1
    }

    fn depth(&self) -> usize {
        0
    }
}

/// An insertion splices at most this many scalars into one chunk, so the chunk splits at most
/// once and every chunk stays within [`CHUNK_MAX`].
const SPLICE: usize = CHUNK_MAX / 2;

#[derive(Clone, Default)]
pub struct AuthorText {
    order: Order<RawScalar>,
    /// The label of the chunk holding each scalar, rewritten for every chunk the order writes.
    locations: PersistentMap<RawScalar, u128>,
    retracted: PersistentSet<RawScalar>,
}

impl AuthorText {
    /// How many scalars the text has ever held, retracted ones included.
    #[must_use]
    pub fn length(&self) -> usize {
        self.order.length()
    }

    #[must_use]
    pub fn holds(&self, scalar: &RawScalar) -> bool {
        self.locations.contains_key(scalar)
    }

    #[must_use]
    pub fn retracted(&self, scalar: &RawScalar) -> bool {
        self.retracted.contains(scalar)
    }

    /// The scalar's index among every scalar held.
    #[must_use]
    pub fn rank(&self, scalar: &RawScalar) -> Option<usize> {
        let (label, at) = self.locate(scalar)?;
        Some(self.order.prefix(label) + at)
    }

    /// The scalar at `index` among every scalar held.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<RawScalar> {
        let mut cursor = self.order.position(index);
        let scalar = self.order.next(&mut cursor).copied();
        visit(1);
        scalar
    }

    #[must_use]
    pub fn last(&self) -> Option<RawScalar> {
        self.length()
            .checked_sub(1)
            .and_then(|index| self.get(index))
    }

    /// Whether a scalar strictly between ranks `from` and `to` is still visible; the walk
    /// covers only the scalars between them.
    #[must_use]
    pub fn visible_between(&self, from: usize, to: usize) -> bool {
        let Some(between) = to.checked_sub(from + 1).filter(|between| *between > 0) else {
            return false;
        };
        let mut cursor = self.order.position(from + 1);
        (0..between).any(|_| {
            visit(1);
            self.order
                .next(&mut cursor)
                .is_some_and(|scalar| !self.retracted.contains(scalar))
        })
    }

    pub fn retract(&mut self, scalars: impl IntoIterator<Item = RawScalar>) {
        self.retracted.extend(scalars);
    }

    /// Place `scalars` in order right after `after`, or first when `after` is `None` or a scalar
    /// this text does not hold.
    pub fn insert(
        &mut self,
        after: Option<&RawScalar>,
        scalars: impl IntoIterator<Item = RawScalar>,
    ) {
        let mut anchor = after.and_then(|scalar| self.locate(scalar));
        let scalars: Vec<RawScalar> = scalars.into_iter().collect();
        for splice in scalars.chunks(SPLICE) {
            let Some(&last) = splice.last() else {
                continue;
            };
            let Self {
                order, locations, ..
            } = self;
            let mut index = |chunk: &Chunk<RawScalar>| {
                visit(chunk.entries.len());
                for scalar in &chunk.entries {
                    locations.insert(*scalar, chunk.label);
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

    fn locate(&self, scalar: &RawScalar) -> Option<(u128, usize)> {
        let label = *self.locations.get(scalar)?;
        let chunk = self.order.find(label)?;
        let at = chunk.entries.iter().position(|held| held == scalar)?;
        visit(at + 1);
        Some((label, at))
    }
}
