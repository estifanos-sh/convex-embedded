//! Collection (docs/laws/retention.md): a drop takes tombstones out of every view at its seq, a
//! purge takes a dropped run's bytes out once nothing retained or placed later can read it, and
//! expiry clears a writer's overrides and own-authored-delete marks once its pin reaches them.
//! Which runs qualify is the caller's rule (the tombstone rule, the `named` watermark, an
//! override's runs); these are the writes.

use std::sync::Arc;

use crate::error::Error;
use crate::id::{Id, Writer};

use super::frame::Override;
use super::held::Held;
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

    /// Purge the dropped items `first..first + len`, consecutive in one run, by contraction:
    /// the items they parent take their place under their parent, their subtree rises by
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
    /// Clear `writer`'s overrides, own-authored-delete marks and own runs (`Order::own`) its pin
    /// `pin` has reached: its overrides at or below the floor its branch stands on for that pin
    /// (`Override::floor`). Answers how many it cleared.
    pub fn expire(&mut self, writer: Writer, pin: u64) -> Result<usize, Error> {
        let floor = Override::floor(self.overrides, writer, pin);
        let overrides = self.overrides.take(writer, floor);
        for held in &overrides {
            if let Some(spot) = self.order.locate(&held.first)? {
                self.order.update(spot.total, spot.total + 1, &mut |run| {
                    if let Some(branch) = run
                        .extra
                        .as_mut()
                        .and_then(|extra| Arc::make_mut(extra).branched())
                    {
                        branch.under = None;
                        branch.pin = 0;
                    }
                    run.settle();
                })?;
            }
        }
        let marks = self.marks.take(writer, pin);
        for mark in &marks {
            let low = self.order.locate(&mark.first)?;
            let high = self.order.locate(&mark.last)?;
            if let (Some(low), Some(high)) = (low, high) {
                let aliases = self.order.aliases.clone();
                self.order.update(low.total, high.total + 1, &mut |run| {
                    if let Some(branch) = run
                        .extra
                        .as_mut()
                        .and_then(|extra| Arc::make_mut(extra).branched())
                    {
                        branch.authored.retain(|(author, seq)| {
                            aliases.of(*author) != mark.writer || *seq != mark.seq
                        });
                    }
                    run.settle();
                })?;
            }
        }
        let own = self.order.own.take(writer, pin);
        Ok(overrides.len() + marks.len() + own.len())
    }
}

impl Text {
    /// Clear `writer`'s overrides and own-authored-delete marks its pin `pin` has reached.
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
    /// A reclaim: the fresh writer `to` takes `from`'s frame. Its overrides and
    /// own-authored-delete marks become `to`'s, and the order reads every run and authored
    /// placement of `from` as `to`'s through its aliases (`Order::author`), so nothing in the order
    /// is rewritten: the cost is the overrides and marks held.
    pub fn reclaim(&mut self, from: Writer, to: Writer) {
        if self.order.aliases.of(from) == to {
            return;
        }
        self.overrides.rename(from, to);
        self.marks.rename(from, to);
        self.order.own.rename(from, to);
        self.order.aliases = self.order.aliases.add(from, to);
    }
}

impl Text {
    /// A reclaim of this text: `Lane::reclaim`.
    pub fn reclaim(&mut self, from: Writer, to: Writer) {
        Lane {
            order: &mut self.order,
            overrides: &mut self.overrides,
            marks: &mut self.marks,
        }
        .reclaim(from, to);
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

    /// The first dropped run at or past `from` a purge at `pin` may take: dropped and
    /// named at or below the pin, and no override carrying or naming it (`overrides`).
    /// The descent enters only subtrees holding a run the pin has passed (`Summary::waits`).
    /// Answers its first id and length, and where the search goes on from.
    pub fn purgeable(
        &self,
        from: u64,
        pin: u64,
        overrides: &Held<Override>,
    ) -> Result<Option<Purgeable>, Error> {
        let total = self.total();
        let Some(found) = self.find(
            from,
            total,
            &|summary| summary.waits <= pin,
            &|run| run.dropped.is_some_and(|dropped| dropped <= pin) && run.named <= pin,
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
        Ok(Some(if overrides.names(&first, len) {
            (found + u64::from(len), None)
        } else {
            (found, Some((first, len)))
        }))
    }
}

impl Text {
    /// Purge every dropped run no record standing at or past `pin` can read: whether it
    /// purged any.
    pub fn purge(&mut self, pin: u64) -> Result<bool, Error> {
        let mut at = 0;
        let mut purged = false;
        while let Some((next, ready)) = self.order.purgeable(at, pin, &self.overrides)? {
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
