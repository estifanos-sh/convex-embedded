//! The device's field store run inside the store's transactions (`crate::fields`): each operation
//! is one store transaction under the operation lock, its writes gathered while the engine reads
//! and staged once it succeeds. A field is resident from its first use until an operation on it
//! fails or a page it answers does not hold, which drops it, so the next use reads it again from
//! what the store committed.

use std::sync::Arc;

use rustc_hash::FxHashMap;
use sequence::{Answer, Change, Edit, Entry, Kind, Record, Write, Writer};
use value::Value;

use super::Txn;
use crate::error::StorageError;
use crate::fields::{
    Fed, Field, Flight, Meta, Prefix, Replica, Shown, Stored, Text, Unsent, Writes,
};
use crate::keyspace::merge::Place;
use crate::keyspace::Keys;

/// A resident field's key: its identity, table, row and field.
pub(crate) type Resident = (Arc<str>, String, String, String);

/// The fields resident in one store instance.
pub(crate) type Residents = FxHashMap<Resident, Text>;

#[cold]
#[inline(never)]
fn pending(field: &Field<'_>) -> StorageError {
    StorageError::FieldPending(format!(
        "{}.{} of {}",
        field.at.table, field.at.field, field.at.row_id
    ))
}

#[cold]
#[inline(never)]
fn unsupported(kind: &Kind) -> StorageError {
    StorageError::InvalidArgument(format!(
        "a field of kind {kind:?} is not held by this store"
    ))
}

#[cold]
#[inline(never)]
fn invalid(what: &str) -> StorageError {
    StorageError::InvalidArgument(what.to_owned())
}

/// What one operation touched: the fields it took from the residents, put back once its
/// transaction commits.
#[derive(Default)]
struct Touched(Vec<(Resident, Text)>);

impl Touched {
    fn held(&mut self, key: &Resident) -> Option<&mut Text> {
        self.0
            .iter_mut()
            .find(|(held, _)| held == key)
            .map(|(_, text)| text)
    }
}

impl Txn<'_> {
    fn resident(identity: &Arc<str>, place: (&str, &str, &str)) -> Resident {
        (
            Arc::clone(identity),
            place.0.to_owned(),
            place.1.to_owned(),
            place.2.to_owned(),
        )
    }

    fn prefix(
        keys: &Keys<'_>,
        identity: &str,
        place: (&str, &str, &str),
    ) -> Result<Prefix, StorageError> {
        keys.field_prefix(Place {
            identity,
            table: place.0,
            row: place.1,
            field: place.2,
        })
    }

    /// The field at `place`, taken from the residents or read from the store into `touched`:
    /// `None` when the store holds no meta for it.
    fn take<'t>(
        &self,
        keys: &Keys<'_>,
        touched: &'t mut Touched,
        identity: &Arc<str>,
        place: (&str, &str, &str),
        prefix: &Prefix,
    ) -> Result<Option<&'t mut Text>, StorageError> {
        let key = Self::resident(identity, place);
        if touched.held(&key).is_none() {
            let held = self.store().fields.lock().remove(&key);
            let text = if let Some(text) = held {
                text
            } else {
                let Some(bytes) = keys.read(&prefix.meta)? else {
                    return Ok(None);
                };
                let meta = Meta::decode(&bytes).map_err(|refusal| StorageError::Decode {
                    expected: "a field's meta",
                    index: 0,
                    got: refusal.to_string(),
                })?;
                Text::open(keys, prefix, meta)?
            };
            touched.0.push((key.clone(), text));
        }
        Ok(touched.held(&key))
    }

    /// Runs `work` as one store transaction over the fields' keyspaces, then puts the fields it
    /// touched back among the residents once the transaction commits.
    fn fields_run<T>(
        &self,
        work: &mut dyn FnMut(&Self, &mut Keys<'_>, &mut Touched) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut touched = Touched::default();
        let out = self.atomic(|| self.driver.keys(&mut |keys| work(self, keys, &mut touched)))?;
        let mut residents = self.store().fields.lock();
        for (key, text) in touched.0 {
            residents.insert(key, text);
        }
        Ok(out)
    }

    fn identity(&self) -> Arc<str> {
        self.identity_key.read()
    }

    fn place<'f>(field: &Field<'f>) -> (&'f str, &'f str, &'f str) {
        (field.at.table, field.at.row_id, field.at.field)
    }

    pub(crate) fn fields_bind(&self, writer: Writer) -> Result<(), StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let mut replica = keys.field_replica_read(&identity)?;
            replica.writer = Some(writer);
            keys.field_replica_write(&identity, &replica)
        })
    }

    pub(crate) fn fields_replica(&self) -> Result<Replica, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| Ok(keys.field_replica_read(&identity)?.into()))
    }

    /// A field this device creates: a row it inserts holds it empty at seq 0.
    pub(crate) fn fields_create(&self, field: &Field<'_>) -> Result<(), StorageError> {
        self.fields_hold(field, 0, None).map(|_| ())
    }

    /// A page disclosed the field at `seq` with `cap`: answers the seq the device holds it at,
    /// the one its feed follows from.
    pub(crate) fn fields_hold(
        &self,
        field: &Field<'_>,
        seq: u64,
        cap: Option<[u8; 16]>,
    ) -> Result<u64, StorageError> {
        Self::kind(field.kind)?;
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            let mut writes = Writes::default();
            let key = Self::resident(&identity, place);
            if txn
                .take(keys, touched, &identity, place, &prefix)?
                .is_none()
            {
                let meta = Meta::new(field.kind.clone(), field.name.to_vec());
                touched
                    .0
                    .push((key.clone(), Text::open(keys, &prefix, meta)?));
            }
            let held = touched
                .held(&key)
                .ok_or_else(|| StorageError::Invariant("a field just opened".to_owned()))?;
            held.meta.cap = cap.or(held.meta.cap);
            held.meta.due = held.meta.due.max(seq);
            held.meta.ready |= held.meta.seq >= held.meta.due;
            let at = held.meta.seq;
            held.finish(&prefix, &mut writes);
            writes.apply(keys);
            Ok(at)
        })
    }

    /// The kinds this store holds.
    fn kind(kind: &Kind) -> Result<(), StorageError> {
        match kind {
            Kind::Text => Ok(()),
            other => Err(unsupported(other)),
        }
    }

    pub(crate) fn fields_read(&self, field: &Field<'_>) -> Result<Value, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            let text = txn
                .take(keys, touched, &identity, place, &prefix)?
                .filter(|text| text.meta.ready)
                .ok_or_else(|| pending(field))?;
            Ok(Value::String(text.overlay().to_owned()))
        })
    }

    pub(crate) fn fields_seq(&self, field: &Field<'_>) -> Result<u64, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            Ok(txn
                .take(keys, touched, &identity, place, &prefix)?
                .map_or(0, |text| text.meta.seq))
        })
    }

    pub(crate) fn fields_pending(&self, field: &Field<'_>) -> Result<Vec<u64>, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            Ok(txn
                .take(keys, touched, &identity, place, &prefix)?
                .map_or_else(Vec::new, |text| text.meta.pending.keys().copied().collect()))
        })
    }

    /// A mutation's writes to collaborative fields, each diffed against the field's overlay: one
    /// record under `counter`, its clocks minted from the replica's, held unsent.
    pub(crate) fn fields_author(
        &self,
        counter: u64,
        written: &[(Field<'_>, Value)],
    ) -> Result<Option<Record>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |txn, keys, touched| {
            let mut replica = keys.field_replica_read(&identity)?;
            if counter < replica.next {
                return Err(invalid("a record's counter below one the replica authored"));
            }
            let mut record = Record {
                counter,
                clock: replica.clock,
                fields: Vec::new(),
            };
            let mut places = Vec::new();
            let mut writes = Writes::default();
            for (field, value) in written {
                Self::kind(field.kind)?;
                let place = Self::place(field);
                let prefix = Self::prefix(keys, &identity, place)?;
                let text = txn
                    .take(keys, touched, &identity, place, &prefix)?
                    .filter(|text| text.meta.ready)
                    .ok_or_else(|| pending(field))?;
                let Value::String(value) = value else {
                    return Err(invalid("a text field's value is a string"));
                };
                let Some(changes) = text.edit(keys, &prefix, &mut writes, counter, value) else {
                    continue;
                };
                record.fields.push(Write {
                    field: text.meta.name.clone(),
                    base: text.meta.seq,
                    cap: text.meta.cap,
                    edits: Self::edits(changes),
                    sig: None,
                });
                places.push((place.0.to_owned(), place.1.to_owned(), place.2.to_owned()));
                text.finish(&prefix, &mut writes);
            }
            replica.next = counter + 1;
            replica.clock += record.minted();
            writes.apply(keys);
            keys.field_replica_write(&identity, &replica)?;
            if record.fields.is_empty() {
                return Ok(None);
            }
            keys.field_record_write(
                &identity,
                &Unsent {
                    record: record.clone(),
                    sent: false,
                    left: u32::try_from(places.len()).unwrap_or(u32::MAX),
                    places,
                },
            )?;
            Ok(Some(record))
        })
    }

    fn edits(changes: Vec<Change>) -> Vec<Edit> {
        changes
            .into_iter()
            .map(|change| Edit {
                path: Vec::new(),
                change,
            })
            .collect()
    }

    pub(crate) fn fields_flight(&self) -> Result<Flight, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let mut flight = Flight::default();
            for unsent in keys.field_records(&identity)? {
                if unsent.sent {
                    flight.sent.push(unsent.record.counter);
                } else {
                    flight.unsent.push(unsent.record.counter);
                }
            }
            Ok(flight)
        })
    }

    /// Author on send (§4.4): every unsent record, oldest first, now sent. From the first one
    /// whose field moved under it (another writer's entry merged since it was authored), each is
    /// authored again on the overlay as it stands, its clocks minted again from that first one's.
    /// Every record stands on the seq its fields hold now.
    pub(crate) fn fields_batch(&self) -> Result<Vec<Record>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |txn, keys, touched| {
            let mut replica = keys.field_replica_read(&identity)?;
            let mut batch = Vec::new();
            let mut again: Option<u64> = None;
            let mut writes = Writes::default();
            let mut moved = Vec::new();
            for mut unsent in keys.field_records(&identity)? {
                if unsent.sent {
                    continue;
                }
                let counter = unsent.record.counter;
                let clock = again.unwrap_or(unsent.record.clock);
                for (write, (table, row, name)) in
                    unsent.record.fields.iter_mut().zip(&unsent.places)
                {
                    let place = (table.as_str(), row.as_str(), name.as_str());
                    let prefix = Self::prefix(keys, &identity, place)?;
                    let text = txn
                        .take(keys, touched, &identity, place, &prefix)?
                        .ok_or_else(|| StorageError::Invariant("a record's field".to_owned()))?;
                    if text.meta.moved && again.is_none() {
                        again = Some(unsent.record.clock);
                    }
                    if again.is_some() {
                        write.edits = Self::edits(text.rewrite(keys, &prefix, counter)?);
                        moved.push((table.clone(), row.clone(), name.clone()));
                    }
                    write.base = text.meta.seq;
                    write.cap = text.meta.cap;
                }
                if again.is_some() {
                    unsent.record.clock = clock;
                    again = Some(clock + unsent.record.minted());
                    replica.clock = replica.clock.max(clock + unsent.record.minted());
                }
                unsent.sent = true;
                keys.field_record_write(&identity, &unsent)?;
                batch.push(unsent.record);
            }
            for (table, row, name) in &moved {
                let place = (table.as_str(), row.as_str(), name.as_str());
                let prefix = Self::prefix(keys, &identity, place)?;
                if let Some(text) = txn.take(keys, touched, &identity, place, &prefix)? {
                    text.meta.moved = false;
                    text.finish(&prefix, &mut writes);
                }
            }
            writes.apply(keys);
            keys.field_replica_write(&identity, &replica)?;
            Ok(batch)
        })
    }

    /// One feed answer page for `field` (§2.6, §4.1). A page that does not hold writes nothing
    /// and drops the resident field.
    pub(crate) fn fields_answer(
        &self,
        field: &Field<'_>,
        entries: &[Entry],
    ) -> Result<Fed, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        let mut dropped = false;
        let fed = self.fields_run(&mut |txn, keys, touched| {
            let author = keys.field_replica_read(&identity)?.writer;
            let prefix = Self::prefix(keys, &identity, place)?;
            let mut writes = Writes::default();
            let text = txn
                .take(keys, touched, &identity, place, &prefix)?
                .ok_or_else(|| pending(field))?;
            let fed = text.answer(keys, &prefix, &mut writes, author, entries)?;
            let Fed::Applied { own, .. } = &fed else {
                touched.0.clear();
                dropped = true;
                return Ok(fed);
            };
            text.meta.ready |= text.meta.seq >= text.meta.due;
            text.finish(&prefix, &mut writes);
            writes.apply(keys);
            for counter in own {
                Self::resolve(keys, &identity, *counter)?;
            }
            Ok(fed)
        })?;
        if dropped {
            self.store()
                .fields
                .lock()
                .remove(&Self::resident(&identity, place));
        }
        Ok(fed)
    }

    /// One field resolved record `counter`: the record leaves once every field it wrote has.
    fn resolve(keys: &mut Keys<'_>, identity: &str, counter: u64) -> Result<(), StorageError> {
        let Some(mut unsent) = keys.field_record_read(identity, counter)? else {
            return Ok(());
        };
        unsent.left = unsent.left.saturating_sub(1);
        if unsent.left == 0 {
            keys.field_record_delete(identity, counter)
        } else {
            keys.field_record_write(identity, &unsent)
        }
    }

    /// A push's answer for one record. Answers whether a snapshot had authored it again, so what
    /// it archives is its write as re-authored.
    pub(crate) fn fields_settle(&self, answer: &Answer) -> Result<bool, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |txn, keys, touched| {
            let counter = answer.counter();
            let Some(mut unsent) = keys.field_record_read(&identity, counter)? else {
                return Ok(false);
            };
            match answer {
                Answer::Merge { .. } | Answer::Acked { .. } | Answer::OutOfOrder { .. } => {
                    Ok(false)
                }
                Answer::Clock { clock, .. } => {
                    let mut replica = keys.field_replica_read(&identity)?;
                    replica.clock = replica.clock.max(*clock);
                    unsent.record.clock = replica.clock;
                    replica.clock += unsent.record.minted();
                    unsent.sent = false;
                    keys.field_replica_write(&identity, &replica)?;
                    keys.field_record_write(&identity, &unsent)?;
                    Ok(false)
                }
                Answer::Head { .. } | Answer::None { .. } | Answer::Rejected { .. } => {
                    let mut writes = Writes::default();
                    let mut again = false;
                    for (table, row, name) in &unsent.places {
                        let place = (table.as_str(), row.as_str(), name.as_str());
                        let prefix = Self::prefix(keys, &identity, place)?;
                        if let Some(text) = txn.take(keys, touched, &identity, place, &prefix)? {
                            again |= text.reauthored.contains(&counter);
                            text.refuse(keys, &prefix, &mut writes, counter)?;
                            text.finish(&prefix, &mut writes);
                        }
                    }
                    writes.apply(keys);
                    keys.field_record_delete(&identity, counter)?;
                    Ok(again)
                }
            }
        })
    }

    /// One snapshot answer page for `field` (§3.4). Answers, on the last page, the records the
    /// snapshot holds; a root that does not check clears what was staged and drops the resident
    /// field.
    pub(crate) fn fields_stage(
        &self,
        field: &Field<'_>,
        seq: u64,
        pages: &[Vec<u8>],
        root: Option<[u8; 32]>,
        held: &[u64],
    ) -> Result<Result<Option<Vec<u64>>, String>, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        let mut dropped = false;
        let staged = self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            let mut writes = Writes::default();
            let text = txn
                .take(keys, touched, &identity, place, &prefix)?
                .ok_or_else(|| pending(field))?;
            let before: Vec<u64> = text.meta.pending.keys().copied().collect();
            let name = text.meta.name.clone();
            let records = |counter: u64| -> Result<Vec<Change>, StorageError> {
                Ok(keys
                    .field_record_read(&identity, counter)?
                    .and_then(|unsent| {
                        unsent
                            .record
                            .fields
                            .into_iter()
                            .find(|write| write.field == name)
                    })
                    .map_or_else(Vec::new, |write| {
                        write.edits.into_iter().map(|edit| edit.change).collect()
                    }))
            };
            let staged = text.stage(&prefix, &mut writes, seq, pages, root, held, &records)?;
            if staged.is_err() {
                touched.0.clear();
                dropped = true;
                writes.apply(keys);
                return Ok(staged);
            }
            let mut left = before;
            left.retain(|counter| !text.meta.pending.contains_key(counter));
            text.meta.ready |= text.meta.seq >= text.meta.due;
            text.finish(&prefix, &mut writes);
            writes.apply(keys);
            for counter in left {
                Self::resolve(keys, &identity, counter)?;
            }
            Ok(staged)
        })?;
        if dropped {
            self.store()
                .fields
                .lock()
                .remove(&Self::resident(&identity, place));
        }
        Ok(staged)
    }

    /// The field as the device holds it, for a check.
    pub(crate) fn fields_shown(&self, field: &Field<'_>) -> Result<Shown, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            let text = txn
                .take(keys, touched, &identity, place, &prefix)?
                .ok_or_else(|| pending(field))?;
            let mut archive = Vec::new();
            let mut failed = None;
            keys.visit(
                std::ops::Bound::Included(prefix.archive.as_slice()),
                std::ops::Bound::Excluded(Prefix::end(&prefix.archive).as_slice()),
                lsm::Order::Asc,
                usize::MAX,
                &mut |_, bytes| match Value::decode(bytes) {
                    Ok(value) => archive.push(value),
                    Err(refusal) => {
                        failed = Some(StorageError::Invariant(refusal.to_string()));
                    }
                },
            )?;
            if let Some(failed) = failed {
                return Err(failed);
            }
            Ok(Shown {
                overlay: Value::String(text.overlay().to_owned()),
                canonical: Value::String(text.canonical(keys)?),
                root: text.root(),
                seq: text.meta.seq,
                pending: text.meta.pending.len(),
                divergences: text.divergences,
                archive,
            })
        })
    }

    /// The scalars a text field's overlay holds, when the store holds it.
    pub(crate) fn fields_len(&self, field: &Field<'_>) -> Result<usize, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            Ok(txn
                .take(keys, touched, &identity, place, &prefix)?
                .map_or(0, |text| text.len()))
        })
    }
}

/// The replica as its stored record holds it.
impl From<Stored> for Replica {
    fn from(stored: Stored) -> Self {
        Self {
            writer: stored.writer,
            next: stored.next,
            clock: stored.clock,
        }
    }
}
