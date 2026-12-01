//! The indexes a held field's writers are held under past the dictionary's, as maximal runs
//! (docs/spec/sync/peers.yaml, Indexed): a session's later writers and the device's own retired
//! ones take the highest index none holds, found by stepping over runs, never index by index.

use std::collections::BTreeMap;

/// Each run of held indexes, by its highest index, to its lowest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Runs(BTreeMap<u32, u32>);

impl Runs {
    /// The lowest index of the run holding `at`, none where no run holds it.
    fn low(&self, at: u32) -> Option<u32> {
        self.0
            .range(at..)
            .next()
            .and_then(|(_, low)| (*low <= at).then_some(*low))
    }

    #[must_use]
    pub fn holds(&self, at: u32) -> bool {
        self.low(at).is_some()
    }

    /// `at` is held, joining the runs beside it.
    pub fn hold(&mut self, at: u32) {
        if self.holds(at) {
            return;
        }
        let mut high = at;
        if let Some(above) = at.checked_add(1)
            && let Some((&top, &low)) = self.0.range(above..).next()
            && low == above
        {
            self.0.remove(&top);
            high = top;
        }
        let low = at
            .checked_sub(1)
            .and_then(|below| self.0.remove(&below))
            .unwrap_or(at);
        self.0.insert(high, low);
    }

    /// `at` is held no more, splitting its run.
    pub fn free(&mut self, at: u32) {
        let Some((&high, &low)) = self.0.range(at..).next() else {
            return;
        };
        if low > at {
            return;
        }
        self.0.remove(&high);
        if at > low {
            self.0.insert(at - 1, low);
        }
        if high > at {
            self.0.insert(high, at + 1);
        }
    }

    /// The highest index from `top` down to `floor` no run holds, none where every one is held:
    /// the run holding `top`, if any, is stepped over whole, and the index below it is free, for
    /// runs are maximal.
    #[must_use]
    pub fn highest(&self, top: u32, floor: u32) -> Option<u32> {
        match self.low(top) {
            None => Some(top),
            Some(low) => low.checked_sub(1).filter(|below| *below >= floor),
        }
    }

    /// How many runs it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
