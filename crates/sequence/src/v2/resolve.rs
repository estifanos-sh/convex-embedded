//! Positions on `B` to identities, and a framed range back to the identities it names
//! (architecture v2 §2.1, D12). A range is two ids and the frame it is read in: exactly the
//! items visible in its record's `B` between them. At the head, or on a later `B`, it names the
//! items between them that the record knew and that still render, split into maximal intervals
//! by the items it did not know (concurrent ones, which a delete leaves and a mark does not
//! cover). The branches show one visible order, so the shared order answers.

use crate::error::Error;
use crate::id::{Id, Writer};

use super::frame::Frame;
use super::integrate::FOLD;
use super::order::{Order, Spot};
use super::store::Nodes;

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
    pub nodes: &'a dyn Nodes,
    pub writer: Writer,
    pub base: u64,
}

impl Resolve<'_> {
    fn spot(&self, id: &Id) -> Result<Spot, Error> {
        self.order
            .locate(self.nodes, id)?
            .ok_or_else(|| Error::mismatch("a range end the order does not hold"))
    }

    /// The origins of an insert at visible rank `rank` on `frame`: the visible item before it,
    /// and the item after that in the branch, tombstones included, that the base holds.
    pub fn gap(&self, frame: &Frame, rank: u64) -> Result<(Option<Id>, Option<Id>), Error> {
        let (left, from) = if rank == 0 {
            (None, 0)
        } else {
            let spot = self
                .order
                .seek_visible(self.nodes, rank - 1)?
                .ok_or_else(|| Error::mismatch("an insert past the visible end"))?;
            (Some(spot.id()), frame.branch(spot.total) + 1)
        };
        let at = frame.present(self.order, self.nodes, from, self.base)?;
        let right = frame
            .seek(self.order, self.nodes, at)?
            .map(|spot| spot.id());
        Ok((left, right))
    }

    /// The identities that visible ranks `from..from + len` name.
    pub fn range(&self, from: u64, len: u64) -> Result<(Id, Id), Error> {
        let first = self
            .order
            .seek_visible(self.nodes, from)?
            .ok_or_else(|| Error::mismatch("a selection past the visible end"))?;
        let last = self
            .order
            .seek_visible(self.nodes, from + len - 1)?
            .ok_or_else(|| Error::mismatch("a selection past the visible end"))?;
        Ok((first.id(), last.id()))
    }

    /// The branch positions of `first` and `last`, ordered.
    fn ends(&self, frame: &Frame, first: &Id, last: &Id) -> Result<(u64, u64), Error> {
        let low = frame.branch(self.spot(first)?.total);
        let high = frame.branch(self.spot(last)?.total);
        Ok((low.min(high), low.max(high)))
    }

    /// The intervals `first..=last` names here: the visible items between them in the writer's
    /// branch that the record knew, split by the visible items it did not. The ends may be
    /// tombstones now, which only the branch orders as the record did; the items between them
    /// that render are a run of visible ranks, the same in every branch.
    pub fn intervals(&self, frame: &Frame, first: &Id, last: &Id) -> Result<Vec<Interval>, Error> {
        let (low, high) = self.ends(frame, first, last)?;
        let from = frame.visible_before(self.order, self.nodes, low)?;
        let to = frame.visible_before(self.order, self.nodes, high + 1)?;
        if to <= from {
            return Ok(Vec::new());
        }
        let start = self
            .order
            .seek_visible(self.nodes, from)?
            .ok_or_else(|| Error::mismatch("a visible rank past the order"))?
            .total;
        let end = self
            .order
            .seek_visible(self.nodes, to - 1)?
            .ok_or_else(|| Error::mismatch("a visible rank past the order"))?
            .total
            + 1;
        let mut cuts: Vec<(u64, u64)> = Vec::new();
        let mut at = start;
        let base = self.base;
        let writer = self.writer;
        while let Some(found) = self.order.find(
            self.nodes,
            at,
            end,
            &|summary| summary.newest > base,
            &|run| {
                run.visible()
                    && run.writer() != writer
                    && run.placed.seq < FOLD
                    && run.after(base).is_some()
            },
            false,
        )? {
            let spot = self
                .order
                .seek(self.nodes, found)?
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
        Ok(Interval { first, last })
    }

    /// The runs between `first` and `last` in the writer's branch that the record knew rendering
    /// at its base and that another entry took out since: what its delete names though it is a
    /// no-op here (FIX 4). Shared positions, a range a run.
    pub fn passed(&self, frame: &Frame, first: &Id, last: &Id) -> Result<Vec<(u64, u64)>, Error> {
        let (low, high) = self.ends(frame, first, last)?;
        let base = self.base;
        let writer = self.writer;
        let mut out = Vec::new();
        for segment in frame.segments() {
            let len = segment.to - segment.from;
            let (seg_low, seg_high) = (segment.at, segment.at + len);
            if seg_high <= low || seg_low > high {
                continue;
            }
            let mut at = segment.from + low.max(seg_low) - seg_low;
            let end = segment.from + (high + 1).min(seg_high) - seg_low;
            while let Some(found) = self.order.find(
                self.nodes,
                at,
                end,
                &|summary| summary.removed > base,
                &|run| {
                    run.deleted.is_some_and(|tag| tag.seq > base)
                        && (run.writer() == writer
                            || run.placed.seq <= base
                            || run.placed.seq >= FOLD)
                },
                false,
            )? {
                let spot = self
                    .order
                    .seek(self.nodes, found)?
                    .ok_or_else(|| Error::mismatch("a found item past the order"))?;
                let rest = u64::from(spot.run.len - spot.offset);
                let known = if spot.run.writer() == writer || spot.run.placed.seq >= FOLD {
                    rest
                } else {
                    u64::from(
                        spot.run
                            .after(base)
                            .unwrap_or(spot.run.len)
                            .saturating_sub(spot.offset),
                    )
                };
                let count = known.min(end - found);
                if count > 0 {
                    out.push((found, found + count));
                }
                at = found + rest.min(end - found);
            }
        }
        Ok(out)
    }
}
