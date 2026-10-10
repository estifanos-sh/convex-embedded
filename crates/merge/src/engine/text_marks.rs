use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap},
};

use super::{
    text_mark_index::{MarkEntry, MarkIndex, Winners},
    text_mark_tree::{After, Point},
    OpRef, Priority, TextState,
};

/// The marks covering the rank a read has reached, advanced one rank at a time: the windows
/// covering its first scalar found once in the mark tree, then each later window met as the read
/// reaches its start, so a page touches the windows over it and none elsewhere. Open windows are
/// kept per key by priority and their closings in a heap, so opening or closing one costs a
/// logarithm of the open windows, and only the keys a window opened or closed on are derived
/// again.
pub(super) struct MarkSweep<'a> {
    index: &'a MarkIndex,
    upcoming: After<'a>,
    /// The next window to open: the rank it starts at, its mark and its end.
    next: Option<(usize, &'a Priority, &'a Point)>,
    /// The open windows, per key by priority.
    active: BTreeMap<&'a str, BTreeMap<&'a Priority, &'a MarkEntry>>,
    /// Each open window by the rank it closes at, least first.
    closings: BinaryHeap<Reverse<(usize, &'a Priority)>>,
    /// The keys a window opened or closed on since winners were last derived.
    changed: BTreeSet<&'a str>,
}

impl<'a> MarkSweep<'a> {
    /// The sweep standing at `rank`: every window covering the scalar there.
    pub(super) fn new(state: &'a TextState, rank: usize) -> Self {
        let at = state
            .scalar_key(rank)
            .map_or(Point::Last, |key| Point::At(key, 0));
        let mut sweep = Self {
            index: state.mark_index(),
            upcoming: state.mark_tree().after(&at, state.order()),
            next: None,
            active: BTreeMap::new(),
            closings: BinaryHeap::new(),
            changed: BTreeSet::new(),
        };
        for (mark, end) in state.mark_tree().covering(&at, state.order()) {
            if let Some(closes) = state.through(end).filter(|closes| *closes > rank) {
                sweep.open(mark, closes);
            }
        }
        sweep.next = sweep.upcoming(state);
        sweep
    }

    fn upcoming(&mut self, state: &TextState) -> Option<(usize, &'a Priority, &'a Point)> {
        for (mark, start, end) in self.upcoming.by_ref() {
            if let Some(opens) = state.below(start) {
                return Some((opens, mark, end));
            }
        }
        None
    }

    fn open(&mut self, mark: &'a Priority, closes: usize) {
        let entry = self.index.entry(mark);
        let key = entry.key.as_str();
        self.active.entry(key).or_default().insert(mark, entry);
        self.closings.push(Reverse((closes, mark)));
        self.changed.insert(key);
    }

    /// Stand at `rank`, which must not be below the rank the sweep last stood at.
    pub(super) fn advance(&mut self, state: &TextState, rank: usize) {
        while let Some((opens, mark, end)) = self.next {
            if opens > rank {
                break;
            }
            if let Some(closes) = state.through(end).filter(|closes| *closes > rank) {
                self.open(mark, closes);
            }
            self.next = self.upcoming(state);
        }
        while let Some(&Reverse((closes, mark))) = self.closings.peek() {
            if closes > rank {
                break;
            }
            self.closings.pop();
            let key = self.index.entry(mark).key.as_str();
            if let Some(open) = self.active.get_mut(key) {
                if open.remove(mark).is_some() {
                    self.changed.insert(key);
                }
                if open.is_empty() {
                    self.active.remove(key);
                }
            }
        }
    }

    /// Per key, the highest open window whose author had not seen `source`, the insertion that
    /// wrote the scalar: the same for every scalar of one source while no window opens or closes.
    pub(super) fn winners(&mut self, source: &OpRef) -> Winners<'a> {
        self.changed.clear();
        self.active
            .iter()
            .filter_map(|(key, open)| Some((*key, Self::winner(open, source)?)))
            .collect()
    }

    /// Brings `winners`, derived for `source`, up to the windows opened and closed since, deriving
    /// only the keys they changed; whether any key did.
    pub(super) fn update(&mut self, winners: &mut Winners<'a>, source: &OpRef) -> bool {
        let mut moved = false;
        for key in std::mem::take(&mut self.changed) {
            let winner = self
                .active
                .get(key)
                .and_then(|open| Self::winner(open, source));
            let held = match winner {
                Some(entry) => winners.insert(key, entry),
                None => winners.remove(key),
            };
            moved |= match (held, winner) {
                (Some(held), Some(entry)) => !std::ptr::eq(held, entry),
                (held, winner) => held.is_some() || winner.is_some(),
            };
        }
        moved
    }

    /// [`Self::update`], naming each key it derived again in `changed`.
    pub(super) fn update_keys(
        &mut self,
        winners: &mut Winners<'a>,
        source: &OpRef,
        changed: &mut Vec<&'a str>,
    ) {
        for key in std::mem::take(&mut self.changed) {
            match self
                .active
                .get(key)
                .and_then(|open| Self::winner(open, source))
            {
                Some(entry) => winners.insert(key, entry),
                None => winners.remove(key),
            };
            changed.push(key);
        }
    }

    fn winner(
        open: &BTreeMap<&'a Priority, &'a MarkEntry>,
        source: &OpRef,
    ) -> Option<&'a MarkEntry> {
        open.values()
            .rev()
            .copied()
            .find(|entry| !entry.op.saw(source))
    }
}
