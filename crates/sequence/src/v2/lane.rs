//! One sequence's placements, whatever they place: the order
//! tree with its writers' overrides and own-authored-delete marks. A text's scalars and a list's or
//! tree's placements are each placed here the one way, by `integrate` on the writer's branch, and a
//! range of them selected the one way, by head intervals; what a placement renders is its
//! container's.

use crate::error::Error;
use crate::id::Id;

use super::frame::{Frame, Override};
use super::held::Held;
use super::integrate::{FOLD, Integrate, Own, Placement};
use super::order::{Order, Spot};
use super::resolve::{Interval, Range, Resolve};
use super::run::Run;
use super::summary::Lazy;
use super::tag::{Tag, Under};
use super::text::{Mark, Placing};

/// A sequence's order and what its writers keep beside it, borrowed from its container.
pub struct Lane<'a> {
    pub order: &'a mut Order,
    pub overrides: &'a mut Held<Override>,
    pub marks: &'a mut Held<Mark>,
}

/// A selection's head intervals, and the shared positions of what it named that another entry
/// took out since its base.
pub type Selection = (Vec<Interval>, Vec<(u64, u64)>);

/// Where a run landed: its order position, the visible rank of its first item, and its shared
/// left (the canonical op's `left`).
#[derive(Clone, Copy, Debug)]
pub struct Landed {
    pub at: u64,
    pub rank: u64,
    pub canon: Option<Id>,
}

impl Lane<'_> {
    /// The overrides and own-authored-delete marks an order's runs carry, which a container
    /// opened from its pages indexes for its frames and its expiry.
    pub fn indexed(order: &Order) -> Result<(Held<Override>, Held<Mark>), Error> {
        let mut overrides = Vec::new();
        let mut marks = Vec::new();
        for run in order.runs()? {
            if let Some(under) = run.under() {
                overrides.push(Override {
                    writer: order.author(&run),
                    first: run.first,
                    under,
                    placed: run.placed,
                    pin: run.extra.as_ref().map_or_default(|extra| extra.pin()),
                });
            }
            for (writer, seq) in run.authored() {
                marks.push(Mark {
                    writer: order.aliases.of(*writer),
                    seq: *seq,
                    first: run.first,
                    last: run.last(),
                });
            }
        }
        Ok((overrides.into_iter().collect(), marks.into_iter().collect()))
    }

    /// `placing.writer`'s branch as the record reads it.
    pub fn frame(&self, placing: &Placing) -> Result<Frame, Error> {
        Frame::standing(self.order, placing.writer, self.overrides, placing.pin)
    }

    /// The placement of a run whose left origin stands at `left`, on `frame`: nothing is
    /// written.
    pub fn integrate(
        &self,
        frame: &Frame,
        left: Option<&Spot>,
        placing: &Placing,
    ) -> Result<Placement, Error> {
        Integrate {
            order: self.order,
            frame,
            base: placing.base,
        }
        .place(left)
    }

    /// Insert `run` where `placement` puts it, with its owner and its author's override when it
    /// is the writer's own, then raise `named` over what it can be read through.
    pub fn insert(
        &mut self,
        placement: &Placement,
        mut run: Run,
        origin: Option<Id>,
        placing: &Placing,
    ) -> Result<Landed, Error> {
        let canon = placement.cursor.as_ref().map(Spot::id);
        let first = run.first;
        let tag = run.placed;
        if placing.own && first.writer != placing.writer {
            run.extra().branch().owner = Some(placing.writer);
        }
        if placing.own && placement.pred != canon {
            let under = placement.pred.map_or(Under::Start, Under::After);
            let branch = run.extra().branch();
            branch.under = Some(under);
            branch.pin = placing.pin;
            self.overrides.push(Override {
                writer: placing.writer,
                first,
                under,
                placed: tag,
                pin: placing.pin,
            });
        }
        let under = run.under();
        let len = u64::from(run.len);
        let at = placement
            .cursor
            .as_ref()
            .map_or_default(|spot| spot.total + 1);
        let own = Own {
            writer: placing.writer,
            seq: tag.seq,
            first,
            len: run.len,
        };
        let owned = tag.seq < FOLD && self.order.author(&run) == placing.writer;
        self.order.insert_after(placement.cursor.as_ref(), run)?;
        // A writer's records are placed in the order it authored them, on bases that never fall,
        // so what it placed at or below this record's base no later record of it reads as its own.
        if owned {
            self.order.own.take(placing.writer, placing.base);
            self.order.own.push(own);
        }
        if placing.names {
            self.name(at, len, placement.rank, origin, under, placing.seq)?;
        }
        Ok(Landed {
            at,
            rank: placement.rank,
            canon,
        })
    }

    /// Raise `named` to `seq` on what the placement at `at` can be read through: its
    /// left origin, the tombstones between it and the next visible item, and its override's
    /// target. Each is one lazy raise.
    fn name(
        &mut self,
        at: u64,
        len: u64,
        rank: u64,
        origin: Option<Id>,
        under: Option<Under>,
        seq: u64,
    ) -> Result<(), Error> {
        let raise = Lazy {
            named: seq,
            ..Lazy::default()
        };
        let gap = at + len;
        let next = self
            .order
            .seek_visible(rank + len)?
            .map_or_else(|| self.order.total(), |spot| spot.total);
        if next > gap {
            self.order.tag(gap, next, raise)?;
        }
        let target = match under {
            Some(Under::After(id)) => Some(id),
            _ => None,
        };
        for id in origin.iter().chain(target.iter()) {
            if let Some(spot) = self.order.locate(id)? {
                self.order.tag(spot.total, spot.total + 1, raise)?;
            }
        }
        Ok(())
    }

    /// Where `first` and `last` stand.
    pub fn ends(order: &Order, first: &Id, last: &Id) -> Result<(Spot, Spot), Error> {
        let low = order
            .locate(first)?
            .ok_or_else(|| Error::mismatch("a selection of an id the order does not hold"))?;
        let high = order
            .locate(last)?
            .ok_or_else(|| Error::mismatch("a selection of an id the order does not hold"))?;
        Ok((low, high))
    }

    /// The visible ranks an interval from `low` through `high` renders at.
    pub fn ranks(low: &Spot, high: &Spot) -> Result<(u64, u64), Error> {
        let from = low.visible;
        let to = high.visible + u64::from(high.run.visible());
        if !low.run.visible() || !high.run.visible() || to <= from {
            return Err(Error::mismatch(
                "a selection interval whose ends do not render",
            ));
        }
        Ok((from, to))
    }

    /// A selection's range, its ends standing at `ends`, expanded into the intervals it takes
    /// here; the writer's own selection also marks what it names that another entry took out
    /// since its base (docs/spec/fields/conflicts.yaml, Branches), and answers those placements'
    /// shared positions.
    pub fn select(
        &mut self,
        range: &Range,
        ends: &(Spot, Spot),
        placing: &Placing,
    ) -> Result<Selection, Error> {
        let frame = self.frame(placing)?;
        let resolve = Resolve {
            order: self.order,
            writer: placing.writer,
            base: placing.base,
        };
        let passed = if placing.own {
            resolve.passed(&frame, &ends.0, &ends.1)?
        } else {
            Vec::new()
        };
        let intervals = resolve.intervals(&frame, &ends.0, &ends.1)?;
        if !passed.is_empty() {
            let writer = placing.writer;
            let seq = placing.seq;
            for (from, to) in &passed {
                self.order.update(*from, *to, &mut |run| {
                    run.extra().branch().authored.push((writer, seq));
                })?;
            }
            self.marks.push(Mark {
                writer,
                seq,
                first: range.first,
                last: range.last,
            });
        }
        Ok((intervals, passed))
    }

    /// docs/spec/fields/conflicts.yaml, Commutes
    pub fn splits(
        order: &Order,
        overrides: &Held<Override>,
        left: Option<&Id>,
    ) -> Result<bool, Error> {
        let mut pending = overrides
            .iter()
            .filter(|held| held.placed.seq >= FOLD)
            .peekable();
        if pending.peek().is_none() {
            return Ok(false);
        }
        let at = |id: &Id| {
            order
                .locate(id)?
                .ok_or_else(|| Error::mismatch("an override the order does not hold"))
        };
        let left = match left {
            Some(id) => {
                let spot = at(id)?;
                if spot.run.visible() {
                    return Ok(false);
                }
                Some(spot.total)
            }
            None => None,
        };
        for held in pending {
            let run = at(&held.first)?;
            let under = match held.under {
                Under::After(id) => Some(at(&id)?.total),
                Under::Start => None,
            };
            let gap = if under < Some(run.total) {
                under..Some(run.total)
            } else {
                Some(order.end(&run)?)..under
            };
            if gap.contains(&left) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the placement at `spot` rendered when the entry at `tag` was placed: a pending
    /// record folded on after it may have taken it out since.
    #[must_use]
    pub fn renders(spot: &Spot, tag: Tag) -> bool {
        spot.run.deleted.is_none_or(|deleted| deleted > tag)
            && spot.run.retracted().is_none_or(|retracted| retracted > tag)
    }

    /// The visible ranks from `low` through `high` holding what was placed before the entry at
    /// `tag`, as maximal intervals cut at whatever was placed after it: an entry takes out only
    /// what it was placed among, never what a pending record folded on after it put between its
    /// ends, rendering or taken out by that record.
    pub fn placed_before(
        order: &Order,
        low: &Spot,
        high: &Spot,
        tag: Tag,
    ) -> Result<Vec<(u64, u64)>, Error> {
        let from = low.visible;
        let to = high.visible + u64::from(high.run.visible());
        let mut out = Vec::new();
        let mut open = from;
        let mut at = low.total;
        let end = high.total + 1;
        let seq = tag.seq;
        while let Some(found) = order.find(
            at,
            end,
            &|summary| summary.latest > seq,
            &|run| run.tag(run.len - 1).seq > seq,
            false,
        )? {
            let spot = order
                .seek(found)?
                .ok_or_else(|| Error::mismatch("a found item past the order"))?;
            let stop = (found + u64::from(spot.run.len - spot.offset)).min(end);
            if spot.visible > open {
                out.push((open, spot.visible));
            }
            open = spot.visible + if spot.run.visible() { stop - found } else { 0 };
            at = stop;
        }
        if to > open {
            out.push((open, to));
        }
        Ok(out)
    }

    /// Take the placements from `low` through `high` out under `tag`: a delete, or a
    /// retraction.
    pub fn take(&mut self, low: &Spot, high: &Spot, tag: Tag, retract: bool) -> Result<(), Error> {
        let lazy = if retract {
            Lazy {
                retract: Some(tag),
                ..Lazy::default()
            }
        } else {
            Lazy {
                delete: Some(tag),
                ..Lazy::default()
            }
        };
        self.order.tag(low.total, high.total + 1, lazy)
    }
}
