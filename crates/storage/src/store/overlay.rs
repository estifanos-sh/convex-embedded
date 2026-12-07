//! A room's overlay over the rows the store holds (docs/spec/sync/peers.yaml, Released, Ranked,
//! Departed): what another account's room frames show at a row's cells, written into the row the
//! device's reads see, each cell keeping what it held before so the overlay goes back once no
//! foreign write stands there, and the row's landing at or past a reconnect ends it. A row another
//! account inserted appears whole; a collaborative field's rows file into its field log as a
//! member's frame's rows do (Placed), and a count adds what other accounts' sums stand there.

use value::{Object, Value};

use super::fields::Roomed;
use super::{CommitOptions, CommitSource, RowKey, StorageError, Txn};
use crate::keyspace::rooms::Overlaid;
use crate::room::Shown;

/// The row's own cell (docs/spec/sync/peers.yaml, Ranked): no Convex field is named `""`.
const ROW: &str = "";
/// The system field an insert's image carries its creation time in.
const CREATED: &str = "_creationTime";

/// One row as the overlay leaves it, read once and written once.
struct Row<'a> {
    identity: &'a str,
    table: &'a str,
    id: &'a str,
    fields: Object,
    created: f64,
    present: bool,
    changed: bool,
    /// Whether another account's insert brought the row: its fields' first rows file with no
    /// landing (docs/spec/fields/disclosure.yaml, Absent).
    inserted: bool,
}

impl Txn<'_> {
    /// docs/spec/sync/peers.yaml, Released: `cells`, what a room shows at each cell of the row
    /// `id` of `table` (the id the store files it under), its plain cells written into the row in
    /// one commit, its own cell first, then its collaborative fields' rows filed and rendered;
    /// answers whether the row moved. A field the overlay never wrote keeps what the store holds;
    /// a row the store does not hold takes no field.
    pub(super) fn room_show(
        &self,
        table: &str,
        id: &str,
        cells: &[(String, Shown)],
    ) -> Result<bool, StorageError> {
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
            inserted: false,
        };
        let mut ordered: Vec<&(String, Shown)> = cells.iter().collect();
        ordered.sort_by_key(|(field, _)| !field.is_empty());
        let mut logged: Vec<Roomed<'_>> = Vec::new();
        for (field, shown) in ordered {
            match shown {
                _ if field.is_empty() => self.room_row_cell(&mut row, shown)?,
                Shown::Logged { rows, taken } => logged.push((field, rows, taken)),
                _ => self.room_field_cell(&mut row, field, shown)?,
            }
        }
        let (present, inserted) = (row.present, row.inserted);
        let moved = self.room_row_write(&runtime, held, row)?;
        if logged.is_empty() || !present {
            return Ok(moved);
        }
        Ok(self.fields_logged((table, id), &logged, inserted)? || moved)
    }

    /// The row as the overlay left it, written in one commit; whether it moved.
    fn room_row_write(
        &self,
        runtime: &super::documents::TableRuntime,
        held: bool,
        row: Row<'_>,
    ) -> Result<bool, StorageError> {
        let (table, id) = (row.table, row.id);
        if !row.changed {
            return Ok(false);
        }
        if row.present {
            let encoded = Value::Object(row.fields).encode();
            let doc = runtime.layout.data.doc(&encoded, row.created, &[])?;
            self.documents(runtime, |documents| documents.write(id, doc, !held))?;
        } else if held {
            self.documents(runtime, |documents| documents.delete(id).map(drop))?;
        } else {
            return Ok(false);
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
        )?;
        Ok(true)
    }

    /// The row's own cell: brought whole by another account's insert, hidden as deleted or
    /// withheld, its fields and creation time kept, or brought back from them; a row an insert
    /// brought goes once that insert no longer stands.
    fn room_row_cell(&self, row: &mut Row<'_>, shown: &Shown) -> Result<(), StorageError> {
        let (identity, table, id) = (row.identity, row.table, row.id);
        let cell = self
            .driver
            .keys(&mut |keys| keys.room_cell(identity, table, id, ROW))?;
        let image = match shown {
            Shown::Value(Some(Value::Object(image))) => Some(image),
            _ => None,
        };
        let hidden = match shown {
            Shown::Deleted => Some(false),
            Shown::Withheld => Some(true),
            Shown::Base
            | Shown::Kept
            | Shown::Value(_)
            | Shown::Logged { .. }
            | Shown::Summed(_) => None,
        };
        match (cell, image, hidden) {
            (Some(cell), Some(_), _) if cell.inserted() => row.inserted = true,
            (Some(cell), None, _) if cell.inserted() => {
                self.driver
                    .keys(&mut |keys| keys.room_cell_delete(identity, table, id, ROW))?;
                if row.present {
                    row.present = false;
                    row.changed = true;
                }
            }
            (Some(mut cell), _, Some(withheld)) => {
                if cell.withheld != withheld {
                    cell.withheld = withheld;
                    self.driver
                        .keys(&mut |keys| keys.room_cell_write(identity, table, id, ROW, &cell))?;
                }
            }
            (Some(cell), _, None) => {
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
            (None, Some(image), _) if !row.present => {
                let mut fields = Object::new();
                for (field, value) in image.iter() {
                    if field == CREATED {
                        if let Value::Float64(created) = value {
                            row.created = *created;
                        }
                    } else if !field.starts_with('_') {
                        fields.insert(field, value.clone());
                    }
                }
                let cell = Overlaid {
                    shown: Some(Value::Object(image.clone())),
                    base: None,
                    created: row.created,
                    withheld: false,
                };
                self.driver
                    .keys(&mut |keys| keys.room_cell_write(identity, table, id, ROW, &cell))?;
                row.fields = fields;
                row.present = true;
                row.changed = true;
                row.inserted = true;
            }
            (None, _, Some(withheld)) if row.present => {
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
            (None, ..) => {}
        }
        Ok(())
    }

    /// A plain field's cell: another account's value written over what it held, kept as its
    /// base; a count's, what it held with other accounts' sums added (Ranked); or, where none
    /// stands (`Base`, or its own account's write: `Kept`), the base back where the field still
    /// shows what the overlay wrote. A field another write moved off what the overlay showed holds
    /// that write, the base from then on, so an own write a foreign one outranks shows again at its
    /// verdict (docs/spec/sync/peers.yaml, Superseded).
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
        let base = |row: &Row<'_>| {
            let now = row.fields.get(field).cloned();
            match &cell {
                Some(cell) if now == cell.shown => cell.base.clone(),
                Some(_) | None => now,
            }
        };
        let value = match shown {
            Shown::Value(value) => Some(value.clone()),
            Shown::Summed(sum) if *sum != 0 => Some(Some(added(base(row).as_ref(), *sum))),
            Shown::Base
            | Shown::Kept
            | Shown::Deleted
            | Shown::Withheld
            | Shown::Logged { .. }
            | Shown::Summed(_) => None,
        };
        if let Some(value) = value {
            if !row.present {
                return Ok(());
            }
            let cell = Overlaid {
                shown: value.clone(),
                base: base(row),
                created: 0.0,
                withheld: false,
            };
            if row.fields.get(field) != value.as_ref() {
                put(&mut row.fields, field, value);
                row.changed = true;
            }
            return self
                .driver
                .keys(&mut |keys| keys.room_cell_write(identity, table, id, field, &cell));
        }
        let Some(cell) = cell else {
            return Ok(());
        };
        self.driver
            .keys(&mut |keys| keys.room_cell_delete(identity, table, id, field))?;
        if matches!(shown, Shown::Base | Shown::Kept | Shown::Summed(_))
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

/// docs/spec/fields/conflicts.yaml, Exact: a count `held` with `sum` added, read as the float
/// the count is read as; a count the row holds none of is the sum alone.
fn added(held: Option<&Value>, sum: i64) -> Value {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a count's sum is within 2^53 - 1 of zero (Exact)"
    )]
    let sum = sum as f64;
    Value::Float64(match held {
        Some(Value::Float64(count)) => count + sum,
        Some(Value::Int64(count)) => {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a count is within 2^53 - 1 of zero (Exact)"
            )]
            let count = *count as f64;
            count + sum
        }
        Some(_) | None => sum,
    })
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
