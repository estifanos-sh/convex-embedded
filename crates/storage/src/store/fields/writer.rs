//! docs/spec/fields/log.yaml

use rustc_hash::FxHashMap;
use sequence::Writer;
use sequence::fold::Row;

use super::commit::{Minted, count, wire};
use super::faults::corrupt;
use super::places::{at_place, view};
use crate::error::StorageError;
use crate::fields::{Deferred, Logged, Move, Renames, Retired};
use crate::keyspace::fields::{FieldPlace, Place};
use crate::store::Txn;
use crate::types::WriteBatch;

impl Txn<'_> {
    /// docs/spec/fields/log.yaml, Owed
    pub(super) fn fields_deferred(
        &self,
        at: Place<'_>,
        writer: &Writer,
        counter: u64,
        deferred: &Deferred,
    ) -> Result<(), StorageError> {
        // docs/spec/sync/reclaim.yaml, Fresh
        let Some(replica) = self.replica_named(writer)? else {
            return Err(StorageError::Invariant(
                "an answered record's writer is none of the store's".to_owned(),
            ));
        };
        let replica = replica.name();
        let changed = self.driver.keys(&mut |keys| {
            keys.field_deferred_write(at, writer, counter, deferred)?;
            keys.field_owed_write(at, writer, replica.as_str(), counter)
        })?;
        if changed {
            self.fields_owed_changed();
        }
        Ok(())
    }

    pub(crate) fn fields_owed_changed(&self) {
        self.store()
            .owed
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn fields_owed_changes(&self) -> u64 {
        self.store().owed.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(super) fn fields_identity(&self) -> std::sync::Arc<str> {
        #[cfg(feature = "counters")]
        let _identity = crate::Phase::enter("fields_identity");
        self.identity_key.read()
    }

    pub(crate) fn fields_replica(&self) -> Result<crate::fields::Replica, StorageError> {
        let identity = self.fields_identity();
        self.driver
            .keys(&mut |keys| keys.field_replica_read(&identity))
    }

    pub(super) fn fields_replica_write(
        &self,
        replica: &crate::fields::Replica,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        self.driver
            .keys(&mut |keys| keys.field_replica_write(&identity, replica))
    }

    /// docs/spec/fields/base.yaml, Landed
    pub(crate) fn fields_landed(&self) -> Result<u64, StorageError> {
        Ok(self.fields_replica()?.landed)
    }

    /// docs/spec/fields/base.yaml, Landed
    pub(in crate::store) fn fields_landed_next(&self) -> Result<u64, StorageError> {
        let mut replica = self.fields_replica()?;
        replica.landed += 1;
        self.fields_replica_write(&replica)?;
        Ok(replica.landed)
    }

    /// docs/spec/fields/base.yaml, Unwritten
    pub(in crate::store) fn fields_gone(&self, landing: u64) -> Result<(), StorageError> {
        let mut replica = self.fields_replica()?;
        if replica.gone < landing {
            replica.gone = landing;
            self.fields_replica_write(&replica)?;
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Refused
    pub(crate) fn fields_reclaimed(&self, through: u64) -> Result<(), StorageError> {
        let mut replica = self.fields_replica()?;
        replica.reclaimed = Some(replica.reclaimed.map_or(through, |held| held.max(through)));
        self.fields_replica_write(&replica)
    }

    /// docs/spec/sync/reclaim.yaml, Ahead
    pub(super) fn fields_ahead(&self, row: &Row) -> Result<(), StorageError> {
        let replica = self.fields_replica()?;
        if row.counter <= replica.next {
            return Ok(());
        }
        let clock = row
            .ops
            .iter()
            .filter_map(sequence::fold::Op::run)
            .map(|(_, last)| last.clock + 1)
            .fold(0, u64::max);
        self.fields_past(replica, row.counter, clock)?;
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Ahead
    pub(crate) fn fields_past(
        &self,
        mut replica: crate::fields::Replica,
        counter: u64,
        clock: u64,
    ) -> Result<bool, StorageError> {
        if counter <= replica.next {
            return Ok(false);
        }
        replica.next = counter;
        replica.clock = replica.clock.max(clock);
        replica.reclaimed = replica.reclaimed.max(counter.checked_sub(1));
        self.fields_replica_write(&replica)?;
        Ok(true)
    }

    pub(in crate::store) fn fields_writer(&self) -> Result<Minted, StorageError> {
        let mut replica = self.fields_replica()?;
        if let Some(writer) = replica.writer {
            return Ok((replica, writer));
        }
        let writer = self.replica_own()?.writer();
        replica.writer = Some(writer);
        replica.clock = 1;
        Ok((replica, writer))
    }

    /// docs/spec/fields/ids.yaml, Prefix
    pub(crate) fn fields_minting(&self) -> Result<([u8; 8], u64), StorageError> {
        let (replica, writer) = self.fields_writer()?;
        Ok((writer.prefix(), replica.rows))
    }

    /// docs/spec/fields/ids.yaml, Prefix
    pub(crate) fn fields_minted(&self, batch: &WriteBatch<'_>) -> Result<Minted, StorageError> {
        let (mut replica, writer) = self.fields_writer()?;
        let prefix = writer.prefix();
        let mut rows = replica.rows;
        let ids = batch
            .doc_writes
            .iter()
            .filter(|write| write.insert)
            .map(|write| write.id.as_str())
            .chain(batch.id_mappings.iter().map(|map| map.local_id.as_str()))
            .chain(batch.schedules.iter().map(|job| job.job_id.as_str()));
        for id in ids {
            if let Some(minted) = value::Minted::decode(id)
                && minted.bits[..8] == prefix
            {
                let mut counter = [0u8; 8];
                counter.copy_from_slice(&minted.bits[8..]);
                rows = rows.max(u64::from_be_bytes(counter).saturating_add(1));
            }
        }
        if rows != replica.rows {
            replica.rows = rows;
            self.fields_replica_write(&replica)?;
        }
        Ok((replica, writer))
    }

    #[cfg(feature = "counters")]
    pub(crate) fn fields_counters(&self) -> Result<(u64, u64), StorageError> {
        let (replica, _) = self.fields_writer()?;
        Ok((replica.next, replica.clock))
    }

    #[cfg(feature = "counters")]
    pub(crate) fn fields_seed(&self, next: u64, clock: u64) -> Result<(), StorageError> {
        let (mut replica, _) = self.fields_writer()?;
        replica.next = next;
        replica.clock = clock;
        self.fields_replica_write(&replica)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(crate) fn fields_rotate(&self, to: Writer) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let mut replica = self.fields_replica()?;
        let queue = self.fields_queued()?;
        let Some(from) = replica.writer else {
            replica.writer = Some(to);
            replica.clock = 1;
            replica.rows = 0;
            self.fields_replica_write(&replica)?;
            return Ok(());
        };
        let mut renames = Renames::new(from, to);
        let mut settled: FxHashMap<FieldPlace, u64> = FxHashMap::default();
        let mut pushes = Vec::with_capacity(queue.len());
        for id in queue {
            let push = self
                .queued_push_held(&id)?
                .ok_or_else(|| corrupt("a queued record's envelope"))?;
            renames.add(count(push.clock), count(push.minted), count(push.clock));
            renames.count(push.counter + 1, renames.counted() + 1);
            pushes.push((id, push));
        }
        self.fields_kept_across(from)?;
        let moved = pushes.first().map(|(_, push)| push.counter);
        let mut next = 0;
        for (id, push) in &mut pushes {
            let old = push.counter + 1;
            push.counter = next;
            let new = next + 1;
            next = new;
            for wrote in &mut push.fields {
                let place = (
                    wrote.table.clone(),
                    wrote.row_id.clone(),
                    wrote.field.clone(),
                );
                let at = at_place(&identity, &place);
                let (ordinal, meta) = self.driver.keys(&mut |keys| {
                    Ok((
                        keys.field_own_read(at, &from, old)?,
                        keys.field_meta_read(at)?,
                    ))
                })?;
                let mut meta = meta.unwrap_or_default();
                let filed = meta.filed(&from);
                let stood = meta.stood(&from);
                meta.stood.retain(|(by, _)| *by != from);
                let Some(ordinal) = ordinal else {
                    continue;
                };
                let moved = Row::decode(&wrote.row).map_err(|_| corrupt("a queued row"))?;
                let bound = if let Some(bound) = settled.get(&place) {
                    *bound
                } else {
                    let named = renames.settled(moved.frontier.get(&from));
                    let floor = named.min(stood.unwrap_or(u64::MAX));
                    let bound = self.fields_stamped(at, &from, (floor, named))?;
                    meta.known = view(&meta.known, from, floor.max(filed));
                    settled.insert(place.clone(), bound);
                    bound
                };
                let (moved, second) = renames
                    .queued(wrote, moved, (bound, new))
                    .map_err(|_| corrupt("a queued row's second form"))?;
                let retired = meta.retired.get_or_insert_with(Retired::default);
                retired.through = new;
                if !retired.writers.iter().any(|(by, _)| *by == from) {
                    retired.writers.push((from, filed));
                }
                self.driver.keys(&mut |keys| {
                    if let Some(kept) = keys.field_shown_read(at, &from, old)? {
                        keys.field_shown_delete(at, &from, old)?;
                        keys.field_shown_write(at, &to, new, &kept)?;
                    }
                    keys.field_own_delete(at, &from, old)?;
                    keys.field_own_write(at, &to, new, ordinal)?;
                    keys.field_row_write(at, ordinal, &Logged::Held(moved.clone(), second.clone()))
                })?;
                self.fields_flipped(&place)?;
                meta.known.raise(to, new);
                self.driver
                    .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
            }
            self.queued_push_moved(id, push)?;
        }
        self.store().fields.lock().clear();
        replica.writer = Some(to);
        replica.rows = 0;
        (replica.base, replica.next) = (replica.base + moved.unwrap_or(replica.next), next);
        replica.reclaimed = None;
        replica.moved = moved.map(|counter| Move {
            writer: to,
            from: counter,
            succeeds: from,
        });
        self.fields_replica_write(&replica)?;
        Ok(())
    }

    /// docs/spec/mutations/admission.yaml, Clock
    pub(crate) fn fields_reclock(&self, counter: u64, clock: u64) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let mut replica = self.fields_replica()?;
        let Some(writer) = replica.writer else {
            return Ok(());
        };
        let queue = self.fields_queued()?;
        let mut renames = Renames::new(writer, writer);
        let mut next = clock;
        let mut pushes = Vec::new();
        for id in queue {
            let mut push = self
                .queued_push_held(&id)?
                .ok_or_else(|| corrupt("a queued record's envelope"))?;
            if push.counter < counter {
                continue;
            }
            renames.add(count(push.clock), count(push.minted), next);
            push.clock = wire(next);
            next += count(push.minted);
            pushes.push((id, push));
        }
        for (id, push) in &mut pushes {
            let dot = push.counter + 1;
            for wrote in &mut push.fields {
                let place = (
                    wrote.table.clone(),
                    wrote.row_id.clone(),
                    wrote.field.clone(),
                );
                let at = at_place(&identity, &place);
                let moved = Row::decode(&wrote.row).map_err(|_| corrupt("a queued row"))?;
                let (moved, second) = renames
                    .queued(wrote, moved, (0, dot))
                    .map_err(|_| corrupt("a queued row's second form"))?;
                if let Some(ordinal) = self
                    .driver
                    .keys(&mut |keys| keys.field_own_read(at, &writer, dot))?
                {
                    self.driver.keys(&mut |keys| {
                        keys.field_row_write(
                            at,
                            ordinal,
                            &Logged::Held(moved.clone(), second.clone()),
                        )
                    })?;
                }
            }
            self.queued_push_held_write(id, push)?;
        }
        self.store().fields.lock().clear();
        replica.clock = next;
        self.fields_replica_write(&replica)
    }
}
