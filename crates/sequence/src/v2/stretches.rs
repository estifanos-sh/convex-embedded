//! The stretches of visible text a text's order changed since its view was last projected
//! (`Text::project`), in the run tree (`crate::tree`). Each holds its distance from the one before
//! rather than its rank, so an edit moves every later stretch by changing none of them: marking
//! one is a descent to it and the stretches it joins, never a pass over those after.

use crate::shared::Shared;
use crate::tree::{At, Total, Tree, Unit, Write};

/// Stretches closer than this are projected as one: a projection reads the leaf before a
/// stretch's and the one after, at most two leaves each side, so two stretches this far apart
/// never read each other's leaves.
const NEAR: u64 = 2 * super::text::LEAF + 1;

/// A stretch of visible text the order changed: `gap` ranks past where the one before ends,
/// `len` ranks long now, holding `len - delta` scalars in the view.
#[derive(Clone, Copy, Debug)]
pub(super) struct Stretch {
    gap: u64,
    len: u64,
    delta: i64,
}

/// What a subtree of stretches reaches: the ranks from the start of its first gap to the end of
/// its last stretch, what its stretches changed the text's length by, and how many it holds.
#[derive(Clone, Copy, Debug)]
pub(super) struct Reach {
    ranks: u64,
    delta: i64,
    count: u64,
}

impl Total for Reach {
    const ZERO: Self = Self {
        ranks: 0,
        delta: 0,
        count: 0,
    };

    fn add(&mut self, other: &Self) {
        self.ranks += other.ranks;
        self.delta += other.delta;
        self.count += other.count;
    }

    fn items(&self) -> u64 {
        self.count
    }
}

impl Unit for Stretch {
    type Key = ();
    type Sum = Reach;
    type Tag = ();
    type Layout = Shared;
    const CAP: usize = 16;
    const TAGGED: bool = false;
    const INDEXED: bool = false;

    fn key(&self) {}

    fn last(&self) {}

    fn len(&self) -> u32 {
        1
    }

    fn offset(&self, _key: &()) -> Option<u32> {
        None
    }

    // A stretch is one item: the tree cuts only between them.
    fn split(&mut self, _at: u32) -> Self {
        *self
    }

    fn continues(&self, _next: &Self) -> bool {
        false
    }

    fn absorb(&mut self, _next: &Self) {}

    fn sum(&self) -> Reach {
        Reach {
            ranks: self.gap + self.len,
            delta: self.delta,
            count: 1,
        }
    }
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// The changed stretches, ordered and apart by more than `NEAR`; none until an edit marks one.
#[derive(Clone, Default)]
pub(super) struct Stretches {
    tree: Option<Tree<Stretch>>,
}

impl std::fmt::Debug for Stretches {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self.tree.as_ref().map_or_default(Tree::units);
        write!(out, "Stretches({count})")
    }
}

impl Stretches {
    /// Steps descents onto the stretches have taken so far.
    #[cfg(feature = "bench")]
    pub(super) fn steps(&self) -> u64 {
        self.tree.as_ref().map_or_default(Tree::steps)
    }

    #[cfg(feature = "bench")]
    pub(super) fn heap(&self) -> usize {
        self.tree.as_ref().map_or_default(Tree::heap)
    }

    /// Mark visible ranks `at..at + removed` replaced by `inserted` scalars: one stretch with
    /// every stretch within `NEAR` of them, the stretches after it moved along.
    pub(super) fn mark(&mut self, at: u64, removed: u64, inserted: u64) {
        let tree = self.tree.get_or_insert_with(Tree::new);
        let end = at + removed;
        let (mut place, before) = match at.checked_sub(NEAR + 1) {
            Some(below) => match tree.seek(&|sum| sum.ranks, below) {
                Some(found) => (Some(found.at), found.before),
                None => (None, tree.total()),
            },
            None => (tree.item(tree.start()), Reach::ZERO),
        };
        let (index, prior) = (before.count, before.ranks);
        let (mut lo, mut hi, mut delta) = (at, end, 0);
        let (mut edge, mut joined, mut head, mut next) = (prior, 0, None, None);
        while let Some(spot) = place.and_then(|spot| tree.item(spot)) {
            let stretch = *tree.span(spot);
            let start = edge + stretch.gap;
            if start > end + NEAR {
                next = Some(start);
                break;
            }
            head = head.or(Some(spot));
            lo = lo.min(start);
            hi = hi.max(start + stretch.len);
            delta += stretch.delta;
            edge = start + stretch.len;
            joined += 1;
            place = Some(tree.past(spot));
        }
        let shift = signed(inserted) - signed(removed);
        let marked = Stretch {
            gap: lo - prior,
            len: unsigned(signed(hi - lo) + shift),
            delta: delta + shift,
        };
        // The first stretch joined becomes the marked one in place, the rest leave; with none
        // joined it is placed before the stretch after.
        if let Some(head) = head {
            tree.reshape(head, &mut |stretch| *stretch = marked);
            if joined > 1 {
                tree.write(index + 1, index + joined, &mut Write::Remove);
            }
        } else {
            let place = match index.checked_sub(1) {
                Some(last) => match tree.seek(&|sum| sum.count, last) {
                    Some(found) => tree.past(found.at),
                    None => return,
                },
                None => tree.start(),
            };
            let _: At = tree.insert(place, marked);
        }
        // The stretch after moves with the marked one's end, so its distance from it holds.
        if let Some(start) = next
            && let Some(found) = tree.seek(&|sum| sum.count, index + 1)
        {
            tree.reshape(found.at, &mut |stretch| stretch.gap = start - hi);
        }
    }

    /// The stretches marked so far, to project; none when no edit marked one since.
    pub(super) fn take(&mut self) -> Option<Taken> {
        if self.tree.as_ref().is_none_or(|tree| tree.units() == 0) {
            return None;
        }
        self.tree.take().map(Taken)
    }

    /// Give back stretches taken and not projected.
    pub(super) fn put(&mut self, taken: Taken) {
        self.tree = Some(taken.0);
    }

    /// Keep `taken`'s tree emptied, so the next stretch marked reuses what it allocated.
    pub(super) fn clear(&mut self, taken: Taken) {
        let mut tree = taken.0;
        tree.write(0, tree.total().count, &mut Write::Remove);
        drop(tree.freed());
        self.tree = Some(tree);
    }
}

/// Stretches taken to project.
pub(super) struct Taken(Tree<Stretch>);

impl Taken {
    /// Every stretch, last first, as the view held it: its ranks `low..high` there, what the
    /// stretches before it shifted the view by, and what it changed the length by.
    pub(super) fn views(&self) -> impl Iterator<Item = (u64, u64, i64, i64)> + '_ {
        let total = self.0.total();
        self.0
            .spans_rev()
            .scan((total.ranks, total.delta), |(end, left), stretch| {
                let lo = *end - stretch.len;
                *left -= stretch.delta;
                *end = lo - stretch.gap;
                let low = unsigned(signed(lo) - *left);
                let high = unsigned(signed(stretch.len) - stretch.delta) + low;
                Some((low, high, *left, stretch.delta))
            })
    }
}
