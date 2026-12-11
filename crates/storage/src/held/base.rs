//! A declared whole-value write against the keyed view at the version its client was handed,
//! plus every row of this device's writer, landed or not (docs/spec/fields/base.yaml, Device):
//! `B(V, client)`. The edit is the engine's diff
//! of the argument against render(B) (docs/spec/fields/kinds.yaml, Diff): deletes of B's cells
//! and an insert placed first in B's gap, ahead of keyed chars that landed after V. Nothing of B
//! leaves the device; the edit is keyed at send.

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Change;
use sequence::Diff;
use value::Value;

use super::Chars;
use super::record::{Delete, Insert, Mutation, Record, Target};
use super::view::{Cell, Handle, Piece, fits, lost};
use crate::error::StorageError;

/// The edit a write makes of B: the cell before the run of B it deletes, that run as runs of
/// handles each of one piece, and the text it inserts after that cell.
struct Edit {
    after: Option<Handle>,
    struck: Vec<(Handle, u32)>,
    text: String,
}

/// What B(V, client) holds apart from the view: the cells landings and records it does not see
/// inserted, and how many of the deletes it does not see each cell holds.
#[derive(Default)]
struct Unseen {
    excluded: FxHashSet<Handle>,
    shown: FxHashMap<Handle, u32>,
}

impl Unseen {
    fn none(&self) -> bool {
        self.excluded.is_empty() && self.shown.is_empty()
    }
}

/// One piece's cells of B as runs of consecutive shown chars, from the front or from the back:
/// each its text and first handle. A base the view is (nothing unseen) is the piece whole or
/// nothing, read without a char's lookup.
struct Runs<'a> {
    piece: &'a Piece,
    text: &'a str,
    unseen: &'a Unseen,
    own: bool,
    back: bool,
    /// Byte bounds of the piece's text still to walk, and the handle at the first of them.
    from: usize,
    to: usize,
    first: Handle,
    last: Handle,
}

impl<'a> Runs<'a> {
    fn new(piece: &'a Piece, unseen: &'a Unseen, own: bool, back: bool) -> Self {
        let none = unseen.none() && piece.hidden != 0;
        let text = piece.text();
        Self {
            piece,
            text,
            unseen,
            own,
            back,
            from: 0,
            to: if none { 0 } else { text.len() },
            first: piece.first,
            last: piece.first + piece.len,
        }
    }

    fn shows(&self, handle: Handle) -> bool {
        let unhidden = if self.piece.keyed() {
            self.unseen.shown.get(&handle).copied().unwrap_or(0)
        } else {
            0
        };
        (self.own || !self.unseen.excluded.contains(&handle)) && self.piece.hidden <= unhidden
    }

    /// The char before the bytes still to walk, from the back: its byte offset.
    fn before(&self) -> Option<usize> {
        let (at, _) = self
            .text
            .get(self.from..self.to)?
            .char_indices()
            .next_back()?;
        Some(self.from + at)
    }

    /// The char at the front of the bytes still to walk: its length in bytes.
    fn ahead(&self) -> Option<usize> {
        let char = self.text.get(self.from..self.to)?.chars().next()?;
        Some(char.len_utf8())
    }
}

impl<'a> Iterator for Runs<'a> {
    type Item = (&'a str, Handle);

    fn next(&mut self) -> Option<Self::Item> {
        let text = self.text;
        if self.unseen.none() {
            let run = text.get(self.from..self.to).filter(|run| !run.is_empty())?;
            self.from = self.to;
            return Some((run, self.first));
        }
        if self.back {
            loop {
                let at = self.before()?;
                if self.shows(self.last - 1) {
                    break;
                }
                self.to = at;
                self.last -= 1;
            }
            let end = self.to;
            while let Some(at) = self.before().filter(|_| self.shows(self.last - 1)) {
                self.to = at;
                self.last -= 1;
            }
            return text.get(self.to..end).map(|run| (run, self.last));
        }
        loop {
            let len = self.ahead()?;
            if self.shows(self.first) {
                break;
            }
            self.from += len;
            self.first += 1;
        }
        let (start, handle) = (self.from, self.first);
        while let Some(len) = self.ahead().filter(|_| self.shows(self.first)) {
            self.from += len;
            self.first += 1;
        }
        text.get(start..self.from).map(|run| (run, handle))
    }
}

impl Chars {
    cfg_select! {
        feature = "counters" => {
            /// Own by writer under the bench's control, by call otherwise.
            const fn writer(&self) -> bool {
                self.controls.writer
            }
        }
        _ => {
            #[expect(clippy::unused_self, reason = "the bench build reads its control here")]
            const fn writer(&self) -> bool {
                false
            }
        }
    }

    /// Whether `cell` is a row of this device's writer, which every base holds landed or not
    /// (docs/spec/fields/base.yaml, Device): a local cell, or a key the writer's run names. Only
    /// the writer takes a local cell out, so a base never shows one again.
    fn owns(&self, piece: &Piece) -> bool {
        self.view
            .key(piece)
            .is_none_or(|(run, _)| self.authored(run))
    }

    /// What B(`version`, `client`) does not see of the view.
    fn unseen(&self, version: u64, client: u32) -> Unseen {
        let writer = self.writer();
        let mut unseen = Unseen::default();
        for (sequence, landing) in self.retained.range(version + 1..) {
            if sees(writer, version, client, landing.client, *sequence) {
                continue;
            }
            for (first, len) in &landing.inserted {
                unseen.excluded.extend(*first..first + len);
            }
        }
        for (handle, removals) in self.dead.past(version) {
            let hidden = removals
                .iter()
                .all(|(sequence, of)| !sees(writer, version, client, *of, *sequence));
            if hidden {
                *unseen.shown.entry(handle).or_default() += 1;
            }
        }
        // Records commit in counter order at rising sequences, so those a base at `version` may
        // not see are a suffix of them ([`Chars::window`]).
        for record in self
            .records
            .values()
            .rev()
            .take_while(|record| record.sequence > version)
        {
            if sees(
                writer,
                version,
                client,
                Some(record.client),
                record.sequence,
            ) {
                continue;
            }
            for insert in record.inserts() {
                unseen
                    .excluded
                    .extend(insert.handle..insert.handle + insert.len);
            }
            for delete in record.deletes() {
                for handle in delete.handle..delete.handle + delete.len {
                    *unseen.shown.entry(handle).or_default() += 1;
                }
            }
        }
        unseen
    }

    /// B's chars as runs, each of one piece, in order or from the last: each its text and first
    /// handle, read off the view where they lie.
    fn runs<'a>(
        &'a self,
        unseen: &'a Unseen,
        back: bool,
    ) -> Box<dyn Iterator<Item = (&'a str, Handle)> + 'a> {
        let runs = move |piece: &'a Piece| Runs::new(piece, unseen, self.owns(piece), back);
        if unseen.none() {
            Box::new(self.view.showing(back).flat_map(runs))
        } else if back {
            Box::new(self.view.pieces_rev().flat_map(runs))
        } else {
            Box::new(self.view.pieces().flat_map(runs))
        }
    }

    /// Whether B(`version`, `client`) is the view, so a write's edit of it leaves the view
    /// rendering as the value written.
    #[must_use]
    pub fn sees_view(&self, version: u64, client: u32) -> bool {
        self.unseen(version, client).none()
    }

    /// render(B(`version`, `client`)).
    #[must_use]
    pub fn base(&self, version: u64, client: u32) -> String {
        let unseen = self.unseen(version, client);
        self.runs(&unseen, false).map(|(text, _)| text).collect()
    }

    /// The landings past `version` other than `client`'s own (build5.md §9.3): when there are
    /// any, the kernel runs the handler again on [`Chars::write`]. Records commit in counter
    /// order at rising sequences, so those past `version` are a suffix of them, the only ones it
    /// steps over.
    #[must_use]
    pub fn window(&self, version: u64, client: u32) -> usize {
        let writer = self.writer();
        let landed = self
            .retained
            .range(version + 1..)
            .filter(|(sequence, landing)| {
                !sees(writer, version, client, landing.client, **sequence)
            })
            .count();
        let mut stepped = 0;
        let committed = self
            .records
            .values()
            .rev()
            .take_while(|record| record.sequence > version)
            .inspect(|_| stepped += 1)
            .filter(|record| {
                !sees(
                    writer,
                    version,
                    client,
                    Some(record.client),
                    record.sequence,
                )
            })
            .count();
        self.windowed.set(self.windowed.get() + stepped);
        landed + committed
    }

    fn edit(&self, argument: &str, version: u64, client: u32) -> Result<Edit, StorageError> {
        let unseen = self.unseen(version, client);
        let len = if unseen.none() {
            usize::try_from(self.view.tree.total().shown).map_err(|_| lost("length"))?
        } else {
            self.runs(&unseen, false)
                .map(|(text, _)| text.chars().count())
                .sum()
        };
        let changes = Diff::text_changes(
            (
                len,
                self.runs(&unseen, false).map(|(text, _)| text),
                self.runs(&unseen, true).map(|(text, _)| text),
            ),
            argument,
        )
        .map_err(crate::fields::engine)?;
        let (mut from, mut to, mut text) = (0, 0, String::new());
        for change in changes {
            match change {
                Change::Delete { rank, len } => {
                    from = rank as usize;
                    to = rank as usize + len as usize;
                }
                Change::Insert {
                    rank,
                    text: inserted,
                } => {
                    from = rank as usize;
                    to = to.max(from);
                    text = inserted;
                }
                _ => return Err(lost("a text diff's change")),
            }
        }
        let mut edit = Edit {
            after: None,
            struck: Vec::new(),
            text,
        };
        if from == to && edit.text.is_empty() {
            return Ok(edit);
        }
        let mut rank = 0;
        for (run, first) in self.runs(&unseen, false) {
            if rank >= to && (from == 0 || edit.after.is_some()) {
                break;
            }
            let chars = run.chars().count();
            let at = |rank_of: usize| first + u32::try_from(rank_of - rank).unwrap_or(u32::MAX);
            if let Some(before) = from
                .checked_sub(1)
                .filter(|before| (rank..rank + chars).contains(before))
            {
                edit.after = Some(at(before));
            }
            let (lo, hi) = (from.max(rank), to.min(rank + chars));
            if lo < hi {
                edit.struck
                    .push((at(lo), u32::try_from(hi - lo).map_err(|_| lost("length"))?));
            }
            rank += chars;
        }
        Ok(edit)
    }

    /// Writes the whole value `argument` as `client`'s call in `mutation`, against its base at
    /// `version`: a record of the edit, or none when the argument is the base.
    pub fn write(
        &mut self,
        argument: &Value,
        version: u64,
        client: u32,
        mutation: Mutation,
    ) -> Result<Option<i64>, StorageError> {
        let edit = self.edit(text(argument)?, version, client)?;
        if edit.struck.is_empty() && edit.text.is_empty() {
            return Ok(None);
        }
        fits(edit.text.chars().count())?;
        self.view.room(edit.text.chars().count())?;
        let (counter, mut record) = self.commit(client, mutation);
        for (handle, len) in &edit.struck {
            self.strike_cells(&mut record, *handle, *len)?;
        }
        if !edit.text.is_empty() {
            let after = edit.after;
            let items = match after {
                None => 0,
                Some(handle) => self.view.locate(handle)? + 1,
            };
            let handle = self.view.place_local(items, &edit.text)?;
            record.push_insert(Insert::new(
                after,
                u32::try_from(edit.text.chars().count()).map_err(|_| lost("length"))?,
                handle,
            ));
        }
        self.records.push(counter, record)?;
        Ok(Some(counter))
    }

    /// The `len` cells of B from `handle`, all of one piece, the write deletes, a run of one
    /// identity at a time. One the head no longer holds is hidden all the same, so the client's
    /// later bases lack it; its row names it not (no work at the deployment).
    fn strike_cells(
        &mut self,
        record: &mut Record,
        handle: Handle,
        len: u32,
    ) -> Result<(), StorageError> {
        let end = handle + len;
        let mut handle = handle;
        while handle < end {
            let (cell, run) = self.cell(handle)?;
            let len = run.min(end - handle);
            let target = match cell {
                Cell::Keyed { run, off } => Target::Key(run, off, u64::from(len)),
                Cell::Local { record, index } => Target::Local(record, index, u64::from(len)),
            };
            self.view.change(
                handle,
                usize::try_from(len).map_err(|_| lost("length"))?,
                &mut |piece| piece.hidden += 1,
            )?;
            self.work.hidden += u64::from(len);
            match record.deletes_mut().last_mut() {
                Some(last)
                    if last.handle + last.len == handle && continues(&last.target, &target) =>
                {
                    last.len += len;
                    grow(&mut last.target, u64::from(len));
                }
                _ => record.push_delete(Delete {
                    handle,
                    len,
                    target,
                }),
            }
            handle += len;
        }
        Ok(())
    }

    /// The field's plain value as the device shows it: head ⊕ pending.
    #[must_use]
    pub fn read(&self) -> Value {
        Value::String(self.render())
    }
}

/// A text's written value: a string (docs/spec/fields/kinds.yaml, Diff).
fn text(value: &Value) -> Result<&str, StorageError> {
    match value {
        Value::String(text) => Ok(text),
        _ => Err(unstrung()),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unstrung() -> StorageError {
    StorageError::InvalidArgument("a text's value is a string".to_owned())
}

/// Whether `client` sees a call of `of` committed at `sequence` in its base at `version`.
const fn sees(writer: bool, version: u64, client: u32, of: Option<u32>, sequence: u64) -> bool {
    if writer && of.is_some() {
        return true;
    }
    sequence <= version || matches!(of, Some(of) if of == client)
}

fn continues(last: &Target, next: &Target) -> bool {
    match (last, next) {
        (Target::Key(run, off, len), Target::Key(next_run, next_off, _)) => {
            run == next_run && off + i64::try_from(*len).unwrap_or(i64::MAX) == *next_off
        }
        (Target::Local(record, index, len), Target::Local(next_record, next_index, _)) => {
            record == next_record && u64::from(*index) + len == u64::from(*next_index)
        }
        _ => false,
    }
}

fn grow(target: &mut Target, by: u64) {
    match target {
        Target::Key(_, _, len) | Target::Local(_, _, len) => *len += by,
    }
}
