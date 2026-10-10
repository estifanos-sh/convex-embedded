//! A fact about each scalar of a text, held by run: one entry for every stretch of one
//! insertion's consecutive scalars that hold the same value, split where a change starts or ends
//! inside one and joined again where neighbours come to agree. A retraction or a mark names its
//! scalars as runs, so what it leaves behind is as many entries as it has runs, never one per
//! scalar.

use imbl::OrdMap as PersistentOrdMap;

use super::text::ScalarKey;
use crate::OperationId;

/// Runs keyed by their first scalar, each holding its last offset and its value.
#[derive(Clone)]
pub(super) struct Runs<V: Clone> {
    runs: PersistentOrdMap<ScalarKey, (u16, V)>,
}

impl<V: Clone> Default for Runs<V> {
    fn default() -> Self {
        Self {
            runs: PersistentOrdMap::new(),
        }
    }
}

impl<V: Clone> Runs<V> {
    pub(super) fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    pub(super) fn get(&self, key: &ScalarKey) -> Option<&V> {
        let (start, (last, value)) = self.runs.range(..=*key).next_back()?;
        (start.insert == key.insert && key.offset <= *last).then_some(value)
    }

    pub(super) fn contains_key(&self, key: &ScalarKey) -> bool {
        self.get(key).is_some()
    }

    /// Set every scalar `first..=last` of `insert` to what `change` makes of its value, `None`
    /// clearing it; `same` says when two values may share a run. It costs the runs it touches and
    /// a logarithm.
    pub(super) fn update(
        &mut self,
        insert: OperationId,
        (first, last): (u16, u16),
        same: &dyn Fn(&V, &V) -> bool,
        change: &dyn Fn(Option<&V>) -> Option<V>,
    ) {
        let at = |offset: u16| ScalarKey { insert, offset };
        let mut hits: Vec<(u16, u16, V)> = Vec::new();
        if let Some((start, (end, value))) = self.runs.range(..at(first)).next_back() {
            if start.insert == insert && *end >= first {
                hits.push((start.offset, *end, value.clone()));
            }
        }
        for (start, (end, value)) in self.runs.range(at(first)..=at(last)) {
            hits.push((start.offset, *end, value.clone()));
        }
        for (start, _, _) in &hits {
            self.runs.remove(&at(*start));
        }
        let mut pieces: Vec<(u16, u16, V)> = Vec::new();
        let mut push = |from: u16, to: u16, value: Option<V>| {
            let Some(value) = value else { return };
            match pieces.last_mut() {
                Some((_, end, held))
                    if u32::from(*end) + 1 == u32::from(from) && same(held, &value) =>
                {
                    *end = to;
                }
                _ => pieces.push((from, to, value)),
            }
        };
        let mut cursor = u32::from(first);
        for (start, end, value) in hits {
            if start < first {
                push(start, first - 1, Some(value.clone()));
            }
            let (from, to) = (start.max(first), end.min(last));
            if cursor < u32::from(from) {
                push(narrow(cursor), from - 1, change(None));
            }
            push(from, to, change(Some(&value)));
            cursor = u32::from(to) + 1;
            if end > last {
                push(last + 1, end, Some(value));
            }
        }
        if cursor <= u32::from(last) {
            push(narrow(cursor), last, change(None));
        }
        let Some((head, _, _)) = pieces.first() else {
            return;
        };
        let head = *head;
        // A neighbour holding the same value either side joins the run it now touches.
        if let Some(before) = head.checked_sub(1) {
            let joined = self
                .runs
                .range(..at(head))
                .next_back()
                .filter(|(start, (end, value))| {
                    start.insert == insert && *end == before && same(value, &pieces[0].2)
                })
                .map(|(start, _)| start.offset);
            if let Some(start) = joined {
                self.runs.remove(&at(start));
                pieces[0].0 = start;
            }
        }
        let tail = pieces.len() - 1;
        if let Some(after) = pieces[tail].1.checked_add(1) {
            let joined = self
                .runs
                .get(&at(after))
                .filter(|(_, value)| same(value, &pieces[tail].2))
                .map(|(end, _)| *end);
            if let Some(end) = joined {
                self.runs.remove(&at(after));
                pieces[tail].1 = end;
            }
        }
        for (from, to, value) in pieces {
            self.runs.insert(at(from), (to, value));
        }
    }
}

/// An offset the caller bounded by a `u16` it was given.
#[expect(
    clippy::cast_possible_truncation,
    reason = "every cursor passed here is at most a u16 offset"
)]
const fn narrow(offset: u32) -> u16 {
    offset as u16
}
