//! The device's side of the field log (docs/spec/fields/log.yaml): a landed field's document holds
//! what its fold renders, the rows it holds in arrival order, and a mutation's write of it authors
//! a row in the transaction that commits the document.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod placed;

pub(in crate::store) use placed::Roomed;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::fold::{Fold, Frontier, Op, PENDING, Pager, Row};
use sequence::{Kind, SAFE, Step, Writer};
use value::{Domain, Hasher, Hex, Object, Value};

use super::Txn;
use crate::data::put_path;
use crate::error::StorageError;
use crate::fields::{
    Deferred, Fed, Follow, Followed, Grant, Ground, Kept, Logged, Meta, Names, Reach, Renames,
    Retired, Round, Stand, Tail, Typed, Unlanded, Unshown, engine,
};
use crate::keyspace::Keys;
use crate::keyspace::fields::{FieldPlace, Place};
use crate::types::{
    CommitChanges, CommitOptions, CommitResult, CommitSource, FieldWrite, IdMappingContent,
    RemoteMember, RetainedRevision, RowKey, SettledRows, WriteBatch,
};

/// The folds the device holds in memory, what a rolled-back transaction leaves ahead of the store
/// dropped; the fields a run met that the device has not landed, which the driver follows; and
/// the fields whose feed moved since the driver last read them.
#[derive(Default)]
pub(crate) struct Residents {
    folds: FxHashMap<Vec<u8>, Fold>,
    touched: FxHashSet<Vec<u8>>,
    written: FxHashSet<Vec<u8>>,
    answering: FxHashSet<Vec<u8>>,
    wanted: FxHashSet<FieldPlace>,
    /// docs/spec/sync/peers.yaml, Released: the field-log rows a room offered that have not filed,
    /// by field.
    roomed: FxHashMap<FieldPlace, placed::Offers>,
    changed: FxHashSet<FieldPlace>,
    left: FxHashSet<FieldPlace>,
    /// docs/spec/fields/log.yaml, Unlisted: each named row at its latest naming, and in that order.
    unlisted: FxHashMap<RemoteMember, i64>,
    unlisting: BTreeSet<(i64, RemoteMember)>,
    /// docs/spec/storage/fields/cost.md, Resident
    reading: FxHashSet<Vec<u8>>,
    named: FxHashSet<Vec<u8>>,
    shadows: FxHashMap<Vec<u8>, Shadow>,
}

/// docs/spec/mutations/revisions.yaml, Shown
struct Shadow {
    from: u64,
    limit: u64,
    fold: Fold,
}

impl Residents {
    pub(super) fn clear(&mut self) {
        self.folds.clear();
        self.shadows.clear();
        self.touched.clear();
        self.written.clear();
        self.answering.clear();
    }

    pub(crate) fn resident(&self) -> usize {
        self.folds.len()
    }

    pub(crate) fn reads(&self) -> usize {
        self.reading.len()
    }

    pub(super) fn forget(&mut self) {
        self.clear();
        self.unlisted.clear();
        self.unlisting.clear();
    }

    fn unlist(&mut self, member: RemoteMember, at: i64) {
        match self.unlisted.get(&member) {
            Some(held) if *held >= at => return,
            Some(held) => {
                self.unlisting.remove(&(*held, member.clone()));
            }
            None => {}
        }
        self.unlisting.insert((at, member.clone()));
        self.unlisted.insert(member, at);
    }

    fn unlisted_through(&self, through: i64) -> Vec<(i64, RemoteMember)> {
        let end = (
            through.saturating_add(1),
            RemoteMember {
                table: String::new(),
                server_document_id: String::new(),
            },
        );
        self.unlisting.range(..end).cloned().collect()
    }

    fn settled(&mut self, due: Vec<(i64, RemoteMember)>) {
        for entry in due {
            if self.unlisting.remove(&entry) {
                self.unlisted.remove(&entry.1);
            }
        }
    }

    fn put(&mut self, key: Vec<u8>, fold: Fold) {
        self.touched.insert(key.clone());
        self.folds.insert(key, fold);
    }

    fn leave(&mut self, key: &[u8]) {
        self.folds.remove(key);
        self.shadows.remove(key);
        self.touched.remove(key);
        self.written.remove(key);
        self.answering.remove(key);
        self.named.remove(key);
    }

    fn moved(&mut self, old: &[u8], new: Vec<u8>) {
        if self.reading.remove(old) {
            self.reading.insert(new.clone());
        }
        if self.named.remove(old) {
            self.named.insert(new.clone());
        }
        self.shadows.remove(old);
        let Some(fold) = self.folds.remove(old) else {
            return;
        };
        if self.written.remove(old) {
            self.written.insert(new.clone());
        }
        if self.answering.remove(old) {
            self.answering.insert(new.clone());
        }
        self.touched.remove(old);
        self.put(new, fold);
    }

    fn working(&self, key: &[u8]) -> bool {
        self.written.contains(key) || self.answering.contains(key)
    }
}

/// One record's rows, as its push carries them.
#[derive(Default)]
pub(super) struct Authored {
    pub(super) counter: u64,
    pub(super) clock: i64,
    pub(super) minted: i64,
    pub(super) fields: Vec<crate::push::FieldRow>,
    pub(super) named: Vec<(String, String, String)>,
    pub(super) shown: Vec<(FieldPlace, Value)>,
    /// docs/spec/fields/kinds.yaml, Opaque
    pub(super) rendered: Vec<(FieldPlace, Value)>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn pending(table: &str, row: &str, field: &str) -> StorageError {
    StorageError::Unheld(format!("{table}.{field} of {row}"))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "none".to_owned(),
    }
}

/// docs/spec/fields/merge.yaml, Unheld: the feed hands only rows the deployment showed, and a row
/// flips only before it is shown, so the log refusing a row filed settled is no path a store holds.
#[cold]
#[optimize(size)]
#[inline(never)]
fn refused_settled() -> StorageError {
    StorageError::Invariant("the log refused a row the device holds settled".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unfolded() -> StorageError {
    StorageError::Invariant(
        "a job's write of a field whose log this device, not replicating, does not hold".to_owned(),
    )
}

/// docs/spec/fields/log.yaml, Bounded
#[cold]
#[optimize(size)]
#[inline(never)]
fn too_large(refusal: String) -> StorageError {
    StorageError::Inadmissible(crate::types::Refusal::LimitExceeded, refusal)
}

/// docs/spec/runtime/limits/fields.yaml, Counter
#[cold]
#[optimize(size)]
#[inline(never)]
fn exhausted() -> StorageError {
    StorageError::Inadmissible(
        crate::types::Refusal::LimitExceeded,
        "a record whose counter or clock passes 2^53 - 1".to_owned(),
    )
}

/// The counter and clock a replica stands at after a record at `dot` that names `first` and
/// mints up to `clock`, each of which crosses as a JavaScript number.
fn minted(dot: u64, first: u64, clock: u64) -> Result<(u64, u64), StorageError> {
    if dot > SAFE || first.max(clock.saturating_sub(1)) > SAFE {
        return Err(exhausted());
    }
    Ok((dot, clock))
}

fn counted(commands: usize, ops: usize) -> Result<usize, StorageError> {
    let commands = commands + ops;
    if commands > value::Limits::RECORD_COMMANDS {
        return Err(StorageError::crowded());
    }
    Ok(commands)
}

/// A wire counter, clock or count: never negative as the store wrote it.
fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn wire(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// What `object` holds at the dotted `path`.
fn at_path<'o>(object: &'o Object, path: &str) -> Option<&'o Value> {
    let (first, rest) = path
        .split_once('.')
        .map_or((path, None), |(h, r)| (h, Some(r)));
    let found = object.get(first)?;
    match (rest, found) {
        (None, found) => Some(found),
        (Some(rest), Value::Object(inner)) => at_path(inner, rest),
        _ => None,
    }
}

/// The value `row` holds at `path`, decoding only the top-level field it lies in.
fn paged(row: &value::Shared, path: &str) -> Result<Option<Value>, StorageError> {
    let (top, rest) = path
        .split_once('.')
        .map_or((path, None), |(top, rest)| (top, Some(rest)));
    let Some((_, bytes)) = value::Entries::new(row.bytes())
        .map_err(crate::data::refused)?
        .find(|(name, _)| *name == top)
    else {
        return Ok(None);
    };
    let value = Value::decode(bytes).map_err(crate::data::refused)?;
    Ok(match (rest, value) {
        (None, value) => Some(value),
        (Some(rest), Value::Object(inner)) => at_path(&inner, rest).cloned(),
        _ => None,
    })
}

/// docs/spec/fields/log.yaml, Removed
pub(super) fn stays(value: Value) -> Option<Value> {
    (!matches!(value, Value::Null)).then_some(value)
}

/// An own row's entry: its ordinal and the answer its record holds, or none where no record of
/// it is held.
type Owned = Option<(u64, Option<Deferred>)>;

/// What a page's stop search found ([`Txn::fields_stop`]): the counter of the own row it stops
/// at, each own row's entry by its index, and the index of the row it would stall at.
struct Stop {
    at: Option<u64>,
    owned: Vec<Option<Owned>>,
    stall: Option<usize>,
}

/// What filing a run of rows did ([`Txn::fields_file_rows`]).
#[derive(Default)]
struct Filed {
    moved: bool,
    stalled: bool,
    answered: bool,
}

/// A page's rows, each with whether the deployment refused it.
type Page = Vec<(Row, bool)>;

/// Whose queued record a field is owed the answer to: the current writer's, at its counter, or a
/// retired writer's.
enum Debtor {
    Current(u64),
    Retired(Writer),
}

/// One field's tail a write filed, as its row's round reads it (docs/spec/fields/log.yaml,
/// Unrendered): the bound it was read through, and whether it ended there.
struct Tailed {
    field: String,
    up_to: Option<i64>,
    ended: bool,
    /// The field's state as the write left it, where the write knows it.
    meta: Option<Meta>,
    /// docs/spec/fields/log.yaml, Unrendered: the page's rows, taken unfiled, which file with
    /// the row's render or wait in the field's window.
    taken: Option<Page>,
}

fn known_covers(known: &Frontier, row: &Row) -> bool {
    row.frontier
        .entries()
        .iter()
        .all(|(writer, counter)| *writer == row.writer || known.get(writer) >= *counter)
}

impl Txn<'_> {
    /// docs/spec/fields/log.yaml, Owed
    fn fields_deferred(
        &self,
        at: Place<'_>,
        writer: &Writer,
        counter: u64,
        deferred: &Deferred,
    ) -> Result<(), StorageError> {
        // docs/spec/sync/reclaim.yaml, Fresh: a retired writer's record is owed under its own
        // replica, which the owed watch asks the deployment by.
        let Some(replica) = self.replica_named(writer)? else {
            return Err(StorageError::Invariant(
                "an answered record's writer is none of the store's".to_owned(),
            ));
        };
        let replica = Hex::encode(&replica);
        let changed = self.driver.keys(&mut |keys| {
            keys.field_deferred_write(at, writer, counter, deferred)?;
            keys.field_owed_write(at, writer, &replica, counter)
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

    fn fields_identity(&self) -> std::sync::Arc<str> {
        #[cfg(feature = "counters")]
        let _identity = crate::Phase::enter("fields_identity");
        self.identity_key.read()
    }

    pub(crate) fn fields_replica(&self) -> Result<crate::fields::Replica, StorageError> {
        let identity = self.fields_identity();
        self.driver
            .keys(&mut |keys| keys.field_replica_read(&identity))
    }

    fn fields_replica_write(&self, replica: &crate::fields::Replica) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        self.driver
            .keys(&mut |keys| keys.field_replica_write(&identity, replica))
    }

    /// docs/spec/fields/base.yaml, Landed: the landing a transition the core releases now stands
    /// at.
    pub(crate) fn fields_landed(&self) -> Result<u64, StorageError> {
        Ok(self.fields_replica()?.landed)
    }

    /// docs/spec/fields/base.yaml, Landed: the next landing, taken by a row filed now.
    pub(super) fn fields_landed_next(&self) -> Result<u64, StorageError> {
        let mut replica = self.fields_replica()?;
        replica.landed += 1;
        self.fields_replica_write(&replica)?;
        Ok(replica.landed)
    }

    /// docs/spec/sync/reclaim.yaml, Refused
    pub(crate) fn fields_reclaimed(&self, through: u64) -> Result<(), StorageError> {
        let mut replica = self.fields_replica()?;
        replica.reclaimed = Some(replica.reclaimed.map_or(through, |held| held.max(through)));
        self.fields_replica_write(&replica)
    }

    /// docs/spec/sync/reclaim.yaml, Ahead: `row` is the replica writer's, and no record of that
    /// writer is held, as the page's stop search found ([`Txn::fields_stop`]).
    fn fields_ahead(&self, row: &Row) -> Result<(), StorageError> {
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

    /// docs/spec/sync/reclaim.yaml, Ahead: a counter of the replica's writer the deployment holds
    /// past its last is a copy's, so the replica's counter and clock move past it, a write made
    /// meanwhile authoring no second row there, and it is reclaimed through it. Whether it was
    /// past.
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

    fn fields_writer(&self) -> Result<(crate::fields::Replica, Writer), StorageError> {
        let mut replica = self.fields_replica()?;
        if let Some(writer) = replica.writer {
            return Ok((replica, writer));
        }
        let writer = Writer::replica(&Hex::encode(&self.replica_id()?));
        replica.writer = Some(writer);
        replica.clock = 1;
        Ok((replica, writer))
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

    /// Forgets every resident fold: a transaction that moved one rolled back.
    pub(crate) fn fields_forget(&self) {
        self.store().fields.lock().clear();
    }

    /// Runs `work` on the field's fold, built from its rows when no resident holds it. A failed
    /// step leaves the fold out, as it may have moved.
    fn fields_fold<T>(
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

    fn fields_build(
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
                Some(logged @ Logged::Held(_)) => {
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

    fn fields_key(&self, place: &FieldPlace) -> Result<Vec<u8>, StorageError> {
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
    fn fields_wrote(&self) {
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

    fn fields_settled(&self) {
        let leaving: Vec<Vec<u8>> = {
            let mut residents = self.store().fields.lock();
            let touched = std::mem::take(&mut residents.touched);
            touched
                .into_iter()
                .filter(|key| !residents.working(key))
                .collect()
        };
        self.fields_leaving(&leaving);
    }

    fn fields_answering(
        &self,
        (writer, dot): (Writer, u64),
        places: &[FieldPlace],
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        for place in places {
            let key = self.fields_key(place)?;
            if !self.store().fields.lock().folds.contains_key(&key) {
                continue;
            }
            let pending = self.driver.keys(&mut |keys| {
                keys.field_own_after(at_place(&identity, place), &writer, dot, 1)
            })?;
            let mut residents = self.store().fields.lock();
            if pending.is_empty() {
                residents.answering.remove(&key);
                residents.touched.insert(key);
            } else {
                residents.touched.remove(&key);
                residents.answering.insert(key);
            }
        }
        Ok(())
    }

    fn fields_leaving(&self, leaving: &[Vec<u8>]) {
        let mut residents = self.store().fields.lock();
        for key in leaving {
            if !residents.reading.contains(key) {
                residents.leave(key);
            }
        }
    }

    pub(crate) fn fields_reading(&self, places: &[FieldPlace]) -> Result<(), StorageError> {
        for place in places {
            let key = self.fields_key(place)?;
            let mut residents = self.store().fields.lock();
            residents.reading.insert(key.clone());
            residents.named.insert(key);
        }
        Ok(())
    }

    fn fields_flipped(&self, place: &FieldPlace) -> Result<(), StorageError> {
        let key = self.fields_key(place)?;
        let mut residents = self.store().fields.lock();
        if residents.named.contains(&key) {
            residents.changed.insert(place.clone());
        }
        Ok(())
    }

    /// Whether a read follows `place`, whose tails a round's bound waits on.
    fn fields_read(&self, place: &FieldPlace) -> Result<bool, StorageError> {
        let key = self.fields_key(place)?;
        Ok(self.store().fields.lock().named.contains(&key))
    }

    pub(crate) fn fields_unfollowed(&self, place: &FieldPlace) -> Result<(), StorageError> {
        let key = self.fields_key(place)?;
        self.store().fields.lock().named.remove(&key);
        let (table, row, field) = place;
        self.store()
            .held
            .lock()
            .unfollow(Some(&super::reference(table, row, field)));
        self.fields_released(place)
    }

    fn fields_released(&self, place: &FieldPlace) -> Result<(), StorageError> {
        let key = self.fields_key(place)?;
        let mut residents = self.store().fields.lock();
        residents.reading.remove(&key);
        if !residents.working(&key) {
            residents.leave(&key);
        }
        Ok(())
    }

    pub(crate) fn fields_unfollowed_all(&self) {
        let mut residents = self.store().fields.lock();
        residents.reading.clear();
        residents.named.clear();
        drop(residents);
        self.store().held.lock().unfollow(None);
    }

    /// The record of a pushed mutation: every field it wrote is one row under its dot, authored
    /// against the field's fold (docs/spec/fields/log.yaml, Dot). A row the commit inserts lays
    /// each field on the seed of its value and authors no row of it
    /// (docs/spec/fields/log.yaml, Born); a field its row holds no value of starts empty
    /// (docs/spec/fields/disclosure.yaml, Absent); any other field the device has not landed
    /// refuses, which a run waits on while the deployment is reachable.
    #[expect(
        clippy::too_many_lines,
        reason = "one record's fields, each authored in the order the commit wrote them"
    )]
    pub(super) fn fields_commit(
        &self,
        mutation_id: &str,
        fresh: &[RowKey],
        absent: &[bool],
        held: &[Option<Value>],
        edits: Vec<FieldWrite>,
        client: Option<(Option<u64>, &Value)>,
    ) -> Result<Authored, StorageError> {
        let identity = self.fields_identity();
        let (mut replica, writer) = self.fields_writer()?;
        let counter = replica.next;
        let dot = counter + 1;
        let mut clock = replica.clock;
        let first = clock;
        let mut commands = 0;
        let fresh: FxHashSet<&RowKey> = fresh.iter().collect();
        let mut fields = Vec::with_capacity(edits.len());
        let mut named = Vec::with_capacity(edits.len());
        let mut unshown = Vec::new();
        let mut rendered = Vec::new();
        for ((write, absent), base) in edits.into_iter().zip(absent).zip(held) {
            let FieldWrite { row, field, value } = write;
            let place = (row.table, row.document_id, field);
            let at = at_place(&identity, &place);
            if let Some(refusal) = value::Large::refusal(value.size()) {
                return Err(too_large(refusal));
            }
            let stored = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
            let inserted = fresh.contains(&RowKey {
                table: place.0.clone(),
                document_id: place.1.clone(),
            });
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
            let (argument, handed) = declared(client, &value, meta.shown);
            // docs/spec/fields/log.yaml, Unrendered: the document shows every row of the
            // device's writers, a retired one's too (docs/spec/sync/reclaim.yaml, Fresh).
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
            let (row, based) = self.fields_landed_row(
                &place,
                &kind,
                (&writer, own, dot),
                clock,
                &value,
                (handed, shown.as_ref()),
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
                keys.field_row_file(at, ordinal, replica.landed, &Logged::Held(row.clone()))?;
                keys.field_own_write(at, &writer, dot, ordinal)?;
                keys.field_meta_write(at, &meta)
            })?;
            self.fields_flipped(&place)?;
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
                expected: None,
            });
        }
        (replica.next, replica.clock) = minted(dot, first, clock)?;
        self.fields_replica_write(&replica)?;
        self.fields_wrote();
        Ok(Authored {
            counter,
            clock: wire(first),
            minted: wire(clock - first),
            fields,
            named,
            shown: unshown,
            rendered,
        })
    }

    /// docs/spec/fields/log.yaml, Born: a field of a row the commit inserts holds, as its first
    /// landed row, the seed every start of the unmoved row writes, the deployment's first row
    /// taking the empty value to `value` (docs/spec/fields/log.yaml, Seeded), so the record that
    /// inserts it carries no row of it and every later record is an ordinary row on that seed.
    /// A value whose row would author only presence seeds none, as no start on the deployment
    /// logs one, so no later record names a seed never logged (docs/spec/fields/log.yaml, Stated).
    /// The seed's digest is of what that row renders, which names each item the value left
    /// unnamed as the deployment's start at the insert does (docs/spec/fields/merge.yaml,
    /// Assigned). Answers what the field renders.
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

    /// docs/spec/fields/log.yaml, Born: the seed digest a record of the field carries, none once
    /// the device holds the field's log as the deployment's.
    pub(crate) fn fields_seeded(&self, place: &FieldPlace) -> Result<Option<String>, StorageError> {
        let identity = self.fields_identity();
        Ok(self
            .driver
            .keys(&mut |keys| keys.field_meta_read(at_place(&identity, place)))?
            .and_then(|meta| meta.seed))
    }

    /// docs/spec/fields/log.yaml, Born: whether the deployment's first row of the field is the
    /// seed the device laid at its insert.
    fn fields_sown(&self, at: Place<'_>, row: &Row) -> Result<bool, StorageError> {
        let laid = self.driver.keys(&mut |keys| keys.field_row_read(at, 0))?;
        Ok(
            matches!(laid, Some(Logged::Settled(seed, _)) if seed.writer == row.writer
            && seed.counter == row.counter
            && seed.ops == row.ops),
        )
    }

    /// docs/spec/fields/log.yaml, Born: another start's seed is not the one the device laid, a
    /// plain write having moved the row first, so its records run at head: each unsent one goes
    /// carrying no row of the field, and the field is let go (Unlanded).
    fn fields_unsown(&self, place: &FieldPlace) -> Result<(), StorageError> {
        for mutation_id in self.fields_queued()? {
            let Some(mut push) = self.queued_push_held(&mutation_id)? else {
                continue;
            };
            let before = push.fields.len();
            let mut kept = Vec::with_capacity(before);
            for wrote in push.fields {
                let row = self.fields_row_now(&wrote.table, &wrote.row_id)?;
                if wrote.table != place.0 || row != place.1 || wrote.field != place.2 {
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

    /// docs/spec/mutations/scheduler.yaml, Unreplicated: a job's writes of field-log fields on a
    /// device that does not replicate, each folded at once as the deployment folds a record, the
    /// device its own deployment. The row is the deployment writer's next in its field, so it
    /// takes no record counter a later push would (the deployment admits a writer's counters
    /// only in turn), and its ids are minted from this device's clock, so they are final: nothing
    /// adopts them, and every later row reads them from this log. A field whose log the device
    /// does not hold has no head here to fold into, and is refused.
    pub(super) fn fields_folded(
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
            let FieldWrite { row, field, value } = write;
            let place = (row.table, row.document_id, field);
            let at = at_place(&identity, &place);
            if let Some(refusal) = value::Large::refusal(value.size()) {
                return Err(too_large(refusal));
            }
            let stored = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
            let starts = stored.is_none()
                && (*absent
                    || fresh.contains(&RowKey {
                        table: place.0.clone(),
                        document_id: place.1.clone(),
                    }));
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

    /// docs/spec/fields/kinds.yaml, Opaque; docs/spec/fields/base.yaml, Shown: the document
    /// shows what the fold renders, at `at` while the field's rows wait unrendered
    /// (docs/spec/fields/log.yaml, Unrendered), which is the written value itself unless it names
    /// unnamed items or was diffed, as `based` says, against a base short of that at a landing.
    #[inline(never)]
    fn fields_landed_render(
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
    fn fields_typed_render(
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

    pub(super) fn fields_rendered(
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
            let mut document =
                Value::decode(&write.data).map_err(|_| corrupt("a batch's document"))?;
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

    /// docs/spec/fields/base.yaml, Device: a write of the call's argument is diffed against the
    /// field as the caller's client was handed it at the landing `handed`, with this writer's own
    /// rows; any other against the field as its document shows it, the frontier `rendered` it
    /// last rendered while rows wait unrendered (docs/spec/fields/log.yaml, Unrendered). Answers
    /// the row and whether its base fell short of that at a landing.
    #[inline(never)]
    fn fields_landed_row(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        (writer, own, dot): (&Writer, u64, u64),
        clock: u64,
        value: &Value,
        (handed, rendered): (Option<u64>, Option<&Frontier>),
    ) -> Result<(Row, bool), StorageError> {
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
            Ok((row, based))
        })
    }

    /// docs/spec/fields/log.yaml, Unrendered: the field's value as its document shows it, under
    /// the ids its fold names, or none where the document holds none.
    fn fields_document(&self, place: &FieldPlace) -> Result<Option<Value>, StorageError> {
        let Some(doc) = self.doc_before(&place.0, &place.1)? else {
            return Ok(None);
        };
        let Some(value) = at_path(&doc, &place.2).cloned() else {
            return Ok(None);
        };
        let runtime = self.store().runtime(&place.0)?;
        self.lineage(&runtime, &place.2, value).map(Some)
    }

    /// The work the field's fold has counted since it was built.
    #[cfg(feature = "counters")]
    pub(crate) fn fields_work(
        &self,
        place: &FieldPlace,
    ) -> Result<sequence::fold::Work, StorageError> {
        let kind = self.fields_kind(&place.0, &place.2)?;
        self.fields_fold(place, &kind, &mut |fold| Ok(fold.work))
    }

    /// The rows the field's window keeps, and whether its row waits.
    #[cfg(feature = "counters")]
    pub(crate) fn fields_window_held(
        &self,
        place: &FieldPlace,
    ) -> Result<(u64, bool), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        self.driver.keys(&mut |keys| {
            let waits = keys
                .field_meta_read(at)?
                .is_some_and(|meta| meta.round.is_some());
            Ok((keys.field_window_rows(at)?, waits))
        })
    }

    /// The counter the partition's last record took and the clock its next one mints from.
    #[cfg(feature = "counters")]
    pub(crate) fn fields_counters(&self) -> Result<(u64, u64), StorageError> {
        let (replica, _) = self.fields_writer()?;
        Ok((replica.next, replica.clock))
    }

    /// Stands the partition's replica at `next` and `clock`, as one that minted that many holds it.
    #[cfg(feature = "counters")]
    pub(crate) fn fields_seed(&self, next: u64, clock: u64) -> Result<(), StorageError> {
        let (mut replica, _) = self.fields_writer()?;
        replica.next = next;
        replica.clock = clock;
        self.fields_replica_write(&replica)
    }

    /// docs/spec/fields/base.yaml, Landed: each other writer that filed a row of the field after
    /// the landing `handed`, with its counter at `handed`: walked back from the newest row, a
    /// settled or held row naming its writer's row before it (docs/spec/fields/merge.yaml,
    /// Frontier), a spent one read back to its writer's row before it.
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
                        Logged::Settled(row, _) | Logged::Held(row) => row.frontier.get(&by),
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

    /// docs/spec/fields/log.yaml, Unlanded: a write of a field whose log the device does not hold
    /// stands in the row at once and is kept as a row of a local fold, which holds its value at a
    /// cost of what it changed, until the log lands.
    #[inline(never)]
    fn fields_typed(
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
            keys.field_row_write(there, ordinal, &Logged::Held(row.clone()))?;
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

    /// docs/spec/fields/log.yaml, Unlanded: the frontier whose value is the one the writes were
    /// made on: the log as far as the grant reaches, or the seed that started the log, which a
    /// bound later than its own page's reads past. `None` when neither holds it.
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

    /// docs/spec/fields/log.yaml, Unlanded: the digest of `value` as the row shows it.
    fn fields_proved(&self, place: &FieldPlace, mut value: Value) -> Result<String, StorageError> {
        let runtime = self.store().runtime(&place.0)?;
        self.localize_ids(&runtime.def, &place.2, &mut value)?;
        Ok(digest_of(&value))
    }

    /// docs/spec/fields/log.yaml, Unlanded: the field's log landed, so each write made before it
    /// becomes the row it would have been, in its record, on the frontier its value stands on.
    /// Answers whether they did; otherwise the field is let go and its records run at head.
    fn fields_compile(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        meta: &mut Meta,
        unlanded: Option<Unlanded>,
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
            self.fields_spend(place, &unlanded.grant)?;
            return Ok(false);
        };
        let writer = self.fields_writer()?.1;
        let names = self.driver.keys(&mut |keys| keys.field_names_read(there))?;
        let rows = self.fields_local_rows(there)?;
        let runtime = self.store().runtime(&place.0)?;
        let mut shadow = Fold::new(kind.clone(), Fold::TOP);
        let mut frontier = stand;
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
            let Some(mut push) = self.queued_push_held(&typed.mutation_id)? else {
                continue;
            };
            self.fields_rendering();
            let mut value = shadow.value(None).map_err(engine)?;
            names.real(kind, &mut value);
            let value = self.lineage(&runtime, &place.2, value)?;
            let dot = push.counter + 1;
            let mint = count(push.clock) + typed.offset;
            let reserved = row.ops.iter().map(sequence::fold::Op::minted).sum::<u64>();
            let authored = self.fields_fold(place, kind, &mut |fold| {
                let ops = fold
                    .rewrite(
                        Some(&frontier),
                        (&writer, dot),
                        (&writer, mint),
                        reserved,
                        &value,
                    )
                    .map_err(engine)?;
                Ok(Row {
                    writer,
                    counter: dot,
                    stamp: PENDING,
                    frontier: frontier.clone(),
                    ops,
                })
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
                keys.field_row_write(at, number, &Logged::Held(authored.clone()))?;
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
                expected: None,
            });
            self.queued_push_held_write(&typed.mutation_id, &push)?;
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

    fn shadowed(shadow: &mut Fold, logged: Logged) -> Result<Option<Row>, StorageError> {
        match logged {
            Logged::Held(row) => {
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

    /// docs/spec/fields/log.yaml, Unlanded: no log reaches the value the writes were made on, so
    /// the field is no longer followed and its records run at head as plain Convex.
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

    /// docs/spec/fields/log.yaml, Unlanded: no frontier under the bound renders what the writes
    /// stood on, so a later write under it could only fold the same answer again. A page's grant
    /// since names a later bound, which stands.
    fn fields_spend(&self, place: &FieldPlace, stood: &Grant) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        self.driver
            .keys(&mut |keys| match keys.field_grant_read(at)? {
                Some(grant) if grant.up_to != stood.up_to => Ok(()),
                Some(_) => keys.field_grant_delete(at),
                None => Ok(()),
            })
    }

    /// docs/spec/mutations/revisions.yaml, Named: each record a let-go field's writes stand for
    /// keeps what its write showed in its after-image, the local log that rendered it going.
    fn fields_shown(&self, place: &FieldPlace) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let local = local_place(place);
        let there = at_place(&identity, &local);
        let rows = self.fields_local_rows(there)?;
        if rows.is_empty() {
            return Ok(());
        }
        let kind = self.fields_kind(&place.0, &place.2)?;
        let names = self.driver.keys(&mut |keys| keys.field_names_read(there))?;
        let mut shadow = Fold::new(kind.clone(), Fold::TOP);
        for (ordinal, logged) in (0_u64..).zip(rows) {
            if Self::shadowed(&mut shadow, logged)?.is_none() {
                continue;
            }
            let Some(typed) = self
                .driver
                .keys(&mut |keys| keys.field_typed_read(there, ordinal))?
            else {
                continue;
            };
            let Some(mut push) = self.queued_push_held(&typed.mutation_id)? else {
                continue;
            };
            self.fields_rendering();
            let mut value = shadow.value(None).map_err(engine)?;
            names.real(&kind, &mut value);
            self.fields_show(&mut push.after_images, place, value)?;
            self.queued_push_held_write(&typed.mutation_id, &push)?;
        }
        Ok(())
    }

    pub(super) fn fields_show(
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

    /// A capability the deployment does not take, or an `open` that answered none, ends the wait
    /// of a field's unlanded writes and spends the grant they stood under.
    pub(crate) fn fields_unreached(&self, place: &FieldPlace) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let stood = self
            .driver
            .keys(&mut |keys| keys.field_meta_read(at_place(&identity, place)))?
            .and_then(Meta::into_unlanded)
            .map(|unlanded| unlanded.grant);
        if let Some(stood) = stood {
            self.fields_let_go(place)?;
            self.fields_spend(place, &stood)?;
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Seeded: the digest of the value the device holds of `place`
    /// as the deployment rendered it, before any write of its own.
    pub(crate) fn fields_proof(&self, place: &FieldPlace) -> Result<String, StorageError> {
        let identity = self.fields_identity();
        let base = self
            .driver
            .keys(&mut |keys| keys.field_meta_read(at_place(&identity, place)))?
            .and_then(Meta::into_unlanded)
            .map(|unlanded| unlanded.base);
        if let Some(base) = base {
            return Ok(base);
        }
        let doc = self.doc_before(&place.0, &place.1)?;
        let held = doc
            .as_ref()
            .and_then(|doc| at_path(doc, &place.2))
            .unwrap_or(&Value::Null);
        self.fields_proved(place, held.clone())
    }

    /// Whether `push` names a field whose log has yet to land: it goes once it has, as a row.
    pub(crate) fn fields_landing(&self, push: &crate::push::Push) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        for image in &push.after_images {
            let crate::push::Image::Value {
                table,
                row_id,
                value,
                collaborative,
                ..
            } = image
            else {
                continue;
            };
            for field in collaborative {
                let shown =
                    matches!(value, Value::Object(fields) if at_path(fields, field).is_some());
                if shown
                    || push.fields.iter().any(|row| {
                        &row.field == field && &row.table == table && &row.row_id == row_id
                    })
                {
                    continue;
                }
                let row = self.fields_row_now(table, row_id)?;
                let at = Place {
                    identity: &identity,
                    table,
                    row: &row,
                    field,
                };
                let waits = self
                    .driver
                    .keys(&mut |keys| keys.field_meta_read(at))?
                    .is_some_and(|meta| meta.unlanded().is_some());
                if waits {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    #[cfg(feature = "counters")]
    pub(crate) fn fields_stall(&self) -> Result<Vec<String>, StorageError> {
        let identity = self.fields_identity();
        let followed = self.fields_followed()?;
        let mut out = Vec::new();
        for follow in followed {
            let place = (follow.table, follow.row, follow.field);
            let meta = self
                .driver
                .keys(&mut |keys| keys.field_meta_read(at_place(&identity, &place)))?
                .unwrap_or_default();
            if meta.landed() && meta.unlanded().is_none() {
                continue;
            }
            let unlanded = meta.unlanded().map_or_else(
                || "none".to_owned(),
                |unlanded| {
                    format!(
                        "writes={} opened={} upTo={}",
                        unlanded.next, unlanded.opened, unlanded.grant.up_to
                    )
                },
            );
            let grant = self
                .driver
                .keys(&mut |keys| keys.field_grant_read(at_place(&identity, &place)))?
                .map_or(-1, |grant| grant.up_to);
            out.push(format!(
                "{}.{}.{} landed={} next={} cursor={:?} grant={grant} unlanded[{unlanded}]",
                place.0,
                place.1,
                place.2,
                meta.landed(),
                meta.next,
                meta.cursor.map(|cursor| cursor.ts)
            ));
        }
        Ok(out)
    }

    /// What each write's field holds before the commit, as a fold reads it, for a field the device
    /// has not landed.
    pub(super) fn fields_held_before(
        &self,
        writes: &[FieldWrite],
    ) -> Result<Vec<Option<Value>>, StorageError> {
        let identity = self.fields_identity();
        writes
            .iter()
            .map(|write| {
                let at = Place {
                    identity: &identity,
                    table: &write.row.table,
                    row: &write.row.document_id,
                    field: &write.field,
                };
                let stored = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
                if stored.is_some_and(|meta| meta.landed() || meta.unlanded().is_some()) {
                    return Ok(None);
                }
                let Some(doc) = self.doc_before(&write.row.table, &write.row.document_id)? else {
                    return Ok(None);
                };
                let Some(value) = at_path(&doc, &write.field).cloned() else {
                    return Ok(None);
                };
                let runtime = self.store().runtime(&write.row.table)?;
                self.lineage(&runtime, &write.field, value).map(Some)
            })
            .collect()
    }

    /// docs/spec/fields/disclosure.yaml, Absent: each write's row held none of its field before
    /// the commit that writes it.
    pub(super) fn fields_absent_before(
        &self,
        writes: &[FieldWrite],
    ) -> Result<Vec<bool>, StorageError> {
        let identity = self.fields_identity();
        writes
            .iter()
            .map(|write| {
                let held = self.driver.keys(&mut |keys| {
                    keys.field_meta_read(Place {
                        identity: &identity,
                        table: &write.row.table,
                        row: &write.row.document_id,
                        field: &write.field,
                    })
                })?;
                if held.is_some() {
                    return Ok(false);
                }
                self.fields_absent(&write.row.table, &write.row.document_id, &write.field)
            })
            .collect()
    }

    fn fields_absent(&self, table: &str, row: &str, field: &str) -> Result<bool, StorageError> {
        let runtime = self.store().runtime(table)?;
        let optional = runtime
            .def
            .merge_fields
            .iter()
            .any(|def| def.field == field && def.optional);
        if !optional {
            return Ok(false);
        }
        let held = self.doc_before(table, row)?;
        Ok(held.is_none_or(|doc| doc.get(field).is_none()))
    }

    /// Counts a read that met a field the row lacks: a query that caught the refusal answers
    /// nothing online until the field lands.
    pub(super) fn fields_met(&self) {
        self.store()
            .met
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn fields_met_count(&self) -> u64 {
        self.store().met.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Adds to `unheld` each of `fields` that `stored` holds no value of. A scan's visitor calls
    /// this and refuses once the scan ends, for a visitor holds the driver and cannot read again.
    pub(super) fn fields_unheld(
        runtime: &super::documents::TableRuntime,
        id: &str,
        stored: &[u8],
        fields: &[String],
        unheld: &mut Vec<(String, String)>,
    ) -> Result<(), StorageError> {
        if fields.is_empty() {
            return Ok(());
        }
        let roots: Vec<&str> = fields
            .iter()
            .map(|field| field.split('.').next().unwrap_or(field))
            .collect();
        let (picked, _) = runtime.layout.data.pick(stored, &roots)?;
        for field in fields {
            if at_path(&picked, field).is_none() {
                unheld.push((id.to_owned(), field.clone()));
            }
        }
        Ok(())
    }

    /// How many writes met a field the device has not landed.
    pub(crate) fn fields_loads(&self) -> u64 {
        self.store()
            .loads
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether a write, or a member's frame placed, waits on a field the device follows from the
    /// driver's next turn (docs/spec/fields/log.yaml, Followed).
    pub(crate) fn fields_wanting(&self) -> bool {
        !self.store().fields.lock().wanted.is_empty()
    }

    /// The fields a write waits on, each followed from here on.
    pub(crate) fn fields_follow_wanted(&self) -> Result<(), StorageError> {
        let wanted: Vec<FieldPlace> = {
            let mut residents = self.store().fields.lock();
            residents.wanted.drain().collect()
        };
        let identity = self.fields_identity();
        for place in wanted {
            self.driver.keys(&mut |keys| {
                let at = at_place(&identity, &place);
                if keys.field_meta_read(at)?.is_none() {
                    keys.field_meta_write(at, &Meta::default())?;
                }
                Ok(())
            })?;
            self.store().fields.lock().changed.insert(place);
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Paired
    pub(super) fn fields_page_grants(
        &self,
        table: &str,
        row: &str,
        caps: &[(String, String, i64)],
    ) -> Result<(), StorageError> {
        if !self.row_has_pending_edit(table, row)? {
            return self.fields_grants(table, row, caps);
        }
        let base = self
            .remote_doc_read(table, row)?
            .and_then(|head| head.server_base);
        let identity = self.fields_identity();
        let mut landed = Vec::with_capacity(caps.len());
        for grant in caps {
            let at = Place {
                identity: &identity,
                table,
                row,
                field: &grant.0,
            };
            let kept = self.driver.keys(&mut |keys| {
                // docs/spec/fields/feeds.yaml, Reasked
                if keys.field_meta_read(at)?.is_some_and(|meta| meta.landed())
                    || keys
                        .field_grant_read(at)?
                        .is_none_or(|held| held.cap.is_empty())
                {
                    keys.field_kept_delete(at)?;
                    return Ok(false);
                }
                if let Some(base) = &base {
                    keys.field_kept_write(
                        at,
                        &Kept {
                            base: base.clone(),
                            grant: Grant {
                                cap: grant.1.clone(),
                                up_to: grant.2,
                            },
                        },
                    )?;
                }
                Ok(true)
            })?;
            if !kept {
                landed.push(grant.clone());
            }
        }
        self.fields_grants(table, row, &landed)
    }

    /// docs/spec/sync/pages.yaml, Paired
    pub(super) fn fields_kept_apply(&self, table: &str, row: &str) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let kept = self.driver.keys(&mut |keys| {
            let kept = keys.field_kept_list(&identity, table, row)?;
            if !kept.is_empty() {
                keys.field_kept_clear(&identity, table, row)?;
            }
            Ok(kept)
        })?;
        if kept.is_empty() {
            return Ok(());
        }
        let Some(base) = self
            .remote_doc_read(table, row)?
            .and_then(|head| head.server_base)
        else {
            return Ok(());
        };
        let held = kept
            .into_iter()
            .filter(|(_, kept)| kept.base == base)
            .map(|(field, kept)| (field, kept.grant.cap, kept.grant.up_to))
            .collect::<Vec<_>>();
        self.fields_grants(table, row, &held)
    }

    /// docs/spec/sync/pages.yaml, Paired
    pub(super) fn fields_kept_clear(&self, table: &str, row: &str) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        self.driver
            .keys(&mut |keys| keys.field_kept_clear(&identity, table, row))
    }

    /// docs/spec/fields/log.yaml, Feed: what the page's row carried of each of its fields.
    pub(crate) fn fields_grants(
        &self,
        table: &str,
        row: &str,
        caps: &[(String, String, i64)],
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        if !caps.is_empty() {
            self.store()
                .held
                .lock()
                .granted
                .push((table.to_owned(), row.to_owned()));
        }
        for (field, cap, up_to) in caps {
            let at = Place {
                identity: &identity,
                table,
                row,
                field,
            };
            let followed = self.driver.keys(&mut |keys| {
                keys.field_grant_write(
                    at,
                    &Grant {
                        cap: cap.clone(),
                        up_to: *up_to,
                    },
                )?;
                Ok(keys.field_meta_read(at)?.is_some())
            })?;
            if followed {
                self.store().fields.lock().changed.insert((
                    table.to_owned(),
                    row.to_owned(),
                    field.clone(),
                ));
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Seeded: an `open`'s bound, which unlanded writes wait on too.
    pub(crate) fn fields_opened(
        &self,
        table: &str,
        row: &str,
        field: &str,
        cap: &str,
        up_to: i64,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = Place {
            identity: &identity,
            table,
            row,
            field,
        };
        self.driver.keys(&mut |keys| {
            if let Some(mut meta) = keys.field_meta_read(at)?
                && let Some(unlanded) = meta.unlanded_mut()
            {
                unlanded.grant = Grant {
                    cap: cap.to_owned(),
                    up_to,
                };
                unlanded.opened = true;
                keys.field_meta_write(at, &meta)?;
            }
            Ok(())
        })?;
        self.fields_grants(table, row, &[(field.to_owned(), cap.to_owned(), up_to)])
    }

    pub(crate) fn fields_ungrant(&self, place: &FieldPlace) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        self.driver
            .keys(&mut |keys| keys.field_grant_delete(at_place(&identity, place)))?;
        self.fields_released(place)
    }

    /// The capability and bound the device holds of a field, which a record's row carries.
    pub(super) fn fields_grant(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<(String, i64)>, StorageError> {
        let identity = self.fields_identity();
        Ok(self
            .driver
            .keys(&mut |keys| {
                keys.field_grant_read(Place {
                    identity: &identity,
                    table,
                    row,
                    field,
                })
            })?
            .filter(|grant| !grant.cap.is_empty())
            .map(|grant| (grant.cap, grant.up_to)))
    }

    fn fields_follow_of(
        keys: &Keys<'_>,
        identity: &str,
        place: &FieldPlace,
        meta: &Meta,
    ) -> Result<Follow, StorageError> {
        let grant = match meta.unlanded() {
            Some(unlanded) => Some(unlanded.grant.clone()),
            None => keys
                .field_grant_read(at_place(identity, place))?
                .filter(|grant| !grant.cap.is_empty()),
        };
        let (cap, up_to) = grant.map_or((None, None), |grant| (Some(grant.cap), Some(grant.up_to)));
        Ok(Follow {
            table: place.0.clone(),
            row: place.1.clone(),
            field: place.2.clone(),
            name: super::reference(&place.0, &place.1, &place.2),
            cursor: meta.cursor,
            cap,
            up_to,
            stand: match &meta.ground {
                Ground::Followed => Stand::Followed,
                Ground::Unlanded(unlanded) => Stand::Unlanded {
                    opened: unlanded.opened,
                },
                Ground::Landed => Stand::Landed,
            },
            waits: meta.round.is_some(),
        })
    }

    /// Every field the device follows.
    pub(crate) fn fields_followed(&self) -> Result<Vec<Follow>, StorageError> {
        let identity = self.fields_identity();
        self.driver.keys(&mut |keys| {
            keys.field_metas(&identity)?
                .into_iter()
                .map(|(place, meta)| Self::fields_follow_of(keys, &identity, &place, &meta))
                .collect()
        })
    }

    /// The followed fields that moved since the last call.
    pub(crate) fn fields_changed(&self) -> Result<Vec<Follow>, StorageError> {
        let changed: Vec<FieldPlace> = {
            let mut residents = self.store().fields.lock();
            residents.changed.drain().collect()
        };
        let identity = self.fields_identity();
        self.driver.keys(&mut |keys| {
            let mut out = Vec::with_capacity(changed.len());
            for place in &changed {
                if let Some(meta) = keys.field_meta_read(at_place(&identity, place))? {
                    out.push(Self::fields_follow_of(keys, &identity, place, &meta)?);
                }
            }
            Ok(out)
        })
    }

    pub(crate) fn fields_disclosed(&self, subscription: &str) -> Result<Vec<String>, StorageError> {
        let identity = self.fields_identity();
        let members = self
            .driver
            .keys(&mut |keys| keys.memberships(&identity, subscription))?;
        let mut names = Vec::new();
        for member in members {
            let runtime = self.store().runtime(&member.table)?;
            if runtime.def.merge_fields.is_empty() {
                continue;
            }
            let Some(mapping) = self.id_hosted(&member.table, &member.server_document_id)? else {
                continue;
            };
            let row = self.fields_row_now(&member.table, &mapping.local_id)?;
            for def in &runtime.def.merge_fields {
                names.push(super::reference(&member.table, &row, &def.field));
            }
        }
        Ok(names)
    }

    /// docs/spec/fields/log.yaml, Unlisted
    pub(super) fn fields_unlisting(
        &self,
        member: RemoteMember,
        at: Option<i64>,
    ) -> Result<(), StorageError> {
        if !self
            .fields_waiting(&member.table, &member.server_document_id)?
            .is_empty()
        {
            self.store()
                .fields
                .lock()
                .unlist(member, at.unwrap_or(i64::MIN));
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Unlisted
    pub(crate) fn fields_unlisted(&self, through: i64) -> Result<(), StorageError> {
        let due = self.store().fields.lock().unlisted_through(through);
        if due.is_empty() {
            return Ok(());
        }
        self.atomic(|| {
            for (_, member) in &due {
                if self.membership_row_has_edge(member)?
                    || self.result_member_disclosed(member, &[])?
                {
                    continue;
                }
                for place in self.fields_waiting(&member.table, &member.server_document_id)? {
                    self.fields_let_go(&place)?;
                }
            }
            Ok(())
        })?;
        self.store().fields.lock().settled(due);
        Ok(())
    }

    /// The merge fields of a row whose writes wait unlanded.
    fn fields_waiting(&self, table: &str, hosted: &str) -> Result<Vec<FieldPlace>, StorageError> {
        let runtime = match self.store().runtime(table) {
            Ok(runtime) => runtime,
            Err(StorageError::InvalidIdent(_)) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        if runtime.def.merge_fields.is_empty() {
            return Ok(Vec::new());
        }
        let Some(mapping) = self.id_hosted(table, hosted)? else {
            return Ok(Vec::new());
        };
        let identity = self.fields_identity();
        let row = self.fields_row_now(table, &mapping.local_id)?;
        let mut waiting = Vec::new();
        for def in &runtime.def.merge_fields {
            let place = (table.to_owned(), row.clone(), def.field.clone());
            if self
                .driver
                .keys(&mut |keys| keys.field_meta_read(at_place(&identity, &place)))?
                .is_some_and(|meta| meta.unlanded().is_some())
            {
                waiting.push(place);
            }
        }
        Ok(waiting)
    }

    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) fn fields_follows(
        &self,
        members: &[(&str, &str)],
    ) -> Result<Vec<Followed>, StorageError> {
        let identity = self.fields_identity();
        let mut tables = FxHashMap::default();
        let mut out = Vec::new();
        for (table, hosted) in members {
            let runtime = match self.store().runtime(table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            let followed = if let Some(followed) = tables.get(table) {
                *followed
            } else {
                let followed = !runtime.def.merge_fields.is_empty()
                    && self
                        .driver
                        .keys(&mut |keys| keys.field_metas_in(&identity, table))?;
                tables.insert(*table, followed);
                followed
            };
            if !followed {
                continue;
            }
            let Some(mapping) = self.id_hosted(table, hosted)? else {
                continue;
            };
            let row = self.fields_row_now(table, &mapping.local_id)?;
            for def in &runtime.def.merge_fields {
                let place = ((*table).to_owned(), row.clone(), def.field.clone());
                let Some(meta) = self
                    .driver
                    .keys(&mut |keys| keys.field_meta_read(at_place(&identity, &place)))?
                else {
                    continue;
                };
                let owed = self.fields_owed(&place)?.is_some();
                let pending = owed || self.fields_recorded(&place)?;
                out.push(Followed {
                    reference: super::reference(table, hosted, &def.field),
                    place,
                    cursor: meta.cursor,
                    owed,
                    pending,
                    bound: meta
                        .unlanded()
                        .map(|unlanded| unlanded.grant.up_to)
                        .or_else(|| meta.round.and_then(|round| round.bound)),
                });
            }
        }
        Ok(out)
    }

    pub(crate) fn fields_hosted(&self, table: &str, row: &str) -> Result<String, StorageError> {
        Ok(
            match self.id_read(table, row)?.map(|mapping| mapping.mapping) {
                Some(
                    IdMappingContent::Mapped { convex_id }
                    | IdMappingContent::Deleted {
                        convex_id: Some(convex_id),
                    },
                ) => convex_id,
                _ => row.to_owned(),
            },
        )
    }

    pub(crate) fn fields_disclosers(
        &self,
        table: &str,
        row: &str,
    ) -> Result<Vec<String>, StorageError> {
        let identity = self.fields_identity();
        let hosted = self.fields_hosted(table, row)?;
        self.driver
            .keys(&mut |keys| keys.membership_row_subscriptions(&identity, table, &hosted))
    }

    pub(crate) fn fields_pending(&self, place: &FieldPlace) -> Result<bool, StorageError> {
        Ok(self.fields_owed(place)?.is_some() || self.fields_recorded(place)?)
    }

    fn fields_recorded(&self, place: &FieldPlace) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        // docs/spec/sync/reclaim.yaml, Fresh: a retired writer's queued records are the store's
        // own as the current writer's are.
        let mut writers: Vec<Writer> = self.fields_replica()?.writer.into_iter().collect();
        if let Some(record) = self.read_replica_for_identity(&identity)? {
            writers.extend(
                record
                    .retired
                    .iter()
                    .map(|retired| Writer::replica(&Hex::encode(&retired.id))),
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
                // docs/spec/sync/push.yaml, Ordered
                let answered = keys.field_deferred_last(at, writer)?.unwrap_or(0);
                if !keys.field_own_after(at, writer, answered, 1)?.is_empty() {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    #[cfg(feature = "counters")]
    pub(crate) fn fields_spent(
        &self,
        place: &FieldPlace,
    ) -> Result<Vec<(Writer, u64)>, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let meta = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
        Ok(meta.map_or_else(Vec::new, |meta| {
            meta.spent
                .iter()
                .map(|(writer, counter, _)| (*writer, *counter))
                .collect()
        }))
    }

    pub(crate) fn fields_unshown(&self, limit: usize) -> Result<Vec<Unshown>, StorageError> {
        let identity = self.fields_identity();
        let owed = self
            .driver
            .keys(&mut |keys| keys.field_owed_list(&identity, limit))?;
        Ok(owed
            .into_iter()
            .map(|(place, writer, owed)| Unshown {
                field: super::reference(&place.0, &place.1, &place.2),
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

    /// The first queued record the field is owed an answer to: the current writer's, else the
    /// first retired writer's.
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

    /// docs/spec/fields/log.yaml, Reread: the replica of the writer the field is owed rows of,
    /// the current one first, else a retired one's (docs/spec/sync/reclaim.yaml, Fresh).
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
        Ok(self.replica_named(&owed)?.map(|id| Hex::encode(&id)))
    }

    pub(crate) fn fields_ended(&self) -> Result<Vec<String>, StorageError> {
        let left: Vec<FieldPlace> = self.store().fields.lock().left.drain().collect();
        let identity = self.fields_identity();
        let mut gone = Vec::with_capacity(left.len());
        for place in left {
            let at = at_place(&identity, &place);
            if self
                .driver
                .keys(&mut |keys| keys.field_meta_read(at))?
                .is_none()
            {
                gone.push(super::reference(&place.0, &place.1, &place.2));
            }
        }
        Ok(gone)
    }

    /// docs/spec/fields/feeds.yaml, Tail, Walked
    pub(super) fn fields_page_tails(
        &self,
        tails: &[crate::types::PageTail],
        out: &mut crate::types::RemotePageWriteResult,
    ) -> Result<(), StorageError> {
        if tails.is_empty() {
            return Ok(());
        }
        let identity = self.fields_identity();
        let mut rows: BTreeMap<(&str, &str), Vec<Tailed>> = BTreeMap::new();
        let mut fed_at: FxHashMap<FieldPlace, usize> = FxHashMap::default();
        for page in tails {
            let place = (page.table.clone(), page.row.clone(), page.field.clone());
            let at = at_place(&identity, &place);
            let held = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
            let covered = held
                .as_ref()
                .and_then(|meta| meta.cursor)
                .is_some_and(|cursor| page.tail.cursor.is_none_or(|end| end <= cursor));
            let past = held.as_ref().is_some_and(|meta| {
                meta.unlanded()
                    .is_some_and(|unlanded| page.up_to > unlanded.grant.up_to)
                    || meta
                        .round
                        .and_then(|round| round.bound)
                        .is_some_and(|bound| page.up_to > bound)
            });
            let dropped;
            let tail = if covered || past {
                dropped = Tail {
                    rows: Vec::new(),
                    prefix: 0,
                    cursor: None,
                    more: page.tail.more,
                };
                &dropped
            } else {
                if held.is_some() {
                    let (filed, commit) = self.id_name(&page.named)?;
                    out.filed.extend(filed);
                    out.tailed.extend(commit);
                }
                &page.tail
            };
            let (mut kept, mut taken) = (None, None);
            let (fed, committed) = self.fields_tail(
                &place,
                (tail, Some(page.up_to)),
                &mut out.flipped,
                (&mut kept, &mut taken),
            )?;
            out.tailed.extend(committed);
            if page.walked && page.tail.more && page.tail.rows.is_empty() {
                self.fields_unreached(&place)?;
            }
            self.store().fields.lock().changed.insert(place.clone());
            rows.entry((&page.table, &page.row))
                .or_default()
                .push(Tailed {
                    field: page.field.clone(),
                    up_to: Some(page.up_to),
                    ended: !page.tail.more && matches!(fed, Fed::Applied { stalled: false, .. }),
                    meta: kept,
                    taken,
                });
            fed_at.insert(place.clone(), out.fed.len());
            out.fed.push((place, fed));
        }
        for (row, tailed) in rows {
            for (place, committed) in self.fields_row(row, tailed, Some(&mut out.flipped))? {
                if committed.is_empty() {
                    continue;
                }
                out.tailed.extend(committed);
                match fed_at.get(&place).and_then(|at| out.fed.get_mut(*at)) {
                    Some((_, Fed::Applied { moved, .. })) => *moved = true,
                    Some(_) => {}
                    None => out.fed.push((
                        place,
                        Fed::Applied {
                            moved: true,
                            stalled: false,
                        },
                    )),
                }
            }
        }
        self.fields_settled();
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Unrendered: the landed fields of `row` render together, once
    /// each has read its tail to the row's bound: the bound the row holds while it waits, or else
    /// the one `tailed`, the tails this write filed, were read through. A tail short of it, or
    /// rows to show beside a landed field no tail of this write read, makes the row wait: each
    /// of its landed fields holds the round, so the driver reads every one through the bound and
    /// no page or push answer renders a field with rows the round holds back
    /// (docs/spec/fields/merge.yaml, Cut). Answers each field it rendered and the commits that
    /// showed it.
    #[expect(
        clippy::too_many_lines,
        reason = "one row's round: its fields' reach, then each field's window, meta and render"
    )]
    fn fields_row(
        &self,
        (table, row): (&str, &str),
        mut tailed: Vec<Tailed>,
        mut filing: Option<&mut Vec<RetainedRevision>>,
    ) -> Result<Vec<(FieldPlace, Vec<CommitResult>)>, StorageError> {
        let identity = self.fields_identity();
        let runtime = self.store().runtime(table)?;
        let mut landed = Vec::with_capacity(runtime.def.merge_fields.len());
        // A later tail of the row can file another member's rows in a field tailed before it
        // (docs/spec/sync/peers.yaml, Placed), so only the last tail's state is current.
        let last = tailed.len().saturating_sub(1);
        for def in &runtime.def.merge_fields {
            let tail = tailed
                .iter_mut()
                .enumerate()
                .find(|(_, tail)| tail.field == def.field);
            let fed = tail.as_ref().map(|(_, tail)| (tail.up_to, tail.ended));
            let place = (table.to_owned(), row.to_owned(), def.field.clone());
            let mut meta = None;
            if let Some((at, tail)) = tail
                && at == last
            {
                meta = tail.meta.take();
            }
            let taken = tailed
                .iter_mut()
                .filter(|tail| tail.field == def.field)
                .filter_map(|tail| tail.taken.take())
                .reduce(|mut page, more| {
                    page.extend(more);
                    page
                });
            if meta.is_none() {
                let at = at_place(&identity, &place);
                meta = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
            }
            if let Some(meta) = meta
                && meta.landed()
            {
                landed.push((place, meta, fed, taken));
            }
        }
        let pinned = landed
            .iter()
            .find_map(|(_, meta, ..)| meta.round.map(|round| round.bound));
        // A field joining the round (its first, or a field that landed through a grant past the
        // pin) cannot be read back below what it filed, so the pin rises to it.
        let joined = landed
            .iter()
            .filter(|(_, meta, ..)| meta.round.is_none())
            .filter_map(|(_, _, fed, _)| fed.and_then(|(up_to, _)| up_to))
            .max();
        let bound = pinned.flatten().max(joined);
        let filed = landed.iter().any(|(_, meta, fed, taken)| {
            fed.is_some()
                && (meta.rendered.is_some() || taken.as_ref().is_some_and(|page| !page.is_empty()))
        });
        let reach: Vec<Reach> = landed
            .iter()
            .map(|(_, meta, fed, _)| match *fed {
                Some((up_to, ended)) if ended && (up_to.is_none() || up_to == bound) => {
                    Reach::Reached
                }
                Some(_) => Reach::Short,
                None => match meta.round {
                    Some(round) => round.reach,
                    None if pinned.is_none() && !filed => Reach::Reached,
                    None => Reach::Unread,
                },
            })
            .collect();
        // docs/spec/fields/log.yaml, Unrendered: a window files with the feed answer that ends
        // its round.
        let all = reach.iter().all(|reach| *reach == Reach::Reached)
            && (filing.is_some() || landed.iter().all(|(_, meta, ..)| meta.window.is_none()));
        let ended = all && pinned.is_some();
        let mut shown = Vec::new();
        let mut answered = false;
        let first = landed.first().map(|(place, ..)| place.clone());
        for ((place, mut meta, fed, taken), reach) in landed.into_iter().zip(reach) {
            let round = (!all).then_some(Round { bound, reach });
            let windowed = meta.window.is_some() || taken.is_some();
            let render = all && (meta.rendered.is_some() || windowed);
            let read = match (all, fed, meta.round) {
                (true, Some((up_to, _)), _) => up_to.or(bound).max(meta.read),
                (true, None, Some(_)) => bound.max(meta.read),
                _ => meta.read,
            };
            if meta.round == round && !render && meta.read == read && taken.is_none() {
                continue;
            }
            if meta.round.is_some() != round.is_some() {
                self.store().fields.lock().changed.insert(place.clone());
            }
            let mut committed = Vec::new();
            match (render, taken, filing.as_mut()) {
                (true, taken, Some(flipped)) if windowed => {
                    let kind = self.fields_kind(table, &place.2)?;
                    let Some(settled) = self.fields_window_file(
                        &place,
                        (&kind, &mut meta),
                        taken,
                        (&mut committed, flipped),
                    )?
                    else {
                        if !committed.is_empty() {
                            shown.push((place, committed));
                        }
                        continue;
                    };
                    answered |= settled;
                }
                (false, Some(taken), _) => self.fields_window_keep(&place, &mut meta, &taken)?,
                _ => {}
            }
            meta.read = read;
            meta.round = round;
            if render {
                meta.rendered = None;
            }
            let at = at_place(&identity, &place);
            self.driver
                .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
            if render {
                let kind = self.fields_kind(table, &place.2)?;
                committed.extend(self.fields_render(&place, &kind)?);
                shown.push((place, committed));
            }
        }
        if ended && let Some(first) = first {
            let mut released = self.fields_unpinned(table, row)?;
            if !released.is_empty() {
                match shown.last_mut() {
                    Some((_, committed)) => committed.append(&mut released),
                    None => shown.push((first, released)),
                }
            }
        }
        if answered {
            self.fields_unfollow(table, row)?;
        }
        Ok(shown)
    }

    /// docs/spec/fields/merge.yaml, Holds: the round of `row` ended, so its held fields, whose
    /// views the round kept filed unrendered, render with it. Answers the commits that showed
    /// them.
    fn fields_unpinned(&self, table: &str, row: &str) -> Result<Vec<CommitResult>, StorageError> {
        let runtime = self.store().runtime(table)?;
        let mut names = Vec::new();
        for def in &runtime.def.merge_fields {
            if def.held()? {
                names.push(super::reference(table, row, &def.field));
            }
        }
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let written = self.held_with(&names, &mut |holds| {
            for name in &names {
                if let Some(field) = holds.fields.get(name) {
                    field.stale();
                }
            }
            Ok(())
        })?;
        Ok(written.committed)
    }

    /// docs/spec/fields/merge.yaml, Holds: whether `row` keeps its held fields' moved views
    /// filed unrendered: a landed field of it a read follows holds a round, or chunk answers
    /// taken at the transition `at`, past the one the row last rendered through, pin one there,
    /// every such field read through it before the row renders at one transition. A row with no
    /// landed field a read follows, or rendered through `at`, renders them at once: no tail would
    /// end a round pinned for it (principles.Events).
    pub(super) fn fields_holding(
        &self,
        table: &str,
        row: &str,
        at: Option<i64>,
    ) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let runtime = self.store().runtime(table)?;
        let mut landed = Vec::new();
        for def in &runtime.def.merge_fields {
            let place = (table.to_owned(), row.to_owned(), def.field.clone());
            let key = at_place(&identity, &place);
            let Some(meta) = self.driver.keys(&mut |keys| keys.field_meta_read(key))? else {
                continue;
            };
            if !meta.landed() || !self.fields_read(&place)? {
                continue;
            }
            if meta.round.is_some() {
                return Ok(true);
            }
            landed.push((place, meta));
        }
        let Some(ts) = at else {
            return Ok(false);
        };
        if landed
            .iter()
            .all(|(_, meta)| meta.read.is_some_and(|read| read >= ts))
        {
            return Ok(false);
        }
        for (place, mut meta) in landed {
            meta.round = Some(Round {
                bound: Some(ts),
                reach: Reach::Unread,
            });
            let key = at_place(&identity, &place);
            self.driver
                .keys(&mut |keys| keys.field_meta_write(key, &meta))?;
            self.store().fields.lock().changed.insert(place);
        }
        Ok(true)
    }

    /// docs/spec/fields/log.yaml, Unrendered: whether `row` waits at a bound below `ts`: a landed
    /// field of it holds a round that began before the transition at `ts`, so a held field's
    /// answer there would show the row past the state its other fields render at.
    pub(super) fn fields_pinned(
        &self,
        table: &str,
        row: &str,
        ts: i64,
    ) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let runtime = self.store().runtime(table)?;
        for def in &runtime.def.merge_fields {
            let place = (table.to_owned(), row.to_owned(), def.field.clone());
            let at = at_place(&identity, &place);
            let Some(meta) = self.driver.keys(&mut |keys| keys.field_meta_read(at))? else {
                continue;
            };
            if meta.landed()
                && meta
                    .round
                    .is_some_and(|round| round.bound.is_none_or(|bound| bound < ts))
                && self.fields_read(&place)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// One field's feed answer: its rows filed in arrival order and folded, its document moved to
    /// what the fold renders once the field has landed (docs/spec/fields/log.yaml, Feed).
    pub(crate) fn fields_feed(
        &self,
        place: &FieldPlace,
        tail: &Tail,
        up_to: Option<i64>,
        flipped: &mut Vec<RetainedRevision>,
    ) -> Result<(Fed, Vec<CommitResult>), StorageError> {
        let (mut kept, mut taken) = (None, None);
        let (mut fed, mut committed) =
            self.fields_tail(place, (tail, up_to), flipped, (&mut kept, &mut taken))?;
        let tailed = Tailed {
            field: place.2.clone(),
            up_to,
            ended: !tail.more && matches!(fed, Fed::Applied { stalled: false, .. }),
            meta: kept,
            taken,
        };
        for (shown, mut rendered) in
            self.fields_row((&place.0, &place.1), vec![tailed], Some(flipped))?
        {
            if shown == *place
                && !rendered.is_empty()
                && let Fed::Applied { moved, .. } = &mut fed
            {
                *moved = true;
            }
            committed.append(&mut rendered);
        }
        self.fields_settled();
        Ok((fed, committed))
    }

    /// docs/spec/fields/log.yaml, Unrendered: the own row `page` stops at, found before any of
    /// its rows files, so a page that stops files none and the document keeps the rows it shows:
    /// a queued record whose answer has not landed, a retired writer's as the current writer's
    /// (docs/spec/sync/reclaim.yaml, Wait, Fresh), or a row past the replica's last while one is
    /// queued (docs/spec/sync/reclaim.yaml, Ahead). Filing reaches no row past the one this
    /// search stops at: its `known` never runs behind the filing's, so it ends no later. Answers
    /// that row's counter, each own row's entry read on the way by its index in `page`, and the
    /// index of the row the page would stall at. `known` follows the page as it would file, from
    /// the field's known rows and its window's, so the rows it answers, and the window's own rows,
    /// settle the queued records `fields_ahead` waits on; a row the page would stall at ends the
    /// search, as filing ends there. A page holding no row of the device's writers, of a field
    /// keeping no window, reads and keeps nothing here.
    fn fields_stop(
        &self,
        at: Place<'_>,
        page: &[(Row, bool)],
        (known, window): (&Frontier, Option<&crate::fields::Window>),
        (writer, writers): (Option<Writer>, &[Writer]),
    ) -> Result<Stop, StorageError> {
        let ours = |by: &Writer| Some(*by) == writer || writers.contains(by);
        let mut stop = Stop {
            at: None,
            owned: Vec::new(),
            stall: None,
        };
        if window.is_none() && !page.iter().any(|(row, _)| ours(&row.writer)) {
            return Ok(stop);
        }
        let mut known = known.clone();
        let mut through = 0;
        if let Some(window) = window {
            for (by, counter) in window.known.entries() {
                known.raise(*by, *counter);
            }
            through = writer.map_or_default(|own| window.known.get(&own));
        }
        let next = self.fields_replica()?.next;
        let mut answered = Vec::new();
        stop.owned.reserve(page.len());
        for (index, (row, refused)) in page.iter().enumerate() {
            if !ours(&row.writer) {
                stop.owned.push(None);
                if known.get(&row.writer) >= row.counter {
                    continue;
                }
                if !refused && !known_covers(&known, row) {
                    stop.stall = Some(index);
                    break;
                }
                known.raise(row.writer, row.counter);
                continue;
            }
            let entry = self.driver.keys(&mut |keys| {
                let Some(ordinal) = keys.field_own_read(at, &row.writer, row.counter)? else {
                    return Ok(None);
                };
                let deferred = keys.field_deferred_read(at, &row.writer, row.counter)?;
                Ok(Some((ordinal, deferred)))
            })?;
            let queued = entry.as_ref().map(|(_, deferred)| deferred.is_none());
            stop.owned.push(Some(entry));
            match queued {
                Some(true) => {
                    stop.at = Some(row.counter);
                    return Ok(stop);
                }
                Some(false) => {
                    if !refused && !known_covers(&known, row) {
                        stop.stall = Some(index);
                        break;
                    }
                    if Some(row.writer) == writer {
                        answered.push(row.counter);
                    }
                }
                None => {
                    if Some(row.writer) == writer && row.counter > next {
                        let held = self.driver.keys(&mut |keys| {
                            keys.field_own_after(at, &row.writer, through, answered.len() + 1)
                        })?;
                        if held.iter().any(|(counter, _)| !answered.contains(counter)) {
                            stop.at = Some(row.counter);
                            return Ok(stop);
                        }
                    }
                    if known.get(&row.writer) >= row.counter {
                        continue;
                    }
                    if !refused && !known_covers(&known, row) {
                        stop.stall = Some(index);
                        break;
                    }
                    known.raise(row.writer, row.counter);
                }
            }
        }
        Ok(stop)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one transaction's steps, in the order the answer's rows take them"
    )]
    fn fields_tail(
        &self,
        place: &FieldPlace,
        (tail, up_to): (&Tail, Option<i64>),
        flipped: &mut Vec<RetainedRevision>,
        (kept, taken): (&mut Option<Meta>, &mut Option<Page>),
    ) -> Result<(Fed, Vec<CommitResult>), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let Some(mut meta) = self.driver.keys(&mut |keys| keys.field_meta_read(at))? else {
            return Ok((
                Fed::Applied {
                    moved: false,
                    stalled: false,
                },
                Vec::new(),
            ));
        };
        let writer = self.fields_replica()?.writer;
        let writers = self.replica_writers()?;
        let kind = self.fields_kind(&place.0, &place.2)?;
        let before = meta.known.clone();
        let mut stalled = false;
        let mut committed = Vec::new();
        let mut reading = Pager::default();
        #[cfg(feature = "counters")]
        let bases = crate::Phase::enter("feed: bases read");
        for held in &tail.rows {
            let named = Pager::writer(&held.row).map_err(|_| corrupt("a feed's row"))?;
            if !reading.holds(&named) {
                let base = self
                    .driver
                    .keys(&mut |keys| keys.field_base_read(at, &named))?;
                reading.load(named, base);
            }
        }
        #[cfg(feature = "counters")]
        drop(bases);
        #[cfg(feature = "counters")]
        let rows = crate::Phase::enter("feed: rows filed");
        let mut page = Vec::with_capacity(tail.rows.len());
        for held in &tail.rows {
            let Some(row) = reading
                .read(&held.row)
                .map_err(|_| corrupt("a feed's row"))?
            else {
                stalled = true;
                break;
            };
            page.push((row.clone(), held.refused));
        }
        let stop = self.fields_stop(
            at,
            &page,
            (&meta.known, meta.window.as_ref()),
            (writer, &writers),
        )?;
        if let Some(counter) = stop.at {
            self.fields_risen(place, &before, &meta)?;
            return Ok((Fed::Wait(counter), committed));
        }
        // docs/spec/fields/log.yaml, Unrendered: from the page holding a row the device holds
        // pending, the field's pages file with the row's render.
        if meta.landed()
            && (meta.window.is_some()
                || stop
                    .owned
                    .iter()
                    .any(|entry| matches!(entry, Some(Some(_)))))
        {
            stalled |= stop.stall.is_some();
            if !stalled {
                if !self.fields_window_sown(at, &mut meta, &page)? {
                    self.fields_unsown(place)?;
                    return Ok((
                        Fed::Applied {
                            moved: false,
                            stalled: false,
                        },
                        committed,
                    ));
                }
                // docs/spec/sync/reclaim.yaml, Ahead: the replica moves past a copy's row when
                // the page is kept, so no write made while the row waits takes its counter.
                for ((row, _), entry) in page.iter().zip(&stop.owned) {
                    if matches!(entry, Some(None)) && Some(row.writer) == writer {
                        self.fields_ahead(row)?;
                    }
                }
                meta.cursor = tail.cursor.max(meta.cursor);
                for (named, base) in reading.through(tail.prefix).entries() {
                    self.driver
                        .keys(&mut |keys| keys.field_base_write(at, named, base))?;
                }
                self.driver
                    .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
                *taken = Some(page);
            }
            *kept = Some(meta);
            return Ok((
                Fed::Applied {
                    moved: false,
                    stalled,
                },
                committed,
            ));
        }
        let Some(filed) = self.fields_file_rows(
            place,
            (&kind, &mut meta),
            (page, stop.owned),
            (writer, &writers),
            (&mut committed, flipped),
        )?
        else {
            return Ok((
                Fed::Applied {
                    moved: false,
                    stalled: false,
                },
                committed,
            ));
        };
        let (mut moved, answered) = (filed.moved, filed.answered);
        stalled |= filed.stalled;
        #[cfg(feature = "counters")]
        drop(rows);
        #[cfg(feature = "counters")]
        let landing_phase = crate::Phase::enter("feed: bases written and landing");
        if !stalled {
            meta.cursor = tail.cursor.max(meta.cursor);
            for (named, base) in reading.through(tail.prefix).entries() {
                self.driver
                    .keys(&mut |keys| keys.field_base_write(at, named, base))?;
            }
        }
        let bound = match meta.unlanded() {
            Some(unlanded) => Some(unlanded.grant.up_to),
            None => self
                .driver
                .keys(&mut |keys| keys.field_grant_read(at))?
                .map(|grant| grant.up_to),
        };
        let current = bound.is_some() && bound == up_to;
        // docs/spec/fields/merge.yaml, Unlogged
        if !meta.landed() && !tail.more && current && meta.next == 0 && !super::held::holds(&kind) {
            let seeded = match meta.unlanded() {
                Some(unlanded) => !unlanded.opened && unlanded.base != digest_of(&empty(&kind)?),
                None => self
                    .doc_before(&place.0, &place.1)?
                    .and_then(|doc| doc.get(place.2.as_str()).cloned())
                    .map_or(Ok(None), |rendered| seeds(&kind, &rendered))?
                    .unwrap_or(false),
            };
            if seeded {
                self.driver
                    .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
                return Ok((Fed::Unseeded, Vec::new()));
            }
        }
        let landing = !meta.landed() && !tail.more && current && !stalled;
        if landing {
            let unlanded = meta.land();
            let handed = unlanded.is_some();
            if !self.fields_compile(place, &kind, &mut meta, unlanded)? {
                return Ok((
                    Fed::Applied {
                        moved: false,
                        stalled,
                    },
                    committed,
                ));
            }
            if handed {
                self.store().fields.lock().changed.insert(place.clone());
            }
        }
        if meta.landed() && self.fields_risen(place, &before, &meta)? {
            moved = true;
            if let Some(risen) = self.driver.keys(&mut |keys| keys.field_meta_read(at))? {
                meta = risen;
            }
        }
        #[cfg(feature = "counters")]
        drop(landing_phase);
        if meta.landed() && (moved || landing) {
            meta.rendered.get_or_insert(before);
        }
        self.driver
            .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
        if answered {
            self.fields_unfollow(&place.0, &place.1)?;
        } else {
            *kept = Some(meta);
        }
        Ok((
            Fed::Applied {
                moved: landing || !committed.is_empty(),
                stalled,
            },
            committed,
        ))
    }

    /// Files `rows`, a page's or a window's, in the order they came, each own row's entry where
    /// the page's stop search read it (`owned`), passing each row as the next is filed and the
    /// last once all are. Answers what filing them did, none where the deployment's first row
    /// is not the seed the field stands on (docs/spec/fields/log.yaml, Born).
    fn fields_file_rows(
        &self,
        place: &FieldPlace,
        (kind, meta): (&Kind, &mut Meta),
        (rows, mut owned): (Page, Vec<Option<Owned>>),
        (writer, writers): (Option<Writer>, &[Writer]),
        (committed, flipped): (&mut Vec<CommitResult>, &mut Vec<RetainedRevision>),
    ) -> Result<Option<Filed>, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let mut filed = Filed::default();
        let mut passing = None;
        let mut refiled: Vec<Writer> = Vec::new();
        for (index, (taken, refused)) in rows.into_iter().enumerate() {
            let row = &taken;
            if let Some((by, counter)) = passing.take() {
                meta.pass(writer, by, counter);
            }
            passing = Some((row.writer, row.counter));
            let read = owned
                .get_mut(index)
                .and_then(Option::take)
                .filter(|_| !refiled.contains(&row.writer));
            let entry = match read {
                Some(entry) => entry,
                None => self.driver.keys(&mut |keys| {
                    let Some(ordinal) = keys.field_own_read(at, &row.writer, row.counter)? else {
                        return Ok(None);
                    };
                    let deferred = keys.field_deferred_read(at, &row.writer, row.counter)?;
                    Ok(Some((ordinal, deferred)))
                })?,
            };
            if let Some((ordinal, deferred)) = entry {
                if !refused && !known_covers(&meta.known, row) {
                    filed.stalled = true;
                    break;
                }
                let after = meta.after(writer, row);
                let (by, counter) = (row.writer, row.counter);
                let (listed, kept) = self.fields_answered(
                    place,
                    kind,
                    ordinal,
                    (taken, after),
                    refused.then_some(crate::types::Rejection::Rejected),
                    deferred.as_ref(),
                )?;
                self.fields_unstood(at, meta, (&by, counter))?;
                self.fields_unretire(at, writer, meta)?;
                committed.extend(listed);
                flipped.extend(kept);
                filed.moved = true;
                filed.answered = true;
                continue;
            }
            if meta.seed.is_some() && row.writer == Writer::deployment() && row.counter == 1 {
                if !self.fields_sown(at, row)? {
                    self.fields_unsown(place)?;
                    return Ok(None);
                }
                meta.seed = None;
                self.store()
                    .sown
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            let own = Some(row.writer) == writer;
            if meta.known.get(&row.writer) >= row.counter {
                if !(own || refused) {
                    continue;
                }
                let holds = self.fields_fold(place, kind, &mut |fold| {
                    Ok(fold.holds(&row.writer, row.counter))
                })?;
                if refused && holds {
                    return Err(refused_settled());
                }
                if holds || refused {
                    continue;
                }
            }
            if !refused && !known_covers(&meta.known, row) {
                filed.stalled = true;
                break;
            }
            if own {
                self.fields_ahead(row)?;
            }
            let by = row.writer;
            self.fields_take(place, kind, meta, taken, refused)?;
            if Some(by) == writer || writers.contains(&by) {
                refiled.push(by);
            }
            filed.moved = true;
        }
        if !filed.stalled
            && let Some((by, counter)) = passing
        {
            meta.pass(writer, by, counter);
        }
        Ok(Some(filed))
    }

    /// docs/spec/fields/log.yaml, Born: whether the field still stands on the seed the device
    /// laid, checked as a page holding the deployment's first row is kept, so the window never
    /// holds a seed the render would find is another start's.
    fn fields_window_sown(
        &self,
        at: Place<'_>,
        meta: &mut Meta,
        page: &[(Row, bool)],
    ) -> Result<bool, StorageError> {
        if meta.seed.is_none() {
            return Ok(true);
        }
        let Some((seed, _)) = page
            .iter()
            .find(|(row, _)| row.writer == Writer::deployment() && row.counter == 1)
        else {
            return Ok(true);
        };
        if !self.fields_sown(at, seed)? {
            return Ok(false);
        }
        meta.seed = None;
        self.store()
            .sown
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(true)
    }

    /// docs/spec/fields/log.yaml, Unrendered: the pages the field's window kept and the page
    /// `taken` this answer brought, filed at once as the row renders, a page decoded at a time.
    /// Answers whether a row of the device's own settled, its row then let go of where nothing
    /// else keeps it; none where the deployment's first row is not the seed the field stands on,
    /// the field then let go (docs/spec/fields/log.yaml, Born).
    fn fields_window_file(
        &self,
        place: &FieldPlace,
        (kind, meta): (&Kind, &mut Meta),
        taken: Option<Page>,
        (committed, flipped): (&mut Vec<CommitResult>, &mut Vec<RetainedRevision>),
    ) -> Result<Option<bool>, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let pages = meta.window.take().map_or_default(|window| window.pages);
        let mut taken = taken.filter(|page| !page.is_empty());
        if pages == 0 && taken.is_none() {
            return Ok(Some(false));
        }
        let writer = self.fields_replica()?.writer;
        let writers = self.replica_writers()?;
        let before = meta.known.clone();
        let mut answered = false;
        for page in 0..=pages {
            let rows = if page < pages {
                self.driver
                    .keys(&mut |keys| keys.field_window_page(at, page))?
            } else {
                match taken.take() {
                    Some(rows) => rows,
                    None => break,
                }
            };
            let Some(filed) = self.fields_file_rows(
                place,
                (kind, meta),
                (rows, Vec::new()),
                (writer, &writers),
                (committed, flipped),
            )?
            else {
                return Ok(None);
            };
            if filed.stalled {
                return Err(corrupt("a window's row before a row its frontier names"));
            }
            answered |= filed.answered;
        }
        if pages > 0 {
            self.driver.keys(&mut |keys| keys.field_window_drop(at))?;
        }
        if self.fields_risen(place, &before, meta)?
            && let Some(risen) = self.driver.keys(&mut |keys| keys.field_meta_read(at))?
        {
            *meta = risen;
        }
        Ok(Some(answered))
    }

    /// docs/spec/fields/log.yaml, Unrendered: the page `taken` kept in the field's window, after
    /// the pages it keeps, until the row renders.
    fn fields_window_keep(
        &self,
        place: &FieldPlace,
        meta: &mut Meta,
        taken: &[(Row, bool)],
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let window = meta.window.get_or_insert_with(|| crate::fields::Window {
            pages: 0,
            known: Frontier::default(),
        });
        if taken.is_empty() {
            return Ok(());
        }
        let page = window.pages;
        for (index, (row, refused)) in (0_u64..).zip(taken) {
            self.driver
                .keys(&mut |keys| keys.field_window_write(at, (page, index), (row, *refused)))?;
            window.known.raise(row.writer, row.counter);
        }
        window.pages += 1;
        Ok(())
    }

    /// Files one row a feed brought: the row, or the bare counter of one the deployment refused
    /// (docs/spec/fields/merge.yaml, Ready).
    fn fields_take(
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

    fn fields_file(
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
            if matches!(logged, Logged::Held(_)) {
                keys.field_own_write(at, &writer, counter, ordinal)?;
            }
            Ok(())
        })?;
        if matches!(logged, Logged::Held(_)) {
            self.fields_flipped(place)?;
        }
        if self.fields_resident(at)? {
            let (_, reader) = self.fields_writer()?;
            self.fields_fold(place, kind, &mut |fold| {
                match logged {
                    Logged::Settled(row, _) => fold.apply(row),
                    Logged::Held(row) => fold.restore(row, &reader),
                    Logged::Spent(writer, counter) => fold.spend(writer, *counter),
                }
                .map_err(engine)
            })?;
        }
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Ready: a row of a writer files below that writer's rows the
    /// device holds above it, which fold again after it: a record's run can write at head a field
    /// the record carried no row of, while the device has written that field since
    /// (docs/spec/fields/log.yaml, Written), and below a spend (docs/spec/sync/reclaim.yaml, Spent).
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
            let Some(Logged::Held(row)) = held else {
                return Err(corrupt("a held row's entry names no held row"));
            };
            rows.push(Logged::Held(row));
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

    /// docs/spec/sync/reset.md, Denied: each of `denied`, a record of one of this replica's
    /// writers, the current one or one a fresh writer at an open retired, by its writer, its
    /// field's reference and counter, which the deployment answered merged and a reset cleared
    /// untold, refused as its log refusing it would refuse it where the store holds its deferred
    /// row, its write kept as a `rejected` revision under its rejection. The places are those the
    /// store holds a deferred row of, so what it reads is what it holds unsettled.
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
            named.insert(super::reference(&place.0, &hosted, &place.2), place);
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
            let Some(Logged::Held(mine)) = self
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

    /// docs/spec/fields/merge.yaml, Unsettled: the log answers a row the device holds. Settled, it
    /// is the log's row at the log's stamp; refused, it leaves the fold, and a write the device
    /// was told merged keeps a `rejected` revision under the refusal (docs/spec/fields/log.yaml,
    /// Flipped).
    fn fields_answered(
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
        let Some(Logged::Held(mine)) = held else {
            return Err(corrupt("a held row's entry names no held row"));
        };
        let (writer, counter) = (row.writer, row.counter);
        let same = mine.frontier == row.frontier && Op::bytes(&mine.ops) == Op::bytes(&row.ops);
        if refused || Op::bytes(&mine.ops) != Op::bytes(&row.ops) {
            self.fields_lowered(
                place,
                kind,
                &FxHashMap::from_iter([(writer, counter)]),
                false,
            )?;
        }
        let (mut listed, mut flipped) = (None, Vec::new());
        if let (Some(rejection), Some(deferred)) = (refusal, deferred) {
            listed =
                self.fields_flip_archive(place, kind, &mine, deferred, rejection, &mut flipped)?;
            self.store()
                .flipped
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        if refused || !same {
            self.fields_replaced(place, (writer, counter), false, Some(&Logged::Held(mine)))?;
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
            keys.field_ask_delete(at, &writer, counter)?;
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
        self.fields_refused_archive(place, stays(value), deferred, Some(rejection), flipped)
    }

    /// The refused write `deferred` of the row `place` names kept as its `rejected` revision: the
    /// row as held, its field `place` names as the write rendered it (`value`), or the revision an
    /// earlier archive of the write and row kept with that field written over it.
    /// docs/spec/mutations/revisions.yaml, Denial
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn fields_refused_archive(
        &self,
        place: &FieldPlace,
        value: Option<Value>,
        deferred: &Deferred,
        rejection: Option<crate::types::Rejection>,
        flipped: &mut Vec<RetainedRevision>,
    ) -> Result<Option<CommitResult>, StorageError> {
        let (table, id, field) = place;
        let Some(doc) = self.doc_before(table, id)? else {
            return Ok(None);
        };
        let creation_time = match doc.get("_creationTime") {
            Some(Value::Float64(time)) => *time,
            _ => 0.0,
        };
        let kept = if self.rev_refused_held(&deferred.mutation_id, table, id)? {
            self.rev_refused_value(&deferred.mutation_id, table, id)?
        } else {
            None
        };
        let mut object = match kept {
            Some(Value::Object(kept)) => kept,
            _ => Object::clone(&doc),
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
        let archive = super::revision::Archive {
            mutation_id: &deferred.mutation_id,
            time: deferred.time,
            left: &[],
            refused: rejection.map(|rejection| super::revision::Refused::of(rejection, None)),
        };
        let listed = self.rev_list_archived(
            &archive,
            &super::revision::Images::new(&images),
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

    fn fields_kept(&self, place: &FieldPlace, row: &Row) -> Result<Option<Value>, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        self.driver
            .keys(&mut |keys| keys.field_shown_read(at, &row.writer, row.counter))
    }

    /// docs/spec/mutations/revisions.yaml, Shown
    fn fields_view(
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
                Some(Logged::Held(last)) => {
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
        // docs/spec/mutations/revisions.yaml, Shown; docs/spec/fields/merge.yaml, Ready: no
        // settled row folds above a pending one of its writer.
        let pending = versions
            .iter()
            .filter(|((writer, counter), version)| {
                *writer == own
                    && named(writer, *counter)
                    && matches!(version, Some(Logged::Held(_)))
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
                    Some(Logged::Settled(row, _))
                        if row.writer == own
                            && pending.is_some_and(|pending| row.counter > pending) =>
                    {
                        Some(Logged::Held(Row {
                            stamp: PENDING,
                            ..row
                        }))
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

    /// docs/spec/mutations/revisions.yaml, Shown
    fn fields_replaced(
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
        crate::WAS_KEPT[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        #[cfg(feature = "counters")]
        for retired in self.replica_writers()?.iter().filter(|each| **each != own) {
            if !self
                .driver
                .keys(&mut |keys| keys.field_own_after(at, retired, 0, 1))?
                .is_empty()
            {
                crate::WAS_KEPT[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                break;
            }
        }
        self.driver.keys(&mut |keys| {
            keys.field_was_write(at, replica.base + replica.next, (&writer, counter), was)
        })
    }

    fn fields_unreplaced(&self, place: &FieldPlace) -> Result<(), StorageError> {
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

    fn fields_rendering(&self) {
        self.store()
            .rendered
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// How many times a fold rendered a field's value.
    pub(crate) fn fields_rendered_count(&self) -> u64 {
        self.store()
            .rendered
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    fn fields_unretire(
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

    /// docs/spec/storage/fields/cost.md, Reopen
    pub(crate) fn fields_replayed_count(&self) -> u64 {
        self.store()
            .replayed
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn fields_retried_count(&self) -> u64 {
        self.store()
            .retried
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn fields_walked_count(&self) -> u64 {
        self.store()
            .walked
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How many merged writes the feed later refused (docs/spec/fields/log.yaml, Flipped).
    pub(crate) fn fields_flipped_count(&self) -> u64 {
        self.store()
            .flipped
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    fn fields_resident(&self, at: Place<'_>) -> Result<bool, StorageError> {
        let key = self.driver.keys(&mut |keys| {
            Ok(keys
                .place(crate::keyspace::table::Table::FieldMeta, at)?
                .into_bytes())
        })?;
        Ok(self.store().fields.lock().folds.contains_key(&key))
    }

    fn fields_value(&self, place: &FieldPlace, kind: &Kind) -> Result<Value, StorageError> {
        self.fields_rendering();
        let mut value =
            self.fields_fold(place, kind, &mut |fold| fold.value(None).map_err(engine))?;
        let runtime = self.store().runtime(&place.0)?;
        self.localize_ids(&runtime.def, &place.2, &mut value)?;
        Ok(value)
    }

    /// docs/spec/fields/base.yaml, Landed: the document shows what the fold renders at the landing
    /// the store stands at.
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

    /// Moves the document's value of a landed field to what its fold renders, writing nothing
    /// where it already holds that. A field with rows its row's round holds back renders at the
    /// frontier it last rendered, which a record leaving the fold took below it (`Meta::fall`),
    /// with the device's own rows: the record leaves every field of the row at once and nothing
    /// filed past that frontier shows (docs/spec/fields/log.yaml, Unrendered;
    /// `lean/Embedded/Snapshot.lean`, `removal_whole`).
    fn fields_render(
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
        committed.push(self.commit(
            &mut WriteBatch {
                doc_writes: vec![write],
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                changes: CommitChanges::Rows,
                ..CommitOptions::default()
            },
        )?);
        Ok(committed)
    }

    /// docs/spec/storage/outbox.md
    pub(super) fn fields_record(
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
            if Writer::replica(&Hex::encode(&retired.id)) == *writer {
                range = Some((from, retired.through));
                break;
            }
            from = from.max(retired.through.saturating_add(1));
        }
        if range.is_none() && Writer::replica(&Hex::encode(&replica.id)) == *writer {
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

    /// The landed collaborative fields of the row `id` keep what the device's document holds of
    /// them: the fold renders them, and a page's value of one only trails it
    /// (docs/spec/fields/log.yaml, Feed). A held field holding records the deployment has not
    /// folded keeps its view, those records with it, and one holding none its head's render where
    /// the page's value is that head's (docs/spec/fields/base.yaml, Device).
    pub(super) fn fields_overlay(
        &self,
        table: &str,
        id: &str,
        row: &mut value::Shared,
    ) -> Result<(), StorageError> {
        let runtime = self.store().runtime(table)?;
        if runtime.def.merge_fields.is_empty() {
            return Ok(());
        }
        let identity = self.fields_identity();
        let mut held = None;
        let mut edits = Vec::new();
        for (def, kind) in runtime.def.merge_fields.iter().zip(&runtime.kinds) {
            if super::held::holds(kind) {
                let value = paged(row, &def.field)?;
                if let Some(view) = self.held_view((table, id, &def.field), value.as_ref())? {
                    edits.push((def.field.as_str(), stays(view)));
                }
                continue;
            }
            let at = Place {
                identity: &identity,
                table,
                row: id,
                field: &def.field,
            };
            let (landed, unlanded) = self
                .driver
                .keys(&mut |keys| keys.field_meta_read(at))?
                .map_or((false, false), |meta| {
                    (meta.landed(), meta.unlanded().is_some())
                });
            if !landed && !unlanded {
                continue;
            }
            if held.is_none() {
                held = Some(self.doc_before(table, id)?);
            }
            let kept = match held.as_ref().and_then(Option::as_ref) {
                Some(doc) => at_path(doc, &def.field).cloned(),
                None if landed => {
                    let place = (table.to_owned(), id.to_owned(), def.field.clone());
                    let kind = self.fields_kind(table, &def.field)?;
                    stays(self.fields_value(&place, &kind)?)
                }
                None => None,
            };
            edits.push((def.field.as_str(), kept));
        }
        if let Some(patched) = crate::data::put_paths(row, edits)? {
            *row = patched;
        }
        Ok(())
    }

    /// The writer the queued `push` was written under: a retired one's while the replica holds it
    /// retired, else the current one (docs/spec/sync/reclaim.yaml, Fresh).
    fn fields_pushed(&self, commit_seq: i64) -> Result<Option<Writer>, StorageError> {
        let identity = self.fields_identity();
        let current = self.fields_replica()?.writer;
        let Some(record) = self.read_replica_for_identity(&identity)? else {
            return Ok(current);
        };
        let of = record.writer_of(commit_seq);
        if of == record.id {
            return Ok(current);
        }
        Ok(Some(Writer::replica(&Hex::encode(&of))))
    }

    /// Resolves the rows of the queued `push` by its answer: each stands stamped, is replaced by
    /// a head row, or is refused and spent; the document follows what its fold then renders.
    pub(super) fn fields_settle(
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
            let row = self.fields_row_now(wrote.table, &wrote.row_id)?;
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
            let reference = super::reference(&place.0, &place.1, &place.2);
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
                    let unlogged = held.as_ref().filter(|_| !reclaimed);
                    self.fields_unlogged_own(&place, &kind, &mut meta, unlogged)?;
                    if flipped && let Some(Logged::Held(mine)) = &held {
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

    /// docs/spec/fields/log.yaml, Spent, Lowered: a push answer refused the device's own row
    /// `held`, which the log never holds, so the field falls below it as it does below another
    /// writer's; a retired writer's is another writer's to the deployment (Stated), so each row of
    /// the current writer standing on it is lowered first.
    fn fields_unlogged_own(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        meta: &mut Meta,
        held: Option<&Logged>,
    ) -> Result<(), StorageError> {
        let Some(Logged::Held(mine)) = held else {
            return Ok(());
        };
        if Some(mine.writer) != self.fields_replica()?.writer {
            let low = FxHashMap::from_iter([(mine.writer, mine.counter)]);
            self.fields_lowered(place, kind, &low, false)?;
        }
        meta.unlog(mine.writer, mine.counter, mine.frontier.get(&mine.writer));
        Ok(())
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

    /// docs/spec/sync/reclaim.yaml, Reclaimed: `stood` stands while a held row of the writer stands
    /// above it, and the known frontier falls no lower than the rows the feed filed (Filed).
    fn fields_unstood(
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
            let Some(Logged::Held(row)) = self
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
                if wrote.table == place.0
                    && wrote.field == place.2
                    && self.fields_row_now(&wrote.table, &wrote.row_id)? == place.1
                {
                    let named = (wrote.table, wrote.row_id, wrote.field);
                    self.fields_show(&mut push.after_images, &named, value.clone())?;
                }
            }
            self.queued_push_held_write(&record.mutation_id, &push)?;
        }
        Ok(())
    }

    /// What each row of `push` shows of its fields, the value its device showed: read before the
    /// answer resolves them, for the revisions of a refused or headed write
    /// (docs/spec/mutations/revisions.yaml, Named).
    pub(super) fn fields_images(
        &self,
        push: &crate::push::Push,
    ) -> Result<Vec<(FieldPlace, Value)>, StorageError> {
        let identity = self.fields_identity();
        let Some(writer) = self.fields_pushed(push.commit_seq)? else {
            return Ok(Vec::new());
        };
        let mut images = Vec::with_capacity(push.fields.len());
        let dot = push.counter + 1;
        for wrote in &push.fields {
            let row = self.fields_row_now(&wrote.table, &wrote.row_id)?;
            let place = (wrote.table.clone(), row, wrote.field.clone());
            let Some(ordinal) = self
                .driver
                .keys(&mut |keys| keys.field_own_read(at_place(&identity, &place), &writer, dot))?
            else {
                continue;
            };
            let Some(Logged::Held(authored)) = self
                .driver
                .keys(&mut |keys| keys.field_row_read(at_place(&identity, &place), ordinal))?
            else {
                continue;
            };
            if push.after_images.iter().any(|image| {
                matches!(
                    image,
                    crate::push::Image::Value { table, row_id, value: Value::Object(fields), .. }
                        if *table == wrote.table
                            && *row_id == wrote.row_id
                            && at_path(fields, &wrote.field).is_some()
                )
            }) {
                continue;
            }
            let kind = self.fields_kind(&place.0, &place.2)?;
            let mut value = self.fields_image(&place, &kind, &authored)?;
            let runtime = self.store().runtime(&place.0)?;
            self.localize_ids(&runtime.def, &place.2, &mut value)?;
            images.push((
                (
                    wrote.table.clone(),
                    wrote.row_id.clone(),
                    wrote.field.clone(),
                ),
                value,
            ));
        }
        Ok(images)
    }

    /// docs/spec/mutations/revisions.yaml, Named
    fn fields_image(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        authored: &Row,
    ) -> Result<Value, StorageError> {
        if let Some(kept) = self.fields_kept(place, authored)? {
            return Ok(kept);
        }
        self.fields_view(place, kind, authored)?.map_err(engine)
    }

    /// The id the store files `row` under now: a minted id while its row's mapping is filed under
    /// it, else the hosted id its lineage names once the insert's settlement moved the row
    /// (docs/spec/storage/ids.md, Settled).
    pub(super) fn fields_row_now(&self, table: &str, row: &str) -> Result<String, StorageError> {
        if value::Minted::decode(row).is_none() || self.id_read(table, row)?.is_some() {
            return Ok(row.to_owned());
        }
        Ok(self
            .lineage_read(table, row)?
            .unwrap_or_else(|| row.to_owned()))
    }

    /// The resident folds of the row `from` filed under `to`.
    pub(super) fn fields_resident_moved(
        &self,
        table: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let runtime = self.store().runtime(table)?;
        for def in &runtime.def.merge_fields {
            let keyed = |row: &str| {
                self.driver.keys(&mut |keys| {
                    Ok(keys
                        .place(
                            crate::keyspace::table::Table::FieldMeta,
                            Place {
                                identity: &identity,
                                table,
                                row,
                                field: &def.field,
                            },
                        )?
                        .into_bytes())
                })
            };
            let (old, new) = (keyed(from)?, keyed(to)?);
            let mut residents = self.store().fields.lock();
            residents.moved(&old, new);
        }
        Ok(())
    }

    /// A row left the device: nothing of its fields stays unless a queued record's rows stand.
    pub(super) fn fields_row_left(&self, table: &str, row: &str) -> Result<(), StorageError> {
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

    /// docs/spec/fields/log.yaml, Followed
    fn fields_unfollow(&self, table: &str, row: &str) -> Result<(), StorageError> {
        if self.doc_has(table, row)? || self.row_has_pending_edit(table, row)? {
            return Ok(());
        }
        self.fields_row_left(table, row)
    }

    /// The counter of the oldest queued record of the current writer: a retired writer's queued
    /// records, which a fresh writer at an unclean open leaves under their own counters
    /// (docs/spec/sync/reclaim.yaml, Fresh), count none of its answers.
    pub(crate) fn fields_front(&self) -> Result<Option<u64>, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let after = keys
                .replica_read(&identity)?
                .and_then(|replica| replica.retired.iter().map(|retired| retired.through).max());
            keys.remote_front(&identity, after)
        })
    }

    /// The mutation id of every queued push, in order.
    fn fields_queued(&self) -> Result<Vec<String>, StorageError> {
        let identity = self.fields_identity();
        Ok(self
            .driver
            .keys(&mut |keys| keys.remote_queued(&identity, None, usize::MAX))?
            .into_iter()
            .map(|(_, id)| id)
            .collect())
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: the highest of `from`'s rows in (`floor`, `named`] a
    /// receipt answered, else `floor`.
    fn fields_stamped(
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
    fn fields_kept_across(&self, from: Writer) -> Result<(), StorageError> {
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
                let Some(Logged::Held(row)) = logged else {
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

    /// docs/spec/sync/reclaim.yaml, Rotate: a fresh writer, every queued record moved to it,
    /// counted from zero, its rows renamed.
    pub(crate) fn fields_rotate(&self, to: Writer) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let mut replica = self.fields_replica()?;
        let queue = self.fields_queued()?;
        let Some(from) = replica.writer else {
            replica.writer = Some(to);
            replica.clock = 1;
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
                let row = self.fields_row_now(&wrote.table, &wrote.row_id)?;
                let place = (wrote.table.clone(), row, wrote.field.clone());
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
                let mut moved = Row::decode(&wrote.row).map_err(|_| corrupt("a queued row"))?;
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
                renames.row(&mut moved, bound);
                moved.counter = new;
                wrote.row = moved.encode();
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
                    keys.field_row_write(at, ordinal, &Logged::Held(moved.clone()))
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
        (replica.base, replica.next) = (replica.base + moved.unwrap_or(replica.next), next);
        replica.reclaimed = None;
        replica.from = moved;
        self.fields_replica_write(&replica)?;
        Ok(())
    }

    /// A `clock` answer (docs/spec/mutations/admission.yaml, Clock): the records from `counter`
    /// on mint from `clock` instead, every id they mint or name moved with them.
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
                let row = self.fields_row_now(&wrote.table, &wrote.row_id)?;
                let place = (wrote.table.clone(), row, wrote.field.clone());
                let at = at_place(&identity, &place);
                let mut moved = Row::decode(&wrote.row).map_err(|_| corrupt("a queued row"))?;
                renames.row(&mut moved, 0);
                wrote.row = moved.encode();
                if let Some(ordinal) = self
                    .driver
                    .keys(&mut |keys| keys.field_own_read(at, &writer, dot))?
                {
                    self.driver.keys(&mut |keys| {
                        keys.field_row_write(at, ordinal, &Logged::Held(moved.clone()))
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

/// docs/spec/fields/merge.yaml, Ready; docs/spec/sync/reclaim.yaml, Cost
#[derive(Default)]
struct Parked {
    on: FxHashMap<Writer, BTreeMap<u64, Vec<Logged>>>,
    behind: FxHashMap<Writer, VecDeque<Logged>>,
    settled: VecDeque<Logged>,
    held: VecDeque<Logged>,
    retried: u64,
    walked: u64,
}

impl Parked {
    fn offer(
        &mut self,
        fold: &mut Fold,
        logged: Logged,
        reader: &Writer,
    ) -> Result<(), StorageError> {
        match self.behind.get_mut(&logged.dot().0) {
            Some(queue) => {
                queue.push_back(logged);
                Ok(())
            }
            None => self.place(fold, logged, reader),
        }
    }

    fn drain(&mut self, fold: &mut Fold, reader: &Writer) -> Result<(), StorageError> {
        while let Some(logged) = self.settled.pop_front().or_else(|| self.held.pop_front()) {
            self.retried += 1;
            self.place(fold, logged, reader)?;
        }
        Ok(())
    }

    fn place(
        &mut self,
        fold: &mut Fold,
        logged: Logged,
        reader: &Writer,
    ) -> Result<(), StorageError> {
        let writer = logged.dot().0;
        let mut next = Some(logged);
        while let Some(logged) = next {
            let lacked = match &logged {
                Logged::Settled(row, bound) => fold.lacks(row, bound),
                Logged::Held(row) => fold.lacks(row, &Frontier::default()),
                Logged::Spent(..) => None,
            };
            if let Some((by, counter)) = lacked {
                let on = self.on.entry(by).or_default();
                on.entry(counter).or_default().push(logged);
                self.behind.entry(writer).or_default();
                return Ok(());
            }
            match &logged {
                Logged::Settled(row, _) => fold.apply(row),
                Logged::Held(row) => fold.restore(row, reader),
                Logged::Spent(by, counter) => fold.spend(by, *counter),
            }
            .map_err(engine)?;
            self.wake(writer, logged.dot().1);
            next = self.behind.get_mut(&writer).and_then(VecDeque::pop_front);
        }
        self.behind.remove(&writer);
        Ok(())
    }

    fn wake(&mut self, writer: Writer, counter: u64) {
        let Some(on) = self.on.get_mut(&writer) else {
            return;
        };
        self.walked += 1;
        while let Some(entry) = on.first_entry().filter(|entry| *entry.key() <= counter) {
            self.walked += 1;
            for logged in entry.remove() {
                match logged {
                    Logged::Held(_) => self.held.push_back(logged),
                    Logged::Settled(..) | Logged::Spent(..) => self.settled.push_back(logged),
                }
            }
        }
        if on.is_empty() {
            self.on.remove(&writer);
        }
    }
}

/// docs/spec/fields/base.yaml, Declared: the argument a write of `value` took as the field's
/// whole value, and the landing its client was handed where it took one.
fn declared(
    client: Option<(Option<u64>, &Value)>,
    value: &Value,
    shown: u64,
) -> (Option<String>, Option<u64>) {
    let Some((at, args)) = client else {
        return (None, None);
    };
    let argument = argument(args, &|arg| arg == value);
    let handed = at.filter(|_| argument.is_some()).map(|at| at.min(shown));
    (argument, handed)
}

/// docs/spec/fields/base.yaml, Declared: the argument a write took as the field's whole value,
/// the first whose value `written` holds.
fn argument(args: &Value, written: &dyn Fn(&Value) -> bool) -> Option<String> {
    let Value::Object(args) = args else {
        return None;
    };
    args.iter()
        .find(|(_, arg)| written(arg))
        .map(|(name, _)| name.to_owned())
}

fn view(base: &Frontier, writer: Writer, counter: u64) -> Frontier {
    let mut named: Vec<_> = base
        .entries()
        .iter()
        .filter(|(other, _)| *other != writer)
        .copied()
        .collect();
    if counter > 0 {
        named.push((writer, counter));
    }
    Frontier::new(named)
}

/// Where a field's unlanded writes sit: a local fold, beside the field's and never its log.
fn local_place(place: &FieldPlace) -> FieldPlace {
    (
        place.0.clone(),
        place.1.clone(),
        format!("{}\u{0}", place.2),
    )
}

/// What a field's fold renders with no rows.
pub(super) fn empty(kind: &Kind) -> Result<Value, StorageError> {
    Fold::new(kind.clone(), Fold::TOP)
        .value(None)
        .map_err(engine)
}

/// docs/spec/fields/log.yaml, Seeded: whether taking the empty value to `value` writes a row.
/// Whether `value` seeds a log, `None` when it names items of a log already started.
fn seeds(kind: &Kind, value: &Value) -> Result<Option<bool>, StorageError> {
    let deployment = Writer::deployment();
    match Fold::new(kind.clone(), Fold::TOP).write(None, (&deployment, 1), (&deployment, 1), value)
    {
        Ok(ops) => Ok(Some(ops.iter().any(|op| !Step::present(&op.path)))),
        Err(sequence::Error::Invalid(_)) => Ok(None),
        Err(error) => Err(engine(error)),
    }
}

fn digest_of(value: &Value) -> String {
    let mut hasher = Hasher::new(Domain::PLAIN);
    hasher.value(value);
    Hex::encode(&hasher.finish())
}

fn at_place<'a>(identity: &'a str, place: &'a FieldPlace) -> Place<'a> {
    Place {
        identity,
        table: &place.0,
        row: &place.1,
        field: &place.2,
    }
}
