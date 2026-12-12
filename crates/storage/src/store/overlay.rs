//! A room's render of the rows the store holds (docs/spec/sync/peers.yaml, Released, Ranked,
//! Departed): a row a room write stands on is its landed copy with each standing write folded
//! over it, whoever wrote it, written into the row the device's reads see. The landed copy is the
//! deployment's last answer for the row, kept in its Origin `RemoteProjection` record while any
//! write stands on the row; the document is a cache of that copy and the room's frames, so a render
//! reads nothing it wrote before. A row another account inserted appears whole; a collaborative
//! field's rows file into its field log as a member's frame's rows do (Placed), and a count adds
//! the sums standing there over its landed value.

use std::borrow::Cow;

use value::{Object, Value};

use super::fields::Roomed;
use super::origin::Projection;
use super::{
    CommitOptions, CommitSource, DeleteIn, DocWrite, OriginKind, Rendered, RowKey, StorageError,
    Txn, WriteBatch,
};
use crate::keyspace::counts::Count;
use crate::room::Shown;
use crate::types::Origin;
use crate::types::{MergeFieldKind, Residue, Rowed};

/// The system field an insert's image carries its creation time in.
const CREATED: &str = "_creationTime";

/// A row as the deployment last answered it: its fields and creation time, none where it holds
/// no row.
type Landed = Option<(Object, f64)>;

impl Txn<'_> {
    /// docs/spec/sync/peers.yaml, Released: each row of `rows` rendered ([`Self::room_show`]) in
    /// the caller's transaction, the rows whose documents moved written as one commit: the rows
    /// that moved, and the room records their held fields took and let go.
    pub(super) fn room_render(
        &self,
        rows: &[crate::room::Render],
    ) -> Result<(Vec<(String, String)>, Rendered), StorageError> {
        let mut written = Vec::new();
        let mut moved = Vec::new();
        let mut rendered = Rendered::default();
        for row in rows {
            let shown = self.room_show(&row.table, &row.id, &row.cells, &mut written)?;
            rendered.placed.extend(shown.placed);
            rendered.left.extend(shown.left);
            rendered.unlanded.extend(shown.unlanded);
            if shown.moved {
                rendered.moved = true;
                moved.push((row.table.clone(), row.id.clone()));
            }
        }
        if !written.is_empty() {
            self.write_commit(
                written,
                &CommitOptions {
                    source: CommitSource::Remote,
                    ..CommitOptions::default()
                },
            )?;
        }
        Ok((moved, rendered))
    }

    /// What the store holds of each row of `rows`, by table and whichever id names it
    /// (`crate::room::RowState`), none for a row it files under no id.
    pub(super) fn room_states(
        &self,
        rows: &[(String, String)],
    ) -> Result<Vec<Option<crate::room::RowState>>, StorageError> {
        let mut states = Vec::with_capacity(rows.len());
        for (table, row) in rows {
            let Some(filing) =
                value::RowId::decode(row).and_then(|id| self.id_resolve(table, id).ok())
            else {
                states.push(None);
                continue;
            };
            let id = filing.id().to_owned();
            let switched = self.origin_standing(table, &id)?.switched;
            let image = self.doc_image(table, &id)?;
            states.push(Some(crate::room::RowState {
                id,
                switched,
                image,
            }));
        }
        Ok(states)
    }

    /// docs/spec/sync/peers.yaml, Released: `cells`, what a room shows at each cell of the row
    /// `id` of `table` (the id the store files it under), rendered over the row's landed copy,
    /// its document noted in `written` where it moved, then its collaborative fields' rows filed
    /// and rendered: whether the row moved, and the room records its held fields took and let go.
    /// A row no write stands on and no render left a state on is not read.
    fn room_show(
        &self,
        table: &str,
        id: &str,
        cells: &[(String, Shown)],
        written: &mut Vec<RowKey>,
    ) -> Result<Rendered, StorageError> {
        let mut logged: Vec<Roomed<'_>> = Vec::new();
        let mut held: Vec<(&str, &Shown)> = Vec::new();
        let mut own = &Shown::Landed;
        let mut plain: Vec<(&str, &Shown)> = Vec::new();
        for (field, shown) in cells {
            match shown {
                Shown::Logged { rows, taken } => logged.push((field, rows, taken)),
                Shown::Held { .. } => held.push((field, shown)),
                _ if field.is_empty() => own = shown,
                _ => plain.push((field, shown)),
            }
        }
        let layered = !matches!(own, Shown::Landed)
            || plain.iter().any(|(_, shown)| match shown {
                Shown::Landed | Shown::Logged { .. } | Shown::Held { .. } => false,
                Shown::Summed(sum) => *sum != 0,
                Shown::Value(_) | Shown::Deleted | Shown::Withheld => true,
            });
        let projection = if layered || self.rooms_rowed()? {
            self.origin_projection(table, id)?
        } else {
            None
        };
        let rowed = projection
            .as_ref()
            .and_then(|projection| projection.standing.rowed);
        let (present, inserted, moved) = if layered || rowed.is_some() {
            self.room_row(
                (table, id),
                own,
                &plain,
                (layered, projection.as_ref()),
                written,
            )?
        } else {
            (self.doc_has(table, id)?, false, false)
        };
        let mut rendered = Rendered {
            moved,
            ..Rendered::default()
        };
        if !present {
            self.fields_hidden((table, id), &logged)?;
            return Ok(rendered);
        }
        for (field, shown) in held {
            if let Shown::Held {
                principal,
                placed,
                taken,
                dropped,
            } = shown
            {
                match self.held_room(
                    (table, id, field),
                    (*principal, inserted),
                    placed,
                    (taken, dropped),
                    &mut rendered,
                )? {
                    super::held::Placement::Placed { moved } => rendered.moved |= moved,
                    super::held::Placement::Unlanded => {
                        rendered.unlanded.push((table.to_owned(), id.to_owned()));
                    }
                }
            }
        }
        if !logged.is_empty() {
            rendered.moved |= self.fields_logged((table, id), &logged, inserted)?;
        }
        Ok(rendered)
    }

    /// The row as `own` (its own cell) and `plain` fold over its landed copy, its document written
    /// and noted in `written` where it moved, its state kept in its projection record while a
    /// write stands; answers whether it is present, whether a standing insert alone brings it, and
    /// whether it moved. Its collaborative fields keep what the field log renders of them, but for
    /// a count's sums.
    fn room_row(
        &self,
        (table, id): (&str, &str),
        own: &Shown,
        plain: &[(&str, &Shown)],
        (layered, projection): (bool, Option<&Projection>),
        written: &mut Vec<RowKey>,
    ) -> Result<(bool, bool, bool), StorageError> {
        let runtime = self.store().runtime(table)?;
        let stored = self.documents(&runtime, |documents| documents.read(id))?;
        let held = match &stored {
            Some(doc) => Some((runtime.layout.data.decode(doc.data())?, doc.creation_time())),
            None => None,
        };
        let image = match own {
            Shown::Value(Some(Value::Object(image))) => Some(image),
            _ => None,
        };
        let hidden = match own {
            Shown::Deleted => Some(Rowed::Deleted),
            Shown::Withheld => Some(Rowed::Withheld),
            _ => None,
        };
        let before = projection.map_or_else(Residue::default, |projection| projection.standing);
        let standing = Residue {
            rowed: layered.then(|| hidden.unwrap_or(Rowed::Shown)),
            ..before
        };
        let (landed, kept) = self.room_landed_copy(
            (table, id),
            (layered, before.rowed.is_some() || image.is_some()),
            (projection, standing),
            held.as_ref(),
        )?;
        let inserted = landed.is_none() && image.is_some();
        let (mut fields, created) = match (&landed, image) {
            (Some((fields, created)), _) => (fields.clone(), *created),
            (None, Some(image)) => imaged(image, held.as_ref().map_or(0.0, |(_, at)| *at)),
            (None, None) => (Object::new(), 0.0),
        };
        let present = (landed.is_some() || image.is_some()) && hidden.is_none();
        let kinds = &runtime.def.merge_fields;
        collaborative(
            &mut fields,
            &runtime,
            held.as_ref().map(|(now, _)| now),
            inserted,
        )?;
        for (field, shown) in plain {
            let kind = kinds
                .iter()
                .find(|def| def.field == *field)
                .map(|def| def.kind);
            match shown {
                Shown::Value(value) if kind.is_none() => put(&mut fields, field, value.clone()),
                Shown::Summed(sum) if kind.is_none_or(|kind| kind == MergeFieldKind::Count) => {
                    let base = landed.as_ref().map_or_else(
                        || fields.get(field).cloned(),
                        |(landed, _)| landed.get(field).cloned(),
                    );
                    let value = if *sum == 0 {
                        base
                    } else {
                        Some(added(base.as_ref(), *sum))
                    };
                    put(&mut fields, field, value);
                }
                _ => {}
            }
        }
        let moved = self.room_written(
            (table, id),
            held.as_ref(),
            present.then_some((fields, created)),
        )?;
        if moved {
            written.push(RowKey {
                table: table.to_owned(),
                document_id: id.to_owned(),
            });
        }
        if kept {
            self.origin_standing_count(before, standing)?;
        } else {
            self.origin_standing_write((table, id), projection, standing)?;
        }
        if !layered && !self.row_has_pending_edit(table, id)? {
            self.origin_base_forget(table, id)?;
        }
        Ok((present, inserted, moved))
    }

    /// docs/spec/sync/peers.yaml, Released; docs/spec/storage/ids.md, Reached
    fn room_written(
        &self,
        (table, id): (&str, &str),
        held: Option<&(Object, f64)>,
        rendered: Option<(Object, f64)>,
    ) -> Result<bool, StorageError> {
        let mut batch = match (held, rendered) {
            (Some((now, at)), Some((fields, created)))
                if *now == fields && at.to_bits() == created.to_bits() =>
            {
                return Ok(false);
            }
            (_, Some((fields, created))) => WriteBatch {
                doc_writes: vec![DocWrite {
                    table: table.to_owned(),
                    id: id.to_owned(),
                    data: Cow::Owned(Value::Object(fields).encode()),
                    creation_time: created,
                    insert: held.is_none(),
                }],
                ..WriteBatch::default()
            },
            (Some(_), None) => WriteBatch {
                deletes: vec![DeleteIn {
                    table: table.to_owned(),
                    id: id.to_owned(),
                }],
                ..WriteBatch::default()
            },
            (None, None) => return Ok(false),
        };
        self.rows_write(&mut batch, CommitSource::Remote)?;
        Ok(true)
    }

    /// docs/spec/sync/peers.yaml, Released: the row's landed copy. Its record's where it keeps
    /// one; else, for a row the deployment answered that no pending write stands on, the row the
    /// documents hold, which is then the deployment's copy, kept as the record where a write now
    /// stands (`layered`), beside what the render leaves on the row (`standing`). A row no answer
    /// brought holds none once a render stood on it or an insert stands (`brought`): another
    /// account's insert, or this device's own; one it never stood on is the row the documents
    /// hold. Answers whether it kept the record.
    fn room_landed_copy(
        &self,
        (table, id): (&str, &str),
        (layered, brought): (bool, bool),
        (projection, standing): (Option<&Projection>, Residue),
        document: Option<&(Object, f64)>,
    ) -> Result<(Landed, bool), StorageError> {
        if let Some(row) = self.origin_landed(projection)? {
            let landed = match row {
                Value::Object(mut fields) => {
                    fields.remove("_id");
                    let created = match fields.remove(CREATED) {
                        Some(Value::Float64(created)) => created,
                        _ => document.map_or(0.0, |(_, at)| *at),
                    };
                    Some((fields, created))
                }
                _ => None,
            };
            return Ok((landed, false));
        }
        let Some(head) = self.remote_doc_read(table, id)? else {
            return Ok((if brought { None } else { document.cloned() }, false));
        };
        if layered && !self.row_has_pending_edit(table, id)? {
            let none = crate::types::Units::new();
            let units = projection.map_or(&none, |projection| &projection.units);
            self.origin_landed_keep(table, id, &head, (standing, units))?;
            return Ok((document.cloned(), true));
        }
        Ok((document.cloned(), false))
    }

    /// docs/spec/sync/peers.yaml, Released: whether a room's render left a write standing on the
    /// row, which then differs from the deployment's copy its hash names: a page carrying that copy
    /// is not held, but lands, and the row keeps its landed copy past every own write.
    pub(super) fn room_rowed(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        Ok(self.origin_standing(table, id)?.rowed.is_some())
    }

    /// docs/spec/sync/peers.yaml, Scope
    pub(super) fn room_projected(
        &self,
        rows: &[crate::RemotePrint],
    ) -> Result<Vec<crate::RemotePrint>, StorageError> {
        let mut projected = Vec::new();
        for row in rows {
            let (standing, units) = self.origin_room(&row.table, &row.id)?;
            if standing.stands() || !units.is_empty() {
                projected.push(row.clone());
            }
        }
        Ok(projected)
    }

    /// Whether a room's render stands on any row of the partition: the partition's count of them
    /// read once a stay, then set by the first render that stands on one. A rolled back render
    /// leaves it set, which costs only the reads it spares.
    pub(super) fn rooms_rowed(&self) -> Result<bool, StorageError> {
        if let Some(rowed) = self.store().rowed.read() {
            return Ok(rowed);
        }
        let identity = self.identity_key.read();
        let rowed = self
            .driver
            .keys(&mut |keys| keys.count_read(&identity, Count::Stood))?
            > 0;
        drop(identity);
        self.store().rowed.write(Some(rowed));
        Ok(rowed)
    }

    /// docs/spec/fields/disclosure.yaml, Withheld: whether a room's departure withholds the row.
    pub(super) fn room_withheld(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        Ok(self.origin_standing(table, id)?.rowed == Some(Rowed::Withheld))
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment's answer for the row `id` of `table`
    /// landed: where a room's render stands on it, or `holds` (a room holds a frame of it), it
    /// shows this device's own writes alone over that answer until the device is offline again;
    /// answers whether it does. The switch keeps the row's landed copy, which a pending own
    /// write's rejection reverts to (docs/spec/sync/pages.yaml, Rejected), so a row a room holds
    /// a frame of reads its record whether or not any render stands in the partition.
    pub(super) fn room_landed(
        &self,
        table: &str,
        id: &str,
        holds: bool,
    ) -> Result<bool, StorageError> {
        let projection = if holds || self.rooms_rowed()? {
            self.origin_projection(table, id)?
        } else {
            None
        };
        let before = projection
            .as_ref()
            .map_or_else(Residue::default, |projection| projection.standing);
        if before.rowed.is_none() && !holds {
            return Ok(false);
        }
        self.origin_standing_write(
            (table, id),
            projection.as_ref(),
            Residue {
                switched: true,
                ..before
            },
        )?;
        Ok(true)
    }

    /// The rows that showed their own writes alone over their answer, by table and the id the store
    /// files them under, each showing its room's frames again.
    pub(super) fn room_rows(&self) -> Result<Vec<(String, String)>, StorageError> {
        if !self.rooms_rowed()? {
            return Ok(Vec::new());
        }
        let identity = self.identity_key.read();
        let records = self.driver.keys(&mut |keys| {
            keys.origin_records(
                keys.generation,
                &identity,
                OriginKind::RemoteProjection as i64,
            )
        })?;
        drop(identity);
        let mut rows = Vec::new();
        for record in records {
            let Origin::RemoteProjection {
                head,
                row,
                applied,
                standing,
                units,
            } = Origin::decode(record.kind, &record.payload)?
            else {
                continue;
            };
            let Some((table, id)) = origin_row(&record.record_key) else {
                continue;
            };
            if !standing.switched {
                continue;
            }
            let projection = Projection {
                head,
                row,
                applied,
                standing,
                units,
            };
            self.origin_standing_write(
                (&table, &id),
                Some(&projection),
                Residue {
                    switched: false,
                    ..standing
                },
            )?;
            rows.push((table, id));
        }
        Ok(rows)
    }
}

/// The row a projection record's key names, by table and the id the store files it under.
fn origin_row(key: &[u8]) -> Option<(String, String)> {
    let mut reader = value::Reader::new(key);
    let table = reader.str().ok()?;
    let id = reader.str().ok()?;
    Some((table, id))
}

/// docs/spec/mutations/admission.yaml, Empty
fn collaborative(
    fields: &mut Object,
    runtime: &super::documents::TableRuntime,
    held: Option<&Object>,
    inserted: bool,
) -> Result<(), StorageError> {
    let kinds = &runtime.def.merge_fields;
    match held {
        Some(now) => {
            for def in kinds {
                put(fields, &def.field, now.get(&def.field).cloned());
            }
        }
        None if inserted => {
            for (def, kind) in kinds.iter().zip(&runtime.kinds) {
                if !def.optional && !fields.contains_key(&def.field) {
                    fields.insert(def.field.as_str(), super::fields::empty(kind)?);
                }
            }
        }
        None => {}
    }
    Ok(())
}

/// An insert's image as a row: its fields but the system ones, and the creation time it carries,
/// else `created`.
fn imaged(image: &Object, created: f64) -> (Object, f64) {
    let mut fields = Object::new();
    let mut at = created;
    for (field, value) in image.iter() {
        if field == CREATED {
            if let Value::Float64(created) = value {
                at = *created;
            }
        } else if !field.starts_with('_') {
            fields.insert(field, value.clone());
        }
    }
    (fields, at)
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
