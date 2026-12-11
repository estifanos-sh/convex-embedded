use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use value::Value;

use super::Work;
use super::covers::Cover;
use super::row::Form;
use super::rows::{Rows, Seen};
use super::runs::Runs;
use super::text::Holds;

pub(super) enum Kept {
    Row,
    Own(Option<Value>),
}

/// docs/spec/fields/conflicts.yaml, Marks
pub(super) struct Mark {
    pub(super) key: Arc<str>,
    pub(super) value: Kept,
    pub(super) nodes: Runs,
}

impl Mark {
    pub(super) fn value<'r, 'h: 'r>(
        &'r self,
        (row, index): Cover,
        holds: &Holds<'h>,
    ) -> Option<&'r Value> {
        match &self.value {
            Kept::Own(value) => value.as_ref(),
            Kept::Row => match holds(row, index) {
                Some((_, Form::Mark { value, .. })) => value.as_ref(),
                _ => None,
            },
        }
    }
}

type Piece = (u32, u32, u32);

/// docs/spec/fields/conflicts.yaml, Keyed
pub(super) struct Over<'a> {
    rows: &'a Rows,
    marks: Vec<(Cover, &'a Mark)>,
    keys: BTreeMap<&'a str, Vec<u32>>,
    dirty: Vec<&'a str>,
}

impl<'a> Over<'a> {
    pub(super) fn walk(
        rows: &'a Rows,
        marks: &'a FxHashMap<Cover, Mark>,
        spans: &[(u32, u32, bool)],
        visit: &mut dyn FnMut(&mut Self, u32, bool) -> bool,
    ) {
        let mut over = Self {
            rows,
            marks: marks.iter().map(|(dot, mark)| (*dot, mark)).collect(),
            keys: BTreeMap::new(),
            dirty: Vec::new(),
        };
        let pieces = over.pieces(spans);
        let mut ends: Vec<(u32, u32)> = Vec::new();
        for (at, (first, len, shown)) in spans.iter().copied().enumerate() {
            let held = pieces.get(at).map_or(&[][..], Vec::as_slice);
            ends.clear();
            ends.extend(held.iter().map(|(_, to, mark)| (*to, *mark)));
            ends.sort_unstable();
            let (mut entered, mut left) = (0, 0);
            for offset in 0..len {
                while let Some((_, mark)) = ends.get(left).filter(|(to, _)| *to == offset) {
                    over.leave(*mark);
                    left += 1;
                }
                while let Some((.., mark)) = held.get(entered).filter(|(from, ..)| *from == offset)
                {
                    over.enter(*mark);
                    entered += 1;
                }
                if !visit(&mut over, first + offset, shown) {
                    return;
                }
            }
            for (_, mark) in &ends[left..] {
                over.leave(*mark);
            }
        }
    }

    fn pieces(&self, spans: &[(u32, u32, bool)]) -> Vec<Vec<Piece>> {
        let mut runs: Vec<Piece> = Vec::new();
        for (at, (_, mark)) in (0u32..).zip(&self.marks) {
            runs.extend(
                mark.nodes
                    .iter()
                    .map(|(first, len)| (first, first + len, at)),
            );
        }
        if runs.is_empty() {
            return Vec::new();
        }
        runs.sort_unstable();
        let mut order: Vec<usize> = (0..spans.len()).collect();
        order.sort_unstable_by_key(|at| spans[*at].0);
        let mut out: Vec<Vec<Piece>> = std::iter::repeat_with(Vec::new).take(spans.len()).collect();
        let mut open: Vec<Piece> = Vec::new();
        let mut next = 0;
        for at in order {
            let (first, len, _) = spans[at];
            let end = first + len;
            while let Some(run) = runs.get(next).copied().filter(|(start, ..)| *start < end) {
                open.push(run);
                next += 1;
            }
            open.retain(|(_, stop, _)| *stop > first);
            let pieces = &mut out[at];
            pieces.extend(open.iter().map(|(start, stop, mark)| {
                ((*start).max(first) - first, (*stop).min(end) - first, *mark)
            }));
            pieces.sort_unstable();
        }
        out
    }

    fn enter(&mut self, mark: u32) {
        let Self {
            rows,
            marks,
            keys,
            dirty,
        } = self;
        let (dot, held) = marks[mark as usize];
        let list = keys.entry(&held.key).or_default();
        let at = list
            .partition_point(|other| rows.order(marks[*other as usize].0, dot) == Ordering::Less);
        list.insert(at, mark);
        dirty.push(&held.key);
    }

    fn leave(&mut self, mark: u32) {
        let (_, held) = self.marks[mark as usize];
        if let Some(list) = self.keys.get_mut(&*held.key) {
            list.retain(|other| *other != mark);
            if list.is_empty() {
                self.keys.remove(&*held.key);
            }
        }
        self.dirty.push(&held.key);
    }

    pub(super) fn changed(&mut self, into: &mut Vec<&'a str>) {
        into.append(&mut self.dirty);
        into.sort_unstable();
        into.dedup();
    }

    pub(super) fn top(&self, key: &str) -> Option<(Cover, &'a Mark)> {
        let at = self.keys.get(key)?.last()?;
        self.marks.get(*at as usize).copied()
    }

    /// docs/spec/fields/merge.yaml, Filter
    pub(super) fn best(
        &self,
        key: &str,
        seen: &Seen,
        work: &mut Work,
    ) -> Option<(Cover, &'a Mark)> {
        let list = self.keys.get(key)?;
        for at in list.iter().rev() {
            let (dot, mark) = self.marks[*at as usize];
            if seen.whole() || seen.knows(self.rows.dot(dot.0)) {
                return Some((dot, mark));
            }
            work.corrected += 1;
        }
        None
    }

    #[cfg(feature = "counters")]
    pub(super) fn all(&self) -> impl Iterator<Item = (Cover, &'a Mark)> + '_ {
        self.keys
            .values()
            .flatten()
            .map(|at| self.marks[*at as usize])
    }
}
