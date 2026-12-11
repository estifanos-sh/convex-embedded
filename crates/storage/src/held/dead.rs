//! The cells landings took out of a text's head, kept in its view as gaps, each with every
//! landing or record that deleted it, by its least deleting sequence as well, so a base seeks the
//! gaps past its version and the floor those at or below it (docs/spec/principles.yaml, Cost).

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;

use super::Arrived;
use super::view::Handle;

/// A gap's deletions: each the sequence that deleted it and the client whose call did, none for
/// another writer's.
type Removals = Vec<(u64, Option<u32>)>;

#[derive(Clone, Debug, Default)]
pub struct Dead {
    cells: FxHashMap<Handle, Removals>,
    /// Each gap by the least sequence among its deletions.
    least: BTreeSet<(u64, Handle)>,
}

fn least(removals: &Removals) -> u64 {
    removals
        .iter()
        .map(|(sequence, _)| *sequence)
        .min()
        .unwrap_or(u64::MAX)
}

impl Dead {
    #[must_use]
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    #[must_use]
    pub fn contains_key(&self, handle: Handle) -> bool {
        self.cells.contains_key(&handle)
    }

    /// `handle` is a gap deleted by `removals` alone.
    pub fn insert(&mut self, handle: Handle, removals: Removals) {
        self.remove(handle);
        self.least.insert((least(&removals), handle));
        self.cells.insert(handle, removals);
    }

    /// `handle` is a gap deleted by `removal` unless it is one already.
    pub fn first(&mut self, handle: Handle, removal: (u64, Option<u32>)) {
        if !self.cells.contains_key(&handle) {
            self.insert(handle, vec![removal]);
        }
    }

    /// The gap `handle`, where it is one, was deleted by `removal` as well.
    pub fn push(&mut self, handle: Handle, removal: (u64, Option<u32>)) {
        let Some(removals) = self.cells.get_mut(&handle) else {
            return;
        };
        let was = least(removals);
        removals.push(removal);
        if removal.0 < was {
            self.least.remove(&(was, handle));
            self.least.insert((removal.0, handle));
        }
    }

    pub fn remove(&mut self, handle: Handle) -> Option<Removals> {
        let removals = self.cells.remove(&handle)?;
        self.least.remove(&(least(&removals), handle));
        Some(removals)
    }

    pub fn retain(&mut self, keep: &mut dyn FnMut(&Handle) -> bool) {
        let Self { cells, least: by } = self;
        cells.retain(|handle, removals| {
            let kept = keep(handle);
            if !kept {
                by.remove(&(least(removals), *handle));
            }
            kept
        });
    }

    /// Each gap whose every deletion is past `version`, with its deletions.
    pub fn past(&self, version: u64) -> impl Iterator<Item = (Handle, &Removals)> + '_ {
        self.least
            .range((version.saturating_add(1), 0)..)
            .filter_map(|(_, handle)| Some((*handle, self.cells.get(handle)?)))
    }

    /// Each gap some deletion at or below `floor` deleted.
    pub fn through(&self, floor: u64) -> impl Iterator<Item = Handle> + '_ {
        self.least
            .range(..=(floor, Handle::MAX))
            .map(|(_, handle)| *handle)
    }
}

/// docs/spec/mutations/revisions.yaml, Shown: the landings after the first pending record's
/// commit, or after the state its document shows, by the sequence each took, and how many of
/// them took each cell out, which keeps that cell's gap while any does.
#[derive(Clone, Debug, Default)]
pub struct Arrivals {
    by: BTreeMap<u64, Arrived>,
    pins: FxHashMap<Handle, u32>,
}

impl Arrivals {
    pub fn insert(&mut self, sequence: u64, arrived: Arrived) {
        if let Some(was) = self.by.remove(&sequence) {
            self.unpin(&was);
        }
        for (handle, len) in &arrived.hid {
            for each in *handle..handle + len {
                *self.pins.entry(each).or_default() += 1;
            }
        }
        self.by.insert(sequence, arrived);
    }

    fn unpin(&mut self, arrived: &Arrived) {
        for (handle, len) in &arrived.hid {
            for each in *handle..handle + len {
                if let Some(pins) = self.pins.get_mut(&each) {
                    *pins -= 1;
                    if *pins == 0 {
                        self.pins.remove(&each);
                    }
                }
            }
        }
    }

    /// The landings at or below `through`, all with none, leave; answers their sequences.
    pub fn leave(&mut self, through: Option<u64>) -> Vec<u64> {
        let kept = match through {
            Some(through) => self.by.split_off(&(through.saturating_add(1))),
            None => BTreeMap::new(),
        };
        let left = std::mem::replace(&mut self.by, kept);
        let mut sequences = Vec::with_capacity(left.len());
        for (sequence, arrived) in left {
            self.unpin(&arrived);
            sequences.push(sequence);
        }
        sequences
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.by.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by.is_empty()
    }

    #[must_use]
    pub fn pinned(&self, handle: Handle) -> bool {
        self.pins.contains_key(&handle)
    }

    #[must_use]
    pub fn get(&self, sequence: u64) -> Option<&Arrived> {
        self.by.get(&sequence)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&u64, &Arrived)> {
        self.by.iter()
    }

    pub fn range(
        &self,
        range: impl std::ops::RangeBounds<u64>,
    ) -> impl Iterator<Item = (&u64, &Arrived)> {
        self.by.range(range)
    }
}
