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
        let mut changed = BTreeMap::new();
        for (_, record) in self.records.range(counter + 1..) {
            Self::past(&mut later, record);
        }
        self.since(&mut later, at, u64::MAX);
        self.settle(&mut later, &mut changed);
        self.shown(&changed)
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
        let mut changed = BTreeMap::new();
        let mut above = u64::MAX;
        let mut kept = Vec::new();
        for (each, record) in self.records.range(lowest..).rev() {
            self.since(&mut later, record.sequence, above);
            above = record.sequence;
            if !self.images.contains_key(&each) {
                self.settle(&mut later, &mut changed);
                kept.push((each, self.shown(&changed)));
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

    fn settle<'a>(&'a self, later: &mut Later, changed: &mut BTreeMap<u64, Option<&'a str>>) {
        for (first, len) in std::mem::take(&mut later.touched) {
            for handle in first..first + len {
                let Some(at) = self.view.tree.find(handle) else {
                    continue;
                };
                let (before, ()) = self.view.tree.prefix(at);
                let piece = self.view.tree.span(at);
                let place = before.items + u64::from(at.item);
                let showed = later.shows(handle, piece.hidden);
                if showed == (piece.hidden == 0) {
                    changed.remove(&place);
                } else {
                    changed.insert(place, showed.then(|| piece.chars(at.item, 1)));
                }
            }
        }
    }

    fn shown(&self, changed: &BTreeMap<u64, Option<&str>>) -> String {
        let mut out = String::new();
        let mut ahead = changed.iter().peekable();
        let mut visible = 0;
        while let Some(found) = self.view.tree.seek(&|sum| sum.shown, visible) {
            let piece = self.view.tree.span(found.at);
            let start = found.before.items;
            visible += u64::from(piece.len);
            while let Some((_, then)) = ahead.next_if(|(place, _)| **place < start) {
                out.extend(*then);
            }
            let mut from = 0;
            while let Some((place, then)) =
                ahead.next_if(|(place, _)| **place < start + u64::from(piece.len))
            {
                let at = u32::try_from(place - start).unwrap_or(piece.len);
                out.push_str(piece.chars(from, at - from));
                out.extend(*then);
                from = at + 1;
            }
            out.push_str(piece.chars(from, piece.len - from));
        }
        out.extend(ahead.filter_map(|(_, then)| *then));
        out
    }
}
