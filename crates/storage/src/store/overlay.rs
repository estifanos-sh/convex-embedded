//! A room's overlay over the rows the store holds (docs/spec/sync/peers.yaml, Released, Ranked,
//! Departed): what another account's room frames show at a row's cells, written into the row the
//! device's reads see, each cell keeping what it held before so the overlay goes back once no
//! foreign write stands there, and the row's landing at or past a reconnect ends it.

use value::{Object, Value};

use super::{CommitOptions, CommitResult, CommitSource, RowKey, StorageError, Txn};
use crate::keyspace::rooms::Overlaid;
use crate::room::Shown;

/// The row's own cell (docs/spec/sync/peers.yaml, Ranked): no Convex field is named `""`.
const ROW: &str = "";

/// One row as the overlay leaves it, read once and written once.
struct Row<'a> {
    identity: &'a str,
    table: &'a str,
    id: &'a str,
    fields: Object,
    created: f64,
    present: bool,
    changed: bool,
}

impl Txn<'_> {
    /// docs/spec/sync/peers.yaml, Released: `cells`, what a room shows at each cell of the row
    /// `id` of `table` (the id the store files it under), written into the row in one commit, its
    /// own cell first; none where the row moved nothing. A field the overlay never wrote keeps
    /// what the store holds; a row the store does not hold takes no field.
    pub(super) fn room_show(
        &self,
        table: &str,
        id: &str,
        cells: &[(String, Shown)],
    ) -> Result<Option<CommitResult>, StorageError> {
        let identity = self.identity_key.read();
        let runtime = self.store().runtime(table)?;
        let stored = self.documents(&runtime, |documents| documents.read(id))?;
        let held = stored.is_some();
        let (fields, created) = match &stored {
            Some(doc) => (runtime.layout.data.decode(doc.data())?, doc.creation_time()),
            None => (Object::new(), 0.0),
        };
        let mut row = Row {
            identity: &identity,
            table,
            id,
            fields,
            created,
            present: held,
            changed: false,
        };
        let mut ordered: Vec<&(String, Shown)> = cells.iter().collect();
        ordered.sort_by_key(|(field, _)| !field.is_empty());
        for (field, shown) in ordered {
            if field.is_empty() {
                self.room_row_cell(&mut row, shown)?;
            } else {
                self.room_field_cell(&mut row, field, shown)?;
            }
        }
        if !row.changed {
            return Ok(None);
        }
        if row.present {
            let encoded = Value::Object(row.fields).encode();
            let doc = runtime.layout.data.doc(&encoded, row.created, &[])?;
            self.documents(&runtime, |documents| documents.write(id, doc, !held))?;
        } else if held {
            self.documents(&runtime, |documents| documents.delete(id).map(drop))?;
        } else {
            return Ok(None);
        }
        self.write_commit(
            vec![table.to_owned()],
            vec![RowKey {
                table: table.to_owned(),
                document_id: id.to_owned(),
            }],
            Vec::new(),
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
        .map(Some)
    }

    /// The row's own cell: hidden as deleted or withheld, its fields and creation time kept, or
    /// brought back from them.
    fn room_row_cell(&self, row: &mut Row<'_>, shown: &Shown) -> Result<(), StorageError> {
        let (identity, table, id) = (row.identity, row.table, row.id);
        let cell = self
            .driver
            .keys(&mut |keys| keys.room_cell(identity, table, id, ROW))?;
        let hidden = match shown {
            Shown::Deleted => Some(false),
            Shown::Withheld => Some(true),
            Shown::Base | Shown::Kept | Shown::Value(_) => None,
        };
        match (hidden, cell) {
            (Some(withheld), Some(mut cell)) if cell.withheld != withheld => {
                cell.withheld = withheld;
                self.driver
                    .keys(&mut |keys| keys.room_cell_write(identity, table, id, ROW, &cell))?;
            }
            (Some(withheld), None) if row.present => {
                let cell = Overlaid {
                    shown: None,
                    base: Some(Value::Object(std::mem::take(&mut row.fields))),
                    created: row.created,
                    withheld,
                };
                self.driver
                    .keys(&mut |keys| keys.room_cell_write(identity, table, id, ROW, &cell))?;
                row.present = false;
                row.changed = true;
            }
            (None, Some(cell)) => {
                self.driver
                    .keys(&mut |keys| keys.room_cell_delete(identity, table, id, ROW))?;
                if !row.present
                    && let Some(Value::Object(base)) = cell.base
                {
                    row.fields = base;
                    row.created = cell.created;
                    row.present = true;
                    row.changed = true;
                }
            }
            (Some(_) | None, _) => {}
        }
        Ok(())
    }

    /// A field's cell: another account's value written over what it held, kept as its base; or,
    /// where none stands (`Base`, or its own account's write: `Kept`), the base back where the
    /// field still shows what the overlay wrote. A field another write moved off what the overlay
    /// showed holds that write, the base from then on, so an own write a foreign one outranks
    /// shows again at its verdict (docs/spec/sync/peers.yaml, Superseded).
    fn room_field_cell(
        &self,
        row: &mut Row<'_>,
        field: &str,
        shown: &Shown,
    ) -> Result<(), StorageError> {
        let (identity, table, id) = (row.identity, row.table, row.id);
        let cell = self
            .driver
            .keys(&mut |keys| keys.room_cell(identity, table, id, field))?;
        if let Shown::Value(value) = shown {
            if !row.present {
                return Ok(());
            }
            let now = row.fields.get(field).cloned();
            let base = match &cell {
                Some(cell) if now == cell.shown => cell.base.clone(),
                Some(_) | None => now.clone(),
            };
            if now != *value {
                put(&mut row.fields, field, value.clone());
                row.changed = true;
            }
            let cell = Overlaid {
                shown: value.clone(),
                base,
                created: 0.0,
                withheld: false,
            };
            return self
                .driver
                .keys(&mut |keys| keys.room_cell_write(identity, table, id, field, &cell));
        }
        let Some(cell) = cell else {
            return Ok(());
        };
        self.driver
            .keys(&mut |keys| keys.room_cell_delete(identity, table, id, field))?;
        if matches!(shown, Shown::Base | Shown::Kept)
            && row.present
            && row.fields.get(field) == cell.shown.as_ref()
        {
            put(&mut row.fields, field, cell.base);
            row.changed = true;
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment's answer for the row landed over what
    /// the overlay wrote, so the overlay's cells of it go and the row is the answer's.
    pub(super) fn room_landed(&self, table: &str, id: &str) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let fields = self
            .driver
            .keys(&mut |keys| keys.room_row_cells(&identity, table, id))?;
        for field in fields {
            self.driver
                .keys(&mut |keys| keys.room_cell_delete(&identity, table, id, &field))?;
        }
        Ok(())
    }

    /// Whether the overlay wrote any cell of the row, which then differs from the deployment's
    /// copy its hash names: a page carrying that copy is not held, but lands (Released).
    pub(super) fn room_shown(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.room_row_shown(&identity, table, id))
    }

    /// docs/spec/fields/disclosure.yaml, Withheld: whether a room's departure withholds the row.
    pub(super) fn room_withheld(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let cell = self
            .driver
            .keys(&mut |keys| keys.room_cell(&identity, table, id, ROW))?;
        Ok(cell.is_some_and(|cell| cell.withheld))
    }
}

/// `field` set to `value`, or unset for none.
fn put(fields: &mut Object, field: &str, value: Option<Value>) {
    match value {
        Some(value) => {
            fields.insert(field, value);
        }
        None => {
            fields.remove(field);
        }
    }
}
