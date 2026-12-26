use std::sync::Arc;

use super::{OriginKind, RowHead, StorageError, Txn, origin_key};
use crate::keyspace::counts::Count;
use crate::keyspace::record::Record;
use crate::push::{Image, Insert, Push, Runtime, Unset};
use crate::types::{Origin, OriginRecord, Residue, Units};
use value::{Object, Value};

pub(super) struct Projection {
    pub(super) head: Option<RowHead>,
    pub(super) row: Option<Value>,
    pub(super) applied: Option<Value>,
    pub(super) standing: Residue,
    pub(super) units: Units,
}

impl Txn<'_> {
    pub(super) fn origin_write(
        &self,
        kind: OriginKind,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        self.origin_write_for_generation_identity(
            self.driver.generation(),
            &self.identity_key.read(),
            kind,
            record_key,
            payload,
        )
    }

    pub(super) fn origin_write_for_generation_identity(
        &self,
        generation: i64,
        identity_key: &str,
        kind: OriginKind,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        self.origin_put_for(generation, (identity_key, kind, record_key), &|value| {
            value.bytes(payload)
        })
    }

    pub(super) fn origin_put(
        &self,
        kind: OriginKind,
        record_key: &[u8],
        value: &dyn Fn(Record) -> Record,
    ) -> Result<(), StorageError> {
        self.origin_put_for(
            self.driver.generation(),
            (&self.identity_key.read(), kind, record_key),
            value,
        )
    }

    fn origin_put_for(
        &self,
        generation: i64,
        (identity, kind, record_key): (&str, OriginKind, &[u8]),
        value: &dyn Fn(Record) -> Record,
    ) -> Result<(), StorageError> {
        self.unkeep(record_key);
        self.driver.keys(&mut |keys| {
            keys.origin_put(generation, (identity, kind as i64, record_key), value)
        })
    }

    #[inline(never)]
    pub(super) fn origin_record_write(
        &self,
        generation: i64,
        record: &OriginRecord,
    ) -> Result<(), StorageError> {
        *self.store().kept.lock() = None;
        self.driver.keys(&mut |keys| {
            keys.origin_write(generation, record)?;
            Ok(())
        })
    }

    pub(super) fn kept_push(&self, mutation_id: &[u8]) -> Option<Arc<crate::types::QueuedPush>> {
        let kept = self.store().kept.lock();
        kept.as_ref()
            .filter(|kept| kept.push.mutation_id.as_bytes() == mutation_id)
            .map(Arc::clone)
    }

    fn unkeep(&self, record_key: &[u8]) {
        let mut kept = self.store().kept.lock();
        if kept
            .as_ref()
            .is_some_and(|kept| kept.push.mutation_id.as_bytes() == record_key)
        {
            *kept = None;
        }
    }

    pub(super) fn origin_delete(
        &self,
        kind: OriginKind,
        record_key: &[u8],
    ) -> Result<(), StorageError> {
        self.unkeep(record_key);
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.origin_delete(keys.generation, &identity, kind as i64, record_key)?;
            Ok(())
        })
    }

    pub(super) fn origin_delete_held(
        &self,
        kind: OriginKind,
        record_key: &[u8],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let key = keys.origin_key(keys.generation, &identity, kind as i64, record_key)?;
            keys.delete_held(key.into_bytes())
        })
    }

    pub(super) fn origin_record_put(
        &self,
        record_key: &[u8],
        origin: &Origin,
    ) -> Result<(), StorageError> {
        self.origin_put(origin.kind(), record_key, &|value| {
            value.nested(&|payload| origin.columns(payload))
        })
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn origin_remote_projection_write(
        &self,
        head: &RowHead,
        row: Option<&value::Shared>,
    ) -> Result<(), StorageError> {
        let (standing, units) = self.origin_room(&head.table, &head.local_document_id)?;
        let pending = self.row_has_pending_edit(&head.table, &head.local_document_id)?;
        if pending && row.is_none() {
            self.origin_removed_keep(&head.table, &head.local_document_id, true)?;
        }
        if pending || standing.stands() {
            let id = value::Value::String(head.server_document_id.clone()).encode();
            let row = row
                .map(|row| row.patched(&mut [("_id", Some(&id))]))
                .transpose()
                .map_err(|refusal| StorageError::undecoded("a pulled row", refusal.to_string()))?;
            self.origin_write(
                OriginKind::RemoteProjection,
                &origin_key(&[head.table.as_bytes(), head.local_document_id.as_bytes()]),
                &Origin::projection_payload_encoded(head, row.as_deref(), standing, &units),
            )
        } else {
            self.origin_base_forget(&head.table, &head.local_document_id)
        }
    }

    /// docs/spec/mutations/revisions.yaml, Archive;
    /// docs/spec/sync/pages.yaml, Dropped
    pub(super) fn origin_removed_keep(
        &self,
        table: &str,
        local_id: &str,
        deleted: bool,
    ) -> Result<(), StorageError> {
        let (kept, was) = match self.origin_removal(table, local_id)? {
            Some(Origin::Removed { landed, deleted }) => (landed, deleted),
            Some(Origin::Unmade) => return Ok(()),
            _ => (None, false),
        };
        let landed = self.origin_accepted_row(table, local_id)?.or(kept);
        self.origin_record_put(
            &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            &Origin::Removed {
                landed,
                deleted: was || deleted,
            },
        )
    }

    /// docs/spec/mutations/revisions.yaml, Archive
    pub(super) fn origin_removed(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<(Option<Value>, bool)>, StorageError> {
        match self.origin_removal(table, local_id)? {
            Some(Origin::Removed { landed, deleted }) => Ok(Some((landed, deleted))),
            _ => Ok(None),
        }
    }

    /// docs/spec/sync/peers.yaml, Unmade
    pub(super) fn origin_unmade(&self, table: &str, local_id: &str) -> Result<bool, StorageError> {
        let removal = self.origin_removal(table, local_id)?;
        Ok(matches!(removal, Some(Origin::Unmade)))
    }

    /// docs/spec/sync/peers.yaml, Unmade
    pub(super) fn origin_unmade_keep(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<(), StorageError> {
        if !self.row_has_pending_edit(table, local_id)? {
            return Ok(());
        }
        let key = origin_key(&[table.as_bytes(), local_id.as_bytes()]);
        self.origin_record_put(&key, &Origin::Unmade)
    }

    fn origin_removal(&self, table: &str, local_id: &str) -> Result<Option<Origin>, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::RemovedBase as i64,
                &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            )
        })?;
        drop(identity);
        record
            .map(|record| Origin::decode(record.kind, &record.payload))
            .transpose()
    }

    /// docs/spec/sync/pages.yaml, Dropped
    pub(super) fn origin_removed_release<'r>(
        &self,
        written: impl IntoIterator<Item = (&'r str, &'r str)>,
    ) -> Result<(), StorageError> {
        for (table, local_id) in written {
            if !self.row_has_pending_edit(table, local_id)? {
                self.origin_delete(OriginKind::RemovedBase, &self.row_key(table, local_id))?;
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Collected
    pub(super) fn origin_deleted(&self, table: &str, local_id: &str) -> Result<bool, StorageError> {
        Ok(self
            .origin_removed(table, local_id)?
            .is_some_and(|(_, deleted)| deleted))
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn origin_base_capture(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<(), StorageError> {
        if self.row_has_pending_edit(table, local_id)? {
            return Ok(());
        }
        let (standing, units) = if self.rooms_rowed()? {
            match self.origin_projection(table, local_id)? {
                Some(Projection { head: Some(_), .. }) => return Ok(()),
                Some(projection) => (projection.standing, projection.units),
                None => (Residue::default(), Units::new()),
            }
        } else {
            (Residue::default(), Units::new())
        };
        let Some(head) = self.remote_doc_read(table, local_id)? else {
            // docs/spec/mutations/revisions.yaml, Refused
            if table != crate::types::REVISIONS {
                return Ok(());
            }
            let Some(row) = self.doc_image(table, local_id)? else {
                return Ok(());
            };
            return self.origin_write(
                OriginKind::RemoteProjection,
                &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
                &Origin::projection_unheaded(Some(&row), standing, &units),
            );
        };
        if !(head.held || head.birth.holds()) {
            return Ok(());
        }
        self.origin_landed_keep(table, local_id, &head, (standing, &units))
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    pub(super) fn origin_device_take(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<Value>, StorageError> {
        let key = origin_key(&[table.as_bytes(), local_id.as_bytes()]);
        let Some(Projection {
            head: None,
            row: Some(row),
            standing,
            units,
            ..
        }) = self.origin_projection_at(&key)?
        else {
            return Ok(None);
        };
        if standing.stands() || !units.is_empty() {
            self.origin_write(
                OriginKind::RemoteProjection,
                &key,
                &Origin::projection_unheaded(None, standing, &units),
            )?;
        } else {
            self.origin_delete(OriginKind::RemoteProjection, &key)?;
        }
        Ok(Some(row))
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn origin_landed_keep(
        &self,
        table: &str,
        local_id: &str,
        head: &RowHead,
        (standing, units): (Residue, &Units),
    ) -> Result<(), StorageError> {
        let table_runtime = self.store().runtime(table)?;
        let row = self
            .documents(&table_runtime, |documents| documents.read(local_id))?
            .map(|doc| {
                table_runtime.layout.data.object(
                    &head.server_document_id,
                    doc.creation_time(),
                    doc.data(),
                    &[],
                )
            })
            .transpose()?;
        self.origin_write(
            OriginKind::RemoteProjection,
            &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            &Origin::projection_payload_encoded(
                head,
                row.as_ref().map(|(row, _)| row.as_slice()),
                standing,
                units,
            ),
        )
    }

    /// docs/spec/sync/pages.yaml, Dropped
    pub(super) fn origin_base_dropped(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<(), StorageError> {
        let Some(head) = self.remote_doc_read(table, local_id)? else {
            return Ok(());
        };
        let (standing, units) = match self.origin_projection(table, local_id)? {
            Some(projection) => (projection.standing, projection.units),
            None => (Residue::default(), Units::new()),
        };
        self.origin_write(
            OriginKind::RemoteProjection,
            &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            &Origin::projection_payload(&head, None, None, standing, &units),
        )
    }

    pub(super) fn origin_projection(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<Projection>, StorageError> {
        self.origin_projection_at(&origin_key(&[table.as_bytes(), local_id.as_bytes()]))
    }

    fn origin_projection_at(&self, key: &[u8]) -> Result<Option<Projection>, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::RemoteProjection as i64,
                key,
            )
        })?;
        drop(identity);
        record.map_or(Ok(None), |record| projected(&record))
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn origin_projections(
        &self,
        rows: &[(&str, &str)],
        visit: &mut dyn FnMut(usize, Projection) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let record_keys: Vec<Vec<u8>> = rows
            .iter()
            .map(|(table, id)| origin_key(&[table.as_bytes(), id.as_bytes()]))
            .collect();
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.origin_read_many(
                (
                    keys.generation,
                    &identity,
                    OriginKind::RemoteProjection as i64,
                ),
                &record_keys,
                &mut |at, record| match projected(&record)? {
                    Some(projection) => visit(at, projection),
                    None => Ok(()),
                },
            )
        })
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn origin_standing(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Residue, StorageError> {
        if !self.rooms_rowed()? {
            return Ok(Residue::default());
        }
        let identity = self.identity_key.read();
        let key = origin_key(&[table.as_bytes(), local_id.as_bytes()]);
        let standing = self
            .driver
            .keys(&mut |keys| keys.origin_standing(&identity, &key))?;
        Ok(standing.unwrap_or_default())
    }

    /// docs/spec/sync/peers.yaml, Switched, Landed
    pub(super) fn origin_room(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<(Residue, Units), StorageError> {
        if !self.rooms_rowed()? {
            return Ok((Residue::default(), Units::new()));
        }
        Ok(self
            .origin_projection(table, local_id)?
            .map_or_else(Default::default, |projection| {
                (projection.standing, projection.units)
            }))
    }

    /// docs/spec/sync/peers.yaml, Landed
    pub(super) fn origin_unit(
        &self,
        table: &str,
        row: &str,
        unit: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self.origin_projection(table, row)?.and_then(|projection| {
            projection
                .units
                .into_iter()
                .find(|(at, _)| at == unit)
                .map(|(_, entry)| entry)
        }))
    }

    /// docs/spec/sync/peers.yaml, Landed
    pub(super) fn origin_unit_write(
        &self,
        (table, row, unit): (&str, &str, &str),
        entry: Vec<u8>,
    ) -> Result<(), StorageError> {
        let projection = self.origin_projection(table, row)?;
        let mut units = projection
            .as_ref()
            .map_or_default(|projection| projection.units.clone());
        let unheld = units.is_empty();
        match units.binary_search_by(|(at, _)| at.as_str().cmp(unit)) {
            Ok(at) => {
                if let Some(held) = units.get_mut(at) {
                    held.1 = entry;
                }
            }
            Err(at) => units.insert(at, (unit.to_owned(), entry)),
        }
        self.origin_units_put((table, row), projection, &units, unheld)
    }

    /// docs/spec/sync/peers.yaml, Landed
    pub(super) fn origin_units_land(
        &self,
        landed: &crate::room::LandedUnits,
        ids: &super::remote::Ids,
    ) -> Result<(), StorageError> {
        for (table, row, landings) in landed {
            // docs/spec/storage/ids.md, First
            let row = ids
                .get(table, row)
                .and_then(super::remote::Resolved::local)
                .unwrap_or(row);
            let projection = self.origin_projection(table, row)?;
            let mut units = projection
                .as_ref()
                .map_or_default(|projection| projection.units.clone());
            let unheld = units.is_empty();
            let mut moved = false;
            for (unit, landing) in landings {
                match units.binary_search_by(|(at, _)| at.as_str().cmp(unit)) {
                    Ok(at) => {
                        if let Some(held) = units.get_mut(at)
                            && crate::room::UnitLanded::decode(&held.1)
                                .map_err(|refusal| StorageError::unread("a landed unit", &refusal))?
                                .ts
                                <= landing.ts
                        {
                            held.1 = landing.encode();
                            moved = true;
                        }
                    }
                    Err(at) => {
                        units.insert(at, (unit.clone(), landing.encode()));
                        moved = true;
                    }
                }
            }
            if moved {
                self.origin_units_put((table, row), projection, &units, unheld)?;
            }
        }
        Ok(())
    }

    fn origin_units_put(
        &self,
        (table, row): (&str, &str),
        projection: Option<Projection>,
        units: &Units,
        unheld: bool,
    ) -> Result<(), StorageError> {
        let key = origin_key(&[table.as_bytes(), row.as_bytes()]);
        let payload = match projection {
            Some(Projection {
                head: Some(head),
                row,
                applied,
                standing,
                ..
            }) => {
                Origin::projection_payload(&head, row.as_ref(), applied.as_ref(), standing, units)
            }
            Some(Projection { row, standing, .. }) => {
                Origin::projection_unheaded(row.as_ref(), standing, units)
            }
            None => Origin::projection_unheaded(None, Residue::default(), units),
        };
        self.origin_write(OriginKind::RemoteProjection, &key, &payload)?;
        if unheld {
            self.origin_rowed_add(1)?;
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Switched, Landed
    pub(in super::super) fn origin_units_drop(
        &self,
        table: &str,
        row: &str,
    ) -> Result<bool, StorageError> {
        if !self.rooms_rowed()? {
            return Ok(false);
        }
        let Some(projection) = self.origin_projection(table, row)? else {
            return Ok(false);
        };
        if projection.units.is_empty() {
            return Ok(false);
        }
        let key = origin_key(&[table.as_bytes(), row.as_bytes()]);
        let units = Units::new();
        match projection {
            Projection {
                head: Some(head),
                row,
                applied,
                standing,
                ..
            } => self.origin_write(
                OriginKind::RemoteProjection,
                &key,
                &Origin::projection_payload(
                    &head,
                    row.as_ref(),
                    applied.as_ref(),
                    standing,
                    &units,
                ),
            )?,
            Projection { row, standing, .. } if standing.stands() || row.is_some() => self
                .origin_write(
                    OriginKind::RemoteProjection,
                    &key,
                    &Origin::projection_unheaded(row.as_ref(), standing, &units),
                )?,
            Projection { .. } => self.origin_delete(OriginKind::RemoteProjection, &key)?,
        }
        self.origin_rowed_add(-1)?;
        Ok(true)
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn origin_standing_write(
        &self,
        (table, local_id): (&str, &str),
        projection: Option<&Projection>,
        standing: Residue,
    ) -> Result<(), StorageError> {
        let before = projection.map_or_else(Residue::default, |projection| projection.standing);
        if before == standing {
            return Ok(());
        }
        let key = origin_key(&[table.as_bytes(), local_id.as_bytes()]);
        match projection {
            Some(Projection {
                head: Some(head),
                row,
                applied,
                units,
                ..
            }) => self.origin_write(
                OriginKind::RemoteProjection,
                &key,
                &Origin::projection_payload(head, row.as_ref(), applied.as_ref(), standing, units),
            )?,
            Some(Projection { row, units, .. })
                if standing.stands() || !units.is_empty() || row.is_some() =>
            {
                self.origin_write(
                    OriginKind::RemoteProjection,
                    &key,
                    &Origin::projection_unheaded(row.as_ref(), standing, units),
                )?;
            }
            None if standing.stands() => self.origin_write(
                OriginKind::RemoteProjection,
                &key,
                &Origin::projection_unheaded(None, standing, &Units::new()),
            )?,
            Some(_) => self.origin_delete(OriginKind::RemoteProjection, &key)?,
            None => {}
        }
        self.origin_standing_count(before, standing)
    }

    pub(super) fn origin_standing_count(
        &self,
        before: Residue,
        after: Residue,
    ) -> Result<(), StorageError> {
        let delta = match (before.stands(), after.stands()) {
            (false, true) => 1,
            (true, false) => -1,
            _ => return Ok(()),
        };
        self.origin_rowed_add(delta)
    }

    /// docs/spec/sync/peers.yaml, Walked, Landed
    fn origin_rowed_add(&self, delta: i64) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.count_add(&identity, Count::Stood, delta))?;
        drop(identity);
        self.store().rowed.write((delta > 0).then_some(true));
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Overlaid; docs/spec/sync/pages.yaml, Applied
    pub(super) fn origin_landed(projection: Option<&Projection>) -> Option<Value> {
        let Some(Projection {
            head: Some(_),
            row,
            applied,
            ..
        }) = projection
        else {
            return None;
        };
        Some(
            applied
                .clone()
                .or_else(|| row.clone())
                .unwrap_or(Value::Null),
        )
    }

    /// docs/spec/sync/peers.yaml, Effects
    pub(super) fn origin_base_inserted(
        &self,
        table: &str,
        local_id: &str,
        image: &[u8],
        created: (f64, bool),
    ) -> Result<Option<Value>, StorageError> {
        match Value::decode(image) {
            Ok(Value::Object(set)) => {
                self.origin_base_advance(table, local_id, (&set, &[]), created)
            }
            Ok(_) => Err(StorageError::corrupt(
                "a push's image",
                "an inserted row is no object".to_owned(),
            )),
            Err(refusal) => Err(StorageError::corrupt("a push's image", refusal.to_string())),
        }
    }

    /// docs/spec/sync/pages.yaml, Rejected, Applied; docs/spec/sync/peers.yaml, Effects
    pub(super) fn origin_base_advance(
        &self,
        table: &str,
        local_id: &str,
        (set, unset): (&Object, &[String]),
        (creation_time, inserts): (f64, bool),
    ) -> Result<Option<Value>, StorageError> {
        let key = origin_key(&[table.as_bytes(), local_id.as_bytes()]);
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::RemoteProjection as i64,
                &key,
            )
        })?;
        drop(identity);
        let Some(record) = record else {
            return Ok(None);
        };
        let Origin::RemoteProjection {
            head: Some(head),
            row,
            applied,
            standing,
            units,
        } = Origin::decode(record.kind, &record.payload)?
        else {
            return Ok(None);
        };
        let runtime = self.store().runtime(table)?;
        // docs/spec/fields/sealed.yaml, Unindexed
        let plain = |field: &str, value: Option<&Value>| {
            field != "_id"
                && field != "_creationTime"
                && (super::run::veiled(value)
                    || !runtime
                        .def
                        .merge_fields
                        .iter()
                        .any(|def| def.field == field))
        };
        let mut accepted = match applied.or_else(|| row.clone()) {
            Some(Value::Object(kept)) => kept,
            _ if inserts => Object::new(),
            // docs/spec/sync/pages.yaml, Dropped
            _ => return Ok(None),
        };
        for field in unset {
            if plain(field, accepted.get(field)) {
                accepted.remove(field);
            }
        }
        for (field, value) in set
            .iter()
            .filter(|(field, value)| plain(field, Some(value)))
        {
            accepted.insert(field, value.clone());
        }
        if !accepted.contains_key("_id") {
            accepted.insert("_id", Value::String(head.server_document_id.clone()));
        }
        if !accepted.contains_key("_creationTime") {
            accepted.insert("_creationTime", Value::Float64(creation_time));
        }
        let mut accepted = Value::Object(accepted);
        self.origin_write(
            OriginKind::RemoteProjection,
            &key,
            &Origin::projection_payload(&head, row.as_ref(), Some(&accepted), standing, &units),
        )?;
        if let Value::Object(accepted) = &mut accepted {
            accepted.insert("_id", Value::String(local_id.to_owned()));
        }
        Ok(Some(accepted))
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn origin_base_forget(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<(), StorageError> {
        let key = self.row_key(table, local_id);
        let Some(projection) = self.origin_projection_at(&key)? else {
            return Ok(());
        };
        match projection {
            Projection {
                head: Some(_),
                standing,
                units,
                ..
            } if standing.stands() || !units.is_empty() => self.origin_write(
                OriginKind::RemoteProjection,
                &key,
                &Origin::projection_unheaded(None, standing, &units),
            ),
            Projection { head: None, .. } => Ok(()),
            Projection { .. } => self.origin_delete(OriginKind::RemoteProjection, &key),
        }
    }

    fn documents_accepted_row(&self, head: &RowHead) -> Result<Option<value::Value>, StorageError> {
        let table = self.store().runtime(&head.table)?;
        let Some(doc) =
            self.documents(&table, |documents| documents.read(&head.local_document_id))?
        else {
            return Ok(None);
        };
        let mut fields = table.layout.data.decode(doc.data())?;
        fields.insert(
            "_id".to_owned(),
            value::Value::String(head.server_document_id.clone()),
        );
        fields.insert(
            "_creationTime".to_owned(),
            value::Value::Float64(doc.creation_time()),
        );
        Ok(Some(value::Value::Object(fields)))
    }

    /// docs/spec/storage/ids.md, Queued
    pub(super) fn origin_accepted_row(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        Ok(self
            .origin_kept_base(table, local_id, true)?
            .map(|(row, _)| row))
    }

    /// docs/spec/sync/pages.yaml, Applied
    pub(super) fn origin_answered_row(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<(value::Value, bool)>, StorageError> {
        self.origin_kept_base(table, local_id, false)
    }

    pub(super) fn origin_kept_base(
        &self,
        table: &str,
        local_id: &str,
        applied: bool,
    ) -> Result<Option<(value::Value, bool)>, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::RemoteProjection as i64,
                &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            )
        })?;
        drop(identity);
        if let Some(Origin::RemoteProjection {
            head: Some(head),
            row,
            applied: written,
            ..
        }) = record
            .map(|record| Origin::decode(record.kind, &record.payload))
            .transpose()?
        {
            let Some(row) = (if applied { written.or(row) } else { row }) else {
                return Ok(None);
            };
            return Ok(Some((row, head.held)));
        }
        match self.remote_doc_read(table, local_id)? {
            Some(head) => Ok(self
                .documents_accepted_row(&head)?
                .map(|row| (row, head.held))),
            None => Ok(None),
        }
    }

    /// docs/spec/storage/outbox.md, Base
    pub(super) fn queued_hold(&self, push: &mut Push) -> Result<Vec<(usize, Value)>, StorageError> {
        let generation = self.driver.generation();
        let identity = self.identity_key.read();
        let runtime = std::mem::replace(
            &mut push.runtime,
            Runtime {
                schema_hash: String::new(),
                module_graph_hash: String::new(),
                contract_id: String::new(),
            },
        );
        let held = self.driver.keys(&mut |keys| {
            keys.origin_held(
                generation,
                (&identity, OriginKind::QueuedRuntimes as i64, &[]),
                &mut |payload| runtime_at(payload, &runtime),
            )
        })?;
        let at = if let Some(at) = held.flatten() {
            at
        } else {
            let mut runtimes = self.queued_runtimes(generation, &identity)?;
            let at = runtimes.len();
            runtimes.push(runtime);
            self.origin_record_put(&[], &Origin::QueuedRuntimes(runtimes))?;
            at
        };
        push.runtime_at = u32::try_from(at).map_err(|_| unheld())?;
        let mut unset = Vec::new();
        let mut held = Vec::new();
        let mut scratch = Vec::new();
        for (at, key, value) in unminted(&mut push.after_images, &push.inserts) {
            let mut whole = Some(std::mem::replace(value, Value::Object(Object::new())));
            let mut compared = None;
            self.driver.keys(&mut |keys| {
                keys.origin_payload(
                    &identity,
                    OriginKind::QueuedBase as i64,
                    &key,
                    &mut |base| {
                        compared = Some(changed(base, whole.take(), &mut scratch)?);
                        Ok(())
                    },
                )
            })?;
            match (compared, whole) {
                (None, Some(whole @ Value::Object(_))) => {
                    let base = Origin::QueuedBase(whole);
                    self.origin_record_put(&key, &base)?;
                    if let Origin::QueuedBase(whole) = base {
                        held.push((at, whole));
                    }
                }
                (Some((changed, absent)), None) => {
                    *value = Value::Object(changed);
                    if !absent.is_empty() {
                        unset.push(Unset {
                            image: u32::try_from(at).map_err(|_| unheld())?,
                            fields: absent,
                        });
                    }
                }
                _ => return Err(unheld()),
            }
        }
        push.unset = unset;
        Ok(held)
    }

    pub(super) fn queued_drain(&self) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            if keys.remote_pending(&identity)? == 0 {
                let generation = keys.generation;
                keys.origin_clear(generation, &identity, OriginKind::QueuedBase as i64)?;
                keys.origin_clear(generation, &identity, OriginKind::RemovedBase as i64)?;
                keys.origin_delete(
                    generation,
                    &identity,
                    OriginKind::QueuedRuntimes as i64,
                    &[],
                )?;
            }
            Ok(())
        })
    }

    pub(super) fn queued_read(
        &self,
        generation: i64,
        identity: &str,
        push: &mut Push,
    ) -> Result<(), StorageError> {
        self.queued_named(generation, identity, push)?;
        self.queued_whole(generation, identity, push)
    }

    pub(super) fn queued_whole(
        &self,
        generation: i64,
        identity: &str,
        push: &mut Push,
    ) -> Result<(), StorageError> {
        let mut unset = std::mem::take(&mut push.unset).into_iter().peekable();
        for (at, key, value) in unminted(&mut push.after_images, &push.inserts) {
            #[cfg(feature = "counters")]
            crate::Walked::named();
            let record = self.driver.keys(&mut |keys| {
                keys.origin_read(generation, identity, OriginKind::QueuedBase as i64, &key)
            })?;
            let Some(Origin::QueuedBase(Value::Object(mut whole))) = record
                .map(|record| Origin::decode(record.kind, &record.payload))
                .transpose()?
            else {
                return Err(unheld());
            };
            if let Some(absent) = unset.next_if(|unset| usize::try_from(unset.image) == Ok(at)) {
                for field in &absent.fields {
                    whole.remove(field);
                }
            }
            let Value::Object(changed) = std::mem::replace(value, Value::Null) else {
                return Err(unheld());
            };
            for (field, changed) in changed {
                whole.insert(field, changed);
            }
            *value = Value::Object(whole);
        }
        Ok(())
    }

    fn queued_named(
        &self,
        generation: i64,
        identity: &str,
        push: &mut Push,
    ) -> Result<(), StorageError> {
        push.runtime = usize::try_from(push.runtime_at)
            .ok()
            .and_then(|at| {
                self.queued_runtimes(generation, identity)
                    .map(|mut runtimes| (at < runtimes.len()).then(|| runtimes.swap_remove(at)))
                    .transpose()
            })
            .transpose()?
            .ok_or_else(unheld)?;
        Ok(())
    }

    fn queued_runtimes(
        &self,
        generation: i64,
        identity: &str,
    ) -> Result<Vec<Runtime>, StorageError> {
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(generation, identity, OriginKind::QueuedRuntimes as i64, &[])
        })?;
        match record
            .map(|record| Origin::decode(record.kind, &record.payload))
            .transpose()?
        {
            None => Ok(Vec::new()),
            Some(Origin::QueuedRuntimes(runtimes)) => Ok(runtimes),
            Some(_) => Err(unheld()),
        }
    }
}

fn runtime_at(payload: &[u8], runtime: &Runtime) -> Result<Option<usize>, StorageError> {
    let mut values = crate::keyspace::record::Values::new(payload);
    for at in 0..values.count()? {
        let held = (values.text_ref()?, values.text_ref()?, values.text_ref()?);
        if held
            == (
                runtime.schema_hash.as_str(),
                runtime.module_graph_hash.as_str(),
                runtime.contract_id.as_str(),
            )
        {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

fn changed(
    payload: &[u8],
    whole: Option<Value>,
    scratch: &mut Vec<u8>,
) -> Result<(Object, Vec<String>), StorageError> {
    let (Some(Value::Object(whole)), Ok(base)) = (whole, value::Entries::new(payload)) else {
        return Err(unheld());
    };
    let absent = base
        .clone()
        .filter(|(field, _)| !whole.contains_key(field))
        .map(|(field, _)| field.to_owned())
        .collect();
    let mut base = base.peekable();
    let mut changed = Object::new();
    for (field, value) in whole {
        while base.next_if(|(held, _)| *held < &*field).is_some() {}
        let same = base
            .next_if(|(held, _)| *held == &*field)
            .is_some_and(|(_, held)| encodes(&value, held, scratch));
        if !same {
            changed.insert(field, value);
        }
    }
    Ok((changed, absent))
}

fn encodes(value: &Value, bytes: &[u8], scratch: &mut Vec<u8>) -> bool {
    let mut measured = value::Writer::measure();
    value.write(&mut measured);
    if measured.size() != bytes.len() {
        return false;
    }
    scratch.clear();
    scratch.resize(bytes.len(), 0);
    let mut out = value::Writer::filling(scratch);
    value.write(&mut out);
    out.filled().is_ok_and(|size| size == bytes.len()) && scratch.as_slice() == bytes
}

/// docs/spec/mutations/revisions.yaml, Refused
#[cfg(feature = "counters")]
pub(crate) fn captured(txn: &Txn<'_>) -> Result<usize, StorageError> {
    let identity = txn.identity_key.read();
    let records = txn.driver.keys(&mut |keys| {
        keys.origin_page(
            keys.generation,
            (&identity, OriginKind::RemoteProjection as i64, &[]),
            usize::MAX,
            usize::MAX,
        )
    })?;
    let revisions = origin_key(&[crate::types::REVISIONS.as_bytes()]);
    let mut captured = 0;
    for record in records.iter().filter(|record| {
        record.identity_key == *identity
            && record.kind == OriginKind::RemoteProjection as i64
            && !record.record_key.starts_with(&revisions)
    }) {
        captured += usize::from(
            projected(record)?
                .is_some_and(|projection| projection.head.is_none() && projection.row.is_some()),
        );
    }
    Ok(captured)
}

fn projected(record: &OriginRecord) -> Result<Option<Projection>, StorageError> {
    let Origin::RemoteProjection {
        head,
        row,
        applied,
        standing,
        units,
    } = Origin::decode(record.kind, &record.payload)?
    else {
        return Ok(None);
    };
    Ok(Some(Projection {
        head,
        row,
        applied,
        standing,
        units,
    }))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld() -> StorageError {
    StorageError::corrupt(
        "a queued push",
        "names a runtime past what the queue can hold".to_owned(),
    )
}

fn unminted<'a>(
    images: &'a mut [Image],
    inserts: &'a [Insert],
) -> impl Iterator<Item = (usize, Vec<u8>, &'a mut Value)> {
    let minted = Insert::minted(inserts);
    images
        .iter_mut()
        .enumerate()
        .filter_map(move |(at, image)| match image {
            Image::Value {
                table,
                row_id,
                value,
                ..
            } if !minted.contains(&(table.as_str(), row_id.as_str())) => Some((
                at,
                origin_key(&[table.as_bytes(), row_id.as_bytes()]),
                value,
            )),
            _ => None,
        })
}
