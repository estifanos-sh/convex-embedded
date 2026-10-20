//! Placement on a writer's branch (docs/laws/conflicts.md, Positions): two writes into one gap
//! render in the order they were placed. The scan from the item after the left origin passes
//! every item the record could not know (placed after its base by another writer, so before the
//! record) that stands in the left origin's subtree, and stops at the first item it knows or at an
//! item outside that subtree. An item a drop at or before the base took out is absent from the
//! record and passed over (docs/laws/retention.md). The first item the record knew past its left
//! is the one its author saw there, so a record names only its left origin.
//!
//! A placement reads only what its record knew and the parents of what it passes, never a later
//! item's origins, so an entry placed before a record and applied after it lands where the record
//! would have passed it: a fold is transparent to the entries that move its base, and what a
//! record resolves never depends on where a tombstone stands.

use crate::error::Error;
use crate::id::Id;

use super::frame::Frame;
use super::order::{Order, Spot};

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
    /// Items the scan compared with.
    pub scanned: u64,
}

pub struct Integrate<'a> {
    pub order: &'a Order,
    pub frame: &'a Frame,
    pub base: u64,
}

impl Integrate<'_> {
    fn known(&self, spot: &Spot) -> bool {
        known(
            spot.tag().seq,
            self.order.author(&spot.run),
            self.base,
            self.frame.writer,
        )
    }

    fn absent(&self, spot: &Spot) -> bool {
        absent(spot.run.dropped, self.base)
    }

    fn spot(&self, id: &Id) -> Result<Spot, Error> {
        self.order
            .locate(id)?
            .ok_or_else(|| Error::mismatch("an origin the order does not hold"))
    }

    fn position(&self, id: &Id) -> Result<u64, Error> {
        Ok(self.frame.branch(self.spot(id)?.total))
    }

    /// Integrate an insert whose record resolved its left origin at `left`.
    pub fn place(&self, left: Option<&Spot>) -> Result<Placement, Error> {
        let total = self.frame.total();
        let my_left = left.map(|spot| self.frame.branch(spot.total));
        let start = my_left.map_or(0, |at| at + 1);
        let mine = my_left.map_or(-1, signed);
        let mut dest = start;
        let mut at = start;
        let mut scanned = 0u64;
        while at < total {
            let spot = self
                .frame
                .seek(self.order, at)?
                .ok_or_else(|| Error::mismatch("a branch position past the order"))?;
            if self.absent(&spot) {
                at = self.frame.present(self.order, at, self.base)?;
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
            let rest = u64::from(spot.run.len - spot.offset);
            at = (at + rest).min(self.frame.span(at));
            dest = at;
        }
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
