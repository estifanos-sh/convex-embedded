//! docs/spec/mutations/revisions.yaml, Shown

use std::collections::{BTreeMap, BTreeSet};

use super::Chars;
use super::record::Record;
use super::view::Handle;

#[derive(Default)]
struct Later {
    touched: Vec<(Handle, u32)>,
    chars: BTreeSet<Handle>,
    hides: BTreeMap<Handle, u32>,
    placed: BTreeMap<Handle, Handle>,
}

impl Later {
    fn shows(&self, handle: Handle, hidden: u32) -> bool {
        let unhidden = self.hides.get(&handle).copied().unwrap_or(0);
        hidden.saturating_sub(unhidden) == 0
            && !self.chars.contains(&handle)
            && self
                .placed
                .range(..=handle)
                .next_back()
                .is_none_or(|(_, end)| *end <= handle)
    }
}

impl Chars {
    /// docs/spec/mutations/revisions.yaml, Shown
    #[must_use]
    pub fn image(&self, counter: i64) -> String {
        if let Some(kept) = self.images.get(&counter) {
            return kept.clone();
        }
        let at = self
            .records
            .get(&counter)
            .map_or(self.sequence, |record| record.sequence);
        let mut later = Later::default();
        let mut shown = self.standing();
        for (_, record) in self.records.range(counter + 1..) {
            Self::past(&mut later, record);
        }
        self.since(&mut later, at, u64::MAX);
        self.settle(&mut later, &mut shown);
        shown.values().copied().collect()
    }

    /// docs/spec/mutations/revisions.yaml, Shown
    pub(super) fn freeze(&mut self, counter: i64) {
        let mut imaged = self.images.range(counter + 1..).map(|(each, _)| *each);
        let walked = &mut self.work.walked;
        let Some(lowest) = self
            .records
            .range(counter + 1..)
            .map(|(each, _)| each)
            .find(|each| {
                *walked += 1;
                imaged.next() != Some(*each)
            })
        else {
            return;
        };
        let mut later = Later::default();
        let mut shown = self.standing();
        let mut above = u64::MAX;
        let mut kept = Vec::new();
        for (each, record) in self.records.range(lowest..).rev() {
            self.since(&mut later, record.sequence, above);
            above = record.sequence;
            if !self.images.contains_key(&each) {
                self.settle(&mut later, &mut shown);
                kept.push((each, shown.values().copied().collect()));
            }
            Self::past(&mut later, record);
        }
        for (each, image) in kept {
            self.unsaved.record(each);
            self.images.insert(each, image);
        }
    }

    fn past(later: &mut Later, record: &Record) {
        for insert in record.inserts() {
            later.touched.push((insert.handle, insert.len));
            later
                .chars
                .extend(insert.handle..insert.handle + insert.len);
        }
        for delete in record.deletes() {
            later.touched.push((delete.handle, delete.len));
            for handle in delete.handle..delete.handle + delete.len {
                *later.hides.entry(handle).or_default() += 1;
            }
        }
    }

    fn since(&self, later: &mut Later, at: u64, through: u64) {
        if at >= through {
            return;
        }
        for arrived in self
            .arrived
            .range(at + 1..=through)
            .map(|(_, arrived)| arrived)
        {
            later
                .touched
                .extend(arrived.placed.iter().chain(&arrived.hid));
            for (handle, len) in &arrived.placed {
                later.placed.insert(*handle, handle + len);
            }
            for (handle, len) in &arrived.hid {
                for each in *handle..handle + len {
                    *later.hides.entry(each).or_default() += 1;
                }
            }
        }
    }

    fn standing(&self) -> BTreeMap<u64, &str> {
        let mut place = 0;
        let runs = self.view.tree.spans().filter_map(|piece| {
            let at = place;
            place += u64::from(piece.len);
            (piece.hidden == 0).then(|| (at, piece.text()))
        });
        runs.collect()
    }

    fn settle<'a>(&'a self, later: &mut Later, shown: &mut BTreeMap<u64, &'a str>) {
        for (first, len) in std::mem::take(&mut later.touched) {
            for handle in first..first + len {
                let Some(at) = self.view.tree.find(handle) else {
                    continue;
                };
                let (before, ()) = self.view.tree.prefix(at);
                let piece = self.view.tree.span(at);
                let place = before.items + u64::from(at.item);
                cut(shown, place);
                if later.shows(handle, piece.hidden) {
                    shown.insert(place, piece.chars(at.item, 1));
                }
            }
        }
    }
}

/// docs/spec/mutations/revisions.yaml, Shown
fn cut(shown: &mut BTreeMap<u64, &str>, place: u64) {
    let Some((&start, &run)) = shown.range(..=place).next_back() else {
        return;
    };
    let Ok(into) = usize::try_from(place - start) else {
        return;
    };
    let Some((offset, found)) = run.char_indices().nth(into) else {
        return;
    };
    let (head, tail) = run.split_at(offset);
    if head.is_empty() {
        shown.remove(&start);
    } else {
        shown.insert(start, head);
    }
    if let Some(tail) = tail.get(found.len_utf8()..).filter(|tail| !tail.is_empty()) {
        shown.insert(place + 1, tail);
    }
}
