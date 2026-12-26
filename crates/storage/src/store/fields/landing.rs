//! docs/spec/fields/log.yaml

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::{
    Kind, Writer,
    fold::{Fold, Frontier, Op, PENDING, Row, Second},
};
use value::Value;

use super::{
    commit::{counted, minted},
    faults::unfolded,
    places::{at_place, local_place},
    values::stays,
};
use crate::{
    data::put_path,
    error::StorageError,
    fields::{Deferred, Logged, Meta, Names, engine},
    keyspace::fields::{FieldPlace, Place},
    store::Txn,
    types::{CommitResult, FieldWrite, RowKey, WriteBatch},
};

impl Txn<'_> {
    /// docs/spec/mutations/scheduler.yaml, Unreplicated
    pub(in crate::store) fn fields_folded(
        &self,
        fresh: &[RowKey],
        absent: &[bool],
        edits: Vec<FieldWrite>,
    ) -> Result<Vec<(FieldPlace, Value)>, StorageError> {
        let identity = self.fields_identity();
        let (mut replica, writer) = self.fields_writer()?;
        let first = replica.clock;
        let mut clock = first;
        let mut commands = 0;
        let deployment = Writer::deployment();
        let fresh: FxHashSet<&RowKey> = fresh.iter().collect();
        let mut rendered = Vec::new();
        for (write, absent) in edits.into_iter().zip(absent) {
            let (place, value, stored, inserted) = self.fields_written(&identity, write, &fresh)?;
            let at = at_place(&identity, &place);
            let starts = stored.is_none() && (*absent || inserted);
            if starts && matches!(value, Value::Null) {
                continue;
            }
            let mut meta = match stored {
                Some(meta) if meta.landed() => meta,
                None if starts => Meta {
                    ground: crate::fields::Ground::Landed,
                    ..Meta::default()
                },
                _ => return Err(unfolded()),
            };
            let kind = self.fields_kind(&place.0, &place.2)?;
            let ordinal = meta.next;
            let row = self.fields_fold(&place, &kind, &mut |fold| {
                let frontier = fold.frontier();
                let counter = frontier.get(&deployment) + 1;
                let ops = fold
                    .write(None, (&deployment, counter), (&writer, clock), &value)
                    .map_err(engine)?;
                Ok(Row {
                    writer: deployment,
                    counter,
                    stamp: ordinal + 1,
                    frontier,
                    ops,
                })
            })?;
            commands = counted(commands, row.ops.len())?;
            clock += row.ops.iter().map(Op::minted).sum::<u64>();
            meta.next += 1;
            meta.known.raise(deployment, row.counter);
            replica.landed += 1;
            meta.shown = replica.landed;
            let logged = Logged::Settled(row, Frontier::default());
            self.driver.keys(&mut |keys| {
                keys.field_row_file(at, ordinal, replica.landed, &logged)?;
                keys.field_meta_write(at, &meta)
            })?;
            self.fields_flipped(&place)?;
            rendered.extend(self.fields_landed_render(&place, &kind, &value, (false, None))?);
        }
        (_, replica.clock) = minted(replica.next, first, clock)?;
        self.fields_replica_write(&replica)?;
        self.fields_wrote();
        Ok(rendered)
    }

    /// docs/spec/fields/kinds.yaml, Opaque; docs/spec/fields/base.yaml, Shown; docs/spec/fields/log.yaml, Unrendered
    #[inline(never)]
    pub(super) fn fields_landed_render(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        written: &Value,
        (based, at): (bool, Option<&Frontier>),
    ) -> Result<Option<(FieldPlace, Value)>, StorageError> {
        if !based && !Names::unnamed(kind, written) {
            return Ok(None);
        }
        self.fields_rendering();
        let mut value =
            self.fields_fold(place, kind, &mut |fold| fold.value(at).map_err(engine))?;
        let runtime = self.store().runtime(&place.0)?;
        self.localize_ids(&runtime.def, &place.2, &mut value)?;
        Ok(Some((place.clone(), value)))
    }

    #[inline(never)]
    pub(super) fn fields_typed_render(
        &self,
        place: FieldPlace,
        written: &Value,
    ) -> Result<Option<(FieldPlace, Value)>, StorageError> {
        let kind = self.fields_kind(&place.0, &place.2)?;
        if !Names::unnamed(&kind, written) {
            return Ok(None);
        }
        let identity = self.fields_identity();
        let local = local_place(&place);
        let there = at_place(&identity, &local);
        let names = self.driver.keys(&mut |keys| keys.field_names_read(there))?;
        self.fields_rendering();
        let mut value =
            self.fields_fold(&local, &kind, &mut |fold| fold.value(None).map_err(engine))?;
        names.real(&kind, &mut value);
        let runtime = self.store().runtime(&place.0)?;
        self.localize_ids(&runtime.def, &place.2, &mut value)?;
        Ok(Some((place, value)))
    }

    pub(in crate::store) fn fields_rendered(
        batch: &mut WriteBatch<'_>,
        rendered: &[(FieldPlace, Value)],
    ) -> Result<(), StorageError> {
        if rendered.is_empty() {
            return Ok(());
        }
        let mut by_row: FxHashMap<(&str, &str), Vec<(&str, &Value)>> = FxHashMap::default();
        for ((table, row, field), value) in rendered {
            by_row
                .entry((table.as_str(), row.as_str()))
                .or_default()
                .push((field.as_str(), value));
        }
        for write in &mut batch.doc_writes {
            #[cfg(feature = "counters")]
            crate::COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(fields) = by_row.remove(&(write.table.as_str(), write.id.as_str())) else {
                continue;
            };
            let mut document = Value::decode(&write.data).map_err(|refusal| {
                StorageError::undecoded("a batch's document", refusal.to_string())
            })?;
            if let Value::Object(object) = &mut document {
                for (field, value) in fields {
                    put_path(object, field, stays(value.clone()));
                }
                write.data = std::borrow::Cow::Owned(document.encode());
            }
            if by_row.is_empty() {
                break;
            }
        }
        Ok(())
    }

    /// docs/spec/fields/base.yaml, Device; docs/spec/fields/log.yaml, Unrendered
    #[inline(never)]
    pub(super) fn fields_landed_row(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        (writer, own, dot): (&Writer, u64, u64),
        clock: u64,
        value: &Value,
        (meta, handed, rendered): (&Meta, Option<u64>, Option<&Frontier>),
    ) -> Result<((Row, Second), bool), StorageError> {
        let since = match handed {
            Some(handed) => self.fields_since(place, writer, handed)?,
            None => FxHashMap::default(),
        };
        let document = match rendered {
            Some(_) if since.is_empty() => self.fields_document(place)?,
            _ => None,
        };
        self.fields_fold(place, kind, &mut |fold| {
            let head = fold.frontier();
            let shows = rendered.unwrap_or(&head);
            let mut frontier = if since.is_empty() {
                shows.clone()
            } else {
                Frontier::new(
                    shows
                        .entries()
                        .iter()
                        .map(|(by, counter)| {
                            let before = since
                                .get(by)
                                .map_or(*counter, |before| (*before).min(*counter));
                            (*by, before)
                        })
                        .collect(),
                )
            };
            frontier.raise(*writer, own);
            let based = !since.is_empty();
            let ops = match &document {
                Some(document) => {
                    fold.write_shown((&frontier, document), (writer, dot), (writer, clock), value)
                }
                None => fold.write(
                    (based || rendered.is_some()).then_some(&frontier),
                    (writer, dot),
                    (writer, clock),
                    value,
                ),
            }
            .map_err(engine)?;
            let row = Row {
                writer: *writer,
                counter: dot,
                stamp: PENDING,
                frontier,
                ops,
            };
            let second = Self::fields_second(fold, meta, &row)?;
            Ok(((row, second), based))
        })
    }

    /// docs/spec/fields/log.yaml, Second
    pub(super) fn fields_second(
        fold: &mut Fold,
        meta: &Meta,
        row: &Row,
    ) -> Result<Second, StorageError> {
        fold.second(&row.writer, row.counter, &mut |writer, below| {
            meta.below(writer, below)
        })
        .map_err(engine)
    }

    /// docs/spec/fields/base.yaml, Landed; docs/spec/fields/merge.yaml, Frontier
    fn fields_since(
        &self,
        place: &FieldPlace,
        writer: &Writer,
        handed: u64,
    ) -> Result<FxHashMap<Writer, u64>, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let mut since: FxHashMap<Writer, u64> = FxHashMap::default();
        let mut open: FxHashSet<Writer> = FxHashSet::default();
        self.driver.keys(&mut |keys| {
            keys.field_rows_back(at, &mut |landed, logged| {
                if landed <= handed && open.is_empty() {
                    return Ok(false);
                }
                let (by, counter) = logged.dot();
                if by == *writer {
                    return Ok(true);
                }
                let before = if landed > handed {
                    open.remove(&by);
                    match &logged {
                        Logged::Settled(row, _) | Logged::Held(row, _) => row.frontier.get(&by),
                        Logged::Spent(..) => {
                            open.insert(by);
                            0
                        }
                    }
                } else if open.remove(&by) {
                    counter
                } else {
                    return Ok(true);
                };
                since.insert(by, before);
                Ok(true)
            })
        })?;
        Ok(since)
    }

    /// docs/spec/mutations/revisions.yaml, Shown
    pub(super) fn fields_replaced(
        &self,
        place: &FieldPlace,
        (writer, counter): (Writer, u64),
        itself: bool,
        was: Option<&Logged>,
    ) -> Result<(), StorageError> {
        let replica = self.fields_replica()?;
        let Some(own) = replica.writer else {
            return Ok(());
        };
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let from = match (writer == own, itself) {
            (true, true) => counter.saturating_sub(1),
            (true, false) => counter,
            (false, _) => 0,
        };
        let named = self.driver.keys(&mut |keys| {
            Ok(!keys.field_own_after(at, &own, from, 1)?.is_empty()
                || (writer != own && !keys.field_own_after(at, &writer, counter, 1)?.is_empty()))
        })?;
        if !named {
            return Ok(());
        }
        #[cfg(feature = "counters")]
        for retired in self.replica_writers()?.iter().filter(|each| **each != own) {
            if !self
                .driver
                .keys(&mut |keys| keys.field_own_after(at, retired, 0, 1))?
                .is_empty()
            {
                break;
            }
        }
        self.driver.keys(&mut |keys| {
            keys.field_was_write(at, replica.base + replica.next, (&writer, counter), was)
        })
    }

    pub(super) fn fields_unreplaced(&self, place: &FieldPlace) -> Result<(), StorageError> {
        let replica = self.fields_replica()?;
        let Some(own) = replica.writer else {
            return Ok(());
        };
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let first = self
            .driver
            .keys(&mut |keys| keys.field_was_after(at, 0, 1))?;
        let Some(first) = first.first() else {
            return Ok(());
        };
        let (low, other) = self.driver.keys(&mut |keys| {
            Ok((
                keys.field_own_after(at, &own, 0, 1)?,
                keys.field_held_other(at, &own)?,
            ))
        })?;
        if other {
            return Ok(());
        }
        let low = low.first().map(|(counter, _)| replica.base + *counter);
        if low.is_some_and(|low| first.through >= low) {
            return Ok(());
        }
        self.driver.keys(&mut |keys| keys.field_was_drop(at, low))?;
        if low.is_none() {
            let key = self.fields_key(place)?;
            self.store().fields.lock().shadows.remove(&key);
        }
        Ok(())
    }

    pub(super) fn fields_rendering(&self) {
        self.store()
            .rendered
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn fields_rendered_count(&self) -> u64 {
        self.store()
            .rendered
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(super) fn fields_unretire(
        &self,
        at: Place<'_>,
        own: Option<Writer>,
        meta: &mut Meta,
    ) -> Result<(), StorageError> {
        let (Some(retired), Some(own)) = (&meta.retired, own) else {
            return Ok(());
        };
        let first = self
            .driver
            .keys(&mut |keys| keys.field_own_after(at, &own, 0, 1))?;
        if first
            .first()
            .is_none_or(|(counter, _)| *counter > retired.through)
        {
            meta.retired = None;
        }
        Ok(())
    }

    pub(crate) fn fields_walked_count(&self) -> u64 {
        self.store()
            .walked
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(super) fn fields_resident(&self, at: Place<'_>) -> Result<bool, StorageError> {
        let key = self.driver.keys(&mut |keys| {
            Ok(keys
                .place(crate::keyspace::table::Table::FieldMeta, at)?
                .into_bytes())
        })?;
        Ok(self.store().fields.lock().folds.contains_key(&key))
    }

    pub(super) fn fields_value(
        &self,
        place: &FieldPlace,
        kind: &Kind,
    ) -> Result<Value, StorageError> {
        self.fields_rendering();
        let mut value =
            self.fields_fold(place, kind, &mut |fold| fold.value(None).map_err(engine))?;
        let runtime = self.store().runtime(&place.0)?;
        self.localize_ids(&runtime.def, &place.2, &mut value)?;
        Ok(value)
    }

    /// docs/spec/fields/base.yaml, Landed
    fn fields_showing(&self, at: Place<'_>) -> Result<(), StorageError> {
        let landed = self.fields_landed()?;
        self.driver.keys(&mut |keys| {
            if let Some(mut meta) = keys.field_meta_read(at)?
                && meta.shown != landed
            {
                meta.shown = landed;
                keys.field_meta_write(at, &meta)?;
            }
            Ok(())
        })
    }

    /// docs/spec/fields/log.yaml, Unrendered
    pub(super) fn fields_render(
        &self,
        place: &FieldPlace,
        kind: &Kind,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let (table, id, field) = place;
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let mut shows = None;
        if let Some(meta) = self.driver.keys(&mut |keys| keys.field_meta_read(at))?
            && let Some(mut shown) = meta.rendered
        {
            for mine in self.replica_writers()? {
                shown.raise(mine, meta.known.get(&mine));
            }
            shows = Some(shown);
        }
        self.fields_rendering();
        let mut committed = Vec::new();
        #[cfg(feature = "counters")]
        let folded = crate::Phase::enter("render: the fold's value");
        let mut value = self.fields_fold(place, kind, &mut |fold| {
            fold.value(shows.as_ref()).map_err(engine)
        })?;
        let runtime = self.store().runtime(table)?;
        self.localize_ids(&runtime.def, field, &mut value)?;
        #[cfg(feature = "counters")]
        drop(folded);
        #[cfg(feature = "counters")]
        let read = crate::Phase::enter("render: the row read and patched");
        let Some(patched) = self.doc_patched(&runtime, id, field, stays(value))? else {
            return Ok(committed);
        };
        #[cfg(feature = "counters")]
        drop(read);
        #[cfg(feature = "counters")]
        let _commit = crate::Phase::enter("render: the row's commit");
        self.fields_showing(at)?;
        let Some(write) = patched else {
            return Ok(committed);
        };
        committed.push(self.commit_rendered(write)?);
        Ok(committed)
    }

    /// docs/spec/storage/outbox.md
    pub(in crate::store) fn fields_record(
        &self,
        writer: &Writer,
        dot: u64,
    ) -> Result<Option<Deferred>, StorageError> {
        let Some(counter) = dot.checked_sub(1) else {
            return Ok(None);
        };
        let replica = self.replica_record()?;
        let mut from = 0;
        let mut range = None;
        for retired in &replica.retired {
            if retired.replica().writer() == *writer {
                range = Some((from, retired.through));
                break;
            }
            from = from.max(retired.through.saturating_add(1));
        }
        if range.is_none() && replica.replica().writer() == *writer {
            range = Some((from, i64::MAX));
        }
        let Some(range) = range else {
            return Ok(None);
        };
        let identity = self.fields_identity();
        let Some(id) = self
            .driver
            .keys(&mut |keys| keys.remote_counter(&identity, range, counter))?
        else {
            return Ok(None);
        };
        Ok(self.queued_push_held(&id)?.map(|push| Deferred {
            mutation_id: push.mutation_id,
            time: push.mutation_time,
        }))
    }
}
