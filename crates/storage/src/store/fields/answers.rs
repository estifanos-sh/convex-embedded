//! docs/spec/fields/log.yaml

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::fold::{Frontier, Op, PENDING, Row, Second};
use sequence::{Kind, Writer};
use value::{Object, Value};

use super::faults::corrupt;
use super::places::{at_place, view};
use super::residents::Shadow;
use super::values::stays;
use crate::data::put_path;
use crate::error::StorageError;
use crate::fields::{Deferred, Logged, Meta, engine};
use crate::keyspace::fields::{FieldPlace, Place};
use crate::store::Txn;
use crate::types::{CommitResult, RetainedRevision, SettledRows};

impl Txn<'_> {
    /// docs/spec/fields/merge.yaml, Ready
    pub(super) fn fields_take(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        meta: &mut Meta,
        row: Row,
        refused: bool,
    ) -> Result<(), StorageError> {
        let (writer, counter) = (row.writer, row.counter);
        let logged = if refused {
            Logged::Spent(writer, counter)
        } else {
            Logged::Settled(row, Frontier::default())
        };
        self.fields_below(place, kind, meta, &logged, writer, counter)
    }

    pub(super) fn fields_file(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        meta: &mut Meta,
        logged: &Logged,
        writer: Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let ordinal = meta.next;
        meta.next += 1;
        meta.known.raise(writer, counter);
        let landed = if meta.landed() {
            self.fields_landed_next()?
        } else {
            0
        };
        self.driver.keys(&mut |keys| {
            keys.field_row_file(at, ordinal, landed, logged)?;
            if matches!(logged, Logged::Held(_, _)) {
                keys.field_own_write(at, &writer, counter, ordinal)?;
            }
            Ok(())
        })?;
        if matches!(logged, Logged::Held(_, _)) {
            self.fields_flipped(place)?;
        }
        if self.fields_resident(at)? {
            let (_, reader) = self.fields_writer()?;
            self.fields_fold(place, kind, &mut |fold| {
                match logged {
                    Logged::Settled(row, _) => fold.apply(row),
                    Logged::Held(row, second) => fold.restore_either(row, second, &reader),
                    Logged::Spent(writer, counter) => fold.spend(writer, *counter),
                }
                .map_err(engine)
            })?;
        }
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Ready; docs/spec/fields/log.yaml, Faithful; docs/spec/sync/reclaim.yaml, Spent
    fn fields_below(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        meta: &mut Meta,
        logged: &Logged,
        writer: Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let later = self
            .driver
            .keys(&mut |keys| keys.field_own_after(at, &writer, counter, usize::MAX))?;
        let spent: Vec<_> = meta
            .spent
            .iter()
            .filter(|(by, at, _)| *by == writer && *at > counter)
            .map(|(_, at, ordinal)| (*at, *ordinal))
            .collect();
        if !later.is_empty() && !matches!(logged, Logged::Spent(..)) {
            self.fields_replaced(place, (writer, counter), false, None)?;
        }
        let mut rows = Vec::with_capacity(later.len());
        for (_, ordinal) in &later {
            let held = self
                .driver
                .keys(&mut |keys| keys.field_row_read(at, *ordinal))?;
            let Some(held @ Logged::Held(..)) = held else {
                return Err(corrupt("a held row's entry names no held row"));
            };
            rows.push(held);
            self.driver
                .keys(&mut |keys| keys.field_row_delete(at, *ordinal))?;
        }
        if spent.is_empty() {
            if self.fields_resident(at)? {
                self.fields_fold(place, kind, &mut |fold| {
                    for (held, _) in later.iter().rev() {
                        fold.replace(&writer, *held, None).map_err(engine)?;
                    }
                    Ok(())
                })?;
            }
        } else {
            let key = self.fields_key(place)?;
            self.store().fields.lock().leave(&key);
            meta.spent
                .retain(|(by, at, _)| *by != writer || *at <= counter);
            for (at_counter, ordinal) in &spent {
                self.driver
                    .keys(&mut |keys| keys.field_row_delete(at, *ordinal))?;
                rows.push(Logged::Spent(writer, *at_counter));
            }
            rows.sort_by_key(|logged| logged.dot().1);
        }
        self.fields_file(place, kind, meta, logged, writer, counter)?;
        for logged in rows {
            if let Logged::Spent(_, spent) = logged {
                meta.spent.push((writer, spent, meta.next));
            }
            self.fields_file(place, kind, meta, &logged, writer, logged.dot().1)?;
        }
        Ok(())
    }

    /// docs/spec/sync/reset.md, Denied
    pub(crate) fn fields_denied(
        &self,
        denied: &[(Writer, String, u64, crate::types::Rejection)],
        flipped: &mut Vec<RetainedRevision>,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let own = self.fields_replica()?.writer;
        let identity = self.fields_identity();
        let places = self
            .driver
            .keys(&mut |keys| keys.field_deferred_places(&identity))?;
        let mut named = FxHashMap::default();
        for place in places {
            let hosted = self.fields_hosted(&place.0, &place.1)?;
            named.insert(crate::store::reference(&place.0, &hosted, &place.2), place);
        }
        let mut committed = Vec::new();
        for (writer, field, counter, rejection) in denied {
            let Some(place) = named.get(field) else {
                continue;
            };
            let at = at_place(&identity, place);
            let (ordinal, deferred) = self.driver.keys(&mut |keys| {
                Ok((
                    keys.field_own_read(at, writer, *counter)?,
                    keys.field_deferred_read(at, writer, *counter)?,
                ))
            })?;
            let (Some(ordinal), Some(deferred)) = (ordinal, deferred) else {
                continue;
            };
            let Some(Logged::Held(mine, _)) = self
                .driver
                .keys(&mut |keys| keys.field_row_read(at, ordinal))?
            else {
                continue;
            };
            let Some(mut meta) = self.driver.keys(&mut |keys| keys.field_meta_read(at))? else {
                continue;
            };
            let kind = self.fields_kind(&place.0, &place.2)?;
            let (listed, kept) = self.fields_answered(
                place,
                &kind,
                ordinal,
                (mine, Frontier::default()),
                Some(*rejection),
                Some(&deferred),
            )?;
            self.fields_unstood(at, &mut meta, (writer, *counter))?;
            self.fields_unretire(at, own, &mut meta)?;
            self.driver
                .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
            committed.extend(listed);
            flipped.extend(kept);
        }
        Ok(committed)
    }

    /// docs/spec/fields/merge.yaml, Unsettled; docs/spec/fields/log.yaml, Flipped
    pub(super) fn fields_answered(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        ordinal: u64,
        (row, after): (Row, Frontier),
        refusal: Option<crate::types::Rejection>,
        deferred: Option<&Deferred>,
    ) -> Result<(Option<CommitResult>, Vec<RetainedRevision>), StorageError> {
        let refused = refusal.is_some();
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let held = self
            .driver
            .keys(&mut |keys| keys.field_row_read(at, ordinal))?;
        let Some(Logged::Held(mine, second)) = held else {
            return Err(corrupt("a held row's entry names no held row"));
        };
        let (writer, counter) = (row.writer, row.counter);
        let same = mine.frontier == row.frontier && Op::bytes(&mine.ops) == Op::bytes(&row.ops);
        let (mut listed, mut flipped) = (None, Vec::new());
        if let (Some(rejection), Some(deferred)) = (refusal, deferred) {
            listed =
                self.fields_flip_archive(place, kind, &mine, deferred, rejection, &mut flipped)?;
            self.store()
                .flipped
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        if refused || !same {
            self.fields_replaced(
                place,
                (writer, counter),
                false,
                Some(&Logged::Held(mine, second)),
            )?;
        }
        let logged = if refused {
            Logged::Spent(writer, counter)
        } else {
            Logged::Settled(row, after)
        };
        let changed = self.driver.keys(&mut |keys| {
            keys.field_row_write(at, ordinal, &logged)?;
            keys.field_own_delete(at, &writer, counter)?;
            keys.field_shown_delete(at, &writer, counter)?;
            keys.field_deferred_delete(at, &writer, counter)?;
            keys.field_owed_delete(at, &writer, counter)
        })?;
        if changed {
            self.fields_owed_changed();
        }
        if self.fields_resident(at)? {
            self.fields_fold(place, kind, &mut |fold| {
                let Logged::Settled(row, _) = &logged else {
                    fold.replace(&writer, counter, None).map_err(engine)?;
                    return fold.spend(&writer, counter).map_err(engine);
                };
                if !same {
                    fold.replace(&writer, counter, Some(row)).map_err(engine)?;
                }
                fold.settle(&writer, counter, row.stamp).map_err(engine)
            })?;
        }
        self.fields_unreplaced(place)?;
        Ok((listed, flipped))
    }

    /// docs/spec/mutations/revisions.yaml, Denial
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn fields_flip_archive(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        row: &Row,
        deferred: &Deferred,
        rejection: crate::types::Rejection,
        flipped: &mut Vec<RetainedRevision>,
    ) -> Result<Option<CommitResult>, StorageError> {
        let (table, _, field) = place;
        if !self.doc_has(table, &place.1)? {
            return Ok(None);
        }
        let mut value = self.fields_seen(place, kind, row)?;
        let runtime = self.store().runtime(table)?;
        self.localize_ids(&runtime.def, field, &mut value)?;
        self.fields_refused_archive(
            place,
            stays(value),
            deferred,
            &crate::store::held::Archived::Refused(rejection, None),
            flipped,
        )
    }

    /// docs/spec/mutations/revisions.yaml, Denial
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(in crate::store) fn fields_refused_archive(
        &self,
        place: &FieldPlace,
        value: Option<Value>,
        deferred: &Deferred,
        archived: &crate::store::held::Archived,
        flipped: &mut Vec<RetainedRevision>,
    ) -> Result<Option<CommitResult>, StorageError> {
        let (table, id, field) = place;
        let doc = self.doc_before(table, id)?;
        let kept = if self.rev_refused_held(&deferred.mutation_id, table, id)? {
            self.rev_refused_value(&deferred.mutation_id, table, id)?
        } else {
            None
        };
        // docs/spec/mutations/revisions.yaml, Archive
        let whole = matches!(kept, Some(Value::Object(_)));
        let (mut object, created) = match (kept, &doc) {
            (Some(Value::Object(kept)), _) => (kept, doc.as_ref()),
            (_, Some(doc)) => (Object::clone(doc), Some(doc)),
            _ => return Ok(None),
        };
        let creation_time = match created.and_then(|doc| doc.get("_creationTime")) {
            Some(Value::Float64(time)) => *time,
            _ => match self.origin_removed(table, id)? {
                Some((Some(Value::Object(landed)), _)) => match landed.get("_creationTime") {
                    Some(Value::Float64(time)) => *time,
                    _ => 0.0,
                },
                _ => 0.0,
            },
        };
        object.remove("_id");
        object.remove("_creationTime");
        put_path(&mut object, field, value);
        let images = [crate::push::Image::Value {
            table: table.clone(),
            row_id: id.clone(),
            value: Value::Object(object),
            creation_time,
            collaborative: Vec::new(),
        }];
        let now = self.store().clock.lock().reading.now_ms();
        let retained: Vec<_> = self
            .archive_row_image(&deferred.mutation_id, images.first(), table, id, now)?
            .into_iter()
            .collect();
        let written = self
            .queued_written(&deferred.mutation_id)?
            .unwrap_or_default();
        let push = self.queued_push_held(&deferred.mutation_id)?;
        let archive = crate::store::revision::Archive {
            mutation_id: &deferred.mutation_id,
            time: deferred.time,
            left: &crate::store::revision::Left::default(),
            written: &crate::store::revision::Written::new(push.as_ref(), &written),
            whole,
            refused: match archived {
                crate::store::held::Archived::Refused(rejection, data) => Some(
                    crate::store::revision::Refused::of(*rejection, data.as_deref()),
                ),
                crate::store::held::Archived::Replaced => None,
            },
        };
        let listed = self.rev_list_archived(
            &archive,
            &crate::store::revision::Images::new(&images),
            &retained,
            now,
        )?;
        flipped.extend(retained);
        Ok(listed)
    }

    /// docs/spec/mutations/revisions.yaml, Shown
    fn fields_seen(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        row: &Row,
    ) -> Result<Value, StorageError> {
        if let Some(kept) = self.fields_kept(place, row)? {
            return Ok(kept);
        }
        self.fields_view(place, kind, row)?.map_err(engine)
    }

    pub(super) fn fields_kept(
        &self,
        place: &FieldPlace,
        row: &Row,
    ) -> Result<Option<Value>, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        self.driver
            .keys(&mut |keys| keys.field_shown_read(at, &row.writer, row.counter))
    }

    /// docs/spec/mutations/revisions.yaml, Shown
    pub(super) fn fields_view(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        row: &Row,
    ) -> Result<Result<Value, sequence::Error>, StorageError> {
        let mut seen = row.frontier.clone();
        seen.raise(row.writer, row.counter);
        self.fields_rendering();
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let replica = self.fields_replica()?;
        let own = replica.writer;
        let from = if own == Some(row.writer) {
            replica.base + row.counter
        } else {
            0
        };
        let reached = match own {
            Some(_) => !self
                .driver
                .keys(&mut |keys| keys.field_was_after(at, from, 1))?
                .is_empty(),
            None => false,
        };
        let (Some(own), true) = (own, reached) else {
            return self.fields_fold(place, kind, &mut |fold| Ok(fold.value(Some(&seen))));
        };
        let key = self.fields_key(place)?;
        let cached = self.store().fields.lock().shadows.remove(&key);
        let mut shadow = match cached {
            Some(shadow) if from > 0 && shadow.from <= from && from <= shadow.limit => shadow,
            _ => self.fields_shadow(at, kind, (own, replica.base), row, &seen)?,
        };
        let value = shadow.fold.value(Some(&seen));
        if from > 0 {
            self.store().fields.lock().shadows.insert(key, shadow);
        }
        Ok(value)
    }

    fn fields_shadow(
        &self,
        at: Place<'_>,
        kind: &Kind,
        (own, base): (Writer, u64),
        row: &Row,
        seen: &Frontier,
    ) -> Result<Shadow, StorageError> {
        let from = if row.writer == own {
            base + row.counter
        } else {
            0
        };
        let kept = self
            .driver
            .keys(&mut |keys| keys.field_was_after(at, from, usize::MAX))?;
        let limit = kept.first().map_or(from, |was| was.through);
        let cover = if from == 0 {
            seen.clone()
        } else {
            let served = self.driver.keys(&mut |keys| {
                keys.field_own_after(at, &own, row.counter.saturating_sub(1), usize::MAX)
            })?;
            let last = served
                .into_iter()
                .take_while(|(counter, _)| base + *counter <= limit)
                .last();
            let held = match last {
                Some((counter, ordinal)) => {
                    match kept
                        .iter()
                        .find(|was| was.writer == own && was.counter == counter)
                        .and_then(|was| was.version.clone())
                    {
                        Some(version) => Some(version),
                        None => self
                            .driver
                            .keys(&mut |keys| keys.field_row_read(at, ordinal))?,
                    }
                }
                None => None,
            };
            match held {
                Some(Logged::Held(last, _)) => {
                    let mut cover = last.frontier;
                    cover.raise(last.writer, last.counter);
                    cover
                }
                _ => seen.clone(),
            }
        };
        let mut versions: FxHashMap<(Writer, u64), Option<Logged>> = FxHashMap::default();
        for was in kept {
            versions
                .entry((was.writer, was.counter))
                .or_insert(was.version);
        }
        let named = |writer: &Writer, counter: u64| cover.get(writer) >= counter;
        // docs/spec/mutations/revisions.yaml, Shown; docs/spec/fields/merge.yaml, Ready
        let pending = versions
            .iter()
            .filter(|((writer, counter), version)| {
                *writer == own
                    && named(writer, *counter)
                    && matches!(version, Some(Logged::Held(_, _)))
            })
            .map(|((_, counter), _)| *counter)
            .min();
        let versions = std::cell::RefCell::new(versions);
        let fold = self.fields_build(
            at,
            kind,
            &mut |logged| {
                let (writer, counter) = logged.dot();
                if !named(&writer, counter) {
                    return None;
                }
                let logged = versions
                    .borrow_mut()
                    .remove(&(writer, counter))
                    .unwrap_or(Some(logged));
                match logged {
                    Some(Logged::Settled(mut row, _))
                        if row.writer == own
                            && pending.is_some_and(|pending| row.counter > pending) =>
                    {
                        row.stamp = PENDING;
                        Some(Logged::Held(row, Second::Same))
                    }
                    Some(Logged::Settled(row, after)) if !after.entries().is_empty() => Some(
                        Logged::Settled(row, Frontier::meet(&[after, cover.clone()])),
                    ),
                    logged => logged,
                }
            },
            &mut || {
                versions
                    .borrow_mut()
                    .drain()
                    .filter(|((writer, counter), _)| named(writer, *counter))
                    .filter_map(|(_, version)| version)
                    .collect()
            },
        )?;
        Ok(Shadow { from, limit, fold })
    }

    pub(in crate::store) fn fields_settle(
        &self,
        (mutation_id, push): (&str, &crate::push::PushView<'_>),
        resolved: &SettledRows,
        flips: &mut Vec<RetainedRevision>,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let Some(writer) = self.fields_pushed(push.commit_seq)? else {
            return Ok(Vec::new());
        };
        let mut places = Vec::with_capacity(push.fields.len());
        let moved =
            self.fields_answer((writer, (mutation_id, push)), resolved, flips, &mut places)?;
        self.fields_answering((writer, push.counter + 1), &places)?;
        self.store()
            .fields
            .lock()
            .changed
            .extend(places.iter().cloned());
        self.fields_settled();
        Ok(moved)
    }

    fn fields_answer(
        &self,
        (writer, (mutation_id, push)): (Writer, (&str, &crate::push::PushView<'_>)),
        resolved: &SettledRows,
        flips: &mut Vec<RetainedRevision>,
        places: &mut Vec<FieldPlace>,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let identity = self.fields_identity();
        let dot = push.counter + 1;
        let reclaimed = matches!(
            resolved,
            SettledRows::Refused {
                reclaimed: true,
                ..
            }
        );
        let mut moved = Vec::new();
        let mut spent = FxHashSet::default();
        for wrote in &push.fields {
            let row = wrote.row_id.clone();
            let place = (wrote.table.to_owned(), row, wrote.field.to_owned());
            places.push(place.clone());
            let at = at_place(&identity, &place);
            let Some(mut meta) = self.driver.keys(&mut |keys| keys.field_meta_read(at))? else {
                continue;
            };
            let Some(ordinal) = self
                .driver
                .keys(&mut |keys| keys.field_own_read(at, &writer, dot))?
            else {
                continue;
            };
            let reference = crate::store::reference(&place.0, &place.1, &place.2);
            // docs/spec/fields/merge.yaml, Answered
            let refused = match resolved {
                SettledRows::Stamped { refused, .. } => {
                    refused.contains(&reference).then_some(true)
                }
                SettledRows::Refused { .. } => Some(false),
            };
            let deferred = Deferred {
                mutation_id: mutation_id.to_owned(),
                time: push.mutation_time,
            };
            match refused {
                None => {
                    self.fields_deferred(at, &writer, dot, &deferred)?;
                }
                Some(flipped) => {
                    let kind = self.fields_kind(&place.0, &place.2)?;
                    let held = self
                        .driver
                        .keys(&mut |keys| keys.field_row_read(at, ordinal))?;
                    if !reclaimed && let Some(Logged::Held(mine, _)) = &held {
                        meta.unlog(mine.writer, mine.counter, mine.frontier.get(&mine.writer));
                    }
                    if flipped && let Some(Logged::Held(mine, _)) = &held {
                        moved.extend(self.fields_flip_archive(
                            &place,
                            &kind,
                            mine,
                            &deferred,
                            crate::types::Rejection::Rejected,
                            flips,
                        )?);
                        self.store()
                            .flipped
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    self.fields_replaced(&place, (writer, dot), false, held.as_ref())?;
                    if reclaimed {
                        self.fields_reclaim(&place, &kind, &mut meta, wrote.row, (&writer, dot))?;
                    }
                    self.driver.keys(&mut |keys| {
                        if reclaimed {
                            keys.field_row_delete(at, ordinal)?;
                            keys.field_meta_write(at, &meta)?;
                        } else {
                            keys.field_row_write(at, ordinal, &Logged::Spent(writer, dot))?;
                        }
                        keys.field_own_delete(at, &writer, dot)?;
                        keys.field_shown_delete(at, &writer, dot)
                    })?;
                    if !reclaimed {
                        meta.spent.push((writer, dot, ordinal));
                        self.fields_unstood(at, &mut meta, (&writer, dot))?;
                        self.driver
                            .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
                    }
                    spent.insert((place.0.clone(), place.1.clone()));
                    if self.fields_resident(at)? {
                        self.fields_fold(&place, &kind, &mut |fold| {
                            fold.replace(&writer, dot, None).map_err(engine)?;
                            if reclaimed {
                                return Ok(());
                            }
                            fold.spend(&writer, dot).map_err(engine)
                        })?;
                    }
                    self.fields_unreplaced(&place)?;
                    moved.extend(self.fields_render(&place, &kind)?);
                }
            }
        }
        for (table, row) in &spent {
            self.fields_unfollow(table, row)?;
        }
        Ok(moved)
    }

    /// docs/spec/sync/reclaim.yaml, Reclaimed
    fn fields_reclaim(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        meta: &mut Meta,
        wrote: &[u8],
        (writer, dot): (&Writer, u64),
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let row = Row::decode(wrote).map_err(|_| corrupt("a queued row"))?;
        let first = meta.stood(writer).is_none();
        if first {
            meta.stood.push((*writer, row.frontier.get(writer)));
            let above = self
                .driver
                .keys(&mut |keys| keys.field_own_after(at, writer, dot, usize::MAX))?;
            self.fields_keep(place, kind, writer, &above)?;
        }
        self.fields_unstood(at, meta, (writer, dot))
    }

    /// docs/spec/sync/reclaim.yaml, Reclaimed
    pub(super) fn fields_unstood(
        &self,
        at: Place<'_>,
        meta: &mut Meta,
        (writer, leaving): (&Writer, u64),
    ) -> Result<(), StorageError> {
        let Some(stood) = meta.stood(writer) else {
            return Ok(());
        };
        let above = self
            .driver
            .keys(&mut |keys| keys.field_own_after(at, writer, stood, 2))?;
        if above.iter().all(|(counter, _)| *counter == leaving) {
            meta.stood.retain(|(by, _)| by != writer);
            meta.known = view(&meta.known, *writer, stood.max(meta.filed(writer)));
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Reclaimed
    fn fields_keep(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        writer: &Writer,
        above: &[(u64, u64)],
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        for (counter, ordinal) in above {
            let Some(Logged::Held(row, _)) = self
                .driver
                .keys(&mut |keys| keys.field_row_read(at, *ordinal))?
            else {
                return Err(corrupt("a held row's entry names no held row"));
            };
            let Some(record) = self.fields_record(writer, *counter)? else {
                continue;
            };
            let value = self.fields_image(place, kind, &row)?;
            let Some(mut push) = self.queued_push_held(&record.mutation_id)? else {
                continue;
            };
            for wrote in push.fields.clone() {
                if wrote.table == place.0 && wrote.field == place.2 && wrote.row_id == place.1 {
                    let named = (wrote.table, wrote.row_id, wrote.field);
                    self.fields_show(&mut push.after_images, &named, value.clone())?;
                }
            }
            self.queued_push_held_write(&record.mutation_id, &push)?;
        }
        Ok(())
    }
}
