//! Placement on a writer's branch (docs/spec/fields/conflicts.md, Pass): two writes into one gap
//! render in the order they were placed. From the item after the left origin a record passes
//! every item it could not know (placed after its base by another writer, so before the record)
//! that stands in the left origin's subtree, and stops at the first item it knows or at the
//! subtree's end. An item a drop at or before the base took out is absent from the record and
//! passed over (docs/spec/fields/drops.md, Passed). The first item the record knew past its left is
//! the one its author saw there, so a record names only its left origin.
//!
//! The order is the origin tree in pre-order, so the left origin's subtree is one interval and its
//! children are its order children: the sibling index is the order tree itself. Known by seq is
//! closed under the order parent (a parent was placed before its child, at a lower ordinal), so the
//! stop is the first present item in the interval whose seq the base knows, one descent pruned by
//! the summary's `earliest`, or one of the writer's own runs placed past the base (`Order::own`),
//! which a record knows whatever their parents. A window drop (`dropped > base`) leaves its item
//! present, which the same descent admits. The destination is the end of the last present item
//! before the stop, one descent from the other end. Each descent is the order's per segment of
//! the branch, so a framed placement, a clone and a tree opened from pages place alike, and none
//! visits the siblings it passes.
//!
//! A placement reads only what its record knew and the parents of what it passes, never a later
//! item's origins, so an entry placed before a record and applied after it lands where the record
//! would have passed it: a fold is transparent to the entries that move its base, and what a
//! record resolves never depends on where a tombstone stands.

use crate::error::Error;
use crate::id::{Id, Writer};

use super::frame::Frame;
use super::held::Track;
use super::order::{Order, Spot};
use super::run::Run;
use super::summary::Summary;

/// Where an insert lands: right after its visible left (`cursor`, its shared parent, where the
/// order inserts it; the container's start when none), the visible items before it, its depth,
/// and the item before it in its author's branch (`pred`, an override's target when it is not
/// the visible left).
#[derive(Clone, Debug)]
pub struct Placement {
    pub cursor: Option<Spot>,
    pub rank: u64,
    pub depth: u32,
    pub pred: Option<Id>,
    /// Order-tree nodes the placement's descents stepped onto.
    #[cfg(feature = "bench")]
    pub visits: u64,
}

/// A run a writer placed as its own past its pin, which a record of that writer at a base before
/// it knows (`Order::own`, expired with the writer's overrides).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Own {
    pub writer: Writer,
    pub seq: u64,
    pub first: Id,
    pub len: u32,
}

impl Track for Own {
    fn writer(&self) -> Writer {
        self.writer
    }

    fn seq(&self) -> u64 {
        self.seq
    }

    fn pin(&self) -> u64 {
        self.seq
    }

    fn names(&self) -> [Option<Id>; 2] {
        [None, None]
    }

    fn with(self, writer: Writer) -> Self {
        Self { writer, ..self }
    }
}

pub struct Integrate<'a> {
    pub order: &'a Order,
    pub frame: &'a Frame,
    pub base: u64,
}

impl Integrate<'_> {
    fn spot(&self, id: &Id) -> Result<Spot, Error> {
        self.order
            .locate(id)?
            .ok_or_else(|| Error::mismatch("an origin the order does not hold"))
    }

    /// The first branch position in `from..to` whose item `accept` takes, by descents `test`
    /// and `hit` prune: the run a range enters in its middle is read at the item it enters on.
    fn first(
        &self,
        (from, to): (u64, u64),
        test: &dyn Fn(&Summary, i64) -> bool,
        hit: &dyn Fn(&Run, i64) -> bool,
        accept: &dyn Fn(&Spot) -> bool,
    ) -> Result<Option<u64>, Error> {
        let mut at = from;
        while at < to {
            let Some((found, entered)) =
                self.frame
                    .within(self.order, (at, to), &mut |order, low, high, shift| {
                        order.find(
                            low,
                            high,
                            &|summary| test(summary, shift),
                            &|run| hit(run, shift),
                            false,
                        )
                    })?
            else {
                return Ok(None);
            };
            // A run the descent found past where it started begins there, so `hit` read the item.
            if !entered {
                return Ok(Some(found));
            }
            let spot = self
                .frame
                .seek(self.order, found)?
                .ok_or_else(|| Error::mismatch("a branch position past the order"))?;
            if accept(&spot) {
                return Ok(Some(found));
            }
            at = (found + u64::from(spot.run.len - spot.offset)).min(self.frame.span(found));
        }
        Ok(None)
    }

    /// Integrate an insert whose record resolved its left origin at `left`.
    #[expect(
        clippy::too_many_lines,
        reason = "one placement is one walk of the order; the bench's counter adds lines to it"
    )]
    pub fn place(&self, left: Option<&Spot>) -> Result<Placement, Error> {
        #[cfg(feature = "bench")]
        let reads = self.order.reads();
        let base = self.base;
        let total = self.frame.total();
        let mine = left.map(|spot| self.frame.branch(spot.total));
        let start = mine.map_or(0, |at| at + 1);
        // The item right after the origin is the least stop any search answers: when the record
        // knows it, by its seq or as its writer's own, none needs to run.
        let first = match self.frame.seek(self.order, start)? {
            Some(spot) if start < total => {
                !absent(spot.run.dropped, base)
                    && (seen(spot.tag().seq, base)
                        || self.order.author(&spot.run) == self.frame.writer)
            }
            _ => false,
        };
        // The first item past the left origin's subtree (one no deeper than it) or the record knows
        // by its seq: one descent answers both.
        let depth = match (mine, left) {
            (Some(at), Some(spot)) => i64::from(self.frame.depth(at, spot)),
            _ => i64::MIN,
        };
        let mut stop = if first {
            start
        } else {
            self.first(
                (start, total),
                &|summary, shift| {
                    i64::from(summary.depth) + shift <= depth
                        || summary.earliest <= base
                        || summary.latest >= FOLD
                        || summary.dropped > base
                },
                &|run, shift| {
                    i64::from(run.depth) + shift <= depth
                        || (!absent(run.dropped, base) && seen(run.tag(0).seq, base))
                },
                &|spot| {
                    i64::from(spot.depth()) <= depth
                        || (!absent(spot.run.dropped, base) && seen(spot.tag().seq, base))
                },
            )?
            .unwrap_or(total)
        };
        if stop > start {
            let origin = left.map(Spot::id);
            // What stands in the origin's subtree descends from it, so was placed no earlier.
            let floor = left.map_or(base, |spot| base.max(spot.tag().seq.saturating_sub(1)));
            for own in self.order.own.after(self.frame.writer, floor) {
                let inside = origin.filter(|origin| {
                    origin.writer == own.first.writer
                        && origin.clock >= own.first.clock
                        && origin.clock + 1 < own.first.clock + u64::from(own.len)
                });
                let at = match inside {
                    Some(origin) => self.spot(&origin.add(1))?,
                    None => self.spot(&own.first)?,
                };
                let at = self.frame.branch(at.total);
                if at >= start && at < stop {
                    stop = at;
                }
            }
        }
        let dest = if stop > start {
            self.frame
                .within_last(self.order, (start, stop), &mut |order, low, high| {
                    order.last(
                        low,
                        high,
                        &|summary| summary.undropped > 0 || summary.dropped > base,
                        &|run| !absent(run.dropped, base),
                    )
                })?
                .unwrap_or(start)
        } else {
            start
        };
        // The item before the destination in the branch, as a shared spot: the left origin
        // when nothing was passed.
        let pred = match (dest, left) {
            (0, _) => None,
            (at, Some(spot)) if at == start => Some(spot.clone()),
            (at, _) => self.order.seek(self.frame.unbranch(at - 1))?,
        };
        let (rank, canon) = if let Some(spot) = pred.as_ref().filter(|spot| spot.run.visible()) {
            (spot.visible + 1, Some(spot.clone()))
        } else {
            let rank = self.frame.visible_before(self.order, dest)?;
            let canon = if rank == 0 {
                None
            } else {
                Some(
                    self.order
                        .seek_visible(rank - 1)?
                        .ok_or_else(|| Error::mismatch("a visible rank past the order"))?,
                )
            };
            (rank, canon)
        };
        Ok(Placement {
            rank,
            depth: canon.as_ref().map_or(0, |spot| spot.depth() + 1),
            pred: pred.map(|spot| spot.id()),
            cursor: canon,
            #[cfg(feature = "bench")]
            visits: self.order.reads() - reads,
        })
    }
}

/// Whether a record at `base` knows a placement at `seq` by its seq alone.
const fn seen(seq: u64, base: u64) -> bool {
    seq <= base || seq >= FOLD
}

/// Placed seqs from here up are a `B`'s fold, past every entry: what a record folds there is its
/// own, and every later record of its writer knows it. `FOLD` and a counter past it stay exact as
/// a JavaScript number, which the TypeScript port holds them as.
pub const FOLD: u64 = 1 << 52;

/// Whether an item a drop took out is absent from a record at `base`.
#[must_use]
pub fn absent(dropped: Option<u64>, base: u64) -> bool {
    dropped.is_some_and(|dropped| dropped <= base)
}

/// Whether a record of `writer` at `base` knew a placement of `run_writer` at `seq`.
#[cfg(feature = "bench")]
#[must_use]
pub fn known(
    seq: u64,
    run_writer: crate::id::Writer,
    base: u64,
    writer: crate::id::Writer,
) -> bool {
    seq <= base || seq >= FOLD || run_writer == writer
}
