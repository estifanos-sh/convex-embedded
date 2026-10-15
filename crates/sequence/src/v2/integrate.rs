//! Placement by `FugueMax` (`YjsMod`, `arch/spike-summary/vendor/sequence/src/rlanes.rs` `insert`)
//! on a writer's branch: the scan from the item after the left origin up to the right origin
//! passes only what the record could not know (placed after its base by another writer), and
//! stops at the first item it knows. An item a drop at or before the base took out is absent
//! from the record and passed over; a right origin reads through every drop (FIX 2). An item of
//! another writer reads its origins from the branch's tree: its left is its parent, its right the
//! first item placed before it that follows its subtree.
//!
//! The scan's tie-break on placement order never decides here: a record is integrated after every
//! entry its scan can meet, and its own earlier items are known, so the item being placed always
//! sorts after the item it is compared with.

use crate::error::Error;
use crate::id::Id;

use super::frame::Frame;
use super::order::{Order, Spot};
use super::store::Nodes;

/// Where an insert lands: the shared position it goes to (right after its visible left), the
/// visible items before it, its visible left (`canon`, its shared parent) and the item before it
/// in its author's branch (`pred`, an override's target when it is not `canon`).
#[derive(Clone, Debug)]
pub struct Placement {
    pub at: u64,
    pub rank: u64,
    pub depth: u32,
    pub canon: Option<Id>,
    pub pred: Option<Id>,
    /// Items the scan compared with.
    pub scanned: u64,
}

pub struct Integrate<'a> {
    pub order: &'a Order,
    pub nodes: &'a dyn Nodes,
    pub frame: &'a Frame,
    pub base: u64,
}

impl Integrate<'_> {
    fn known(&self, spot: &Spot) -> bool {
        known(
            spot.tag().seq,
            spot.run.writer(),
            self.base,
            self.frame.writer,
        )
    }

    fn absent(&self, spot: &Spot) -> bool {
        absent(spot.run.dropped, self.base)
    }

    fn spot(&self, id: &Id) -> Result<Spot, Error> {
        self.order
            .locate(self.nodes, id)?
            .ok_or_else(|| Error::mismatch("an origin the order does not hold"))
    }

    fn position(&self, id: &Id) -> Result<u64, Error> {
        Ok(self.frame.branch(self.spot(id)?.total))
    }

    /// The right origin, in the branch, of the item at branch position `at`: the first item
    /// placed before it that follows its subtree, read through drops.
    fn right(&self, at: u64, spot: &Spot) -> Result<u64, Error> {
        let total = self.frame.total();
        let mut end = self.frame.end(self.order, self.nodes, at, spot.depth())?;
        while end < total {
            let next = self
                .frame
                .seek(self.order, self.nodes, end)?
                .ok_or_else(|| Error::mismatch("a branch position past the order"))?;
            if next.tag() <= spot.tag() {
                break;
            }
            end = self.frame.end(self.order, self.nodes, end, next.depth())?;
        }
        self.frame.undropped(self.order, self.nodes, end)
    }

    /// Integrate an insert whose record resolved `left` and `right`.
    pub fn place(&self, left: Option<Id>, right: Option<Id>) -> Result<Placement, Error> {
        let total = self.frame.total();
        let left_spot = match &left {
            Some(id) => Some(self.spot(id)?),
            None => None,
        };
        let my_left = left_spot.as_ref().map(|spot| self.frame.branch(spot.total));
        let start = my_left.map_or(0, |at| at + 1);
        let right_at = match &right {
            Some(id) => {
                let spot = self.spot(id)?;
                let raw = self.frame.branch(spot.total);
                if spot.run.dropped.is_some() {
                    self.frame.undropped(self.order, self.nodes, raw)?
                } else {
                    raw
                }
            }
            None => total,
        };
        let mine = my_left.map_or(-1, signed);
        let mut dest = start;
        let mut passed = start;
        let mut scanning = false;
        let mut at = start;
        let mut scanned = 0u64;
        loop {
            if !scanning {
                dest = passed;
            }
            if at >= total || at == right_at {
                break;
            }
            let spot = self
                .frame
                .seek(self.order, self.nodes, at)?
                .ok_or_else(|| Error::mismatch("a branch position past the order"))?;
            if self.absent(&spot) {
                at = self
                    .frame
                    .present(self.order, self.nodes, at, self.base)?
                    .min(right_at.max(at + 1));
                continue;
            }
            if self.known(&spot) {
                break;
            }
            scanned += 1;
            let theirs = match spot.parent() {
                Some(parent) => signed(self.position(&parent)?),
                None => -1,
            };
            if theirs < mine {
                break;
            }
            if theirs == mine {
                let right = self.right(at, &spot)?;
                scanning = right < right_at;
            }
            let rest = u64::from(spot.run.len - spot.offset);
            let mut next = (at + rest).min(self.frame.span(at));
            if right_at > at {
                next = next.min(right_at);
            }
            at = next;
            passed = at;
        }
        // The item before the destination in the branch, as a shared spot: the left origin
        // when nothing was passed.
        let pred = match (dest, left_spot) {
            (0, _) => None,
            (at, Some(spot)) if at == start => Some(spot),
            (at, _) => self.order.seek(self.nodes, self.frame.unbranch(at - 1))?,
        };
        let (rank, canon) = if let Some(spot) = pred.as_ref().filter(|spot| spot.run.visible()) {
            (spot.visible + 1, Some(spot.clone()))
        } else {
            let rank = self.frame.visible_before(self.order, self.nodes, dest)?;
            let canon = if rank == 0 {
                None
            } else {
                Some(
                    self.order
                        .seek_visible(self.nodes, rank - 1)?
                        .ok_or_else(|| Error::mismatch("a visible rank past the order"))?,
                )
            };
            (rank, canon)
        };
        let pred = pred.map(|spot| spot.id());
        Ok(Placement {
            at: canon.as_ref().map_or(0, |spot| spot.total + 1),
            rank,
            depth: canon.as_ref().map_or(0, |spot| spot.depth() + 1),
            canon: canon.as_ref().map(Spot::id),
            pred,
            scanned,
        })
    }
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
#[must_use]
pub fn known(
    seq: u64,
    run_writer: crate::id::Writer,
    base: u64,
    writer: crate::id::Writer,
) -> bool {
    seq <= base || seq >= FOLD || run_writer == writer
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
