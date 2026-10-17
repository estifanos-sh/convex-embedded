//! Positions on `B` to identities, and a framed range back to the identities it names
//! (docs/laws/fields.md). A range is two ids and the frame it is read in: exactly the
//! items visible in its record's `B` between them. At the head, or on a later `B`, it names the
//! items between them that the record knew and that still render, split into maximal intervals
//! by the items it did not know (concurrent ones, which a delete leaves and a mark does not
//! cover). The branches show one visible order, so the shared order answers.

use crate::error::Error;
use crate::id::{Id, Writer};

use super::frame::Frame;
use super::integrate::FOLD;
use super::order::{Order, Spot};

/// A selection as a record carries it: its first and last identities, and the index of the edit
/// it was read after.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Range {
    pub first: Id,
    pub last: Id,
    pub frame: u32,
}

/// A maximal run of consecutive selected items, as a canonical op names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Interval {
    pub first: Id,
    pub last: Id,
}

/// One writer's reads at one base.
pub struct Resolve<'a> {
    pub order: &'a Order,
    pub writer: Writer,
    pub base: u64,
}

impl Resolve<'_> {
    /// The origins of an insert at visible rank `rank` on `frame`: the visible item before it,
    /// and the item after that in the branch, tombstones included, that the base holds.
    pub fn gap(&self, frame: &Frame, rank: u64) -> Result<(Option<Spot>, Option<Spot>), Error> {
        // The right origin's depth is its branch's; only its place and drop are read.
        if rank == 0 {
            let at = frame.present(self.order, 0, self.base)?;
            return Ok((None, frame.seek(self.order, at)?));
        }
        let left = self
            .order
            .seek_visible(rank - 1)?
            .ok_or_else(|| Error::mismatch("an insert past the visible end"))?;
        let at = frame.present_after(self.order, &left, self.base)?;
        let right = frame.seek_after(self.order, at, &left)?;
        Ok((Some(left), right))
    }

    /// The items visible ranks `from..from + len` begin and end at.
    pub fn range(&self, from: u64, len: u64) -> Result<(Spot, Spot), Error> {
        let first = self
            .order
            .seek_visible(from)?
            .ok_or_else(|| Error::mismatch("a selection past the visible end"))?;
        let last = if len == 1 {
            first.clone()
        } else {
            self.order
                .seek_visible(from + len - 1)?
                .ok_or_else(|| Error::mismatch("a selection past the visible end"))?
        };
        Ok((first, last))
    }

    /// The branch positions of `first` and `last`, ordered.
    fn ends(frame: &Frame, first: &Spot, last: &Spot) -> (u64, u64) {
        let low = frame.branch(first.total);
        let high = frame.branch(last.total);
        (low.min(high), low.max(high))
    }

    /// The intervals `first..=last` names here: the visible items between them in the writer's
    /// branch that the record knew, split by the visible items it did not. The ends may be
    /// tombstones now, which only the branch orders as the record did; the items between them
    /// that render are a run of visible ranks, the same in every branch.
    pub fn intervals(
        &self,
        frame: &Frame,
        first: &Spot,
        last: &Spot,
    ) -> Result<Vec<Interval>, Error> {
        let (low, high) = Self::ends(frame, first, last);
        let (lower, upper) = if first.total <= last.total {
            (first, last)
        } else {
            (last, first)
        };
        // A branch that is the shared order reads its ranks off the ends' own spots.
        let read = |spot: &Spot| frame.identity() && spot.run.visible();
        let from = if read(lower) {
            lower.visible
        } else {
            frame.visible_before(self.order, low)?
        };
        let to = if read(upper) {
            upper.visible + 1
        } else {
            frame.visible_before(self.order, high + 1)?
        };
        if to <= from {
            return Ok(Vec::new());
        }
        let start = if read(lower) {
            lower.total
        } else {
            self.order
                .seek_visible(from)?
                .ok_or_else(|| Error::mismatch("a visible rank past the order"))?
                .total
        };
        let end = if read(upper) {
            upper.total
        } else {
            self.order
                .seek_visible(to - 1)?
                .ok_or_else(|| Error::mismatch("a visible rank past the order"))?
                .total
        } + 1;
        let mut cuts: Vec<(u64, u64)> = Vec::new();
        let mut at = start;
        let base = self.base;
        let writer = self.writer;
        while let Some(found) = self.order.find(
            at,
            end,
            &|summary| summary.newest > base,
            &|run| {
                run.visible()
                    && self.order.author(run) != writer
                    && run.placed.seq < FOLD
                    && run.after(base).is_some()
            },
            false,
        )? {
            let spot = self
                .order
                .seek(found)?
                .ok_or_else(|| Error::mismatch("a found item past the order"))?;
            let first = spot.run.after(base).unwrap_or(0).max(spot.offset);
            let start = found + u64::from(first - spot.offset);
            let stop = (found + u64::from(spot.run.len - spot.offset)).min(end);
            if start < stop {
                let visible = spot.visible + u64::from(first - spot.offset);
                cuts.push((visible, visible + stop - start));
            }
            at = stop;
        }
        let mut out = Vec::new();
        let mut open = from;
        for (cut, stop) in cuts.into_iter().chain(std::iter::once((to, to))) {
            if cut > open {
                out.push(self.interval(open, cut)?);
            }
            open = stop;
        }
        Ok(out)
    }

    fn interval(&self, from: u64, to: u64) -> Result<Interval, Error> {
        let (first, last) = self.range(from, to - from)?;
        Ok(Interval {
            first: first.id(),
            last: last.id(),
        })
    }

    /// The runs between `first` and `last` in the writer's branch that the record knew rendering
    /// at its base and that another entry took out since: what its delete names though it is a
    /// no-op here (docs/laws/conflicts.md, Branches). Shared positions, a range a run.
    pub fn passed(
        &self,
        frame: &Frame,
        first: &Spot,
        last: &Spot,
    ) -> Result<Vec<(u64, u64)>, Error> {
        let (low, high) = Self::ends(frame, first, last);
        let base = self.base;
        let writer = self.writer;
        let mut out = Vec::new();
        let segments = frame.segments();
        let first =
            segments.partition_point(|segment| segment.at + (segment.to - segment.from) <= low);
        for segment in &segments[first..] {
            let len = segment.to - segment.from;
            let (seg_low, seg_high) = (segment.at, segment.at + len);
            if seg_low > high {
                break;
            }
            let mut at = segment.from + low.max(seg_low) - seg_low;
            let end = segment.from + (high + 1).min(seg_high) - seg_low;
            while let Some(found) = self.order.find(
                at,
                end,
                &|summary| summary.removed > base,
                &|run| {
                    run.removed() > base
                        && (self.order.author(run) == writer
                            || run.placed.seq <= base
                            || run.placed.seq >= FOLD)
                },
                false,
            )? {
                let spot = self
                    .order
                    .seek(found)?
                    .ok_or_else(|| Error::mismatch("a found item past the order"))?;
                let rest = u64::from(spot.run.len - spot.offset);
                let known = if self.order.author(&spot.run) == writer || spot.run.placed.seq >= FOLD
                {
                    spot.run.len
                } else {
                    spot.run.after(base).unwrap_or(spot.run.len)
                };
                // The run's items another entry took out since the base, of those it knew.
                let (low, high) = spot.run.deleted_after(base).unwrap_or((0, 0));
                let from = low.max(spot.offset);
                let to = high.min(known);
                if to > from {
                    let start = found + u64::from(from - spot.offset);
                    let stop = (found + u64::from(to - spot.offset)).min(end);
                    if stop > start {
                        out.push((start, stop));
                    }
                }
                at = found + rest.min(end - found);
            }
        }
        Ok(out)
    }
}
