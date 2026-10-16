//! Collection (architecture v2 §8): a drop takes tombstones out of every view at its seq, a purge
//! takes a dropped run's bytes out once nothing retained or placed later can read it, and expiry
//! clears a writer's overrides and FIX 4 marks once its pin reaches them. Which runs qualify is the
//! caller's rule (§8.2, the `named` watermark, FIX 3); these are the writes.

use std::sync::Arc;

use crate::error::Error;
use crate::id::{Id, Writer};

use super::frame::Override;
use super::lane::Lane;
use super::order::Order;
use super::summary::Lazy;
use super::text::Text;

impl Order {
    /// Drop ids `first..first + len` at head seq `seq`: absent from every view standing past it.
    /// The ids are consecutive in their writer's clock; where a replica's order splits them (it
    /// still holds a run the dropping replica purged between them), each piece is found by its id.
    pub fn drop_run(&mut self, first: &Id, len: u32, seq: u64) -> Result<(), Error> {
        let mut left = len;
        let mut id = *first;
        while left > 0 {
            let spot = self
                .locate(&id)?
                .ok_or_else(|| Error::mismatch("a drop of an id the order does not hold"))?;
            let count = (spot.run.len - spot.offset).min(left);
            self.update(spot.total, spot.total + u64::from(count), &mut |run| {
                run.dropped = Some(seq);
            })?;
            id = id.add(count);
            left -= count;
        }
        Ok(())
    }

    /// Purge the dropped items `first..first + len`, consecutive in one run, by contraction
    /// (§8.3): the items they parent take their place under their parent, their subtree rises by
    /// as many levels, and they leave. Origins naming them stay as they were.
    pub fn purge(&mut self, first: &Id, len: u32) -> Result<(), Error> {
        let spot = self
            .locate(first)?
            .ok_or_else(|| Error::mismatch("a purge of an id the order does not hold"))?;
        if spot.run.len - spot.offset < len || spot.run.dropped.is_none() {
            return Err(Error::mismatch(
                "a purge of items that are not one dropped run",
            ));
        }
        let start = spot.total;
        let count = u64::from(len);
        let end = self.end(&spot)?;
        let parent = spot.parent();
        let depth = spot.depth();
        if start + count < end {
            self.tag(
                start + count,
                end,
                Lazy {
                    shift: -i64::from(len),
                    ..Lazy::default()
                },
            )?;
        }
        self.remove(start, start + count)?;
        let end = end - count;
        let mut at = start;
        while at < end {
            let Some(found) = self.find(
                at,
                end,
                &|summary| summary.depth <= depth,
                &|run| run.depth <= depth,
                true,
            )?
            else {
                break;
            };
            self.update(found, found + 1, &mut |run| run.parent = parent)?;
            let child = self
                .seek(found)?
                .ok_or_else(|| Error::mismatch("a purged run's child past the order"))?;
            at = self.end(&child)?;
        }
        Ok(())
    }
}

impl Lane<'_> {
    /// Clear `writer`'s overrides and FIX 4 marks its pin `pin` has reached (§3.5): its overrides
    /// at or below the floor its branch stands on for that pin (`Override::floor`). Answers how
    /// many it cleared.
    pub fn expire(&mut self, writer: Writer, pin: u64) -> Result<usize, Error> {
        let mut gone = 0;
        let mut kept = Vec::with_capacity(self.overrides.len());
        let floor = Override::floor(self.overrides, writer, pin);
        for held in std::mem::take(self.overrides) {
            if held.writer == writer && held.placed.seq <= floor {
                if let Some(spot) = self.order.locate(&held.first)? {
                    self.order.update(spot.total, spot.total + 1, &mut |run| {
                        if let Some(extra) = run.extra.as_mut().map(Arc::make_mut) {
                            extra.under = None;
                            extra.pin = 0;
                        }
                        run.settle();
                    })?;
                }
                gone += 1;
            } else {
                kept.push(held);
            }
        }
        *self.overrides = kept;
        let mut marks = Vec::with_capacity(self.marks.len());
        for mark in std::mem::take(self.marks) {
            if mark.writer == writer && mark.seq <= pin {
                let low = self.order.locate(&mark.first)?;
                let high = self.order.locate(&mark.last)?;
                if let (Some(low), Some(high)) = (low, high) {
                    let held = (mark.writer, mark.seq);
                    self.order.update(low.total, high.total + 1, &mut |run| {
                        if let Some(extra) = run.extra.as_mut().map(Arc::make_mut) {
                            extra.authored.retain(|mark| *mark != held);
                        }
                        run.settle();
                    })?;
                }
                gone += 1;
            } else {
                marks.push(mark);
            }
        }
        *self.marks = marks;
        Ok(gone)
    }
}

impl Text {
    /// Clear `writer`'s overrides and FIX 4 marks its pin `pin` has reached (§3.5).
    pub fn expire(&mut self, writer: Writer, pin: u64) -> Result<usize, Error> {
        Lane {
            order: &mut self.order,
            overrides: &mut self.overrides,
            marks: &mut self.marks,
        }
        .expire(writer, pin)
    }
}

impl Lane<'_> {
    /// A reclaim (§3.5): the fresh writer `to` takes `from`'s frame. Its overrides and FIX 4 marks
    /// become `to`'s, and every run `from` owns is owned by `to`: a moved record's `B` folds
    /// `from`'s records placed past its base, which stand on bases of their own, as far back as
    /// the writer's first, so no seq bounds the runs it must read as its own. A reclaim is rare,
    /// and this walks the order once.
    pub fn reattribute(&mut self, from: Writer, to: Writer) -> Result<(), Error> {
        for held in self.overrides.iter_mut() {
            if held.writer == from {
                held.writer = to;
            }
        }
        let mut marks = Vec::new();
        for mark in self.marks.iter_mut() {
            if mark.writer == from {
                mark.writer = to;
                marks.push((mark.first, mark.last, mark.seq));
            }
        }
        for (first, last, seq) in marks {
            let low = self.order.locate(&first)?;
            let high = self.order.locate(&last)?;
            if let (Some(low), Some(high)) = (low, high) {
                self.order.update(low.total, high.total + 1, &mut |run| {
                    if let Some(extra) = run.extra.as_mut().map(Arc::make_mut) {
                        for held in &mut extra.authored {
                            if *held == (from, seq) {
                                held.0 = to;
                            }
                        }
                    }
                })?;
            }
        }
        let total = self.order.total();
        let mut at = 0;
        while let Some(found) =
            self.order
                .find(at, total, &|_| true, &|run| run.author() == from, false)?
        {
            let spot = self
                .order
                .seek(found)?
                .ok_or_else(|| Error::mismatch("a found run past the order"))?;
            let end = found + u64::from(spot.run.len - spot.offset);
            self.order.update(found, end, &mut |run| {
                if run.first.writer == to {
                    if let Some(extra) = run.extra.as_mut().map(Arc::make_mut) {
                        extra.owner = None;
                    }
                } else {
                    run.extra().owner = Some(to);
                }
                run.settle();
            })?;
            at = end;
        }
        Ok(())
    }
}

impl Text {
    /// A reclaim (§3.5) of this text: `Lane::reattribute`.
    pub fn reattribute(&mut self, from: Writer, to: Writer) -> Result<(), Error> {
        Lane {
            order: &mut self.order,
            overrides: &mut self.overrides,
            marks: &mut self.marks,
        }
        .reattribute(from, to)
    }
}

/// Where a purge's search goes on from, and the run it found that it may take.
pub type Purgeable = (u64, Option<(Id, u32)>);

impl Order {
    /// Whether it holds a dropped run: one descent by the summaries.
    pub fn dropped(&self) -> Result<bool, Error> {
        Ok(self
            .find(
                0,
                self.total(),
                &|summary| summary.dropped > 0,
                &|run| run.dropped.is_some(),
                false,
            )?
            .is_some())
    }

    /// The first dropped run at or past `from` a purge at `pin` may take (§8.3): dropped and
    /// named at or below the pin, and no override carrying or naming it (FIX 3, `overridden`).
    /// Answers its first id and length, and where the search goes on from.
    pub fn purgeable(
        &self,
        from: u64,
        pin: u64,
        overridden: &std::collections::HashSet<Id>,
    ) -> Result<Option<Purgeable>, Error> {
        let total = self.total();
        let Some(found) = self.find(
            from,
            total,
            &|summary| summary.dropped > 0,
            &|run| run.dropped.is_some(),
            false,
        )?
        else {
            return Ok(None);
        };
        let spot = self
            .seek(found)?
            .ok_or_else(|| Error::mismatch("a dropped run past the order"))?;
        let len = spot.run.len - spot.offset;
        let first = spot.id();
        let named = (0..len).any(|offset| overridden.contains(&first.add(offset)));
        let ready = spot.run.dropped.is_some_and(|dropped| dropped <= pin)
            && spot.run.named <= pin
            && !named;
        Ok(Some(if ready {
            (found, Some((first, len)))
        } else {
            (found + u64::from(len), None)
        }))
    }
}

impl Lane<'_> {
    /// What the writers' overrides carry or name: no purge takes it (FIX 3).
    #[must_use]
    pub fn overridden(overrides: &[super::frame::Override]) -> std::collections::HashSet<Id> {
        let mut out = std::collections::HashSet::new();
        for held in overrides {
            out.insert(held.first);
            if let super::tag::Under::After(id) = held.under {
                out.insert(id);
            }
        }
        out
    }
}

impl Text {
    /// Purge every dropped run no record standing at or past `pin` can read (§8.3): whether it
    /// purged any.
    pub fn purge(&mut self, pin: u64) -> Result<bool, Error> {
        let overridden = Lane::overridden(&self.overrides);
        let mut at = 0;
        let mut purged = false;
        while let Some((next, ready)) = self.order.purgeable(at, pin, &overridden)? {
            match ready {
                Some((first, len)) => {
                    self.order.purge(&first, len)?;
                    purged = true;
                }
                None => at = next,
            }
        }
        Ok(purged)
    }
}
