//! docs/spec/fields/log.yaml

use sequence::Writer;

use super::filed::Debtor;
use super::places::at_place;
use crate::error::StorageError;
use crate::fields::Unshown;
use crate::keyspace::fields::FieldPlace;
use crate::store::Txn;

impl Txn<'_> {
    pub(crate) fn fields_pending(&self, place: &FieldPlace) -> Result<bool, StorageError> {
        Ok(self.fields_owed(place)?.is_some() || self.fields_recorded(place)?)
    }

    pub(super) fn fields_recorded(&self, place: &FieldPlace) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        // docs/spec/sync/reclaim.yaml, Fresh
        let mut writers: Vec<Writer> = self.fields_replica()?.writer.into_iter().collect();
        if let Some(record) = self.read_replica_for_identity(&identity)? {
            writers.extend(
                record
                    .retired
                    .iter()
                    .map(|retired| retired.replica().writer()),
            );
        }
        self.driver.keys(&mut |keys| {
            if keys
                .field_meta_read(at)?
                .is_some_and(|meta| meta.unlanded().is_some())
            {
                return Ok(true);
            }
            for writer in &writers {
                // docs/spec/sync/push.yaml, Serial
                let answered = keys.field_deferred_last(at, writer)?.unwrap_or(0);
                if !keys.field_own_after(at, writer, answered, 1)?.is_empty() {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub(crate) fn fields_unshown(&self, limit: usize) -> Result<Vec<Unshown>, StorageError> {
        let identity = self.fields_identity();
        let owed = self
            .driver
            .keys(&mut |keys| keys.field_owed_list(&identity, limit))?;
        Ok(owed
            .into_iter()
            .map(|(place, writer, owed)| Unshown {
                field: crate::store::reference(&place.0, &place.1, &place.2),
                replica: owed.replica,
                counter: owed.counter,
                place,
                writer,
            })
            .collect())
    }

    pub(crate) fn fields_confirmed(&self, rows: &[Unshown]) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let changed = self.driver.keys(&mut |keys| {
            let mut changed = false;
            for row in rows {
                changed |= keys.field_owed_delete(
                    at_place(&identity, &row.place),
                    &row.writer,
                    row.counter,
                )?;
            }
            Ok(changed)
        })?;
        if changed {
            self.fields_owed_changed();
        }
        Ok(())
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    /// docs/spec/fields/log.yaml, Reread
    pub(crate) fn fields_owed(&self, place: &FieldPlace) -> Result<Option<u64>, StorageError> {
        let Some(writer) = self.fields_replica()?.writer else {
            return Ok(None);
        };
        let owed = match self.fields_owed_first(place, &writer)? {
            Some(Debtor::Current(counter)) => Some(counter),
            Some(Debtor::Retired(_)) => Some(0),
            None => None,
        };
        Ok(match owed {
            Some(_) if !self.doc_has(&place.0, &place.1)? => None,
            owed => owed,
        })
    }

    fn fields_owed_first(
        &self,
        place: &FieldPlace,
        current: &Writer,
    ) -> Result<Option<Debtor>, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        self.driver.keys(&mut |keys| {
            let mut owed = None;
            for (by, counter) in keys.field_own_firsts(at)? {
                if keys.field_deferred_read(at, &by, counter)?.is_none() {
                    continue;
                }
                if by == *current {
                    return Ok(Some(Debtor::Current(counter)));
                }
                owed = owed.or(Some(Debtor::Retired(by)));
            }
            Ok(owed)
        })
    }

    /// docs/spec/fields/log.yaml, Reread; docs/spec/sync/reclaim.yaml, Fresh
    pub(crate) fn fields_own(&self, place: &FieldPlace) -> Result<Option<String>, StorageError> {
        let Some(current) = self.fields_replica()?.writer else {
            return Ok(None);
        };
        let owed = match self.fields_owed_first(place, &current)? {
            Some(Debtor::Current(_)) => Some(current),
            Some(Debtor::Retired(by)) => Some(by),
            None => None,
        };
        let Some(owed) = owed else {
            return Ok(None);
        };
        Ok(self
            .replica_named(&owed)?
            .map(|replica| replica.name().as_str().to_owned()))
    }

    pub(crate) fn fields_ended(&self) -> Result<Vec<String>, StorageError> {
        let left: Vec<FieldPlace> = self.store().fields.lock().left.iter().cloned().collect();
        let identity = self.fields_identity();
        let mut gone = Vec::with_capacity(left.len());
        for place in left {
            let at = at_place(&identity, &place);
            if self
                .driver
                .keys(&mut |keys| keys.field_meta_read(at))?
                .is_none()
            {
                gone.push(crate::store::reference(&place.0, &place.1, &place.2));
            }
        }
        Ok(gone)
    }
}
