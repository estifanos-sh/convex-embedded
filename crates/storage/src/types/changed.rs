//! docs/spec/storage/layout.md, Changed; docs/spec/runtime/kernel.yaml, Recorded

use std::ops::Range;

use rustc_hash::FxHashMap;
use value::{DocId, TableId, Value};

use super::{RowChangeOp, RowKey};
use crate::surface::{self, KeyMove, Keyed, System};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changed {
    cleared: Vec<TableId>,
    rows: Vec<Row>,
    moves: Vec<Move>,
    system: Vec<Entry>,
    uploads: bool,
    mappings: bool,
    keys: Vec<u8>,
    text: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    doc: DocId,
    op: RowChangeOp,
    table: Range<usize>,
    id: Range<usize>,
    image: Option<Value>,
    fields: Option<Vec<String>>,
    moves: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Move {
    order: Keyed,
    start: usize,
    middle: usize,
    end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    File(Range<usize>),
    Job(Range<usize>),
}

pub(crate) struct Shown {
    pub(crate) doc: DocId,
    pub(crate) op: RowChangeOp,
    pub(crate) table: String,
    pub(crate) id: String,
    pub(crate) image: Option<Value>,
    pub(crate) fields: Option<Vec<String>>,
}

/// docs/spec/storage/durability.md, Savepoint
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    rows: usize,
    system: usize,
    cleared: usize,
    uploads: bool,
    mappings: bool,
}

impl Changed {
    pub(crate) fn moved(&mut self, order: Keyed, before: Option<&[u8]>, after: Option<&[u8]>) {
        let start = self.keys.len();
        self.keys.extend_from_slice(before.unwrap_or_default());
        let middle = self.keys.len();
        self.keys.extend_from_slice(after.unwrap_or_default());
        let end = self.keys.len();
        self.moves.push(Move {
            order,
            start,
            middle,
            end,
        });
    }

    pub(crate) fn wrote(&mut self, doc: DocId, op: RowChangeOp, (table, id): (&str, &str)) {
        let table = self.spelled(table);
        let id = self.spelled(id);
        let start = self.rows.last().map_or_default(|row| row.moves.end);
        self.rows.push(Row {
            doc,
            op,
            table,
            id,
            image: None,
            fields: None,
            moves: start..self.moves.len(),
        });
    }

    pub(crate) fn show(&mut self, shown: Vec<Shown>) {
        let mut waiting: FxHashMap<DocId, usize> = shown
            .iter()
            .enumerate()
            .map(|(at, row)| (row.doc, at))
            .collect();
        let mut shown: Vec<Option<Shown>> = shown.into_iter().map(Some).collect();
        for row in &mut self.rows {
            if let Some(found) = waiting
                .remove(&row.doc)
                .and_then(|at| shown.get_mut(at))
                .and_then(Option::take)
            {
                row.op = found.op;
                row.image = found.image;
                row.fields = found.fields;
            }
        }
        for found in shown.into_iter().flatten() {
            self.wrote(found.doc, found.op, (&found.table, &found.id));
            if let Some(row) = self.rows.last_mut() {
                row.image = found.image;
                row.fields = found.fields;
            }
        }
    }

    pub(crate) fn row_keys(&self) -> impl Iterator<Item = RowKey> + '_ {
        self.rows.iter().map(|row| RowKey {
            table: self.text(&row.table).to_owned(),
            document_id: self.text(&row.id).to_owned(),
        })
    }

    pub(crate) fn file(&mut self, storage_id: &str) {
        let at = self.spelled(storage_id);
        self.system.push(Entry::File(at));
    }

    pub(crate) fn job(&mut self, job_id: &str) {
        let at = self.spelled(job_id);
        self.system.push(Entry::Job(at));
    }

    pub(crate) const fn upload(&mut self) {
        self.uploads = true;
    }

    pub(crate) const fn mapping(&mut self) {
        self.mappings = true;
    }

    pub fn append(&mut self, other: Self) {
        let (keys, text) = (self.keys.len(), self.text.len());
        let moves = self.moves.len();
        let shifted = |range: Range<usize>, by: usize| range.start + by..range.end + by;
        self.moves.extend(other.moves.into_iter().map(|held| Move {
            order: held.order,
            start: held.start + keys,
            middle: held.middle + keys,
            end: held.end + keys,
        }));
        self.rows.extend(other.rows.into_iter().map(|row| Row {
            table: shifted(row.table, text),
            id: shifted(row.id, text),
            moves: shifted(row.moves, moves),
            ..row
        }));
        self.system
            .extend(other.system.into_iter().map(|entry| match entry {
                Entry::File(at) => Entry::File(shifted(at, text)),
                Entry::Job(at) => Entry::Job(shifted(at, text)),
            }));
        self.cleared.extend(other.cleared);
        self.uploads |= other.uploads;
        self.mappings |= other.mappings;
        self.keys.extend(other.keys);
        self.text.push_str(&other.text);
    }

    pub(crate) const fn mark(&self) -> Mark {
        Mark {
            rows: self.rows.len(),
            system: self.system.len(),
            cleared: self.cleared.len(),
            uploads: self.uploads,
            mappings: self.mappings,
        }
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub(crate) fn rewind(&mut self, mark: Mark) {
        self.rows.truncate(mark.rows);
        self.moves
            .truncate(self.rows.last().map_or_default(|row| row.moves.end));
        self.keys
            .truncate(self.moves.last().map_or_default(|held| held.end));
        self.system.truncate(mark.system);
        self.cleared.truncate(mark.cleared);
        self.uploads = mark.uploads;
        self.mappings = mark.mappings;
    }

    fn spelled(&mut self, text: &str) -> Range<usize> {
        let start = self.text.len();
        self.text.push_str(text);
        start..self.text.len()
    }

    fn text(&self, at: &Range<usize>) -> &str {
        self.text.get(at.clone()).unwrap_or_default()
    }
}

impl surface::Changed for Changed {
    fn cleared(&self) -> &[TableId] {
        &self.cleared
    }

    fn rows(&self) -> impl Iterator<Item: surface::ChangedRow<'_>> {
        self.rows.iter().map(|row| RowRef { changed: self, row })
    }

    fn system(&self) -> impl Iterator<Item = System<'_>> {
        self.system
            .iter()
            .map(|entry| match entry {
                Entry::File(at) => System::File(self.text(at)),
                Entry::Job(at) => System::Job(self.text(at)),
            })
            .chain(self.uploads.then_some(System::Uploads))
            .chain(self.mappings.then_some(System::Mappings))
    }
}

#[derive(Clone, Copy)]
struct RowRef<'a> {
    changed: &'a Changed,
    row: &'a Row,
}

impl<'a> surface::ChangedRow<'a> for RowRef<'a> {
    fn doc(&self) -> DocId {
        self.row.doc
    }

    fn name(&self) -> (&'a str, &'a str) {
        (
            self.changed.text(&self.row.table),
            self.changed.text(&self.row.id),
        )
    }

    fn op(&self) -> RowChangeOp {
        self.row.op
    }

    fn image(&self) -> Option<&'a Value> {
        self.row.image.as_ref()
    }

    fn fields(&self) -> Option<&'a [String]> {
        self.row.fields.as_deref()
    }

    fn keys(&self) -> impl Iterator<Item = KeyMove<'a>> {
        let keys = &self.changed.keys;
        let held = |from, to| keys.get(from..to).filter(|key| !key.is_empty());
        self.changed
            .moves
            .get(self.row.moves.clone())
            .unwrap_or_default()
            .iter()
            .map(move |moved| KeyMove {
                order: moved.order,
                before: held(moved.start, moved.middle),
                after: held(moved.middle, moved.end),
            })
    }
}
