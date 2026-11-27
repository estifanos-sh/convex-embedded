//! The actions asleep: each an effect awaiting the wall-clock time it wakes at, held in wake
//! order so an exchange costs the actions that wake and a logarithm of those asleep.

#[cfg(feature = "counters")]
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::BTreeSet;

use rustc_hash::FxHashMap;

/// A wake time, ordered as `f64::total_cmp` orders it.
#[derive(Clone, Copy)]
struct Until(f64);

impl PartialEq for Until {
    fn eq(&self, other: &Self) -> bool {
        self.0.total_cmp(&other.0).is_eq()
    }
}

impl Eq for Until {}

impl PartialOrd for Until {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Until {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

#[derive(Default)]
pub(super) struct Sleepers {
    by_time: BTreeSet<(Until, u64, u64)>,
    by_effect: FxHashMap<(u64, u64), Until>,
    #[cfg(feature = "counters")]
    visits: Cell<u64>,
}

impl Sleepers {
    pub(super) fn insert(&mut self, run: u64, effect: u64, until: f64) {
        let until = Until(until);
        if let Some(held) = self.by_effect.insert((run, effect), until) {
            self.by_time.remove(&(held, run, effect));
        }
        self.by_time.insert((until, run, effect));
    }

    pub(super) fn remove(&mut self, run: u64, effect: u64) {
        #[cfg(feature = "counters")]
        self.visits.set(self.visits.get() + 1);
        if let Some(until) = self.by_effect.remove(&(run, effect)) {
            self.by_time.remove(&(until, run, effect));
        }
    }

    /// The earliest wake time.
    pub(super) fn wake(&self) -> Option<f64> {
        #[cfg(feature = "counters")]
        self.visits.set(self.visits.get() + 1);
        self.by_time.first().map(|(until, _, _)| until.0)
    }

    /// The actions whose time is `now` or before, taken in wake order.
    pub(super) fn take_due(&mut self, now: f64) -> Vec<(u64, u64)> {
        let mut due = Vec::new();
        loop {
            #[cfg(feature = "counters")]
            self.visits.set(self.visits.get() + 1);
            match self.by_time.first() {
                Some((until, _, _)) if until.0 <= now => {}
                _ => return due,
            }
            if let Some((_, run, effect)) = self.by_time.pop_first() {
                self.by_effect.remove(&(run, effect));
                due.push((run, effect));
            }
        }
    }

    /// The sleeping entries examined since the engine opened.
    #[cfg(feature = "counters")]
    pub(super) fn visits(&self) -> u64 {
        self.visits.get()
    }
}
