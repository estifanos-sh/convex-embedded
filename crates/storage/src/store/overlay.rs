//! docs/spec/sync/peers.yaml, Overlaid, Ranked, Departed

use std::borrow::Cow;
use std::collections::BTreeMap;

use value::{Object, Value};

use super::fields::Roomed;
use super::origin::Projection;
use super::{
    CommitOptions, CommitSource, DeleteIn, DocWrite, Rendered, RowKey, StorageError, Txn,
    WriteBatch,
};
use crate::keyspace::counts::Count;
use crate::push::Image;
use crate::room::{Shown, Unswitched, Whose, Wrote};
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
        let mut written = Vec::new();
        let mut moved = Vec::new();
        let mut rendered = Rendered::default();
        for row in rows {
            let shown = self.room_show(room, row, &mut written)?;
            rendered.placed.extend(shown.placed);
            rendered.left.extend(shown.left);
            rendered.unlanded.extend(shown.unlanded);
            rendered.unprinted.extend(shown.unprinted);
            if shown.moved {
                rendered.moved = true;
                moved.push((row.table.clone(), row.id.clone()));
            }
        }
        self.room_committed(written)?;
        Ok((moved, rendered))
    }

    /// docs/spec/sync/peers.yaml, Committed, Unseated
    fn room_committed(&self, written: Vec<RowKey>) -> Result<(), StorageError> {
        if written.is_empty() {
            return Ok(());
        }
        self.write_commit(
            written,
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
        .map(drop)
    }

    /// docs/spec/sync/peers.yaml, Unseated
    pub(super) fn room_unseat(
        &self,
        named: Option<&[(String, String)]>,
    ) -> Result<(Vec<(String, String)>, Rendered), StorageError> {
        let mut moved = Vec::new();
        let mut rendered = Rendered::default();
        if !self.rooms_rowed()? {
            return Ok((moved, rendered));
        }
        let mut under = self.room_under(named)?;
        if under.is_empty() {
            return Ok((moved, rendered));
        }
        self.room_queued(&mut under)?;
        let mut written = Vec::new();
        for ((table, id), queued) in &under {
            let row = (table.as_str(), id.as_str());
            if self.room_lifted(row, queued, &mut written)? {
                self.remote_row_unprint(table, id, &mut rendered.unprinted)?;
                moved.push((table.clone(), id.clone()));
            }
        }
        self.room_committed(written)?;
        Ok((moved, rendered))
    }

    /// docs/spec/sync/peers.yaml, Unseated
    fn room_under(
        &self,
        named: Option<&[(String, String)]>,
    ) -> Result<BTreeMap<(String, String), Queued>, StorageError> {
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
        let mut under = BTreeMap::new();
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
                under.insert((table.clone(), id), Queued::default());
            }
        }
        Ok(under)
    }

    /// docs/spec/sync/peers.yaml, Unseated; docs/spec/storage/outbox.md, Rejected
    fn room_queued(
        &self,
        under: &mut BTreeMap<(String, String), Queued>,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let queued = self.driver.keys(&mut |keys| {
            keys.remote_queued(&identity, std::ops::Bound::Unbounded, usize::MAX)
        })?;
        drop(identity);
        for (_, mutation_id) in queued {
            let Some(record) = self.queued_record(&mutation_id)? else {
                continue;
            };
            let mut written = self.queued_written(&mutation_id)?.unwrap_or_default();
            if !written.0.is_empty() && self.queued_replayed(&mutation_id)?.is_some() {
                written = self.replayed_written(written)?;
            }
            for (image, wrote) in self.queued_pushed(&mutation_id, &record)?.wrote(&written) {
                let (table, row) = image.row();
                if let Some(queued) = under.get_mut(&(table.to_owned(), row.to_owned())) {
                    queued.then(image, wrote);
                }
            }
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Unseated
    fn room_lifted(
        &self,
        (table, id): (&str, &str),
        queued: &Queued,
        written: &mut Vec<RowKey>,
    ) -> Result<bool, StorageError> {
        let projection = self.origin_projection(table, id)?;
        if matches!(queued, Queued::Patched(cells) if !cells.is_empty())
            && projection
                .as_ref()
                .is_none_or(|projection| projection.head.is_none())
            && self.remote_doc_read(table, id)?.is_none()
        {
            return Ok(false);
        }
        let own = match queued {
            Queued::Patched(_) => Shown::Landed,
            Queued::Inserted(image) => Shown::Value(Some(Value::Object(image.clone()))),
            Queued::Deleted => Shown::Deleted,
        };
        let cells: Vec<(&str, Shown)> = match queued {
            Queued::Patched(cells) => cells
                .iter()
                .map(|(field, value)| (field.as_str(), Shown::Value(value.clone())))
                .collect(),
            Queued::Inserted(_) | Queued::Deleted => Vec::new(),
        };
        let plain: Vec<(&str, &Shown)> =
            cells.iter().map(|(field, shown)| (*field, shown)).collect();
        let landing = self.room_row(
            (table, id),
            &own,
            &plain,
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
            let image = match self.doc_image(table, &id)? {
                Some(image) => Some(image),
                None => self.origin_accepted_row(table, &id)?,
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
        let landing = if self.room_draws((table, id), (own, layered), projection.as_ref())? {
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
        // docs/spec/sync/pages.yaml, Rewritten
        let placed = cells.iter().any(|(_, shown)| match shown {
            Shown::Held { placed, .. } => !placed.is_empty(),
            Shown::Logged { rows, .. } => !rows.is_empty(),
            _ => false,
        });
        let switched = projection
            .as_ref()
            .is_some_and(|projection| projection.standing.switched);
        if (layered || placed) && !switched {
            self.remote_row_unprint(table, id, &mut rendered.unprinted)?;
        }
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
        if !logged.is_empty() {
            rendered.moved |= self.fields_logged((table, id), &logged, inserted)?;
        }
        Ok(rendered)
    }

    /// docs/spec/sync/peers.yaml, Overlaid; docs/spec/sync/pages.yaml, Applied, Dropped
    fn room_draws(
        &self,
        (table, id): (&str, &str),
        (own, layered): (&Shown, bool),
        projection: Option<&Projection>,
    ) -> Result<bool, StorageError> {
        if !layered && !rowed(projection) {
            return Ok(false);
        }
        let (
            Shown::Landed,
            Some(Projection {
                head: Some(head),
                row: None,
                applied: None,
                ..
            }),
        ) = (own, projection)
        else {
            return Ok(true);
        };
        Ok(self
            .remote_settled_at(table, &head.server_document_id)?
            .is_none()
            || !self.doc_has(table, id)?)
    }

    /// docs/spec/sync/peers.yaml, Overlaid; docs/spec/storage/layout.md, `RoomKeys`
    fn room_linked(
        &self,
        (room, render): (&str, &crate::room::Render),
        landing: &Lodged,
        projection: Option<&Projection>,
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
            keys.room_rowed(&identity, room, (table, id), stands)?;
            keys.room_show(&identity, room, (table, id), shown)
        })
    }

    fn room_row(
        &self,
        (table, id): (&str, &str),
        own: &Shown,
        plain: &[(&str, &Shown)],
        (layer, projection): (Option<Whose>, Option<&Projection>),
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
        let (landed, kept) = self.room_landed_copy(
            (table, id),
            (layered, before.rowed.is_some() || image.is_some()),
            (projection, standing),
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
                collaborative(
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
                    bound = self.fields_overlay(table, id, &mut row, kept_ids)?;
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
        if kept {
            self.origin_standing_count(before, standing)?;
        } else {
            self.origin_standing_write((table, id), projection, standing)?;
        }
        if !layered && !self.row_has_pending_edit(table, id)? {
            self.origin_base_forget(table, id)?;
        }
        Ok(Lodged::Rowed {
            present,
            inserted,
            moved,
            rowed: standing.rowed.is_some(),
        })
    }

    /// docs/spec/sync/peers.yaml, Overlaid; docs/spec/storage/ids.md, Reached
    fn room_written(
        &self,
        (table, id): (&str, &str),
        held: Option<&(Object, f64)>,
        rendered: Option<(Object, f64)>,
        bound: BoundIds,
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
                bound,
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

    /// docs/spec/sync/peers.yaml, Overlaid
    fn room_landed_copy(
        &self,
        (table, id): (&str, &str),
        (layered, brought): (bool, bool),
        (projection, standing): (Option<&Projection>, Residue),
        document: Option<&(Object, f64)>,
    ) -> Result<(Landed, bool), StorageError> {
        if let Some(row) = Self::origin_landed(projection) {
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

    /// docs/spec/sync/peers.yaml, Switched
    pub(super) fn room_rowed(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        Ok(self.origin_standing(table, id)?.rowed.is_some())
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(super) fn room_shown_in(&self, tables: &[&str]) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            for table in tables {
                if keys.room_shown_in(&identity, table)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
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
    #[cfg(feature = "counters")]
    pub(super) fn room_links(
        &self,
        room: &str,
        table: &str,
        id: &str,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.room_links(&identity, room, (table, id)))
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
        // docs/spec/sync/peers.yaml, Overlaid
        if projection
            .as_ref()
            .is_none_or(|projection| projection.head.is_none())
            && self.remote_doc_read(table, id)?.is_none()
        {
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
        self.origin_projections(&rows, &mut |at, projection| {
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

/// docs/spec/sync/peers.yaml, Unseated
enum Queued {
    Patched(BTreeMap<String, Option<Value>>),
    Inserted(Object),
    Deleted,
}

impl Default for Queued {
    fn default() -> Self {
        Self::Patched(BTreeMap::new())
    }
}

impl Queued {
    fn then(&mut self, image: &Image, wrote: Wrote<'_>) {
        match wrote {
            Wrote::Deleted => *self = Self::Deleted,
            Wrote::Inserted => *self = Self::Inserted(image.plain()),
            Wrote::Patched { set, unset } => match self {
                Self::Patched(cells) => {
                    for (field, value) in set.iter() {
                        cells.insert(field.to_owned(), Some(value.clone()));
                    }
                    for field in unset {
                        cells.insert(field.clone(), None);
                    }
                }
                Self::Inserted(row) => {
                    for (field, value) in set.iter() {
                        row.insert(field, value.clone());
                    }
                    for field in unset {
                        row.remove(field);
                    }
                }
                Self::Deleted => {}
            },
        }
    }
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
                let shown = now.get(&def.field);
                // docs/spec/fields/sealed.yaml, Unindexed
                if !super::run::veiled(shown.or_else(|| fields.get(&def.field))) {
                    put(fields, &def.field, shown.cloned());
                }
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
fn rowed(projection: Option<&Projection>) -> bool {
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
