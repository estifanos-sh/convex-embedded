//! docs/spec/fields/log.yaml

use sequence::fold::{Fold, Frontier, PENDING, Row, Second};
use sequence::{Kind, Writer};
use value::Value;

use super::commit::{Owned, count};
use super::places::{at_place, local_place};
use super::values::{digest_of, empty, seeds, stays};
use crate::data::put_path;
use crate::error::StorageError;
use crate::fields::{Grant, Logged, Meta, Names, Typed, Unlanded, engine};
use crate::keyspace::fields::{FieldPlace, Place};
use crate::store::Txn;

pub(super) struct Stop {
    pub(super) at: Option<u64>,
    pub(super) owned: Vec<Option<Owned>>,
    pub(super) stall: Option<usize>,
}

impl Txn<'_> {
    /// docs/spec/fields/log.yaml, Unlanded, Planted
    #[inline(never)]
    pub(super) fn fields_typed(
        &self,
        place: &FieldPlace,
        stored: Option<Meta>,
        base: Option<&Value>,
        value: &Value,
        dot: (&Writer, u64),
        (mutation_id, first, clock): (&str, u64, u64),
    ) -> Result<Option<(u64, usize)>, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let followed = stored.is_some();
        let mut meta = stored.unwrap_or_default();
        let kind = self.fields_kind(&place.0, &place.2)?;
        let local = local_place(place);
        let there = at_place(&identity, &local);
        if meta.unlanded().is_none() {
            let Some(base) = base else {
                if followed {
                    self.fields_let_go(place)?;
                }
                return Ok(None);
            };
            let Some((cap, up_to)) = self.fields_grant(&place.0, &place.1, &place.2)? else {
                return Ok(None);
            };
            let mut next = 0;
            let mut digest = self.fields_proved(place, base.clone())?;
            let stripped = Names::stripped(&kind, base);
            match seeds(&kind, &stripped)? {
                None => return Ok(None),
                Some(true) => {
                    let deployment = Writer::deployment();
                    let mut row = self.fields_local_row(
                        &local,
                        &kind,
                        (&deployment, 1),
                        (&deployment, 1),
                        &stripped,
                    )?;
                    row.stamp = 1;
                    self.fields_rendering();
                    let shown = self.fields_fold(&local, &kind, &mut |fold| {
                        fold.settle(&deployment, 1, 1).map_err(engine)?;
                        fold.value(None).map_err(engine)
                    })?;
                    let names = Names::new(&kind, base, &shown);
                    self.driver.keys(&mut |keys| {
                        keys.field_row_write(
                            there,
                            0,
                            &Logged::Settled(row.clone(), Frontier::default()),
                        )?;
                        if names.is_empty() {
                            return Ok(());
                        }
                        keys.field_names_write(there, &names)
                    })?;
                    next = 1;
                }
                Some(false) => digest = digest_of(&empty(&kind)?),
            }
            meta.ground = crate::fields::Ground::Unlanded(Unlanded {
                base: digest,
                opened: false,
                grant: Grant { cap, up_to },
                next,
            });
            self.store().fields.lock().changed.insert(place.clone());
        }
        let names = self.driver.keys(&mut |keys| keys.field_names_read(there))?;
        let digest = digest_of(value);
        let Some(value) = names.local(&kind, *dot.0, value) else {
            self.fields_let_go(place)?;
            return Ok(None);
        };
        let row = self.fields_local_row(&local, &kind, dot, (dot.0, clock), &value)?;
        let minted = row.ops.iter().map(sequence::fold::Op::minted).sum::<u64>();
        let Some(unlanded) = meta.unlanded_mut() else {
            return Ok(None);
        };
        let ordinal = unlanded.next;
        unlanded.next += 1;
        let typed = Typed {
            mutation_id: mutation_id.to_owned(),
            offset: clock - first,
            digest,
        };
        self.driver.keys(&mut |keys| {
            keys.field_row_write(there, ordinal, &Logged::Held(row.clone(), Second::Same))?;
            keys.field_typed_write(there, ordinal, &typed)?;
            keys.field_meta_write(at, &meta)
        })?;
        Ok(Some((clock + minted, row.ops.len())))
    }

    fn fields_local_row(
        &self,
        local: &FieldPlace,
        kind: &Kind,
        dot: (&Writer, u64),
        mint: (&Writer, u64),
        value: &Value,
    ) -> Result<Row, StorageError> {
        self.fields_fold(local, kind, &mut |fold| {
            let frontier = fold.frontier();
            let ops = fold.write(None, dot, mint, value).map_err(engine)?;
            Ok(Row {
                writer: *dot.0,
                counter: dot.1,
                stamp: PENDING,
                frontier,
                ops,
            })
        })
    }

    /// docs/spec/fields/log.yaml, Landed
    fn fields_stand(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        base: &str,
    ) -> Result<Option<Frontier>, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        self.fields_rendering();
        let (value, frontier) = self.fields_fold(place, kind, &mut |fold| {
            Ok((fold.value(None).map_err(engine)?, fold.frontier()))
        })?;
        if self.fields_proved(place, value)? == base {
            return Ok(Some(frontier));
        }
        let mut first = None;
        self.driver.keys(&mut |keys| {
            keys.field_rows(at, &mut |logged| {
                if first.is_none()
                    && let Logged::Settled(row, _) = logged
                {
                    first = Some((row.writer, row.counter));
                }
                Ok(())
            })
        })?;
        let Some((writer, counter)) = first else {
            return Ok(None);
        };
        if writer != Writer::deployment() {
            return Ok(None);
        }
        let seed = Frontier::new(vec![(writer, counter)]);
        self.fields_rendering();
        let seeded = self.fields_fold(place, kind, &mut |fold| {
            fold.value(Some(&seed)).map_err(engine)
        })?;
        Ok((self.fields_proved(place, seeded)? == base).then_some(seed))
    }

    /// docs/spec/fields/log.yaml, Landed
    pub(super) fn fields_proved(
        &self,
        place: &FieldPlace,
        mut value: Value,
    ) -> Result<String, StorageError> {
        let runtime = self.store().runtime(&place.0)?;
        self.localize_ids(&runtime.def, &place.2, &mut value)?;
        Ok(digest_of(&value))
    }

    /// docs/spec/fields/log.yaml, Landed
    pub(super) fn fields_compile(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        meta: &mut Meta,
        unlanded: Option<Unlanded>,
        unprinted: &mut Vec<(String, [u8; 8])>,
    ) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let local = local_place(place);
        let there = at_place(&identity, &local);
        let Some(unlanded) = unlanded else {
            return Ok(true);
        };
        let Some(stand) = self.fields_stand(place, kind, &unlanded.base)? else {
            self.fields_let_go(place)?;
            self.fields_spend(place, &unlanded.grant, unprinted)?;
            return Ok(false);
        };
        let writer = self.fields_writer()?.1;
        let rows = self.fields_local_rows(there)?;
        let runtime = self.store().runtime(&place.0)?;
        let mut frontier = stand;
        let compiled =
            self.fields_shadows(there, kind, rows, &mut |row, typed, mut push, value| {
                let value = self.lineage(&runtime, &place.2, value)?;
                let dot = push.counter + 1;
                let mint = count(push.clock) + typed.offset;
                let reserved = row.ops.iter().map(sequence::fold::Op::minted).sum::<u64>();
                let (authored, second) = self.fields_fold(place, kind, &mut |fold| {
                    let ops = fold
                        .rewrite(
                            Some(&frontier),
                            (&writer, dot),
                            (&writer, mint),
                            reserved,
                            &value,
                        )
                        .map_err(engine)?;
                    let authored = Row {
                        writer,
                        counter: dot,
                        stamp: PENDING,
                        frontier: frontier.clone(),
                        ops,
                    };
                    let second = Self::fields_second(fold, meta, &authored)?;
                    Ok((authored, second))
                })?;
                if authored
                    .ops
                    .iter()
                    .map(sequence::fold::Op::minted)
                    .sum::<u64>()
                    != reserved
                {
                    self.fields_let_go(place)?;
                    return Ok(false);
                }
                frontier.raise(writer, dot);
                let number = meta.next;
                meta.next += 1;
                meta.known.raise(writer, dot);
                self.driver.keys(&mut |keys| {
                    keys.field_row_write(
                        at,
                        number,
                        &Logged::Held(authored.clone(), second.clone()),
                    )?;
                    keys.field_own_write(at, &writer, dot, number)
                })?;
                self.fields_flipped(place)?;
                let argument = argument(&push.args, &|arg| digest_of(arg) == typed.digest);
                push.fields.push(crate::push::FieldRow {
                    table: place.0.clone(),
                    row_id: place.1.clone(),
                    field: place.2.clone(),
                    row: authored.encode(),
                    digest: typed.digest,
                    argument,
                    delta: second.encode(&authored),
                });
                self.queued_push_held_write(&typed.mutation_id, &push)?;
                Ok(true)
            })?;
        if !compiled {
            return Ok(false);
        }
        self.fields_forget_local(&local)?;
        Ok(true)
    }

    fn fields_local_rows(&self, there: Place<'_>) -> Result<Vec<Logged>, StorageError> {
        let mut rows = Vec::new();
        self.driver.keys(&mut |keys| {
            keys.field_rows(there, &mut |logged| {
                rows.push(logged);
                Ok(())
            })
        })?;
        Ok(rows)
    }

    /// docs/spec/fields/log.yaml, Lapsed; docs/spec/mutations/revisions.yaml, Named
    fn fields_shadows(
        &self,
        there: Place<'_>,
        kind: &Kind,
        rows: Vec<Logged>,
        each: &mut dyn FnMut(Row, Typed, crate::push::Push, Value) -> Result<bool, StorageError>,
    ) -> Result<bool, StorageError> {
        let names = self.driver.keys(&mut |keys| keys.field_names_read(there))?;
        let mut shadow = Fold::new(kind.clone(), Fold::TOP);
        for (ordinal, logged) in (0_u64..).zip(rows) {
            let Some(row) = Self::shadowed(&mut shadow, logged)? else {
                continue;
            };
            let Some(typed) = self
                .driver
                .keys(&mut |keys| keys.field_typed_read(there, ordinal))?
            else {
                continue;
            };
            let Some(push) = self.queued_push_held(&typed.mutation_id)? else {
                continue;
            };
            self.fields_rendering();
            let mut value = shadow.value(None).map_err(engine)?;
            names.real(kind, &mut value);
            if !each(row, typed, push, value)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// docs/spec/fields/log.yaml, Unlanded
    pub(super) fn fields_typed_last(
        &self,
        place: &FieldPlace,
    ) -> Result<Option<Value>, StorageError> {
        let identity = self.fields_identity();
        let local = local_place(place);
        let there = at_place(&identity, &local);
        let mut rows = self.fields_local_rows(there)?;
        while let Some(last) = rows.len().checked_sub(1) {
            if matches!(rows[last], Logged::Held(_, _))
                && let Some(typed) = self
                    .driver
                    .keys(&mut |keys| keys.field_typed_read(there, last as u64))?
                && self.queued_push_stands(&typed.mutation_id)?
            {
                break;
            }
            rows.pop();
        }
        if rows.is_empty() {
            return Ok(None);
        }
        let kind = self.fields_kind(&place.0, &place.2)?;
        let mut shadow = Fold::new(kind.clone(), Fold::TOP);
        for logged in rows {
            Self::shadowed(&mut shadow, logged)?;
        }
        self.fields_rendering();
        let mut value = shadow.value(None).map_err(engine)?;
        self.driver
            .keys(&mut |keys| keys.field_names_read(there))?
            .real(&kind, &mut value);
        let runtime = self.store().runtime(&place.0)?;
        self.localize_ids(&runtime.def, &place.2, &mut value)?;
        Ok(Some(value))
    }

    fn shadowed(shadow: &mut Fold, logged: Logged) -> Result<Option<Row>, StorageError> {
        match logged {
            Logged::Held(row, _) => {
                shadow.hold(&row).map_err(engine)?;
                Ok(Some(row))
            }
            Logged::Settled(row, _) => {
                shadow.apply(&row).map_err(engine)?;
                Ok(None)
            }
            Logged::Spent(..) => Ok(None),
        }
    }

    fn fields_forget_local(&self, local: &FieldPlace) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let there = at_place(&identity, local);
        let key = self.driver.keys(&mut |keys| {
            let key = keys
                .place(crate::keyspace::table::Table::FieldMeta, there)?
                .into_bytes();
            keys.field_forget(there)?;
            Ok(key)
        })?;
        self.store().fields.lock().leave(&key);
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Lapsed
    pub(crate) fn fields_let_go(&self, place: &FieldPlace) -> Result<(), StorageError> {
        self.fields_shown(place)?;
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let key = self.driver.keys(&mut |keys| {
            let key = keys
                .place(crate::keyspace::table::Table::FieldMeta, at)?
                .into_bytes();
            keys.field_forget(at)?;
            Ok(key)
        })?;
        {
            let mut residents = self.store().fields.lock();
            residents.leave(&key);
            residents.left.insert(place.clone());
        }
        self.fields_forget_local(&local_place(place))?;
        self.store()
            .let_go
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Lapsed; docs/spec/sync/pages.yaml, Rewritten
    pub(super) fn fields_spend(
        &self,
        place: &FieldPlace,
        stood: &Grant,
        unprinted: &mut Vec<(String, [u8; 8])>,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let spent = self
            .driver
            .keys(&mut |keys| match keys.field_grant_read(at)? {
                Some(grant) if grant.up_to == stood.up_to => {
                    keys.field_grant_delete(at)?;
                    Ok(true)
                }
                Some(_) | None => Ok(false),
            })?;
        if spent {
            self.remote_row_unprint(&place.0, &place.1, unprinted)?;
        }
        Ok(())
    }

    /// docs/spec/mutations/revisions.yaml, Named
    fn fields_shown(&self, place: &FieldPlace) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let local = local_place(place);
        let there = at_place(&identity, &local);
        let rows = self.fields_local_rows(there)?;
        if rows.is_empty() {
            return Ok(());
        }
        let kind = self.fields_kind(&place.0, &place.2)?;
        self.fields_shadows(there, &kind, rows, &mut |_, typed, mut push, value| {
            self.fields_show(&mut push.after_images, place, value)?;
            self.queued_push_held_write(&typed.mutation_id, &push)?;
            Ok(true)
        })?;
        Ok(())
    }

    pub(in crate::store) fn fields_show(
        &self,
        images: &mut [crate::push::Image],
        place: &FieldPlace,
        mut value: Value,
    ) -> Result<(), StorageError> {
        let runtime = self.store().runtime(&place.0)?;
        self.localize_ids(&runtime.def, &place.2, &mut value)?;
        for image in images {
            if let crate::push::Image::Value {
                table,
                row_id,
                value: Value::Object(fields),
                ..
            } = image
                && *table == place.0
                && *row_id == place.1
            {
                put_path(fields, &place.2, stays(value.clone()));
            }
        }
        Ok(())
    }

    pub(crate) fn fields_sown_count(&self) -> u64 {
        self.store().sown.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn fields_let_go_count(&self) -> u64 {
        self.store()
            .let_go
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// docs/spec/fields/base.yaml, Declared
pub(super) fn argument(args: &Value, written: &dyn Fn(&Value) -> bool) -> Option<String> {
    let Value::Object(args) = args else {
        return None;
    };
    args.iter()
        .find(|(_, arg)| written(arg))
        .map(|(name, _)| name.to_owned())
}
