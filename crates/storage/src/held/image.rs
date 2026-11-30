//! A pending record's after-image: the view as it showed once the record was written
//! (docs/spec/mutations/revisions.yaml, Shown).

use std::collections::{BTreeMap, BTreeSet};

use super::Chars;
use super::record::Record;
use super::view::Handle;

/// What the view holds now that a record's image leaves out: the chars of the records after it,
/// every cell placed from the first handle a landing after it could place, and a hide for each
/// delete of those records and each cell those landings took out.
struct Later {
    chars: BTreeSet<Handle>,
    hides: BTreeMap<Handle, u32>,
    from: Handle,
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
            from: Handle::MAX,
        };
        for (_, record) in self.records.range(counter + 1..) {
            Self::past(&mut later, record);
        }
        self.since(&mut later, at, u64::MAX);
        self.shown(&later)
    }

    /// Keeps the image of each record after `counter` that keeps none yet, before the view loses
    /// what they showed (`counter` leaving it, or a realign taking seed cells out): one walk down
    /// those records, one render each.
    pub(super) fn freeze(&mut self, counter: i64) {
        let mut later = Later {
            chars: BTreeSet::new(),
            hides: BTreeMap::new(),
            from: Handle::MAX,
        };
        let mut above = u64::MAX;
        let mut kept = Vec::new();
        for (each, record) in self.records.range(counter + 1..).rev() {
            self.since(&mut later, record.sequence, above);
            above = record.sequence;
            if !self.images.contains_key(each) {
                kept.push((*each, self.shown(&later)));
            }
            Self::past(&mut later, record);
        }
        self.images.extend(kept);
    }

    fn past(later: &mut Later, record: &Record) {
        for insert in &record.inserts {
            later
                .chars
                .extend(insert.handle..insert.handle + insert.len);
        }
        for delete in &record.deletes {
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
            later.from = later.from.min(arrived.first);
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
            if cells.end <= later.from
                && later.chars.range(cells.clone()).next().is_none()
                && later.hides.range(cells).next().is_none()
            {
                if piece.hidden == 0 {
                    out.push_str(&piece.text);
                }
                continue;
            }
            for (handle, c) in (piece.first..).zip(piece.text.chars()) {
                let unhidden = later.hides.get(&handle).copied().unwrap_or(0);
                if handle < later.from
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
