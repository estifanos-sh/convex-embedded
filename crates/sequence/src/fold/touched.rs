use std::collections::hash_map::Entry;

use rustc_hash::FxHashMap;

type Span = (u32, u32);

/// The nodes each row inserted or struck in one text, as runs: a row's first run in place, and
/// only a row with a second run holds a vector of the rest. Keyed by row, not indexed by it: a
/// list holds a text an item, and each would size a row-indexed vector to the whole fold.
#[derive(Default)]
pub(super) struct Touched {
    first: FxHashMap<u32, Span>,
    more: FxHashMap<u32, Vec<Span>>,
}

impl Touched {
    pub(super) fn touch(&mut self, row: u32, node: u32, len: u32) {
        if let Some(spans) = self.more.get_mut(&row) {
            match spans.last_mut() {
                Some((first, held)) if *first + *held == node => *held += len,
                _ => spans.push((node, len)),
            }
            return;
        }
        match self.first.entry(row) {
            Entry::Vacant(vacant) => {
                vacant.insert((node, len));
            }
            Entry::Occupied(mut occupied) => {
                let (first, held) = occupied.get_mut();
                if *first + *held == node {
                    *held += len;
                } else {
                    self.more.insert(row, vec![(node, len)]);
                }
            }
        }
    }

    /// A row's runs in the order it made them.
    pub(super) fn spans(&self, row: u32) -> Option<(Span, Vec<Span>)> {
        let first = self.first.get(&row)?;
        Some((*first, self.more.get(&row).cloned().unwrap_or_default()))
    }

    pub(super) fn remove(&mut self, row: u32) {
        self.first.remove(&row);
        self.more.remove(&row);
    }

    pub(super) fn retain(&mut self, keep: &dyn Fn(u32) -> bool) {
        self.first.retain(|row, _| keep(*row));
        self.more.retain(|row, _| keep(*row));
    }
}
