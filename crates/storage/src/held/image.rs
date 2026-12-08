//! A pending record's after-image: the view as it showed once the record was written
//! (docs/spec/mutations/revisions.yaml, Shown).

use std::collections::{BTreeMap, BTreeSet};

use super::Chars;
use super::record::Record;
use super::view::Handle;

/// What the view holds now that a record's image leaves out: the chars of the records after it,
/// the cells each landing after it placed, as disjoint runs by their first handle, and a hide for
/// each delete of those records and each cell those landings took out.
struct Later {
    chars: BTreeSet<Handle>,
    hides: BTreeMap<Handle, u32>,
    placed: BTreeMap<Handle, Handle>,
}

impl Later {
    /// Whether a landing after it placed a cell of `cells`.
    fn placed(&self, cells: std::ops::Range<Handle>) -> bool {
        self.placed
            .range(..cells.end)
            .next_back()
            .is_some_and(|(_, end)| *end > cells.start)
    }
}

impl Chars {
    /// The image of the record `counter`: the one kept for it when a record before it left the
    /// view, else the view with every later record taken off and every landing since undone.
    #[must_use]
    pub fn image(&self, counter: i64) -> String {
        if let Some(kept) = self.images.get(&counter) {
            return kept.clone();
        }
        let at = self
            .records
            .get(&counter)
            .map_or(self.sequence, |record| record.sequence);
        let mut later = Later {
            chars: BTreeSet::new(),
            hides: BTreeMap::new(),
            placed: BTreeMap::new(),
        };
        for (_, record) in self.records.range(counter + 1..) {
            Self::past(&mut later, record);
        }
        self.since(&mut later, at, u64::MAX);
        self.shown(&later)
    }

    /// Keeps the image of each record after `counter` that keeps none yet, before the view loses
    /// what they showed (`counter` leaving it, or a realign taking seed cells out): one walk down
    /// the records from the last to the lowest that keeps none, one render each, each written
    /// with its record's row. The records below that one keep theirs, so the walk stops there.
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
        let mut later = Later {
            chars: BTreeSet::new(),
            hides: BTreeMap::new(),
            placed: BTreeMap::new(),
        };
        let mut above = u64::MAX;
        let mut kept = Vec::new();
        for (each, record) in self.records.range(lowest..).rev() {
            self.since(&mut later, record.sequence, above);
            above = record.sequence;
            if !self.images.contains_key(&each) {
                kept.push((each, self.shown(&later)));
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
            later
                .chars
                .extend(insert.handle..insert.handle + insert.len);
        }
        for delete in record.deletes() {
            for handle in delete.handle..delete.handle + delete.len {
                *later.hides.entry(handle).or_default() += 1;
            }
        }
    }

    /// The landings past `at` through `through`.
    fn since(&self, later: &mut Later, at: u64, through: u64) {
        if at >= through {
            return;
        }
        for arrived in self
            .arrived
            .range(at + 1..=through)
            .map(|(_, arrived)| arrived)
        {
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

    fn shown(&self, later: &Later) -> String {
        let mut out = String::new();
        for piece in self.view.tree.spans() {
            let cells = piece.first..piece.first.saturating_add(piece.len);
            if !later.placed(cells.clone())
                && later.chars.range(cells.clone()).next().is_none()
                && later.hides.range(cells).next().is_none()
            {
                if piece.hidden == 0 {
                    out.push_str(piece.text());
                }
                continue;
            }
            for (handle, c) in (piece.first..).zip(piece.text().chars()) {
                let unhidden = later.hides.get(&handle).copied().unwrap_or(0);
                if !later.placed(handle..handle + 1)
                    && !later.chars.contains(&handle)
                    && piece.hidden.saturating_sub(unhidden) == 0
                {
                    out.push(c);
                }
            }
        }
        out
    }
}
