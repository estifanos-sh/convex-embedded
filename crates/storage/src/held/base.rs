//! A declared whole-value write against the keyed view at the version its client was handed,
//! plus every row of this device's writer, landed or not (docs/spec/fields/base.yaml, Device):
//! `B(V, client)`. The edit is the engine's diff
//! of the argument against render(B) (docs/spec/fields/kinds.yaml, Diff): deletes of B's cells
//! and an insert placed first in B's gap, ahead of keyed chars that landed after V. Nothing of B
//! leaves the device; the edit is keyed at send.

use std::iter::once;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Change;
use sequence::Diff;
use sequence::chunk::key::Run;
use value::Value;

use super::Chars;
use super::record::{Delete, Insert, Mutation, Record, Target};
use super::view::{Cell, Handle, lost};
use crate::error::StorageError;

/// The edit a write makes of B: B's cells, the run of them it deletes, and the text it inserts
/// after the cell before that run.
struct Edit {
    cells: Vec<Handle>,
    from: usize,
    to: usize,
    text: String,
}

impl Edit {
    fn after(&self) -> Option<Handle> {
        self.from
            .checked_sub(1)
            .and_then(|index| self.cells.get(index).copied())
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
    fn owns(&self, cell: &Cell) -> bool {
        match cell {
            Cell::Local { .. } => true,
            Cell::Keyed { run, .. } => self.authored(run),
        }
    }

    /// B's chars and cells in order.
    fn cells(&self, version: u64, client: u32) -> (String, Vec<Handle>) {
        let writer = self.writer();
        let mut excluded: FxHashSet<Handle> = FxHashSet::default();
        let mut shown: FxHashMap<Handle, u32> = FxHashMap::default();
        for (sequence, landing) in self.retained.range(version + 1..) {
            if sees(writer, version, client, landing.client, *sequence) {
                continue;
            }
            for (first, len) in &landing.inserted {
                excluded.extend(*first..first + len);
            }
        }
        for (handle, removals) in &self.dead {
            let unseen = removals
                .iter()
                .all(|(sequence, of)| !sees(writer, version, client, *of, *sequence));
            if unseen {
                *shown.entry(*handle).or_default() += 1;
            }
        }
        for record in self.records.values() {
            if sees(
                writer,
                version,
                client,
                Some(record.client),
                record.sequence,
            ) {
                continue;
            }
            for insert in &record.inserts {
                excluded.extend(insert.handle..insert.handle + insert.len);
            }
            for delete in &record.deletes {
                for handle in delete.handle..delete.handle + delete.len {
                    *shown.entry(handle).or_default() += 1;
                }
            }
        }
        let (mut text, mut cells) = (String::new(), Vec::new());
        for piece in self.view.pieces() {
            if excluded.is_empty() && shown.is_empty() {
                if piece.hidden == 0 {
                    text.push_str(&piece.text);
                    cells.extend(piece.first..piece.first + piece.len);
                }
                continue;
            }
            let own = self.owns(&piece.cell);
            for (handle, char) in (piece.first..).zip(piece.text.chars()) {
                let unhidden = match piece.cell {
                    Cell::Local { .. } => 0,
                    Cell::Keyed { .. } => shown.get(&handle).copied().unwrap_or(0),
                };
                if (own || !excluded.contains(&handle)) && piece.hidden <= unhidden {
                    text.push(char);
                    cells.push(handle);
                }
            }
        }
        (text, cells)
    }

    /// render(B(`version`, `client`)).
    #[must_use]
    pub fn base(&self, version: u64, client: u32) -> String {
        self.cells(version, client).0
    }

    /// The landings past `version` other than `client`'s own (build5.md §9.3): when there are
    /// any, the kernel runs the handler again on [`Chars::rebase`]. Records commit in counter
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
        let (text, cells) = self.cells(version, client);
        let changes = Diff::text_changes(
            (cells.len(), once(text.as_str()), once(text.as_str())),
            argument,
        )
        .map_err(crate::fields::engine)?;
        let mut edit = Edit {
            cells,
            from: 0,
            to: 0,
            text: String::new(),
        };
        for change in changes {
            match change {
                Change::Delete { rank, len } => {
                    edit.from = rank as usize;
                    edit.to = rank as usize + len as usize;
                }
                Change::Insert { rank, text } => {
                    edit.from = rank as usize;
                    edit.to = edit.to.max(edit.from);
                    edit.text = text;
                }
                _ => return Err(lost("a text diff's change")),
            }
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
        if edit.from == edit.to && edit.text.is_empty() {
            return Ok(None);
        }
        let mut record = self.commit(client, mutation);
        let mut struck = edit.cells.get(edit.from..edit.to).unwrap_or_default();
        while let Some(&handle) = struck.first() {
            let (piece, item) = self.view.piece(handle)?;
            let run = struck
                .iter()
                .zip(handle..handle + (piece.len - item))
                .take_while(|(cell, next)| **cell == *next)
                .count();
            self.strike_cells(
                &mut record,
                handle,
                u32::try_from(run).map_err(|_| lost("length"))?,
            )?;
            struck = struck.get(run..).unwrap_or_default();
        }
        if !edit.text.is_empty() {
            let after = edit.after();
            let items = match after {
                None => 0,
                Some(handle) => self.view.locate(handle)? + 1,
            };
            let index = record.chars();
            let handle = self
                .view
                .place_local(items, record.counter, index, &edit.text);
            self.unsaved.owns(handle, record.counter);
            record.inserts.push(Insert {
                after,
                index,
                len: u32::try_from(edit.text.chars().count()).map_err(|_| lost("length"))?,
                handle,
            });
        }
        let counter = record.counter;
        self.records.insert(counter, record);
        Ok(Some(counter))
    }

    /// The `len` cells of B from `handle`, all of one piece, the write deletes. One the head no
    /// longer holds is hidden all the same, so the client's later bases lack it; its row names it
    /// not (no work at the deployment).
    fn strike_cells(
        &mut self,
        record: &mut Record,
        handle: Handle,
        len: u32,
    ) -> Result<(), StorageError> {
        let (piece, item) = self.view.piece(handle)?;
        let target = match &piece.cell {
            Cell::Keyed { run, off } => {
                Target::Key(Run::clone(run), off + i64::from(item), u64::from(len))
            }
            Cell::Local { record, index } => Target::Local(*record, index + item, u64::from(len)),
        };
        self.view.change(
            handle,
            usize::try_from(len).map_err(|_| lost("length"))?,
            &mut |piece| piece.hidden += 1,
        )?;
        self.work.hidden += u64::from(len);
        match record.deletes.last_mut() {
            Some(last) if last.handle + last.len == handle && continues(&last.target, &target) => {
                last.len += len;
                grow(&mut last.target, u64::from(len));
            }
            _ => record.deletes.push(Delete {
                handle,
                len,
                target,
            }),
        }
        Ok(())
    }

    /// render(head ⊕ diff(B, `argument`)): the argument the handler runs on again when the
    /// window is not empty (build5.md §9.3).
    pub fn rebase(
        &self,
        argument: &Value,
        version: u64,
        client: u32,
    ) -> Result<Value, StorageError> {
        let edit = self.edit(text(argument)?, version, client)?;
        let deleted: FxHashSet<Handle> = edit
            .cells
            .get(edit.from..edit.to)
            .unwrap_or_default()
            .iter()
            .copied()
            .collect();
        let after = edit.after();
        let mut out = String::new();
        if after.is_none() {
            out.push_str(&edit.text);
        }
        for piece in self.view.pieces() {
            for (handle, char) in (piece.first..).zip(piece.text.chars()) {
                if piece.hidden == 0 && !deleted.contains(&handle) {
                    out.push(char);
                }
                if after == Some(handle) {
                    out.push_str(&edit.text);
                }
            }
        }
        Ok(Value::String(out))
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
