use super::{FxHashSet, ORIGIN_FLAGS_NONE, OriginKind, RowHead, StorageError, Txn, origin_key};
use crate::keyspace::counts::Count;
use crate::keyspace::record::Record;
use crate::push::{Image, Push, Runtime, Unset};
use crate::types::{Origin, OriginRecord, Residue, Units};
use value::{Object, Value};

/// A row's projection record: its head and landed copy where it keeps one, and what a room's
/// render left on it.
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
            value.int(ORIGIN_FLAGS_NONE).bytes(payload)
        })
    }

    /// Writes the record of `kind` and `record_key` whose stored bytes `value` writes: its flags,
    /// then its payload as one bytes column, as a queued push's are written once.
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
        self.driver.keys(&mut |keys| {
            keys.origin_write(generation, record)?;
            Ok(())
        })
    }

    pub(super) fn origin_delete(
        &self,
        kind: OriginKind,
        record_key: &[u8],
    ) -> Result<(), StorageError> {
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
            keys.origin_delete_held(keys.generation, &identity, kind as i64, record_key)
        })
    }

    pub(super) fn origin_record_put(
        &self,
        record_key: &[u8],
        origin: &Origin,
    ) -> Result<(), StorageError> {
        self.origin_put(origin.kind(), record_key, &|value| {
            value
                .int(ORIGIN_FLAGS_NONE)
                .nested(&|payload| origin.columns(payload))
        })
    }

    /// Keeps the row the deployment accepted for `head`'s row while a pending local write or a
    /// room's render stands on the row (docs/spec/sync/peers.yaml, Released: the landed copy);
    /// once neither does, the documents hold that row and the record goes.
    pub(super) fn origin_remote_projection_write(
        &self,
        head: &RowHead,
        row: Option<&value::Shared>,
    ) -> Result<(), StorageError> {
        let (standing, units) = self.origin_room(&head.table, &head.local_document_id)?;
        if self.row_has_pending_edit(&head.table, &head.local_document_id)? || standing.stands() {
            let id = value::Value::String(head.server_document_id.clone()).encode();
            let row = row
                .map(|row| row.patched(&mut [("_id", Some(&id))]))
                .transpose()
                .map_err(crate::data::refused)?;
            self.origin_write(
                OriginKind::RemoteProjection,
                &origin_key(&[head.table.as_bytes(), head.local_document_id.as_bytes()]),
                &Origin::projection_payload_encoded(head, row.as_deref(), standing, &units),
            )
        } else {
            self.origin_base_forget(&head.table, &head.local_document_id)
        }
    }

    /// Before a local write first stands on synced row `local_id` of `table`, keeps the row the
    /// documents hold, the one the deployment last accepted, unless its head is unheld or the row
    /// already keeps its landed copy, which a room's render holds once it stands on the row: the
    /// document then shows that render, never the deployment's copy
    /// (docs/spec/sync/peers.yaml, Released).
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
        let Some(head) = self
            .remote_doc_read(table, local_id)?
            .filter(|head| head.held)
        else {
            return Ok(());
        };
        self.origin_landed_keep(table, local_id, &head, (standing, &units))
    }

    /// docs/spec/sync/peers.yaml, Released: keeps the row the documents hold for `head`'s row as
    /// its landed copy, beside what a render left on it (`standing`); the caller knows they hold
    /// the deployment's copy.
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

    /// `table`'s row `local_id`'s projection record, decoded; none where it keeps none.
    pub(super) fn origin_projection(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<Projection>, StorageError> {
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
        let Some(record) = record else {
            return Ok(None);
        };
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

    /// docs/spec/sync/peers.yaml, Released: what a room's render left on `table`'s row
    /// `local_id`, read only where a render stands on some row of the partition.
    pub(super) fn origin_standing(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Residue, StorageError> {
        Ok(self.origin_room(table, local_id)?.0)
    }

    /// docs/spec/sync/peers.yaml, Released, Ranked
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

    /// docs/spec/sync/peers.yaml, Ranked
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

    /// docs/spec/sync/peers.yaml, Ranked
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

    /// docs/spec/sync/peers.yaml, Ranked: the page commit lands each unit of `landed` on its
    /// row's projection, unless the store keeps that unit read later.
    pub(in super::super) fn origin_units_land(
        &self,
        landed: &crate::room::LandedUnits,
    ) -> Result<(), StorageError> {
        for (table, row, landings) in landed {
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
                                .ok()
                                .is_none_or(|kept| kept.ts <= landing.ts)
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
            Some(Projection { standing, .. }) => Origin::projection_unheaded(standing, units),
            None => Origin::projection_unheaded(Residue::default(), units),
        };
        self.origin_write(OriginKind::RemoteProjection, &key, &payload)?;
        if unheld {
            self.origin_rowed_add(1)?;
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released, Ranked
    pub(in super::super) fn origin_units_drop(
        &self,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        if !self.rooms_rowed()? {
            return Ok(());
        }
        let Some(projection) = self.origin_projection(table, row)? else {
            return Ok(());
        };
        if projection.units.is_empty() {
            return Ok(());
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
            Projection { standing, .. } if standing.stands() => self.origin_write(
                OriginKind::RemoteProjection,
                &key,
                &Origin::projection_unheaded(standing, &units),
            )?,
            Projection { .. } => self.origin_delete(OriginKind::RemoteProjection, &key)?,
        }
        self.origin_rowed_add(-1)
    }

    /// docs/spec/sync/peers.yaml, Released: `table`'s row `local_id` holds what a render left as
    /// `standing` where `projection` held `before`, its landed copy kept as `projection` keeps it;
    /// a row that keeps neither keeps no record. The partition's count of rows a render stands on
    /// moves with it.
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
            Some(Projection { units, .. }) if standing.stands() || !units.is_empty() => self
                .origin_write(
                    OriginKind::RemoteProjection,
                    &key,
                    &Origin::projection_unheaded(standing, units),
                )?,
            None if standing.stands() => self.origin_write(
                OriginKind::RemoteProjection,
                &key,
                &Origin::projection_unheaded(standing, &Units::new()),
            )?,
            Some(_) => self.origin_delete(OriginKind::RemoteProjection, &key)?,
            None => {}
        }
        self.origin_standing_count(before, standing)
    }

    /// The partition's count of rows a render stands on, moved as one row's `before` became
    /// `after`.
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

    /// docs/spec/sync/peers.yaml, Released, Ranked
    fn origin_rowed_add(&self, delta: i64) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.count_add(&identity, Count::Stood, delta))?;
        drop(identity);
        self.store().rowed.write((delta > 0).then_some(true));
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released: the landed copy `table`'s row `local_id` keeps in its
    /// record, the deployment's last answer advanced by the applied records it did not carry
    /// (docs/spec/sync/pages.yaml, Applied); none where the row keeps no landed copy, `Null`
    /// where the deployment holds no row.
    pub(super) fn origin_landed(
        &self,
        projection: Option<&Projection>,
    ) -> Result<Option<Value>, StorageError> {
        let Some(Projection {
            head: Some(_),
            row,
            applied,
            ..
        }) = projection
        else {
            return Ok(None);
        };
        let Some(mut row) = applied.clone().or_else(|| row.clone()) else {
            return Ok(Some(Value::Null));
        };
        self.refs_named(&mut row)?;
        Ok(Some(row))
    }

    /// docs/spec/sync/pages.yaml, Rejected, Applied
    ///
    /// `(set, unset)`, what an applied record whose answer did not carry `table`'s row `local_id`
    /// wrote of it, advances the plain fields of its kept accepted row by those writes alone: the
    /// fields it set take their values, those it unset leave, and every other field, its `_id`,
    /// its `_creationTime` and its collaborative fields stay as kept, so a value another writer's
    /// write rendered into the row never becomes the deployment's. A record committed while no
    /// room's render stood on a row of the partition keeps no write set (`unset` none): `set` is
    /// then its after-image, whose plain fields replace the kept row's, the same row where no
    /// render stood on it (docs/spec/sync/peers.yaml, Effects). The row as the deployment last answered it stays
    /// beside it for the write's release. A row with no kept accepted row reads its documents,
    /// which hold the write already.
    pub(super) fn origin_base_advance(
        &self,
        table: &str,
        local_id: &str,
        (set, unset): (&Object, Option<&[String]>),
        creation_time: f64,
    ) -> Result<(), StorageError> {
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
            return Ok(());
        };
        let Origin::RemoteProjection {
            head: Some(head),
            row,
            applied,
            standing,
            units,
        } = Origin::decode(record.kind, &record.payload)?
        else {
            return Ok(());
        };
        let runtime = self.store().runtime(table)?;
        let plain = |field: &str| {
            field != "_id"
                && field != "_creationTime"
                && !runtime
                    .def
                    .merge_fields
                    .iter()
                    .any(|def| def.field == field)
        };
        let mut accepted = match applied.or_else(|| row.clone()) {
            Some(Value::Object(kept)) => kept,
            _ => Object::new(),
        };
        match unset {
            Some(unset) => {
                for field in unset.iter().filter(|field| plain(field)) {
                    accepted.remove(field);
                }
            }
            None => {
                accepted = accepted
                    .into_iter()
                    .filter(|(field, _)| !plain(field))
                    .collect();
            }
        }
        for (field, value) in set.iter().filter(|(field, _)| plain(field)) {
            accepted.insert(field, value.clone());
        }
        if !accepted.contains_key("_id") {
            accepted.insert("_id", Value::String(head.server_document_id.clone()));
        }
        if !accepted.contains_key("_creationTime") {
            accepted.insert("_creationTime", Value::Float64(creation_time));
        }
        self.origin_write(
            OriginKind::RemoteProjection,
            &key,
            &Origin::projection_payload(
                &head,
                row.as_ref(),
                Some(&Value::Object(accepted)),
                standing,
                &units,
            ),
        )
    }

    /// Forgets the accepted row of `table`'s row `local_id` once no pending write stands on it;
    /// what a room's render left on the row stays (docs/spec/sync/peers.yaml, Released).
    pub(super) fn origin_base_forget(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<(), StorageError> {
        let key = origin_key(&[table.as_bytes(), local_id.as_bytes()]);
        let Some(projection) = self.origin_projection(table, local_id)? else {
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
                &Origin::projection_unheaded(standing, &units),
            ),
            Projection { head: None, .. } => Ok(()),
            Projection { .. } => self.origin_delete(OriginKind::RemoteProjection, &key),
        }
    }

    /// The row the documents hold for a synced row no pending write stands on, as the deployment
    /// delivered it: its plain fields, its creation time and the deployment's id.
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

    /// The row the server last accepted for `table`'s row `local_id`: the one its origin record
    /// keeps while a pending write stands on the row, the row an applied record wrote that its
    /// answer did not carry over the one last answered, read through the lineage of the ids it
    /// names (docs/spec/storage/ids.md, Queued), else the one the documents hold.
    pub(super) fn origin_accepted_row(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        self.origin_kept_row(table, local_id, true)
    }

    /// docs/spec/sync/pages.yaml, Applied
    ///
    /// The row a released write takes: [`Self::origin_accepted_row`] as a page or settlement last
    /// answered it, never the plain fields an applied record wrote that its answer did not carry,
    /// since every held page has answered at or after that record's commit, each the row as the
    /// deployment holds it then.
    pub(super) fn origin_answered_row(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        self.origin_kept_row(table, local_id, false)
    }

    fn origin_kept_row(
        &self,
        table: &str,
        local_id: &str,
        applied: bool,
    ) -> Result<Option<value::Value>, StorageError> {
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
            head: Some(_),
            row,
            applied: written,
            ..
        }) = record
            .map(|record| Origin::decode(record.kind, &record.payload))
            .transpose()?
        {
            let Some(mut row) = (if applied { written.or(row) } else { row }) else {
                return Ok(None);
            };
            self.refs_named(&mut row)?;
            return Ok(Some(row));
        }
        match self.remote_doc_read(table, local_id)? {
            Some(head) => self.documents_accepted_row(&head),
            None => Ok(None),
        }
    }

    /// Holds `push` as the store keeps it: its runtime once among the partition's queued runtimes,
    /// and each image of a row it does not insert as what its write changed against the row's
    /// queued base, the row's image in the first push the queue held for it since the queue was
    /// last empty, which a row the queue holds no base for takes from this one. An image of a row
    /// the push inserts stays whole and leaves no base, since no earlier push names the row. The
    /// runtimes and bases stay until the queue empties ([`Self::queued_drain`]). Answers each base
    /// it kept, by its image's place, for the outbox to lay (docs/spec/storage/outbox.md, Base).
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
            keys.origin_decoded(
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
        let minted: FxHashSet<(&str, &str)> = push
            .inserts
            .iter()
            .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
            .collect();
        let mut unset = Vec::new();
        let mut held = Vec::new();
        let mut scratch = Vec::new();
        for (at, image) in push.after_images.iter_mut().enumerate() {
            let Image::Value {
                table,
                row_id,
                value,
                ..
            } = image
            else {
                continue;
            };
            if minted.contains(&(table.as_str(), row_id.as_str())) {
                continue;
            }
            let key = origin_key(&[table.as_bytes(), row_id.as_bytes()]);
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

    /// The queue of the active partition is empty: its runtimes and its rows' bases go with it.
    pub(super) fn queued_drain(&self) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            if keys.remote_pending(&identity)? == 0 {
                let generation = keys.generation;
                keys.origin_clear(generation, &identity, OriginKind::QueuedBase as i64)?;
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

    /// Rebuilds `push`, as `identity`'s partition of `generation` holds it, whole: its runtime's
    /// strings, its logical fingerprint, and each image of a row it does not insert its row's
    /// queued base with what its write changed, each id it names of a row or file settled since by
    /// its hosted id. Its mutation id is the one its decode named.
    pub(super) fn queued_read(
        &self,
        generation: i64,
        identity: &str,
        push: &mut Push,
    ) -> Result<(), StorageError> {
        self.queued_named(generation, identity, push)?;
        self.push_held_named(generation, identity, push)?;
        self.queued_whole(generation, identity, push)
    }

    /// Rebuilds each image of `push`, as `identity`'s partition of `generation` holds it, of a row
    /// it does not insert whole, its row's queued base with what its write changed, and each id it
    /// names of a row or file settled since by its hosted id. Its runtime and fingerprint stay
    /// unnamed: a settlement reads neither.
    pub(super) fn queued_whole(
        &self,
        generation: i64,
        identity: &str,
        push: &mut Push,
    ) -> Result<(), StorageError> {
        let minted: FxHashSet<(&str, &str)> = push
            .inserts
            .iter()
            .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
            .collect();
        let mut unset = std::mem::take(&mut push.unset).into_iter().peekable();
        for (at, image) in push.after_images.iter_mut().enumerate() {
            let Image::Value {
                table,
                row_id,
                value,
                ..
            } = image
            else {
                continue;
            };
            if minted.contains(&(table.as_str(), row_id.as_str())) {
                continue;
            }
            let key = origin_key(&[table.as_bytes(), row_id.as_bytes()]);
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
        self.push_named(generation, identity, push)
    }

    /// Names `push`, as `identity`'s partition of `generation` holds it, as it went: its
    /// runtime's strings and its logical fingerprint. Its images stay what each write changed
    /// against its row's queued base.
    pub(super) fn queued_named(
        &self,
        generation: i64,
        identity: &str,
        push: &mut Push,
    ) -> Result<(), StorageError> {
        let at = push.runtime_at;
        push.runtime = usize::try_from(at)
            .ok()
            .and_then(|at| {
                self.queued_runtimes(generation, identity)
                    .map(|mut runtimes| (at < runtimes.len()).then(|| runtimes.swap_remove(at)))
                    .transpose()
            })
            .transpose()?
            .ok_or_else(unheld)?;
        let images = std::mem::take(&mut push.after_images);
        let unset = std::mem::take(&mut push.unset);
        // The fingerprint costs the request, not the rows it wrote nor where the store holds its
        // runtime, so neither the images nor `runtime_at` reach the hash.
        push.runtime_at = 0;
        push.logical_fingerprint.clear();
        let mut hasher = value::Hasher::new(value::Domain::FINGERPRINT);
        hasher.written(&mut |out| push.encode(out));
        push.logical_fingerprint = value::Hex::encode(&hasher.finish());
        push.runtime_at = at;
        push.after_images = images;
        push.unset = unset;
        Ok(())
    }

    /// `identity`'s queued runtimes in `generation`.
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

/// The place `runtime` holds among the queue's runtimes `payload` encodes, read in place.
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

/// What `whole` holds that differs from the queued base `payload` encodes, and the fields the
/// base holds that `whole` lacks: both objects, their fields in name order, so one pass compares
/// them, each of `whole`'s values encoded into `scratch` to meet the base's bytes where it lies.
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

/// Whether `value`'s canonical encoding is `bytes`.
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

#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld() -> StorageError {
    StorageError::IncompatibleStore("a queued push names what the queue does not hold".to_owned())
}
