//! docs/spec/queries/watches.yaml, Taken

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Clone, Copy)]
pub(crate) enum Release {
    Handed,
    Replaced,
    Dropped,
}

struct Held<H> {
    at: Option<i64>,
    stood: Option<i64>,
    /// docs/spec/mutations/optimistic.yaml, Native
    releases: u64,
    untaken: u32,
    behind: Vec<(u64, H)>,
}

pub(crate) struct Holds<H> {
    held: Mutex<BTreeMap<u64, Held<H>>>,
    numbered: AtomicU64,
}

impl<H> Holds<H> {
    pub(crate) const fn new() -> Self {
        Self {
            held: Mutex::new(BTreeMap::new()),
            numbered: AtomicU64::new(1),
        }
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<u64, Held<H>>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn open(&self) -> u64 {
        let hold = self.numbered.fetch_add(1, Ordering::Relaxed);
        self.lock().insert(
            hold,
            Held {
                at: None,
                stood: None,
                releases: 0,
                untaken: 0,
                behind: Vec::new(),
            },
        );
        hold
    }

    pub(crate) fn close(&self, hold: u64) -> Vec<H> {
        self.lock().remove(&hold).map_or_else(Vec::new, |client| {
            client.behind.into_iter().map(|(_, hand)| hand).collect()
        })
    }

    pub(crate) fn make(&self, hold: u64) -> Option<i64> {
        let mut open = self.lock();
        let client = open.get_mut(&hold)?;
        client.untaken = client.untaken.saturating_add(1);
        client.at
    }

    /// docs/spec/runtime/kernel.yaml, Acked
    pub(crate) fn applied(&self, hold: u64) -> Option<i64> {
        self.lock().get(&hold)?.at
    }

    /// docs/spec/mutations/optimistic.yaml, Native
    pub(crate) fn held(&self, hold: u64) -> (u64, bool) {
        self.lock().get(&hold).map_or((0, false), |client| {
            (
                client.releases,
                client.untaken > 0 || !client.behind.is_empty(),
            )
        })
    }

    /// docs/spec/mutations/optimistic.yaml, Native
    pub(crate) fn unmake(&self, hold: u64) -> bool {
        self.lock().get_mut(&hold).is_some_and(|client| {
            client.untaken = client.untaken.saturating_sub(1);
            client.untaken == 0
        })
    }

    pub(crate) fn land(
        &self,
        hold: u64,
        landed: Option<i64>,
        took: u32,
        hands: Vec<(u64, H)>,
    ) -> Vec<(H, Release)> {
        let mut open = self.lock();
        let Some(client) = open.get_mut(&hold) else {
            return hands
                .into_iter()
                .map(|(_, hand)| (hand, Release::Dropped))
                .collect();
        };
        client.untaken = client.untaken.saturating_sub(took);
        client.stood = landed;
        client.behind.extend(hands);
        client.released()
    }

    pub(crate) fn release(&self, hold: u64) -> Vec<(H, Release)> {
        self.lock()
            .get_mut(&hold)
            .map_or_else(Vec::new, Held::released)
    }

    pub(crate) fn clear(&self, hold: u64) -> Vec<H> {
        self.lock().get_mut(&hold).map_or_else(Vec::new, |client| {
            client.untaken = 0;
            client.releases = client.releases.wrapping_add(1);
            std::mem::take(&mut client.behind)
                .into_iter()
                .map(|(_, hand)| hand)
                .collect()
        })
    }
}

impl<H> Held<H> {
    fn released(&mut self) -> Vec<(H, Release)> {
        if self.untaken > 0 {
            return Vec::new();
        }
        self.at = self.stood;
        self.releases = self.releases.wrapping_add(1);
        let mut seen = BTreeSet::new();
        let mut released: Vec<(H, Release)> = std::mem::take(&mut self.behind)
            .into_iter()
            .rev()
            .map(|(subscriber, hand)| {
                let release = if seen.insert(subscriber) {
                    Release::Handed
                } else {
                    Release::Replaced
                };
                (hand, release)
            })
            .collect();
        released.reverse();
        released
    }
}
