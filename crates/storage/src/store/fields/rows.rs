//! docs/spec/fields/log.yaml

use sequence::Writer;

use super::places::at_place;
use crate::error::StorageError;
use crate::fields::{Logged, engine};
use crate::keyspace::fields::Place;
use crate::store::Txn;

impl Txn<'_> {
    pub(in crate::store) fn fields_row_left(
        &self,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let runtime = self.store().runtime(table)?;
        let mut standing = false;
        for def in &runtime.def.merge_fields {
            let at = Place {
                identity: &identity,
                table,
                row,
                field: &def.field,
            };
            standing |= self.driver.keys(&mut |keys| {
                let prefix = keys.place(crate::keyspace::table::Table::FieldUnanswered, at)?;
                keys.held(prefix)
            })?;
        }
        if standing {
            return Ok(());
        }
        self.fields_row_gone(table, row)
    }

    /// docs/spec/fields/log.yaml, Collected;
    /// docs/spec/mutations/revisions.yaml, Named
    pub(in crate::store) fn fields_rows_deleted(
        &self,
        projections: &[crate::types::AuthoritativeRow],
    ) -> Result<(), StorageError> {
        for projection in projections
            .iter()
            .filter(|projection| projection.row.is_none())
        {
            if let Some(local) = &projection.local_document_id
                && !self.row_has_pending_edit(&projection.table, local)?
            {
                self.fields_row_gone(&projection.table, local)?;
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Collected;
    /// docs/spec/mutations/revisions.yaml, Named
    pub(in crate::store) fn fields_row_settled(
        &self,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        if self.row_has_pending_edit(table, row)? || !self.origin_deleted(table, row)? {
            return Ok(());
        }
        self.fields_row_gone(table, row)
    }

    /// docs/spec/fields/log.yaml, Collected;
    /// docs/spec/fields/feeds.yaml, Reasked
    pub(in crate::store) fn fields_row_gone(
        &self,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let runtime = match self.store().runtime(table) {
            Ok(runtime) => runtime,
            Err(StorageError::InvalidIdent(_)) => return Ok(()),
            Err(error) => return Err(error),
        };
        if runtime.def.merge_fields.is_empty() {
            return Ok(());
        }
        for def in &runtime.def.merge_fields {
            let key = self.driver.keys(&mut |keys| {
                let key = keys.place(
                    crate::keyspace::table::Table::FieldMeta,
                    Place {
                        identity: &identity,
                        table,
                        row,
                        field: &def.field,
                    },
                )?;
                let owned = key.as_bytes().to_vec();
                keys.done(key.into());
                Ok(owned)
            })?;
            let mut residents = self.store().fields.lock();
            residents.leave(&key);
            residents.reading.remove(&key);
            residents
                .left
                .insert((table.to_owned(), row.to_owned(), def.field.clone()));
        }
        self.driver
            .keys(&mut |keys| keys.fields_forget_row(&identity, table, row))
    }

    /// docs/spec/fields/log.yaml, Followed; docs/spec/storage/ids.md, Dropped
    pub(super) fn fields_unfollow(&self, table: &str, row: &str) -> Result<(), StorageError> {
        if self.doc_has(table, row)? || self.row_has_pending_edit(table, row)? {
            return Ok(());
        }
        self.fields_row_left(table, row)
    }

    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(crate) fn fields_front(&self) -> Result<Option<u64>, StorageError> {
        let replica = self.read_replica_for_identity(&self.identity_key.read())?;
        self.fields_front_of(replica.as_ref())
    }

    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(crate) fn fields_acked(
        &self,
        replica: Option<&crate::keyspace::replicas::ReplicaRecord>,
    ) -> Result<Option<u64>, StorageError> {
        let front = match self.fields_front_of(replica)? {
            Some(front) => front,
            None => self.fields_replica()?.next,
        };
        Ok(front.checked_sub(1))
    }

    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(crate) fn fields_front_of(
        &self,
        replica: Option<&crate::keyspace::replicas::ReplicaRecord>,
    ) -> Result<Option<u64>, StorageError> {
        let identity = self.identity_key.read();
        let after =
            replica.and_then(|replica| replica.retired.iter().map(|retired| retired.through).max());
        self.driver
            .keys(&mut |keys| keys.remote_front(&identity, after))
    }

    pub(in crate::store) fn fields_queued(&self) -> Result<Vec<String>, StorageError> {
        let identity = self.fields_identity();
        Ok(self
            .driver
            .keys(&mut |keys| {
                keys.remote_queued(&identity, std::ops::Bound::Unbounded, usize::MAX)
            })?
            .into_iter()
            .map(|(_, id)| id)
            .collect())
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(super) fn fields_stamped(
        &self,
        at: Place<'_>,
        from: &Writer,
        (floor, named): (u64, u64),
    ) -> Result<u64, StorageError> {
        let mut bound = floor;
        if floor < named {
            let above = self
                .driver
                .keys(&mut |keys| keys.field_own_after(at, from, floor, usize::MAX))?;
            for (counter, _) in above
                .into_iter()
                .take_while(|(counter, _)| *counter <= named)
            {
                let stamped = self
                    .driver
                    .keys(&mut |keys| keys.field_deferred_read(at, from, counter))?;
                if stamped.is_some() {
                    bound = counter;
                }
            }
        }
        Ok(bound)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(super) fn fields_kept_across(&self, from: Writer) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let base = self.fields_replica()?.base;
        let places = self
            .driver
            .keys(&mut |keys| keys.field_deferred_places(&identity))?;
        for place in places {
            let at = at_place(&identity, &place);
            let kept = self
                .driver
                .keys(&mut |keys| keys.field_was_after(at, 0, 1))?;
            if kept.is_empty() {
                continue;
            }
            let kind = self.fields_kind(&place.0, &place.2)?;
            let held = self.driver.keys(&mut |keys| keys.field_held_all(at))?;
            for (writer, counter, ordinal) in held {
                let at_least = if writer == from { base + counter } else { 0 };
                let (logged, reaches) = self.driver.keys(&mut |keys| {
                    Ok((
                        keys.field_row_read(at, ordinal)?,
                        !keys.field_was_after(at, at_least, 1)?.is_empty(),
                    ))
                })?;
                let Some(Logged::Held(row, _)) = logged else {
                    continue;
                };
                if !reaches || self.fields_kept(&place, &row)?.is_some() {
                    continue;
                }
                let value = self.fields_view(&place, &kind, &row)?.map_err(engine)?;
                self.driver
                    .keys(&mut |keys| keys.field_shown_write(at, &writer, counter, &value))?;
            }
            self.driver
                .keys(&mut |keys| keys.field_was_drop(at, None))?;
        }
        Ok(())
    }
}
