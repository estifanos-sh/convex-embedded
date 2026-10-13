//! The device's field store run inside the store's transactions (`crate::fields`): each operation
//! is one store transaction under the operation lock, its writes gathered while the engine reads
//! and staged once it succeeds. A field is resident from its first use until an operation on it
//! fails or a page it answers does not hold, which drops it, so the next use reads it again from
//! what the store committed.

use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use sequence::{Answer, Change, Entry, Kind, Record, Write, Writer};
use value::Value;

use super::Txn;
use crate::error::StorageError;
use crate::fields::{
    Authored, Disclosed, Fed, Field, Flight, Held, Kinds, Meta, Prefix, Renames, Replica, Shown,
    Status, Unsent, Writes,
};
use crate::keyspace::merge::Place;
use crate::keyspace::Keys;

/// A resident field's key: its identity, table, row and field.
pub(crate) type Resident = (Arc<str>, String, String, String);

/// The fields resident in one store instance.
pub(crate) type Residents = FxHashMap<Resident, Held>;

/// A field's table, row and field, owned.
type Owned = (String, String, String);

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
fn invalid(what: &str) -> StorageError {
    StorageError::InvalidArgument(what.to_owned())
}

#[cold]
#[inline(never)]
fn broken(what: &str) -> StorageError {
    StorageError::Invariant(what.to_owned())
}

/// The most a counter or clock reaches: the deployment holds them as JavaScript numbers, exact
/// through 2^53 − 1 (protocol §2.1), so a record that would mint past it is refused.
const SAFE: u64 = (1 << 53) - 1;

#[cold]
#[inline(never)]
fn exhausted() -> StorageError {
    StorageError::Inadmissible(merge::Refusal::LimitExceeded)
}

/// `at` advanced by `by`, within `SAFE`.
fn advance(at: u64, by: u64) -> Result<u64, StorageError> {
    at.checked_add(by)
        .filter(|next| *next <= SAFE)
        .ok_or_else(exhausted)
}

/// What one operation touched: the fields it took from the residents, put back once its
/// transaction commits.
#[derive(Default)]
struct Touched(Vec<(Resident, Held)>);

impl Touched {
    fn held(&mut self, key: &Resident) -> Option<&mut Held> {
        self.0
            .iter_mut()
            .find(|(held, _)| held == key)
            .map(|(_, field)| field)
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
    ) -> Result<Option<&'t mut Held>, StorageError> {
        let key = Self::resident(identity, place);
        if touched.held(&key).is_none() {
            let held = self.store().fields.lock().remove(&key);
            let field = if let Some(field) = held {
                field
            } else {
                let Some(bytes) = keys.read(&prefix.meta)? else {
                    return Ok(None);
                };
                let meta = Meta::decode(&bytes).map_err(|refusal| StorageError::Decode {
                    expected: "a field's meta",
                    index: 0,
                    got: refusal.to_string(),
                })?;
                let writer = keys.field_replica_read(identity)?.writer;
                Held::open(keys, prefix, meta, writer)?
            };
            touched.0.push((key.clone(), field));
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
        for (key, field) in touched.0 {
            residents.insert(key, field);
        }
        Ok(out)
    }

    fn identity(&self) -> Arc<str> {
        self.identity_key.read()
    }

    fn place<'f>(field: &Field<'f>) -> (&'f str, &'f str, &'f str) {
        (field.at.table, field.at.row_id, field.at.field)
    }

    fn borrowed(place: &Owned) -> (&str, &str, &str) {
        (place.0.as_str(), place.1.as_str(), place.2.as_str())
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
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            let mut staged = Writes::default();
            let key = Self::resident(&identity, place);
            if txn
                .take(keys, touched, &identity, place, &prefix)?
                .is_none()
            {
                let meta = Meta::new(field.kind.clone(), field.name.to_vec());
                let writer = keys.field_replica_read(&identity)?.writer;
                touched
                    .0
                    .push((key.clone(), Held::open(keys, &prefix, meta, writer)?));
            }
            let held = touched
                .held(&key)
                .ok_or_else(|| broken("a field just opened"))?;
            let meta = held.meta_mut();
            // The capability kept is the one of the newest seq disclosed, which a feed reads
            // under after a restart.
            if seq >= meta.due {
                meta.cap = cap.or(meta.cap);
            }
            meta.due = meta.due.max(seq);
            meta.ready |= meta.seq >= meta.due;
            let at = meta.seq;
            held.finish(&prefix, &mut staged);
            staged.apply(keys);
            Ok(at)
        })
    }

    pub(crate) fn fields_read(&self, field: &Field<'_>) -> Result<Value, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            let held = txn
                .take(keys, touched, &identity, place, &prefix)?
                .filter(|held| held.meta().ready)
                .ok_or_else(|| pending(field))?;
            Ok(held.overlay())
        })
    }

    pub(crate) fn fields_seq(&self, field: &Field<'_>) -> Result<u64, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            Ok(txn
                .take(keys, touched, &identity, place, &prefix)?
                .map_or(0, |held| held.meta().seq))
        })
    }

    pub(crate) fn fields_pending(&self, field: &Field<'_>) -> Result<Vec<u64>, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            Ok(txn
                .take(keys, touched, &identity, place, &prefix)?
                .map_or_else(Vec::new, |held| held.records().counters()))
        })
    }

    /// A mutation's writes to collaborative fields, each diffed against the field's overlay: one
    /// record under `counter`, its clocks minted from the replica's, held unsent. A mutation that
    /// writes no field changes nothing still has its record, of no field: the deployment admits
    /// every counter of the replica in order, and a record's claim covers its clock, so the one
    /// it is sent with is the one it was authored with.
    pub(crate) fn fields_author(
        &self,
        counter: u64,
        mutation: &str,
        written: &[(Field<'_>, Value)],
    ) -> Result<Record, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |txn, keys, touched| {
            let mut replica = keys.field_replica_read(&identity)?;
            if counter > SAFE {
                return Err(exhausted());
            }
            if counter < replica.next || keys.field_record_read(&identity, counter)?.is_some() {
                return Err(invalid("a record's counter the replica already authored"));
            }
            let writer = replica
                .writer
                .ok_or_else(|| StorageError::Unsatisfiable("the replica has no writer".into()))?;
            let mut record = Record {
                counter,
                clock: replica.clock,
                fields: Vec::new(),
            };
            let mut clock = replica.clock;
            let mut places = Vec::new();
            let mut staged = Writes::default();
            for (field, value) in written {
                let place = Self::place(field);
                let owned = (place.0.to_owned(), place.1.to_owned(), place.2.to_owned());
                let prefix = Self::prefix(keys, &identity, place)?;
                let held = txn
                    .take(keys, touched, &identity, place, &prefix)?
                    .filter(|held| held.meta().ready)
                    .ok_or_else(|| pending(field))?;
                // Only another writer's entry merged since an unsent record was authored moves
                // that record: one authored with none unsent stands on the overlay as it is.
                if held.meta().unsent == 0 {
                    held.meta_mut().moved = false;
                }
                let Some(edits) =
                    held.edit(keys, &prefix, &mut staged, counter, value, writer, clock)?
                else {
                    continue;
                };
                let meta = held.meta();
                let write = Write {
                    field: meta.name.clone(),
                    base: meta.seq,
                    cap: meta.cap,
                    edits,
                    sig: None,
                };
                clock = advance(clock, write.minted())?;
                record.fields.push(write);
                places.push(owned);
                held.meta_mut().unsent += 1;
                held.finish(&prefix, &mut staged);
            }
            replica.next = advance(counter, 1)?;
            replica.clock = clock;
            staged.apply(keys);
            keys.field_replica_write(&identity, &replica)?;
            keys.field_record_write(
                &identity,
                &Unsent {
                    record: record.clone(),
                    mutation: mutation.to_owned(),
                    status: Status::Held,
                    answered: false,
                    left: u32::try_from(places.len()).unwrap_or(u32::MAX),
                    places,
                },
            )?;
            Ok(record)
        })
    }

    /// Every record the replica holds unresolved, oldest first, each as it was last sent or
    /// authored, with its mutation and whether its push answered it.
    pub(crate) fn fields_records(&self) -> Result<Vec<Authored>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            Ok(keys
                .field_records(&identity, 0)?
                .into_iter()
                .map(|unsent| Authored {
                    mutation: unsent.mutation,
                    record: unsent.record,
                    answered: unsent.answered,
                })
                .collect())
        })
    }

    /// The kind the schema declares for `table`'s collaborative `field`.
    pub(crate) fn fields_kind(&self, table: &str, field: &str) -> Result<Kind, StorageError> {
        self.store()
            .def(table)?
            .merge_fields
            .iter()
            .find(|def| def.field == field)
            .map(Kinds::of)
            .ok_or_else(|| invalid("a field the schema declares no collaborative kind for"))
    }

    /// Forgets every resident field: a transaction that settled a record inside a larger one
    /// rolled back, so what it put back among the residents may be ahead of the store.
    pub(crate) fn fields_forget(&self) {
        self.store().fields.lock().clear();
    }

    pub(crate) fn fields_flight(&self) -> Result<Flight, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let mut flight = Flight::default();
            for unsent in keys.field_records(&identity, 0)? {
                if unsent.status == Status::Sent {
                    flight.sent.push(unsent.record.counter);
                } else {
                    flight.unsent.push(unsent.record.counter);
                }
            }
            Ok(flight)
        })
    }

    /// Author on send (§4.4): every record not in flight, oldest first, as it would go now; none
    /// is marked sent, `fields_send` marks what the replica sends. One answered `OutOfOrder` or
    /// `Clock` goes again as it stands. One never sent stands on the seq its fields hold now; when
    /// its field moved under it (another writer's entry merged since it was authored), it is
    /// authored again on the overlay as it stands, with every record after it, their clocks
    /// minted again in order from its own, when each of them writes only plain texts, whose ids no
    /// handler reads; otherwise each keeps the seq it was authored on, and the deployment rebuilds
    /// its base there. A field stays moved while a record of it that was not authored again stands
    /// unsent, so one the replica holds back is authored again, or keeps its seq, when it goes.
    pub(crate) fn fields_batch(&self) -> Result<Vec<Record>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |txn, keys, touched| {
            let mut replica = keys.field_replica_read(&identity)?;
            let unsent: Vec<Unsent> = keys
                .field_records(&identity, 0)?
                .into_iter()
                .filter(|unsent| unsent.status != Status::Sent)
                .collect();
            let mut moved = Vec::with_capacity(unsent.len());
            let mut texts = Vec::with_capacity(unsent.len());
            for record in &unsent {
                let (mut held_moved, mut text) = (false, record.status == Status::Held);
                for place in &record.places {
                    let prefix = Self::prefix(keys, &identity, Self::borrowed(place))?;
                    let held = txn
                        .take(keys, touched, &identity, Self::borrowed(place), &prefix)?
                        .ok_or_else(|| broken("a record's field"))?;
                    held_moved |= held.meta().moved;
                    text &= matches!(held, Held::Text(_));
                }
                moved.push(held_moved && record.status == Status::Held);
                texts.push(text);
            }
            let again = moved
                .iter()
                .position(|moved| *moved)
                .filter(|first| texts[*first..].iter().all(|text| *text));
            let mut clock = again.map(|first| unsent[first].record.clock);
            let mut staged = Writes::default();
            // Each field a held record writes, and whether one of them still stands on a view the
            // field has moved past.
            let mut fields = BTreeMap::<Owned, bool>::new();
            let mut batch = Vec::with_capacity(unsent.len());
            for (at, mut unsent) in unsent.into_iter().enumerate() {
                let counter = unsent.record.counter;
                let held = unsent.status == Status::Held;
                let rewrite = again.is_some_and(|first| at >= first);
                if let (true, Some(first)) = (rewrite, clock) {
                    unsent.record.clock = first;
                }
                for (write, place) in unsent.record.fields.iter_mut().zip(&unsent.places) {
                    let prefix = Self::prefix(keys, &identity, Self::borrowed(place))?;
                    let field = txn
                        .take(keys, touched, &identity, Self::borrowed(place), &prefix)?
                        .ok_or_else(|| broken("a record's field"))?;
                    if let (true, Held::Text(text)) = (rewrite, &mut *field) {
                        write.edits = Held::edits(text.rewrite(keys, &prefix, counter)?);
                    }
                    if rewrite || (held && !moved[at]) {
                        write.base = field.meta().seq;
                    }
                    write.cap = field.meta().cap;
                    if held {
                        *fields.entry(place.clone()).or_default() |= moved[at] && !rewrite;
                    }
                }
                if rewrite {
                    let end = advance(unsent.record.clock, unsent.record.minted())?;
                    clock = Some(end);
                    replica.clock = replica.clock.max(end);
                }
                keys.field_record_write(&identity, &unsent)?;
                batch.push(unsent.record);
            }
            for (place, stale) in &fields {
                let prefix = Self::prefix(keys, &identity, Self::borrowed(place))?;
                if let Some(held) =
                    txn.take(keys, touched, &identity, Self::borrowed(place), &prefix)?
                {
                    let meta = held.meta_mut();
                    meta.moved &= *stale;
                    held.finish(&prefix, &mut staged);
                }
            }
            staged.apply(keys);
            keys.field_replica_write(&identity, &replica)?;
            Ok(batch)
        })
    }

    /// The replica sends its records through counter `through`, as `fields_batch` last answered
    /// them: each is marked sent, and stops counting as unsent in the fields it writes. A field
    /// with no unsent record left is no longer moved.
    pub(crate) fn fields_send(&self, through: u64) -> Result<(), StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |txn, keys, touched| {
            let mut staged = Writes::default();
            let mut fields = BTreeMap::<Owned, u32>::new();
            for mut unsent in keys.field_records(&identity, 0)? {
                if unsent.record.counter > through {
                    break;
                }
                if unsent.status == Status::Sent {
                    continue;
                }
                if unsent.status == Status::Held {
                    for place in &unsent.places {
                        *fields.entry(place.clone()).or_default() += 1;
                    }
                }
                unsent.status = Status::Sent;
                keys.field_record_write(&identity, &unsent)?;
            }
            for (place, sent) in &fields {
                let prefix = Self::prefix(keys, &identity, Self::borrowed(place))?;
                if let Some(held) =
                    txn.take(keys, touched, &identity, Self::borrowed(place), &prefix)?
                {
                    let meta = held.meta_mut();
                    meta.unsent = meta.unsent.saturating_sub(*sent);
                    if meta.unsent == 0 {
                        meta.moved = false;
                    }
                    held.finish(&prefix, &mut staged);
                }
            }
            staged.apply(keys);
            Ok(())
        })
    }

    /// Every field this partition holds under a page's capability: where it is filed, its name
    /// and kind, the seq it holds, and the capability of the newest seq a page disclosed.
    pub(crate) fn fields_list(&self) -> Result<Vec<Disclosed>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            Ok(keys
                .field_metas(&identity)?
                .into_iter()
                .filter_map(|((table, row, field), meta)| {
                    Some(Disclosed {
                        table,
                        row,
                        field,
                        cap: meta.cap?,
                        due: meta.due,
                        seq: meta.seq,
                        kind: meta.kind,
                        name: meta.name,
                    })
                })
                .collect())
        })
    }

    /// Forgets a field no held page discloses any more (the Held law): its meta, pages, copy,
    /// events, state and records leave the store, and the after-images of its refused writes
    /// stay. A field one of this replica's records is still pending in is kept, and answers
    /// `false`: it is released once they resolve.
    pub(crate) fn fields_release(&self, field: &Field<'_>) -> Result<bool, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            let Some(held) = txn.take(keys, touched, &identity, place, &prefix)? else {
                return Ok(true);
            };
            if held.records().count() > 0 {
                return Ok(false);
            }
            touched.0.clear();
            keys.delete(prefix.meta.clone());
            for range in [
                &prefix.pages,
                &prefix.copy,
                &prefix.events,
                &prefix.state,
                &prefix.rows,
                &prefix.bases,
                &prefix.pending,
                &prefix.anchor,
            ] {
                keys.delete_range(range.clone(), Prefix::end(range));
            }
            Ok(true)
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
            let mut staged = Writes::default();
            let held = txn
                .take(keys, touched, &identity, place, &prefix)?
                .ok_or_else(|| pending(field))?;
            let fed = held.answer(keys, &prefix, &mut staged, author, entries)?;
            let Fed::Applied { own, .. } = &fed else {
                touched.0.clear();
                dropped = true;
                return Ok(fed);
            };
            let meta = held.meta_mut();
            meta.ready |= meta.seq >= meta.due;
            held.finish(&prefix, &mut staged);
            staged.apply(keys);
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

    /// One field resolved record `counter`: the record leaves once every field it wrote has and
    /// its push has answered it.
    fn resolve(keys: &mut Keys<'_>, identity: &str, counter: u64) -> Result<(), StorageError> {
        let Some(mut unsent) = keys.field_record_read(identity, counter)? else {
            return Ok(());
        };
        unsent.left = unsent.left.saturating_sub(1);
        if unsent.left == 0 && unsent.answered {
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
            let Some(unsent) = keys.field_record_read(&identity, counter)? else {
                return Ok(false);
            };
            match answer {
                // A merged record leaves once every field it wrote has its entry: at once when
                // the feed brought them first, or when it writes none.
                Answer::Merge { .. } | Answer::Acked { .. } => {
                    let mut unsent = unsent;
                    unsent.answered = true;
                    if unsent.left == 0 {
                        keys.field_record_delete(&identity, counter)?;
                    } else {
                        keys.field_record_write(&identity, &unsent)?;
                    }
                    Ok(false)
                }
                Answer::OutOfOrder { ready_through, .. } => {
                    // The deployment admits only `ready_through + 1` next: every record past it
                    // that was sent is sent again, as it stands, so a resend of one it did admit
                    // meanwhile carries the same claim and is answered by its receipt.
                    let from = ready_through.saturating_add(1);
                    for mut unsent in keys.field_records(&identity, from)? {
                        if unsent.status == Status::Sent {
                            unsent.status = Status::Again;
                            keys.field_record_write(&identity, &unsent)?;
                        }
                    }
                    Ok(false)
                }
                Answer::Clock { clock, .. } => {
                    Self::reclock(txn, keys, touched, &identity, counter, *clock)?;
                    Ok(false)
                }
                Answer::Head { .. } | Answer::None { .. } | Answer::Rejected { .. } => {
                    let writer = keys.field_replica_read(&identity)?.writer;
                    let mut staged = Writes::default();
                    let mut again = false;
                    for place in &unsent.places {
                        let prefix = Self::prefix(keys, &identity, Self::borrowed(place))?;
                        if let Some(held) =
                            txn.take(keys, touched, &identity, Self::borrowed(place), &prefix)?
                        {
                            again |= held.reauthored(counter);
                            held.refuse(keys, &prefix, &mut staged, writer, counter)?;
                            held.finish(&prefix, &mut staged);
                        }
                    }
                    staged.apply(keys);
                    keys.field_record_delete(&identity, counter)?;
                    Ok(again)
                }
            }
        })
    }

    /// A `Clock` answer for record `counter`: the deployment holds the replica's clock at
    /// `clock`, and has admitted nothing from this record on. Every record from it on mints
    /// again, in order, from past both clocks, so no new id is one an old one held; every id they
    /// minted is renamed wherever they and the fields' pending state name it, and each field
    /// folds its overlay again. A sent one goes again at the next batch.
    fn reclock(
        &self,
        keys: &mut Keys<'_>,
        touched: &mut Touched,
        identity: &Arc<str>,
        counter: u64,
        clock: u64,
    ) -> Result<(), StorageError> {
        let mut replica = keys.field_replica_read(identity)?;
        let writer = replica
            .writer
            .ok_or_else(|| StorageError::Unsatisfiable("the replica has no writer".into()))?;
        let mut suffix = keys.field_records(identity, counter)?;
        let mut renames = Renames::new(writer);
        let mut next = replica.clock.max(clock);
        for unsent in &mut suffix {
            let minted = unsent.record.minted();
            renames.add(unsent.record.clock, minted, next);
            unsent.record.clock = next;
            next = advance(next, minted)?;
        }
        let mut fields: BTreeMap<Owned, Vec<(u64, u64)>> = BTreeMap::new();
        for unsent in &mut suffix {
            for write in &mut unsent.record.fields {
                renames.edits(&mut write.edits);
            }
            for (place, first) in unsent.places.iter().zip(unsent.record.clocks()) {
                fields
                    .entry(place.clone())
                    .or_default()
                    .push((unsent.record.counter, first));
            }
            if unsent.status == Status::Sent {
                unsent.status = Status::Again;
            }
            keys.field_record_write(identity, unsent)?;
        }
        let mut staged = Writes::default();
        for (place, moved) in &fields {
            let prefix = Self::prefix(keys, identity, Self::borrowed(place))?;
            if let Some(held) =
                self.take(keys, touched, identity, Self::borrowed(place), &prefix)?
            {
                held.reclock(&prefix, &mut staged, Some(writer), moved, &renames)?;
                held.finish(&prefix, &mut staged);
            }
        }
        staged.apply(keys);
        replica.clock = next;
        keys.field_replica_write(identity, &replica)
    }

    /// One snapshot answer page for `field` (§3.4). Answers, on the last page, the records the
    /// snapshot holds; a root that does not check clears what was staged and drops the resident
    /// field.
    pub(crate) fn fields_stage(
        &self,
        field: &Field<'_>,
        answer: &[u8],
        seq: u64,
        pages: &[Vec<u8>],
        root: Option<[u8; 32]>,
        held: &[u64],
    ) -> Result<Result<Option<Vec<u64>>, String>, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        let mut dropped = false;
        let staged = self.fields_run(&mut |txn, keys, touched| {
            let writer = keys.field_replica_read(&identity)?.writer;
            let prefix = Self::prefix(keys, &identity, place)?;
            let mut staged = Writes::default();
            let held_field = txn
                .take(keys, touched, &identity, place, &prefix)?
                .ok_or_else(|| pending(field))?;
            let before = held_field.records().counters();
            let answered = match held_field {
                Held::Text(text) => {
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
                    text.stage(
                        &prefix,
                        &mut staged,
                        answer,
                        seq,
                        pages,
                        root,
                        held,
                        &records,
                    )?
                }
                Held::Whole(whole) => {
                    whole.stage(&prefix, &mut staged, writer, answer, seq, pages, root, held)?
                }
            };
            if answered.is_err() {
                touched.0.clear();
                dropped = true;
                staged.apply(keys);
                return Ok(answered);
            }
            let held_field = txn
                .take(keys, touched, &identity, place, &prefix)?
                .ok_or_else(|| pending(field))?;
            let mut left = before;
            left.retain(|counter| held_field.records().pending(*counter).is_none());
            let meta = held_field.meta_mut();
            meta.ready |= meta.seq >= meta.due;
            held_field.finish(&prefix, &mut staged);
            staged.apply(keys);
            for counter in left {
                Self::resolve(keys, &identity, counter)?;
            }
            Ok(answered)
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
            let held = txn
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
                    Err(refusal) => failed = Some(broken(&refusal.to_string())),
                },
            )?;
            if let Some(failed) = failed {
                return Err(failed);
            }
            Ok(Shown {
                overlay: held.overlay(),
                canonical: held.canonical(keys)?,
                root: held.root(),
                seq: held.meta().seq,
                pending: held.records().count(),
                divergences: held.divergences(),
                archive,
            })
        })
    }

    /// The elements a field's overlay holds, when the store holds it.
    pub(crate) fn fields_len(&self, field: &Field<'_>) -> Result<usize, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            Ok(txn
                .take(keys, touched, &identity, place, &prefix)?
                .map_or(0, |held| held.len()))
        })
    }
}
