//! docs/spec/fields/log.yaml

use rustc_hash::FxHashSet;
use sequence::fold::{Fold, Frontier, Row};
use sequence::{Kind, SAFE, Step, Writer};
use value::Value;

use super::faults::{corrupt, exhausted, too_large, unclaimed};
use super::parked::{Parked, declared};
use super::places::at_place;
use super::values::digest_of;
use crate::data::at_path;
use crate::error::StorageError;
use crate::fields::{Deferred, Logged, Meta, Names, engine};
use crate::keyspace::fields::{FieldPlace, Place};
use crate::store::Txn;
use crate::types::{FieldWrite, RowKey};

#[derive(Default)]
pub(in crate::store) struct Authored {
    pub(in crate::store) counter: u64,
    pub(in crate::store) clock: i64,
    pub(in crate::store) minted: i64,
    pub(in crate::store) fields: Vec<crate::push::FieldRow>,
    pub(in crate::store) named: Vec<(String, String, String)>,
    pub(in crate::store) shown: Vec<(FieldPlace, Value)>,
    /// docs/spec/fields/kinds.yaml, Opaque
    pub(in crate::store) rendered: Vec<(FieldPlace, Value)>,
}

pub(super) fn minted(dot: u64, first: u64, clock: u64) -> Result<(u64, u64), StorageError> {
    if dot > SAFE || first.max(clock.saturating_sub(1)) > SAFE {
        return Err(exhausted());
    }
    Ok((dot, clock))
}

pub(super) fn counted(commands: usize, ops: usize) -> Result<usize, StorageError> {
    let commands = commands + ops;
    if commands > value::Limits::RECORD_COMMANDS {
        return Err(StorageError::crowded());
    }
    Ok(commands)
}

pub(super) fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

pub(super) fn wire(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(super) type Owned = Option<(u64, Option<Deferred>)>;

/// docs/spec/fields/ids.yaml, Prefix; docs/spec/fields/log.yaml, Dot
pub(in crate::store) type Minted = (crate::fields::Replica, Writer);

impl Txn<'_> {
    pub(super) fn fields_written(
        &self,
        identity: &str,
        write: FieldWrite,
        fresh: &FxHashSet<&RowKey>,
    ) -> Result<(FieldPlace, Value, Option<Meta>, bool), StorageError> {
        let FieldWrite { row, field, value } = write;
        if let Some(refusal) = value::Large::refusal(value.size()) {
            return Err(too_large(refusal));
        }
        let inserted = fresh.contains(&row);
        let place = (row.table, row.document_id, field);
        let stored = self
            .driver
            .keys(&mut |keys| keys.field_meta_read(at_place(identity, &place)))?;
        Ok((place, value, stored, inserted))
    }

    pub(crate) fn fields_kind(&self, table: &str, field: &str) -> Result<Kind, StorageError> {
        let runtime = self.store().runtime(table)?;
        runtime
            .def
            .merge_fields
            .iter()
            .position(|def| def.field == field)
            .and_then(|at| runtime.kinds.get(at).cloned())
            .ok_or_else(|| {
                StorageError::InvalidArgument(format!(
                    "{table}.{field}: the schema declares no collaborative kind for it"
                ))
            })
    }

    pub(crate) fn fields_forget(&self) {
        self.store().fields.lock().clear();
    }

    /// docs/spec/storage/fields/cost.md, Reopen
    pub(super) fn fields_fold<T>(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        work: &mut dyn FnMut(&mut Fold) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let identity = self.fields_identity();
        let at = Place {
            identity: &identity,
            table: &place.0,
            row: &place.1,
            field: &place.2,
        };
        let key = self.driver.keys(&mut |keys| {
            Ok(keys
                .place(crate::keyspace::table::Table::FieldMeta, at)?
                .into_bytes())
        })?;
        let held = self.store().fields.lock().folds.remove(&key);
        let mut resident = if let Some(resident) = held {
            resident
        } else {
            let replays = &self.store().replayed;
            self.fields_build(
                at,
                kind,
                &mut |logged| {
                    replays.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    Some(logged)
                },
                &mut Vec::new,
            )?
        };
        let answer = work(&mut resident)?;
        self.store().fields.lock().put(key, resident);
        Ok(answer)
    }

    pub(super) fn fields_build(
        &self,
        at: Place<'_>,
        kind: &Kind,
        each: &mut dyn FnMut(Logged) -> Option<Logged>,
        rest: &mut dyn FnMut() -> Vec<Logged>,
    ) -> Result<Fold, StorageError> {
        let (_, reader) = self.fields_writer()?;
        let mut fold = Fold::new(kind.clone(), Fold::TOP);
        let (mut parked, mut held) = (Parked::default(), Vec::new());
        self.driver.keys(&mut |keys| {
            keys.field_rows(at, &mut |logged| match each(logged) {
                Some(logged @ Logged::Held(_, _)) => {
                    held.push(logged);
                    Ok(())
                }
                Some(logged) => parked.offer(&mut fold, logged, &reader),
                None => Ok(()),
            })
        })?;
        held.extend(rest());
        parked.drain(&mut fold, &reader)?;
        for logged in held {
            parked.offer(&mut fold, logged, &reader)?;
        }
        parked.drain(&mut fold, &reader)?;
        let store = self.store();
        let relaxed = std::sync::atomic::Ordering::Relaxed;
        store.retried.fetch_add(parked.retried, relaxed);
        store.walked.fetch_add(parked.walked, relaxed);
        if !parked.behind.is_empty() {
            return Err(corrupt("a field's row before a row its frontier names"));
        }
        fold.refold().map_err(engine)?;
        Ok(fold)
    }

    pub(super) fn fields_key(&self, place: &FieldPlace) -> Result<Vec<u8>, StorageError> {
        let identity = self.fields_identity();
        self.driver.keys(&mut |keys| {
            Ok(keys
                .place(
                    crate::keyspace::table::Table::FieldMeta,
                    at_place(&identity, place),
                )?
                .into_bytes())
        })
    }

    /// docs/spec/storage/fields/cost.md, Resident
    pub(super) fn fields_wrote(&self) {
        let leaving: Vec<Vec<u8>> = {
            let mut residents = self.store().fields.lock();
            let touched = std::mem::take(&mut residents.touched);
            if touched.is_empty() {
                return;
            }
            let written = std::mem::replace(&mut residents.written, touched);
            written
                .into_iter()
                .filter(|key| !residents.working(key))
                .collect()
        };
        self.fields_leaving(&leaving);
    }

    /// docs/spec/fields/log.yaml, Dot, Born; docs/spec/fields/disclosure.yaml, Absent
    #[expect(
        clippy::too_many_lines,
        reason = "one record's fields, each authored in the order the commit wrote them"
    )]
    pub(in crate::store) fn fields_commit(
        &self,
        (mutation_id, (mut replica, own)): (&str, Minted),
        fresh: &[RowKey],
        absent: &[bool],
        held: &[Option<Value>],
        edits: Vec<FieldWrite>,
        (client, claim): (
            Option<(crate::Handed, &Value)>,
            Option<&crate::outbox::Claim>,
        ),
    ) -> Result<Authored, StorageError> {
        let identity = self.fields_identity();
        // docs/spec/storage/outbox.md, Claim, Reconcile
        let (writer, counter, first) = match claim {
            Some(claim) => (
                crate::Replica {
                    id: claim.writer,
                    key: claim.key,
                }
                .writer(),
                claim.counter,
                u64::try_from(claim.clock).map_err(|_| unclaimed())?,
            ),
            None => (own, replica.next, replica.clock),
        };
        let dot = counter + 1;
        let mut clock = first;
        let mut commands = 0;
        let fresh: FxHashSet<&RowKey> = fresh.iter().collect();
        let mut fields = Vec::with_capacity(edits.len());
        let mut named = Vec::with_capacity(edits.len());
        let mut unshown = Vec::new();
        let mut rendered = Vec::new();
        for ((write, absent), base) in edits.into_iter().zip(absent).zip(held) {
            let (place, value, stored, inserted) = self.fields_written(&identity, write, &fresh)?;
            let at = at_place(&identity, &place);
            let starts = stored.is_none() && (*absent || inserted);
            if starts && matches!(value, Value::Null) {
                continue;
            }
            named.push(place.clone());
            if starts && inserted {
                rendered.extend(self.fields_born(&place, &value, &mut replica)?);
                continue;
            }
            let mut meta = match stored {
                Some(meta) if meta.landed() => meta,
                None if starts => Meta {
                    ground: crate::fields::Ground::Landed,
                    ..Meta::default()
                },
                stored => {
                    let Some((next, ops)) = self.fields_typed(
                        &place,
                        stored,
                        base.as_ref(),
                        &value,
                        (&writer, dot),
                        (mutation_id, first, clock),
                    )?
                    else {
                        unshown.push((place, value));
                        continue;
                    };
                    clock = next;
                    commands = counted(commands, ops)?;
                    rendered.extend(self.fields_typed_render(place, &value)?);
                    continue;
                }
            };
            let kind = self.fields_kind(&place.0, &place.2)?;
            // docs/spec/fields/merge.yaml, Frontier
            let own = meta.known.get(&writer);
            let (argument, handed) = declared(client, &value, meta.shown)
                .ok_or_else(|| crate::store::held::rewound(&place.0, &place.1, &place.2))?;
            // docs/spec/fields/log.yaml, Unrendered; docs/spec/sync/reclaim.yaml, Fresh
            let shown = match &meta.rendered {
                Some(stood) => {
                    let mut shown = stood.clone();
                    for mine in self.replica_writers()? {
                        shown.raise(mine, meta.known.get(&mine));
                    }
                    Some(shown)
                }
                None => None,
            };
            let ((row, second), based) = self.fields_landed_row(
                &place,
                &kind,
                (&writer, own, dot),
                clock,
                &value,
                (&meta, handed, shown.as_ref()),
            )?;
            commands = counted(commands, row.ops.len())?;
            clock += row.ops.iter().map(sequence::fold::Op::minted).sum::<u64>();
            let ordinal = meta.next;
            meta.next += 1;
            meta.known.raise(writer, dot);
            replica.landed += 1;
            meta.shown = replica.landed;
            let bytes = row.encode();
            self.driver.keys(&mut |keys| {
                keys.field_row_file(
                    at,
                    ordinal,
                    replica.landed,
                    &Logged::Held(row.clone(), second.clone()),
                )?;
                keys.field_own_write(at, &writer, dot, ordinal)?;
                keys.field_meta_write(at, &meta)
            })?;
            // docs/spec/sync/pages.yaml, Closed
            self.store().fields.lock().changed.insert(place.clone());
            let written = shown.map(|mut written| {
                written.raise(writer, dot);
                written
            });
            rendered.extend(self.fields_landed_render(
                &place,
                &kind,
                &value,
                (based, written.as_ref()),
            )?);
            let (table, row_id, field) = place;
            let digest = digest_of(&value);
            fields.push(crate::push::FieldRow {
                table,
                row_id,
                field,
                row: bytes,
                digest,
                argument,
                delta: second.encode(&row),
            });
        }
        let (next, after) = minted(dot, first, clock)?;
        if writer == own {
            replica.next = replica.next.max(next);
            replica.clock = replica.clock.max(after);
        }
        self.fields_replica_write(&replica)?;
        self.fields_wrote();
        let (clock, minted) = match claim {
            Some(claim) => (claim.clock, claim.minted),
            None => (wire(first), wire(clock - first)),
        };
        Ok(Authored {
            counter,
            clock,
            minted,
            fields,
            named,
            shown: unshown,
            rendered,
        })
    }

    /// docs/spec/fields/log.yaml, Born, Seeded, Stated; docs/spec/fields/merge.yaml, Assigned
    #[inline(never)]
    fn fields_born(
        &self,
        place: &FieldPlace,
        value: &Value,
        replica: &mut crate::fields::Replica,
    ) -> Result<Option<(FieldPlace, Value)>, StorageError> {
        let kind = &self.fields_kind(&place.0, &place.2)?;
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let deployment = Writer::deployment();
        let mut fold = Fold::new(kind.clone(), Fold::TOP);
        let frontier = fold.frontier();
        let ops = fold
            .write(None, (&deployment, 1), (&deployment, 1), value)
            .map_err(engine)?;
        let mut meta = Meta {
            ground: crate::fields::Ground::Landed,
            ..Meta::default()
        };
        if !ops.iter().any(|op| !Step::present(&op.path)) {
            self.driver
                .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
            return self.fields_landed_render(place, kind, value, (false, None));
        }
        fold.settle(&deployment, 1, 1).map_err(engine)?;
        // docs/spec/fields/merge.yaml, Assigned
        let shown = if Names::unnamed(kind, value) {
            Some(fold.value(None).map_err(engine)?)
        } else {
            None
        };
        let key = self.fields_key(place)?;
        self.store().fields.lock().put(key, fold);
        let row = Row {
            writer: deployment,
            counter: 1,
            stamp: 1,
            frontier,
            ops,
        };
        meta.next = 1;
        meta.known.raise(deployment, 1);
        replica.landed += 1;
        meta.shown = replica.landed;
        meta.seed = Some(self.fields_proved(place, shown.unwrap_or_else(|| value.clone()))?);
        let logged = Logged::Settled(row, Frontier::default());
        self.driver.keys(&mut |keys| {
            keys.field_row_file(at, 0, replica.landed, &logged)?;
            keys.field_meta_write(at, &meta)
        })?;
        self.fields_flipped(place)?;
        self.fields_landed_render(place, kind, value, (false, None))
    }

    /// docs/spec/fields/log.yaml, Born
    pub(crate) fn fields_seeded(&self, place: &FieldPlace) -> Result<Option<String>, StorageError> {
        let identity = self.fields_identity();
        Ok(self
            .driver
            .keys(&mut |keys| keys.field_meta_read(at_place(&identity, place)))?
            .and_then(|meta| meta.seed))
    }

    /// docs/spec/fields/log.yaml, Born
    pub(super) fn fields_sown(&self, at: Place<'_>, row: &Row) -> Result<bool, StorageError> {
        let laid = self.driver.keys(&mut |keys| keys.field_row_read(at, 0))?;
        Ok(
            matches!(laid, Some(Logged::Settled(seed, _)) if seed.writer == row.writer
            && seed.counter == row.counter
            && seed.ops == row.ops),
        )
    }

    /// docs/spec/fields/log.yaml, Born
    pub(super) fn fields_unsown(&self, place: &FieldPlace) -> Result<(), StorageError> {
        for mutation_id in self.fields_queued()? {
            let Some(mut push) = self.queued_push_held(&mutation_id)? else {
                continue;
            };
            let before = push.fields.len();
            let mut kept = Vec::with_capacity(before);
            for wrote in push.fields {
                if wrote.table != place.0 || wrote.row_id != place.1 || wrote.field != place.2 {
                    kept.push(wrote);
                }
            }
            push.fields = kept;
            if push.fields.len() != before {
                self.queued_push_held_write(&mutation_id, &push)?;
            }
        }
        self.fields_let_go(place)
    }

    /// docs/spec/fields/log.yaml, Unrendered
    pub(super) fn fields_document(
        &self,
        place: &FieldPlace,
    ) -> Result<Option<Value>, StorageError> {
        let Some(doc) = self.doc_before(&place.0, &place.1)? else {
            return Ok(None);
        };
        let Some(value) = at_path(&doc, &place.2).cloned() else {
            return Ok(None);
        };
        let runtime = self.store().runtime(&place.0)?;
        self.lineage(&runtime, &place.2, value).map(Some)
    }
}
