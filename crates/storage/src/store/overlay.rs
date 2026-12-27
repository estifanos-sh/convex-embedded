//! docs/spec/sync/peers.yaml, Overlaid, Ranked, Departed

use crate::keyspace::names::Kind;
use std::borrow::Cow;
use std::collections::BTreeSet;

use value::{Object, Value};

use super::origin::RoomRow;
use super::{CommitOptions, CommitSource, Rendered, RowKey, StorageError, Txn};
use crate::keyspace::counts::Count;
use crate::keyspace::documents::{Image, Put, PutIds};
use crate::keyspace::writes::Copy;
use crate::room::{Shown, Unswitched, Whose};
use crate::types::{BoundIds, Locus, MergeFieldKind, Residue, Rowed};

const CREATED: &str = "_creationTime";

type Landed = Option<(Object, f64)>;

/// docs/spec/sync/peers.yaml, Placed
enum Lodged {
    Rowed {
        present: bool,
        inserted: bool,
        moved: bool,
        rowed: bool,
    },
    Unlanded,
}

impl Txn<'_> {
    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn room_render(
        &self,
        room: &str,
        rows: &[crate::room::Render],
    ) -> Result<(Vec<(String, String)>, Rendered), StorageError> {
        let mut moved = Vec::new();
        let mut rendered = Rendered::default();
        let ((), changed) = self.gathered(|| {
            let mut written = Vec::new();
            for row in rows {
                let shown = self.room_show(room, row, &mut written)?;
                rendered.placed.extend(shown.placed);
                rendered.left.extend(shown.left);
                rendered.unlanded.extend(shown.unlanded);
                if shown.moved {
                    rendered.moved = true;
                    moved.push((row.table.clone(), row.id.clone()));
                }
            }
            self.room_committed(&written)
        })?;
        rendered.changed = changed;
        Ok((moved, rendered))
    }

    /// docs/spec/sync/peers.yaml, Committed, Unseated
    fn room_committed(&self, written: &[RowKey]) -> Result<(), StorageError> {
        if written.is_empty() {
            return Ok(());
        }
        self.write_commit(&CommitOptions {
            source: CommitSource::Remote,
            ..CommitOptions::default()
        })
        .map(drop)
    }

    /// docs/spec/sync/peers.yaml, Unseated
    pub(super) fn room_unseat(
        &self,
        named: Option<&[(String, String)]>,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let mut moved = Vec::new();
        if !self.rooms_rowed()? {
            return Ok(moved);
        }
        let under = self.room_under(named)?;
        if under.is_empty() {
            return Ok(moved);
        }
        let mut written = Vec::new();
        for (table, id) in &under {
            let row = (table.as_str(), id.as_str());
            if self.room_lifted(row, &mut written)? {
                moved.push((table.clone(), id.clone()));
            }
        }
        self.room_committed(&written)?;
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Unseated
    fn room_under(
        &self,
        named: Option<&[(String, String)]>,
    ) -> Result<BTreeSet<(String, String)>, StorageError> {
        let held;
        let rows = if let Some(rows) = named {
            rows
        } else {
            let identity = self.identity_key.read();
            held = self
                .driver
                .keys(&mut |keys| keys.room_rowed_rows(&identity))?;
            &held
        };
        let mut under = BTreeSet::new();
        for (table, row) in rows {
            if self.store().replicated_def(table).is_err() {
                continue;
            }
            let id = match value::RowId::decode(row)
                .map(|id| self.id_resolve(table, id))
                .transpose()?
            {
                Some(filing) => filing.id().to_owned(),
                None => row.clone(),
            };
            if matches!(
                self.origin_standing(table, &id)?.rowed,
                Some(Rowed::Shown(_) | Rowed::Deleted(_))
            ) {
                under.insert((table.clone(), id));
            }
        }
        Ok(under)
    }

    /// docs/spec/sync/peers.yaml, Unseated
    fn room_lifted(
        &self,
        (table, id): (&str, &str),
        written: &mut Vec<RowKey>,
    ) -> Result<bool, StorageError> {
        let projection = self.origin_row(table, id)?;
        let landing = self.room_row(
            (table, id),
            &Shown::Landed,
            &[],
            (None, projection.as_ref()),
            written,
        )?;
        Ok(matches!(landing, Lodged::Rowed { moved: true, .. }))
    }

    pub(super) fn room_states(
        &self,
        rows: &[(String, String)],
    ) -> Result<Vec<Option<crate::room::RowState>>, StorageError> {
        let mut states = Vec::with_capacity(rows.len());
        for (table, row) in rows {
            let Some(filing) = value::RowId::decode(row)
                .map(|id| self.id_resolve(table, id))
                .transpose()?
            else {
                states.push(None);
                continue;
            };
            let id = filing.id().to_owned();
            let switched = self.origin_standing(table, &id)?.switched;
            let image = if let Some(image) = self.doc_image(table, &id)? {
                Some(image)
            } else {
                let writes = self.writes();
                writes.advanced(writes.doc(table, &id)?)?.map(Value::Object)
            };
            states.push(Some(crate::room::RowState {
                id,
                switched,
                image,
            }));
        }
        Ok(states)
    }

    /// docs/spec/sync/peers.yaml, Overlaid, Away
    fn room_show(
        &self,
        room: &str,
        render: &crate::room::Render,
        written: &mut Vec<RowKey>,
    ) -> Result<Rendered, StorageError> {
        let (table, id, cells) = (&*render.table, &*render.id, &render.cells);
        let mut held: Vec<(&str, &Shown)> = Vec::new();
        let mut own = &Shown::Landed;
        let mut plain: Vec<(&str, &Shown)> = Vec::new();
        for (field, shown) in cells {
            match shown {
                Shown::Held { .. } => held.push((field, shown)),
                _ if field.is_empty() => own = shown,
                _ => plain.push((field, shown)),
            }
        }
        let layered = !matches!(own, Shown::Landed)
            || plain.iter().any(|(_, shown)| match shown {
                Shown::Landed | Shown::Held { .. } => false,
                Shown::Summed(sum) => *sum != 0,
                Shown::Value(_) | Shown::Deleted | Shown::Withheld => true,
            });
        let projection = if layered || self.rooms_rowed()? {
            self.origin_row(table, id)?
        } else {
            None
        };
        let landing = if layered || rowed(projection.as_ref()) {
            self.room_row(
                (table, id),
                own,
                &plain,
                (layered.then_some(render.whose), projection.as_ref()),
                written,
            )?
        } else {
            Lodged::Rowed {
                present: self.doc_has(table, id)?,
                inserted: false,
                moved: false,
                rowed: rowed(projection.as_ref()),
            }
        };
        self.room_linked((room, render), &landing, projection.as_ref())?;
        let Lodged::Rowed {
            present,
            inserted,
            moved,
            ..
        } = landing
        else {
            let mut rendered = Rendered::default();
            rendered.unlanded.push((table.to_owned(), id.to_owned()));
            return Ok(rendered);
        };
        let mut rendered = Rendered {
            moved,
            ..Rendered::default()
        };
        if !present {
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
                let placement = self.held_room(
                    (table, id, field),
                    (*principal, inserted),
                    placed,
                    (taken, dropped),
                    &mut rendered,
                )?;
                rendered.moved |= placement.moved;
                if placement.waits {
                    rendered.unlanded.push((table.to_owned(), id.to_owned()));
                }
            }
        }
        Ok(rendered)
    }

    /// docs/spec/sync/peers.yaml, Overlaid; docs/spec/storage/layout.md, `RoomKeys`
    fn room_linked(
        &self,
        (room, render): (&str, &crate::room::Render),
        landing: &Lodged,
        projection: Option<&RoomRow>,
    ) -> Result<(), StorageError> {
        let (table, id) = (&*render.table, &*render.id);
        let layered = matches!(landing, Lodged::Rowed { rowed: true, .. });
        let stands = layered
            || (render.cells)
                .iter()
                .any(|(_, shown)| !matches!(shown, Shown::Landed))
            || projection.is_some_and(|projection| !projection.units.is_empty());
        // docs/spec/queries/watches.yaml, Rebuilt; docs/spec/sync/peers.yaml, Released
        let shown = layered || matches!(landing, Lodged::Unlanded) || render.standing;
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            // docs/spec/storage/layout.md, Names
            if shown {
                keys.ordinal(Kind::Table, table)?;
            }
            keys.room_rowed(&identity, room, (table, id), stands)?;
            keys.room_show(&identity, room, (table, id), shown)
        })
    }

    fn room_row(
        &self,
        (table, id): (&str, &str),
        own: &Shown,
        plain: &[(&str, &Shown)],
        (layer, projection): (Option<Whose>, Option<&RoomRow>),
        written: &mut Vec<RowKey>,
    ) -> Result<Lodged, StorageError> {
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
        let layered = layer.is_some();
        let hidden = matches!(own, Shown::Deleted | Shown::Withheld);
        let before = projection.map_or_else(Residue::default, |projection| projection.standing);
        let standing = Residue {
            rowed: layer.map(|whose| match own {
                Shown::Deleted => Rowed::Deleted(whose),
                Shown::Withheld => Rowed::Withheld,
                _ => Rowed::Shown(whose),
            }),
            ..before
        };
        let landed = self.room_landed_copy(
            (table, id),
            (
                layered && !before.framed(),
                before.rowed.is_some() || image.is_some(),
            ),
            held.as_ref(),
        )?;
        let inserted = landed.is_none() && image.is_some();
        let base = match (&landed, image, hidden) {
            (_, _, true) => Base::Hidden,
            (Some(landed), ..) => Base::Landed(landed.clone()),
            (None, Some(image), false) => {
                Base::Inserted(imaged(image, held.as_ref().map_or(0.0, |(_, at)| *at)))
            }
            // docs/spec/sync/peers.yaml, Placed
            (None, None, false) if held.is_none() && before.rowed.is_none() => {
                return Ok(Lodged::Unlanded);
            }
            (None, None, false) => Base::Absent,
        };
        let mut bound = BoundIds::default();
        let rendered = match base {
            Base::Landed((mut fields, created)) | Base::Inserted((mut fields, created)) => {
                self.room_collaborative(
                    (table, id),
                    &mut fields,
                    &runtime,
                    held.as_ref().map(|(now, _)| now),
                    inserted,
                )?;
                shown(
                    &mut fields,
                    &runtime.def.merge_fields,
                    plain,
                    landed.as_ref().map(|(landed, _)| landed),
                );
                // docs/spec/storage/ids.md, First
                let kept_ids = self.local_bind(table, &mut fields)?;
                // docs/spec/sync/peers.yaml, Overlaid
                if held.is_none() && !inserted {
                    let mut row = value::Shared::from(&Value::Object(fields));
                    let before = self.doc_before(table, id)?;
                    bound =
                        self.fields_overlay(table, id, &mut row, (kept_ids, before.as_ref()))?;
                    let Ok(Value::Object(overlaid)) = row.value() else {
                        return Err(StorageError::corrupt("an overlaid row", id.to_owned()));
                    };
                    fields = overlaid;
                } else {
                    bound = BoundIds::Row(kept_ids);
                }
                Some((fields, created))
            }
            Base::Hidden | Base::Absent => None,
        };
        let present = rendered.is_some();
        let moved = self.room_written((table, id), held.as_ref(), rendered, bound)?;
        if moved {
            written.push(RowKey {
                table: table.to_owned(),
                document_id: id.to_owned(),
            });
        }
        self.origin_standing_write((table, id), projection, standing)?;
        if !layered {
            let writes = self.writes();
            writes.forget(writes.doc(table, id)?)?;
        }
        Ok(Lodged::Rowed {
            present,
            inserted,
            moved,
            rowed: standing.rowed.is_some(),
        })
    }

    /// docs/spec/mutations/admission.yaml, Empty; docs/spec/fields/base.yaml, Device, Unwritten
    fn room_collaborative(
        &self,
        (table, id): (&str, &str),
        fields: &mut Object,
        runtime: &super::documents::TableRuntime,
        held: Option<&Object>,
        inserted: bool,
    ) -> Result<(), StorageError> {
        let kinds = &runtime.def.merge_fields;
        match held {
            Some(now) => {
                for def in kinds {
                    let shown = now.get(&def.field);
                    // docs/spec/fields/sealed.yaml, Unindexed
                    if super::run::veiled(shown.or_else(|| fields.get(&def.field))) {
                        continue;
                    }
                    let name = super::reference(table, id, &def.field);
                    if inserted
                        || (self.held_places(std::slice::from_ref(&name))?.iter())
                            .any(Option::is_some)
                    {
                        put(fields, &def.field, shown.cloned());
                    } else {
                        self.held_view((table, id, &def.field), fields.get(&def.field), held)?;
                    }
                }
            }
            None if inserted => {
                for (def, kind) in kinds.iter().zip(&runtime.kinds) {
                    if !def.optional && !fields.contains_key(&def.field) {
                        fields.insert(
                            def.field.as_str(),
                            crate::held::Field::seed(kind, None)?.read()?,
                        );
                    }
                }
            }
            None => {}
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Overlaid; docs/spec/storage/ids.md, Reached
    fn room_written(
        &self,
        (table, id): (&str, &str),
        held: Option<&(Object, f64)>,
        rendered: Option<(Object, f64)>,
        bound: BoundIds,
    ) -> Result<bool, StorageError> {
        let changed = &mut *self.changed.borrow_mut();
        let data;
        let binding = PutIds {
            ids: Cow::Owned(bound),
            ..PutIds::default()
        };
        let image = match (held, rendered) {
            (Some((now, at)), Some((fields, created)))
                if *now == fields && at.to_bits() == created.to_bits() =>
            {
                return Ok(false);
            }
            (held, Some((fields, creation_time))) => {
                data = Value::Object(fields).encode();
                let put = Put {
                    data: &data,
                    creation_time,
                    binding: &binding,
                };
                held.map_or(Image::Born(put), |_| Image::Put(put))
            }
            (Some(_), None) => Image::Gone,
            (None, None) => return Ok(false),
        };
        self.commit((table, id), image, changed)?;
        Ok(true)
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    fn room_landed_copy(
        &self,
        (table, id): (&str, &str),
        (keeps, brought): (bool, bool),
        document: Option<&(Object, f64)>,
    ) -> Result<Landed, StorageError> {
        let writes = self.writes();
        let doc = writes.doc(table, id)?;
        let row = match writes.copy(doc)? {
            Some(Copy::Row { row, .. }) => row,
            Some(Copy::Gone { .. } | Copy::Unmade) => return Ok(None),
            None => {
                if keeps && let Some((fields, created)) = document {
                    let mut row = fields.clone();
                    row.insert(CREATED, Value::Float64(*created));
                    writes.hold(doc, &row)?;
                }
                return Ok(if brought { None } else { document.cloned() });
            }
        };
        let mut fields = row;
        fields.remove("_id");
        let created = match fields.remove(CREATED) {
            Some(Value::Float64(created)) => created,
            _ => document.map_or(0.0, |(_, at)| *at),
        };
        Ok(Some((fields, created)))
    }

    /// docs/spec/sync/peers.yaml, Switched
    pub(super) fn room_rowed(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        Ok(self.origin_standing(table, id)?.rowed.is_some())
    }

    /// docs/spec/sync/peers.yaml, Scope; docs/spec/storage/ids.md, Bound
    pub(super) fn room_projected(
        &self,
        rows: &[crate::RemotePrint],
    ) -> Result<Vec<crate::RemotePrint>, StorageError> {
        let mut projected = Vec::new();
        for row in rows {
            if self.room_filed(&row.table, &row.id, &|id| {
                let (standing, units) = self.origin_room(&row.table, id)?;
                Ok(standing.stands() || !units.is_empty())
            })? {
                projected.push(row.clone());
            }
        }
        Ok(projected)
    }

    /// docs/spec/sync/peers.yaml, Scope, Switched
    pub(super) fn room_rowing(&self, table: &str, id: &str) -> Result<Vec<String>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.room_rowing(&identity, (table, id)))
    }

    /// docs/spec/storage/layout.md, `RoomKeys`
    pub(super) fn room_kept(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.room_kept(&identity, (table, id)))
    }

    /// docs/spec/sync/peers.yaml, Scope, Walked
    pub(super) fn room_stands(&self, table: &str, row: &str) -> Result<bool, StorageError> {
        self.room_filed(table, row, &|id| {
            Ok(self.origin_standing(table, id)?.stands() || self.room_kept(table, id)?)
        })
    }

    /// docs/spec/storage/ids.md, Bound
    fn room_filed(
        &self,
        table: &str,
        row: &str,
        holds: &dyn Fn(&str) -> Result<bool, StorageError>,
    ) -> Result<bool, StorageError> {
        Ok(holds(row)?
            || match value::RowId::decode(row)
                .map(|id| self.id_resolve(table, id))
                .transpose()?
            {
                Some(Locus::Minted { id, .. }) => holds(&id)?,
                Some(Locus::Hosted(_) | Locus::Unbound(_)) | None => false,
            })
    }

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

    /// docs/spec/fields/disclosure.yaml, Withheld
    pub(super) fn room_withheld(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        Ok(self.origin_standing(table, id)?.rowed == Some(Rowed::Withheld))
    }

    /// docs/spec/sync/peers.yaml, Released; docs/spec/sync/pages.yaml, Rejected
    pub(super) fn room_landed(
        &self,
        table: &str,
        id: &str,
        (holds, rooms): (bool, &[String]),
    ) -> Result<bool, StorageError> {
        let projection = if holds || self.rooms_rowed()? {
            self.origin_row(table, id)?
        } else {
            None
        };
        let before = projection
            .as_ref()
            .map_or_else(Residue::default, |projection| projection.standing);
        if before.rowed.is_none() && !holds {
            return Ok(false);
        }
        // docs/spec/sync/peers.yaml, Overlaid
        let writes = self.writes();
        if writes.answered(writes.doc(table, id)?)?.is_none() {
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
        let identity = self.identity_key.read();
        for room in rooms {
            self.driver
                .keys(&mut |keys| keys.room_switch(&identity, room, (table, id)))?;
        }
        Ok(true)
    }

    /// docs/spec/sync/peers.yaml, Replaced; docs/spec/storage/layout.md, `RoomKeys`
    pub(super) fn room_rows(&self, rooms: &[String]) -> Result<Unswitched, StorageError> {
        if !self.rooms_rowed()? {
            return Ok(Unswitched::default());
        }
        let identity = self.identity_key.read();
        let unswitched = self
            .driver
            .keys(&mut |keys| keys.room_unswitch(&identity, rooms))?;
        drop(identity);
        let rows: std::collections::BTreeSet<(&str, &str)> = (unswitched.rooms.values().flatten())
            .chain(&unswitched.unheld)
            .map(|(table, id)| (table.as_str(), id.as_str()))
            .collect();
        let rows: Vec<(&str, &str)> = rows.into_iter().collect();
        let mut switched = Vec::new();
        self.origin_rows(&rows, &mut |at, projection| {
            if projection.standing.switched {
                switched.push((at, projection));
            }
            Ok(())
        })?;
        for (at, projection) in switched {
            let Some(&row) = rows.get(at) else {
                continue;
            };
            self.origin_standing_write(
                row,
                Some(&projection),
                Residue {
                    switched: false,
                    ..projection.standing
                },
            )?;
        }
        Ok(unswitched)
    }
}

/// docs/spec/sync/peers.yaml, Overlaid
enum Base {
    Landed((Object, f64)),
    Inserted((Object, f64)),
    Hidden,
    Absent,
}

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

/// docs/spec/fields/conflicts.yaml, Exact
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

/// docs/spec/sync/peers.yaml, Overlaid
fn rowed(projection: Option<&RoomRow>) -> bool {
    projection.is_some_and(|projection| projection.standing.rowed.is_some())
}

/// docs/spec/sync/peers.yaml, Overlaid
fn shown(
    fields: &mut Object,
    kinds: &[crate::types::MergeFieldDef],
    plain: &[(&str, &Shown)],
    landed: Option<&Object>,
) {
    for (field, standing) in plain {
        let kind = kinds
            .iter()
            .find(|def| def.field == *field)
            .map(|def| def.kind);
        match standing {
            // docs/spec/fields/sealed.yaml, Unindexed
            Shown::Value(value)
                if kind.is_none()
                    || super::run::veiled(value.as_ref().or_else(|| fields.get(field))) =>
            {
                put(fields, field, value.clone());
            }
            Shown::Summed(sum) if kind.is_none_or(|kind| kind == MergeFieldKind::Count) => {
                let base = landed.map_or_else(
                    || fields.get(field).cloned(),
                    |landed| landed.get(field).cloned(),
                );
                let value = if *sum == 0 {
                    base
                } else {
                    Some(added(base.as_ref(), *sum))
                };
                put(fields, field, value);
            }
            _ => {}
        }
    }
}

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
