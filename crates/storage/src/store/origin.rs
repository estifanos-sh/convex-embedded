use super::{OriginKind, StorageError, Txn, origin_key};
use crate::keyspace::counts::Count;
use crate::keyspace::names::Kind;
use crate::keyspace::record::Record;
use crate::keyspace::writes::QueuedBases;
use crate::push::{Image, Insert, Push, Runtime};
use crate::types::{Origin, OriginRecord, Residue, Units};
use value::Value;

pub(super) struct RoomRow {
    pub(super) standing: Residue,
    pub(super) units: Units,
}

impl Txn<'_> {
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

    pub(super) fn origin_record_put(
        &self,
        record_key: &[u8],
        origin: &Origin,
    ) -> Result<(), StorageError> {
        self.origin_put(origin.kind(), record_key, &|value| {
            value.nested(&|payload| origin.columns(payload))
        })
    }

    pub(super) fn origin_row(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<RoomRow>, StorageError> {
        self.origin_row_at(&origin_key(&[table.as_bytes(), local_id.as_bytes()]))
    }

    fn origin_row_at(&self, key: &[u8]) -> Result<Option<RoomRow>, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(keys.generation, &identity, OriginKind::RoomRow as i64, key)
        })?;
        drop(identity);
        record.map_or(Ok(None), |record| projected(&record))
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn origin_rows(
        &self,
        rows: &[(&str, &str)],
        visit: &mut dyn FnMut(usize, RoomRow) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let record_keys: Vec<Vec<u8>> = rows
            .iter()
            .map(|(table, id)| origin_key(&[table.as_bytes(), id.as_bytes()]))
            .collect();
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.origin_read_many(
                (keys.generation, &identity, OriginKind::RoomRow as i64),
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
            .origin_row(table, local_id)?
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
        Ok(self.origin_row(table, row)?.and_then(|projection| {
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
        let projection = self.origin_row(table, row)?;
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
            let projection = self.origin_row(table, row)?;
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
        held: Option<RoomRow>,
        units: &Units,
        unheld: bool,
    ) -> Result<(), StorageError> {
        let standing = held.map_or_else(Residue::default, |held| held.standing);
        self.origin_record_put(
            &origin_key(&[table.as_bytes(), row.as_bytes()]),
            &Origin::RoomRow {
                standing,
                units: units.clone(),
            },
        )?;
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
        let Some(projection) = self.origin_row(table, row)? else {
            return Ok(false);
        };
        if projection.units.is_empty() {
            return Ok(false);
        }
        let key = origin_key(&[table.as_bytes(), row.as_bytes()]);
        let standing = projection.standing;
        if standing.stands() {
            self.origin_record_put(
                &key,
                &Origin::RoomRow {
                    standing,
                    units: Units::new(),
                },
            )?;
        } else {
            self.origin_delete(OriginKind::RoomRow, &key)?;
        }
        self.origin_rowed_add(-1)?;
        Ok(true)
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn origin_standing_write(
        &self,
        (table, local_id): (&str, &str),
        projection: Option<&RoomRow>,
        standing: Residue,
    ) -> Result<(), StorageError> {
        self.writes()
            .rewritten(std::iter::once((table, local_id)))?;
        let before = projection.map_or_else(Residue::default, |projection| projection.standing);
        if before == standing {
            return Ok(());
        }
        let key = origin_key(&[table.as_bytes(), local_id.as_bytes()]);
        let units = projection.map_or_else(Units::new, |held| held.units.clone());
        if standing.stands() || !units.is_empty() {
            self.origin_record_put(&key, &Origin::RoomRow { standing, units })?;
        } else {
            self.origin_delete(OriginKind::RoomRow, &key)?;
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
        for (at, (table, id), value) in unminted(&mut push.after_images, &push.inserts) {
            let base = self.driver.keys(&mut |keys| {
                keys.generation = generation;
                let partition = keys.ordinal(Kind::Identity, identity)?;
                let doc = super::pages::packed(keys, table, id)?;
                keys.get::<QueuedBases>(&(partition, doc))
            })?;
            let mut whole = base.ok_or_else(unheld)?;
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

    pub(super) fn queued_runtimes(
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

fn projected(record: &OriginRecord) -> Result<Option<RoomRow>, StorageError> {
    let Origin::RoomRow { standing, units } = Origin::decode(record.kind, &record.payload)? else {
        return Ok(None);
    };
    Ok(Some(RoomRow { standing, units }))
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unheld() -> StorageError {
    StorageError::corrupt(
        "a queued push",
        "names a runtime past what the queue can hold".to_owned(),
    )
}

pub(super) fn unminted<'a>(
    images: &'a mut [Image],
    inserts: &'a [Insert],
) -> impl Iterator<Item = (usize, (&'a str, &'a str), &'a mut Value)> {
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
            } if !minted.contains(&(table.as_str(), row_id.as_str())) => {
                Some((at, (table.as_str(), row_id.as_str()), value))
            }
            _ => None,
        })
}
