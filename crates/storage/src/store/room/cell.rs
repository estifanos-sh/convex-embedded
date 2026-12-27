//! docs/spec/sync/peers.yaml, Floored, Absorbed, Whole, Superseded, Landed

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Unbounded};

use sequence::room::{Author, Rank, Reference};

use super::key::Op;

#[derive(Default)]
pub(super) struct Cell {
    pub(super) landed: Option<Landed>,
    pub(super) resets: BTreeSet<Rank>,
    pub(super) live: BTreeSet<Rank>,
    /// docs/spec/sync/peers.yaml, Absorbed, Whole, Superseded
    pub(super) whole: BTreeSet<Rank>,
    pub(super) sums: Sums,
    /// docs/spec/sync/peers.yaml, Offered
    pub(super) reoffer: bool,
}

/// docs/spec/sync/peers.yaml, Landed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Landed {
    pub(super) floor: Rank,
    pub(super) source: [u8; 32],
}

impl Landed {
    pub(super) fn of((reference, op): &(Reference, u32)) -> Self {
        Self {
            floor: reference.rank(*op),
            source: reference.digest,
        }
    }
}

#[derive(Default)]
pub(super) struct Sums {
    pub(super) amounts: BTreeMap<Rank, i64>,
    pub(super) total: i128,
}

impl Sums {
    pub(super) fn put(&mut self, rank: Rank, amount: i64) -> bool {
        let std::collections::btree_map::Entry::Vacant(at) = self.amounts.entry(rank) else {
            return false;
        };
        at.insert(amount);
        self.total += i128::from(amount);
        true
    }

    pub(super) fn out(&mut self, rank: &Rank) -> bool {
        let Some(amount) = self.amounts.remove(rank) else {
            return false;
        };
        self.total -= i128::from(amount);
        true
    }
}

impl Cell {
    pub(super) fn floor(&self) -> Option<Rank> {
        self.landed.map(|landed| landed.floor)
    }

    pub(super) fn below(&self, rank: Rank) -> bool {
        self.floor().is_some_and(|floor| rank < floor)
    }

    /// docs/spec/sync/peers.yaml, Floored, Superseded
    pub(super) fn standing(&self, by: &dyn Fn(Author) -> bool) -> (Option<Rank>, usize) {
        let above = self.floor().map_or(Unbounded, Excluded);
        let mut walked = 0;
        let mut counted = |rank: &&Rank| {
            walked += 1;
            by(rank.author)
        };
        let live = self
            .live
            .range((above, Unbounded))
            .rev()
            .find(&mut counted)
            .copied();
        let whole = self.whole.iter().rev().find(&mut counted).copied();
        (live.max(whole), walked)
    }

    /// docs/spec/sync/peers.yaml, Absorbed, Waited
    pub(super) fn under(&self, rank: Rank) -> Option<Rank> {
        let live = self.live.range(..rank).next_back().copied();
        let live = live.filter(|under| self.floor().is_none_or(|floor| *under > floor));
        live.max(self.whole.range(..rank).next_back().copied())
    }

    pub(super) fn placed(&self) -> BTreeSet<Op> {
        self.standing_writes().collect()
    }

    pub(super) fn standing_writes(&self) -> impl Iterator<Item = Op> + '_ {
        self.resets
            .iter()
            .chain(self.sums.amounts.keys())
            .map(|rank| (rank.author, rank.turn, rank.op))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.resets.is_empty() && self.sums.amounts.is_empty()
    }
}

pub(super) fn saturate(sum: i128) -> i64 {
    i64::try_from(sum).unwrap_or(if sum < 0 { i64::MIN } else { i64::MAX })
}
