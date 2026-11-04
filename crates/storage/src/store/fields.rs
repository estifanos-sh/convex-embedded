//! The device's field store run inside the store's transactions (`crate::fields`): each operation
//! is one store transaction under the operation lock, its writes gathered while the engine reads
//! and staged once it succeeds. A field is decoded for the operation that reads it and leaves when
//! the operation ends, so the next use reads it again from what the store committed; only a field
//! a snapshot is being installed into stays between its answer pages, and a field's rendered
//! value between the operations that leave it under the same meta.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use sequence::v2::rope::Rope;
use sequence::{Answer, Capability, Edits, Entry, Failure, Kind, Own, Record, Write, Writer};
use value::{Limits, Value};

use super::Txn;
use crate::error::StorageError;
use crate::fields::{
    Authored, Disclosed, Fed, Field, Held, Meta, Pinned, Prefix, Renames, Replica, Status, Unsent,
    Writes,
};
use crate::keyspace::documents::Texts;
use crate::keyspace::fields::Place;
use crate::keyspace::holders::Mark;
use crate::keyspace::search::Moved;
use crate::keyspace::Keys;
use crate::types::push::Image;
use crate::types::{AuthoritativeApplyResult, IdMapping, IdMappingContent, Rejection, Reprint};

/// A resident field's key: its identity, table, row and field.
pub(crate) type Resident = (Arc<str>, String, String, String);

/// The fields resident in one store instance between operations
/// (docs/spec/storage/fields/cost.md, Staged; docs/spec/storage/fields/cost.md, Resident). A field
/// leaves early when an
/// operation on it failed, and all of them when the store closes or its partition moves.
#[derive(Default)]
pub(crate) struct Residents {
    held: FxHashMap<Resident, Held>,
    /// docs/spec/storage/fields/cost.md, Rendered
    rendered: Renderings,
}

type Fields = FxHashMap<String, Rendering>;
type Rows = FxHashMap<String, Fields>;

/// The renderings by identity, table, row and field, so a lookup borrows its key and a row's
/// fields leave together without a walk of the others.
#[derive(Default)]
struct Renderings(FxHashMap<Arc<str>, FxHashMap<String, Rows>>);

impl Renderings {
    fn get(&self, identity: &str, place: (&str, &str, &str)) -> Option<&Rendering> {
        self.0
            .get(identity)?
            .get(place.0)?
            .get(place.1)?
            .get(place.2)
    }

    fn insert(&mut self, identity: &Arc<str>, place: (&str, &str, &str), rendering: Rendering) {
        self.0
            .entry(Arc::clone(identity))
            .or_default()
            .entry(place.0.to_owned())
            .or_default()
            .entry(place.1.to_owned())
            .or_default()
            .insert(place.2.to_owned(), rendering);
    }

    fn remove(&mut self, identity: &str, place: (&str, &str, &str)) {
        let Some(rows) = self.0.get_mut(identity).and_then(|at| at.get_mut(place.0)) else {
            return;
        };
        if let Some(fields) = rows.get_mut(place.1) {
            fields.remove(place.2);
            if fields.is_empty() {
                rows.remove(place.1);
            }
        }
    }

    fn forget(&mut self, identity: &str, table: &str, row: &str) {
        if let Some(rows) = self.0.get_mut(identity).and_then(|at| at.get_mut(table)) {
            rows.remove(row);
        }
    }
}

/// A field's value as a read rendered it, stamped with the meta the store held it under.
struct Rendering {
    meta: Box<[u8]>,
    value: Value,
}

impl Residents {
    /// The value a read rendered the field at `key` as while the store held it under `meta`.
    pub(super) fn rendering(
        &self,
        identity: &str,
        place: (&str, &str, &str),
        meta: &[u8],
    ) -> Option<Value> {
        self.rendered
            .get(identity, place)
            .filter(|rendering| *rendering.meta == *meta)
            .map(|rendering| rendering.value.clone())
    }

    /// Keeps `value`, the field at `place` rendered under `meta` as the store holds it, in place
    /// of any it kept before.
    pub(super) fn render(
        &mut self,
        identity: &Arc<str>,
        place: (&str, &str, &str),
        meta: Box<[u8]>,
        value: &Value,
    ) {
        self.rendered.insert(
            identity,
            place,
            Rendering {
                meta,
                value: value.clone(),
            },
        );
    }

    /// Keeps `value` as [`Self::render`] does when the field has no rendering: a read pinned at an
    /// older version leaves the store's newer one.
    pub(super) fn render_pinned(
        &mut self,
        identity: &Arc<str>,
        place: (&str, &str, &str),
        meta: Box<[u8]>,
        value: &Value,
    ) {
        if self.rendered.get(identity, place).is_none() {
            self.render(identity, place, meta, value);
        }
    }

    pub(crate) fn holds(&self, key: &Resident) -> bool {
        self.held.contains_key(key)
    }

    /// Takes the field at `key` out for an operation.
    fn take(&mut self, key: &Resident) -> Option<Held> {
        self.held.remove(key)
    }

    /// The fields an operation touched, once it committed: those still installing go back among
    /// the residents, and none an operation that `moved` them keeps a rendering from before it.
    fn settle(&mut self, touched: Touched, moved: bool) {
        for (key, field) in touched.0 {
            if moved {
                self.rendered.remove(&key.0, (&key.1, &key.2, &key.3));
            }
            if field.installing() {
                self.held.insert(key, field);
            }
        }
    }

    /// Drops the field at `key`.
    fn remove(&mut self, key: &Resident) {
        self.held.remove(key);
        self.rendered.remove(&key.0, (&key.1, &key.2, &key.3));
    }

    /// Drops every field.
    pub(crate) fn clear(&mut self) {
        self.held.clear();
        self.rendered = Renderings::default();
    }

    /// Drops every field of `table`'s row `row` in `identity`'s partition.
    pub(crate) fn forget(&mut self, identity: &str, table: &str, row: &str) {
        self.held
            .retain(|(held, at, id, _), _| !(&**held == identity && at == table && id == row));
        self.rendered.forget(identity, table, row);
    }
}

/// A field's table, row and field, owned.
pub(crate) type Owned = (String, String, String);

/// A field the device holds, as a push names its base.
pub(crate) struct Standing {
    pub(crate) name: Vec<u8>,
    pub(crate) readable: bool,
    pub(crate) seq: u64,
    pub(crate) pin: u64,
    pub(crate) cap: Option<Capability>,
}

#[cold]
#[inline(never)]
fn pending(field: &Field<'_>) -> StorageError {
    StorageError::FieldPending(format!(
        "{}.{} of {}",
        field.at.table, field.at.field, field.at.row_id
    ))
}

/// A field's meta as the store holds it.
fn stored(bytes: &[u8]) -> Result<Meta, StorageError> {
    Meta::decode(bytes).map_err(|refusal| StorageError::Decode {
        expected: "a field's meta",
        index: 0,
        got: refusal.to_string(),
    })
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
/// through 2^53 − 1 (docs/spec/runtime/limits/fields.yaml, Counter), so a record that would mint past
/// it is refused.
const SAFE: u64 = (1 << 53) - 1;

#[cold]
#[inline(never)]
fn exhausted() -> StorageError {
    StorageError::Inadmissible(
        crate::types::Refusal::LimitExceeded,
        format!("a record's counter or clock would pass {SAFE}"),
    )
}

#[cold]
#[inline(never)]
fn crowded() -> StorageError {
    StorageError::Inadmissible(
        crate::types::Refusal::LimitExceeded,
        format!(
            "a record holds more than {} commands",
            Limits::RECORD_COMMANDS
        ),
    )
}

/// `at` advanced by `by`, within `SAFE`.
fn advance(at: u64, by: u64) -> Result<u64, StorageError> {
    at.checked_add(by)
        .filter(|next| *next <= SAFE)
        .ok_or_else(exhausted)
}

/// A merged record of this replica a page's Head entry names: its record, the after-image it
/// shows at the field, and why the sequencer refused it, when it did.
struct Late {
    unsent: Unsent,
    image: Option<Value>,
    refused: Option<Failure>,
}

/// What one operation touched: the fields it took from the residents or read, those still
/// installing put back once its transaction commits.
#[derive(Default)]
struct Touched(FxHashMap<Resident, Held>);

impl Touched {
    fn held(&mut self, key: &Resident) -> Option<&mut Held> {
        self.0.get_mut(key)
    }
}

impl Txn<'_> {
    pub(super) fn resident(identity: &Arc<str>, place: (&str, &str, &str)) -> Resident {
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
            let held = self.store().fields.lock().take(&key);
            let field = if let Some(field) = held {
                field
            } else {
                let Some(bytes) = keys.read(&prefix.meta)? else {
                    return Ok(None);
                };
                let meta = stored(&bytes)?;
                let writer = keys.field_replica_read(identity)?.writer;
                Held::open(keys, prefix, meta, writer)?
            };
            touched.0.insert(key.clone(), field);
        }
        Ok(touched.held(&key))
    }

    /// Runs `work` as one store transaction over the fields' keyspaces, then puts the fields it
    /// touched that are still installing back among the residents once the transaction commits.
    fn fields_run<T>(
        &self,
        work: &mut dyn FnMut(&Self, &mut Keys<'_>, &mut Touched) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.fields_in(true, work)
    }

    /// [`Self::fields_run`] for `work` that moves no field it reads: their renderings stay
    /// (docs/spec/storage/fields/cost.md, Rendered).
    fn fields_look<T>(
        &self,
        work: &mut dyn FnMut(&Self, &mut Keys<'_>, &mut Touched) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.fields_in(false, work)
    }

    fn fields_in<T>(
        &self,
        moved: bool,
        work: &mut dyn FnMut(&Self, &mut Keys<'_>, &mut Touched) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut touched = Touched::default();
        let out = self.atomic(|| self.driver.keys(&mut |keys| work(self, keys, &mut touched)))?;
        self.store().fields.lock().settle(touched, moved);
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

    /// Whether a search index of `table` searches its collaborative text `field`, and so reads
    /// the field's rendered text: a text with marks's as it stands now (`before`), which the
    /// operation's `index` compares against.
    fn searched(
        &self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        held: &mut Held,
        table: &str,
        field: &str,
    ) -> Result<(bool, Option<Rope>), StorageError> {
        if !matches!(held.meta().kind, Kind::Text | Kind::Rich) {
            return Ok((false, None));
        }
        let searched = self
            .store()
            .runtime(table)?
            .layout
            .search
            .iter()
            .any(|index| index.merged && index.field == field);
        Ok((
            searched,
            if searched {
                held.text((keys, prefix))?
            } else {
                None
            },
        ))
    }

    /// The rendered text of the collaborative text at `place`, as [`Self::searched`] reads it;
    /// `None` while the store holds no such field, or it is no text.
    fn text(
        &self,
        keys: &Keys<'_>,
        touched: &mut Touched,
        identity: &Arc<str>,
        place: (&str, &str, &str),
    ) -> Result<Option<String>, StorageError> {
        let prefix = Self::prefix(keys, identity, place)?;
        let Some(held) = self.take(keys, touched, identity, place, &prefix)? else {
            return Ok(None);
        };
        Ok(held.text((keys, &prefix))?.map(|rope| rope.text()))
    }

    /// Runs `work` over the store's keys with the rendered texts of `table`'s collaborative fields
    /// at hand ([`Texts`]), which a row write reads for the search indexes over them; a field it
    /// read that is still installing goes back among the residents, as [`Self::fields_run`] puts
    /// it.
    pub(super) fn texts_run<T>(
        &self,
        table: &str,
        work: &mut dyn FnMut(&mut Keys<'_>, &mut Texts<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let identity = self.identity();
        let mut touched = Touched::default();
        let out = self.driver.keys(&mut |keys| {
            let mut texts = |keys: &Keys<'_>, row: &str, field: &str| {
                self.text(keys, &mut touched, &identity, (table, row, field))
            };
            work(keys, &mut texts)
        });
        if !touched.0.is_empty() {
            self.store().fields.lock().settle(touched, true);
        }
        out
    }

    /// Indexes, in the transaction that moved it, what the field at `place` did to its rendered
    /// text, for the search indexes over it (docs/spec/search/text.yaml, Rendered).
    fn index(
        &self,
        (keys, prefix): (&mut Keys<'_>, &Prefix),
        identity: &str,
        place: (&str, &str, &str),
        held: &mut Held,
        searched: &(bool, Option<Rope>),
    ) -> Result<(), StorageError> {
        let Some(moved) = held.moved((&*keys, prefix), searched.0, searched.1.as_ref())? else {
            return Ok(());
        };
        let runtime = self.store().runtime(place.0)?;
        keys.documents(place.0, identity, &runtime.layout)
            .search_moved(place.2, place.1, &moved)
    }

    pub(crate) fn fields_bind(&self, writer: Writer) -> Result<(), StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let mut replica = keys.field_replica_read(&identity)?;
            replica.writer = Some(writer);
            keys.field_replica_write(&identity, &replica)
        })
    }

    /// The replica takes writer `to` (a reclaim, docs/spec/sync/reclaim.yaml, Rotate): every record
    /// it holds unresolved, none of which the deployment answered, goes again under `to`, its
    /// counter on the wire counted from the oldest of them, its clocks kept, and every id it minted
    /// renamed to `to`'s wherever the records and their fields' pending state name it. Each is held
    /// for the next batch. The replica holds no pin: `to`'s are taken again.
    pub(crate) fn fields_rotate(&self, to: Writer) -> Result<(), StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |txn, keys, touched| {
            keys.field_shown_clear(&identity)?;
            let mut replica = keys.field_replica_read(&identity)?;
            let mut records = keys.field_records(&identity, 0)?;
            if records.iter().any(|unsent| unsent.answered) {
                return Err(broken("a reclaim with a record its push answered"));
            }
            replica.base = records
                .first()
                .map_or(replica.next, |unsent| unsent.record.counter);
            if let Some(from) = replica.writer {
                let mut renames = Renames::new(from, to);
                for unsent in &records {
                    renames.add(
                        unsent.record.clock,
                        unsent.record.minted(),
                        unsent.record.clock,
                    );
                }
                let mut fields: BTreeMap<Owned, Vec<(u64, u64)>> = BTreeMap::new();
                for unsent in &mut records {
                    for write in &mut unsent.record.fields {
                        if let Edits::Resolved(edits) = &mut write.edits {
                            renames.resolved(edits);
                        }
                    }
                    for (place, first) in unsent.places.iter().zip(unsent.record.clocks()) {
                        fields
                            .entry(place.clone())
                            .or_default()
                            .push((unsent.record.counter, first));
                    }
                    unsent.status = Status::Held;
                    keys.field_record_write(&identity, unsent)?;
                }
                let mut staged = Writes::default();
                for (place, moved) in &fields {
                    let prefix = Self::prefix(keys, &identity, Self::borrowed(place))?;
                    if let Some(held) =
                        txn.take(keys, touched, &identity, Self::borrowed(place), &prefix)?
                    {
                        held.reclock(keys, &prefix, &mut staged, Some(to), moved, &renames)?;
                        held.finish((keys, &prefix), &mut staged)?;
                    }
                }
                staged.apply(keys);
            }
            replica.writer = Some(to);
            replica.reclaimed = None;
            keys.field_replica_write(&identity, &replica)?;
            for mark in [
                Mark::Unpinned,
                Mark::Pinning,
                Mark::Parked,
                Mark::Placing,
                Mark::Heading,
            ] {
                keys.field_marks_clear(&identity, mark)?;
            }
            keys.field_pins_clear(&identity)
        })?;
        // Every resident field was opened under the writer the replica left.
        self.fields_forget();
        Ok(())
    }

    /// A push of the replica was answered reclaimed: the deployment settled it through counter
    /// `through`.
    pub(crate) fn fields_reclaimed(&self, through: u64) -> Result<(), StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let mut replica = keys.field_replica_read(&identity)?;
            replica.reclaimed = Some(replica.reclaimed.map_or(through, |held| held.max(through)));
            keys.field_replica_write(&identity, &replica)
        })
    }

    pub(crate) fn fields_pins(&self) -> Result<Vec<Pinned>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| keys.field_pins(&identity))
    }

    pub(crate) fn fields_pinned(&self, pins: &[(String, Option<u64>)]) -> Result<(), StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            for (field, seq) in pins {
                keys.field_pin_write(&identity, field, *seq)?;
                let mark = if seq.is_some() {
                    Mark::Pinning
                } else {
                    Mark::Unpinned
                };
                keys.field_unmark(&identity, mark, field)?;
            }
            Ok(())
        })
    }

    pub(crate) fn fields_mark(
        &self,
        mark: Mark,
        names: &[(String, bool)],
    ) -> Result<(), StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            for (name, on) in names {
                let marked = keys.field_marked(&identity, mark, name)?;
                if *on && !marked {
                    keys.field_mark(&identity, mark, name)?;
                } else if !*on && marked {
                    keys.field_unmark(&identity, mark, name)?;
                }
            }
            Ok(())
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
    /// the one its feed follows from, whether it reads there, and its mark.
    pub(crate) fn fields_hold(
        &self,
        field: &Field<'_>,
        seq: u64,
        cap: Option<[u8; 16]>,
    ) -> Result<(u64, bool, Option<[u8; 16]>), StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            let mut staged = Writes::default();
            let key = Self::resident(&identity, place);
            // A field not installing takes the disclosure in its meta alone: nothing else of it
            // moves, so it is not read.
            if !txn.store().fields.lock().holds(&key) {
                if let Some(bytes) = keys.read(&prefix.meta)? {
                    let mut meta = stored(&bytes)?;
                    let ready = meta.ready();
                    meta.disclose(seq, cap);
                    if !ready && meta.ready() {
                        keys.field_shown_delete(&identity, &String::from_utf8_lossy(field.name))?;
                    }
                    let encoded = meta.encode();
                    if encoded != bytes {
                        staged.put(prefix.meta.clone(), encoded);
                        staged.apply(keys);
                    }
                    Self::marked(keys, &identity, field.name, &meta, true)?;
                    return Ok((meta.seq, meta.ready(), meta.mark));
                }
            }
            let created = txn
                .take(keys, touched, &identity, place, &prefix)?
                .is_none();
            if created {
                let mut meta = Meta::new(field.kind.clone(), field.name.to_vec());
                let name = String::from_utf8_lossy(field.name);
                keys.field_name_write(&identity, &name, place)?;
                if let Some(counter) = keys.field_heading_read(&identity, &name)? {
                    meta.heads.push(counter);
                    if let Some(mut unsent) = keys.field_record_read(&identity, counter)? {
                        unsent.left = unsent.left.saturating_add(1);
                        keys.field_record_write(&identity, &unsent)?;
                    }
                }
                let writer = keys.field_replica_read(&identity)?.writer;
                touched
                    .0
                    .insert(key.clone(), Held::open(keys, &prefix, meta, writer)?);
            }
            let held = touched
                .held(&key)
                .ok_or_else(|| broken("a field just opened"))?;
            let meta = held.meta_mut();
            let ready = !created && meta.ready();
            meta.disclose(seq, cap);
            let at = (meta.seq, meta.ready(), meta.mark);
            if !ready && at.1 {
                keys.field_shown_delete(&identity, &String::from_utf8_lossy(field.name))?;
            }
            Self::marked(keys, &identity, field.name, held.meta(), true)?;
            held.finish((keys, &prefix), &mut staged)?;
            if created {
                staged.put(prefix.meta.clone(), held.meta().encode());
            }
            staged.apply(keys);
            Ok(at)
        })
    }

    /// A collaborative field's canonical value at exactly `seq`, as the deployment renders it
    /// there: none while the device holds it at another seq, or holds no page's disclosure of it.
    pub(crate) fn fields_canonical(
        &self,
        table: &str,
        row: &str,
        field: &str,
        seq: u64,
    ) -> Result<Option<Value>, StorageError> {
        let identity = self.identity();
        let place = (table, row, field);
        self.fields_look(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            match txn.take(keys, touched, &identity, place, &prefix)? {
                Some(held) if held.meta().ready() && held.meta().seq == seq => {
                    held.canonical((keys, &prefix)).map(Some)
                }
                _ => Ok(None),
            }
        })
    }

    /// `refusal`, raised on a field a held page disclosed that the device has not reached yet,
    /// counted: a mutation it refuses while the deployment is reachable waits for the field.
    #[cold]
    #[inline(never)]
    pub(super) fn loading(&self, refusal: StorageError) -> StorageError {
        self.store()
            .loads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        refusal
    }

    /// `refusal`, raised on a field the device does not hold that a row's read renders or refuses,
    /// counted: a query that catches it loads, online, until the field lands.
    #[cold]
    #[inline(never)]
    pub(super) fn met(&self, refusal: StorageError) -> StorageError {
        self.store()
            .met
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        refusal
    }

    /// How many reads met a field the device does not hold.
    pub(crate) fn fields_met(&self) -> u64 {
        self.store().met.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How many reads met a field a held page disclosed that the device has not reached yet.
    pub(crate) fn fields_loads(&self) -> u64 {
        self.store()
            .loads
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How many times a collaborative field's value was rendered from its engine state.
    #[cfg(feature = "bench")]
    pub(crate) fn fields_renders(&self) -> u64 {
        self.store()
            .renders
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(feature = "bench")]
    pub(super) fn fields_rendered(&self) {
        self.store()
            .renders
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// A collaborative field's value as a handler reads it: the rendering the residents keep of
    /// it while the store holds it under the meta it was rendered at, else rendered and kept.
    pub(crate) fn fields_read(&self, field: &Field<'_>) -> Result<Value, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        let mut kept = None;
        self.driver.keys(&mut |keys| {
            let meta = keys.place(
                crate::keyspace::table::Table::FieldMeta,
                Place {
                    identity: &identity,
                    table: place.0,
                    row: place.1,
                    field: place.2,
                },
            )?;
            keys.read_with(meta, &mut |meta| {
                kept = self.store().fields.lock().rendering(&identity, place, meta);
            })
        })?;
        if let Some(value) = kept {
            return Ok(value);
        }
        let (value, meta) = self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            let held = txn
                .take(keys, touched, &identity, place, &prefix)?
                .ok_or_else(|| pending(field))?;
            if !held.meta().readable() {
                return Err(txn.loading(pending(field)));
            }
            #[cfg(feature = "bench")]
            txn.fields_rendered();
            let value = held.overlay((keys, &prefix))?;
            let mut staged = Writes::default();
            held.finish((keys, &prefix), &mut staged)?;
            staged.apply(keys);
            Ok((value, held.meta().encode()))
        })?;
        self.store()
            .fields
            .lock()
            .render(&identity, place, meta.into_boxed_slice(), &value);
        Ok(value)
    }

    #[cfg(feature = "bench")]
    pub(crate) fn fields_audit(&self, field: &Field<'_>) -> Result<bool, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        let runtime = self.store().runtime(place.0)?;
        self.texts_run(place.0, &mut |keys, texts| {
            let mut documents = keys.documents(place.0, &identity, &runtime.layout);
            for index in runtime
                .layout
                .search
                .iter()
                .filter(|index| index.merged && index.field == place.2)
            {
                let Some((number, terms)) = documents.indexed(&index.name, place.1, texts)? else {
                    continue;
                };
                let mut held = true;
                documents.search(&index.name, &mut |search| {
                    held = search.holds(number, &terms)?;
                    Ok(())
                })?;
                if !held {
                    return Ok(false);
                }
            }
            Ok(true)
        })
    }

    #[cfg(feature = "bench")]
    pub(crate) fn fields_parity(
        &self,
        field: &Field<'_>,
    ) -> Result<crate::fields::Parity, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let writer = keys.field_replica_read(&identity)?.writer;
            let prefix = Self::prefix(keys, &identity, place)?;
            txn.take(keys, touched, &identity, place, &prefix)?
                .ok_or_else(|| pending(field))?
                .parity((keys, &prefix), writer)
        })
    }

    /// Each record of `counters`' after-image of the field at `place`, rendered by the
    /// field store while the record is pending there: `None` for one that is not.
    pub(crate) fn fields_images(
        &self,
        place: (&str, &str, &str),
        counters: &[u64],
    ) -> Result<Vec<Option<Value>>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |txn, keys, touched| {
            let writer = keys.field_replica_read(&identity)?.writer;
            let prefix = Self::prefix(keys, &identity, place)?;
            match txn.take(keys, touched, &identity, place, &prefix)? {
                Some(held) => held.images((keys, &prefix), writer, counters),
                None => Ok(vec![None; counters.len()]),
            }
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

    pub(crate) fn fields_pin(&self, field: &Field<'_>) -> Result<Option<u64>, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            Ok(txn
                .standing(keys, touched, &identity, place)?
                .map(|standing| standing.pin))
        })
    }

    /// Each field of `places` the device holds.
    pub(crate) fn fields_standing(&self, places: &[Owned]) -> Result<Vec<Standing>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |txn, keys, touched| {
            let mut out = Vec::with_capacity(places.len());
            for place in places {
                out.extend(txn.standing(keys, touched, &identity, Self::borrowed(place))?);
            }
            Ok(out)
        })
    }

    /// The field at `place`, when the device holds it: a field not resident is read from its meta
    /// and its records, never opened.
    fn standing(
        &self,
        keys: &Keys<'_>,
        touched: &mut Touched,
        identity: &Arc<str>,
        place: (&str, &str, &str),
    ) -> Result<Option<Standing>, StorageError> {
        let prefix = Self::prefix(keys, identity, place)?;
        let key = Self::resident(identity, place);
        if touched.held(&key).is_none() && !self.store().fields.lock().holds(&key) {
            let Some(bytes) = keys.read(&prefix.meta)? else {
                return Ok(None);
            };
            let meta = stored(&bytes)?;
            return Ok(Some(Standing {
                pin: Held::pin_stored(&meta),
                cap: meta.capability(),
                readable: meta.readable(),
                seq: meta.seq,
                name: meta.name,
            }));
        }
        Ok(self
            .take(keys, touched, identity, place, &prefix)?
            .map(|held| Standing {
                name: held.meta().name.clone(),
                readable: held.meta().readable(),
                seq: held.meta().seq,
                pin: held.pin(),
                cap: held.meta().capability(),
            }))
    }

    /// Whether any field `places` names holds a record of this replica its feed has not brought
    /// back: what the device shows of it is its own, ahead of the deployment. A count the field's
    /// records keep, one transaction for all of them.
    pub(crate) fn fields_ahead(
        &self,
        places: &[(String, String, String)],
    ) -> Result<bool, StorageError> {
        let identity = self.identity();
        self.fields_look(&mut |txn, keys, touched| {
            for (table, row, field) in places {
                let place = (table.as_str(), row.as_str(), field.as_str());
                let prefix = Self::prefix(keys, &identity, place)?;
                if txn
                    .take(keys, touched, &identity, place, &prefix)?
                    .is_some_and(|held| held.ahead())
                {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub(crate) fn fields_pending(&self, field: &Field<'_>) -> Result<Vec<u64>, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            let prefix = Self::prefix(keys, &identity, place)?;
            txn.take(keys, touched, &identity, place, &prefix)?
                .map_or_else(|| Ok(Vec::new()), |held| held.counters((keys, &prefix)))
        })
    }

    /// A mutation's writes to collaborative fields, each diffed against the field's overlay: one
    /// record under `counter`, its clocks minted from the replica's, held unsent. A mutation that
    /// writes no field changes nothing still has its record, of no field: the deployment admits
    /// every counter of the replica in order, and a record's claim covers its clock, so the one
    /// it is sent with is the one it was authored with. A record holds at most
    /// `Limits::RECORD_COMMANDS` edits across its fields; past it the mutation is refused
    /// `limitExceeded` and commits nothing. Answers the record and the place of each field it
    /// writes: a field whose value authors nothing is not among them.
    pub(crate) fn fields_author(
        &self,
        counter: u64,
        mutation: &str,
        written: &[(Field<'_>, Value)],
    ) -> Result<(Record, Vec<Owned>), StorageError> {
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
                .ok_or_else(|| StorageError::Invariant("the replica has no writer".into()))?;
            let mut record = Record {
                counter,
                clock: replica.clock,
                since: keys.field_record_first(&identity)?.unwrap_or(counter),
                fields: Vec::new(),
            };
            let mut clock = replica.clock;
            let mut commands = 0;
            let mut places = Vec::new();
            let mut floors = Vec::new();
            let mut staged = Writes::default();
            for (field, value) in written {
                let place = Self::place(field);
                let owned = (place.0.to_owned(), place.1.to_owned(), place.2.to_owned());
                let prefix = Self::prefix(keys, &identity, place)?;
                let held = txn
                    .take(keys, touched, &identity, place, &prefix)?
                    .filter(|held| held.meta().readable())
                    .ok_or_else(|| pending(field))?;
                let searched = txn.searched((keys, &prefix), held, place.0, place.2)?;
                let text = matches!(held, Held::Text(_));
                let edited =
                    held.edit((keys, &prefix, &mut staged), counter, value, writer, clock)?;
                txn.index((keys, &prefix), &identity, place, held, &searched)?;
                let Some(edits) = edited else {
                    held.finish((keys, &prefix), &mut staged)?;
                    continue;
                };
                if let Edits::Resolved(resolved) = &edits {
                    sequence::Logged::check(text, resolved).map_err(crate::fields::engine)?;
                }
                commands += edits.len();
                if commands > Limits::RECORD_COMMANDS {
                    return Err(crowded());
                }
                let meta = held.meta();
                let write = Write {
                    field: meta.name.clone(),
                    base: meta.seq,
                    cap: meta.capability(),
                    edits,
                    sig: None,
                };
                clock = advance(clock, write.minted())?;
                floors.push(held.floor((keys, &prefix), counter)?.unwrap_or(write.base));
                held.finish((keys, &prefix), &mut staged)?;
                record.fields.push(write);
                places.push(owned);
            }
            replica.next = advance(counter, 1)?;
            replica.clock = clock;
            replica.low = record.since;
            staged.apply(keys);
            keys.field_replica_write(&identity, &replica)?;
            let unsent = Unsent {
                record,
                mutation: mutation.to_owned(),
                status: Status::Held,
                answered: false,
                left: u32::try_from(places.len()).unwrap_or(u32::MAX),
                places,
                floors,
                kept: None,
            };
            keys.field_record_author(&identity, &unsent)?;
            Ok((unsent.record, unsent.places))
        })
    }

    /// Where a record this replica holds unresolved writes the field named `name`: its table,
    /// row and field.
    pub(crate) fn fields_place(
        &self,
        counter: u64,
        name: &[u8],
    ) -> Result<Option<(String, String, String)>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            Ok(keys
                .field_record_read(&identity, counter)?
                .and_then(|unsent| {
                    let at = unsent
                        .record
                        .fields
                        .iter()
                        .position(|write| write.field == name)?;
                    unsent.places.get(at).cloned()
                }))
        })
    }

    /// Every record the replica holds unresolved, oldest first, each as it was last sent or
    /// authored, with its mutation and whether its push answered it.
    #[cfg(feature = "bench")]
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
                    floors: unsent.floors,
                })
                .collect())
        })
    }

    /// The kind the schema declares for `table`'s collaborative `field`.
    pub(crate) fn fields_kind(&self, table: &str, field: &str) -> Result<Kind, StorageError> {
        let runtime = self.store().runtime(table)?;
        runtime
            .def
            .merge_fields
            .iter()
            .position(|def| def.field == field)
            .and_then(|at| runtime.kinds.get(at).cloned())
            .ok_or_else(|| invalid("a field the schema declares no collaborative kind for"))
    }

    /// Forgets every resident field: a transaction that settled a record inside a larger one
    /// rolled back, so what it put back among the residents may be ahead of the store.
    pub(crate) fn fields_forget(&self) {
        self.store().fields.lock().clear();
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(crate) fn fields_heading(&self) -> Result<bool, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| Ok(!keys.field_headings(&identity, 1)?.is_empty()))
    }

    /// Whether a record of the replica its push answered awaits its entries through the feed.
    /// The deployment answers records in counter order, so such a record is the oldest one held.
    pub(crate) fn fields_answered(&self) -> Result<bool, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let Some(first) = keys.field_record_first(&identity)? else {
                return Ok(false);
            };
            Ok(keys
                .field_record_read(&identity, first)?
                .is_some_and(|unsent| unsent.answered))
        })
    }

    /// The lowest floor each field of `names` is held at by an unresolved record or a queued
    /// mutation's read, in their order.
    pub(crate) fn fields_floors(&self, names: &[String]) -> Result<Vec<Option<u64>>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            names
                .iter()
                .map(|name| keys.field_floor(&identity, name.as_bytes()))
                .collect()
        })
    }

    /// Whether a record of `counters` is held and its push has not answered it.
    pub(crate) fn fields_unanswered(&self, counters: &[u64]) -> Result<bool, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            for &counter in counters {
                if keys.field_unanswered(&identity, counter)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    /// docs/spec/mutations/admission.yaml, Partitioned
    pub(crate) fn fields_acked(&self) -> Result<Option<u64>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let replica = keys.field_replica_read(&identity)?;
            let first = keys
                .field_unanswered_first(&identity)?
                .unwrap_or(replica.next);
            Ok(first
                .checked_sub(replica.base)
                .and_then(|wire| wire.checked_sub(1)))
        })
    }

    /// Whether a record through counter `through` is held and its push has not answered it.
    pub(crate) fn fields_behind(&self, through: u64) -> Result<bool, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| keys.field_unanswered_through(&identity, through))
    }

    /// Whether a record the replica sent awaits its push's answer: records go in counter order,
    /// and every record a call carried that its answer did not admit goes again
    /// ([`Self::fields_again`], `Clock`), so the oldest unanswered one tells.
    pub(crate) fn fields_awaiting(&self) -> Result<bool, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let Some(first) = keys.field_unanswered_first(&identity)? else {
                return Ok(false);
            };
            Ok(keys
                .field_record_read(&identity, first)?
                .is_some_and(|unsent| unsent.status == Status::Sent))
        })
    }

    /// Keeps the floors queued mutation `mutation`'s reads fold (its envelope's `bases`): its run
    /// read every field it names at the seq its commit found it at, and the deployment's `B` there
    /// folds the records the field held pending then, each from its own floor, whether or not they
    /// have resolved on the device since. The field's pin holds at the lowest of those until the
    /// mutation is answered.
    pub(crate) fn fields_bases_hold(
        &self,
        mutation: &str,
        bases: &[crate::types::push::Base],
        caps: &[Option<Capability>],
    ) -> Result<(), StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| keys.field_bases_write(&identity, mutation, bases, caps))
    }

    pub(crate) fn fields_based(
        &self,
        mutation: &str,
        bases: &[crate::types::push::Base],
    ) -> Result<Vec<Option<Capability>>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            bases
                .iter()
                .map(|base| {
                    keys.field_base_read(keys.generation, &identity, base, mutation)?
                        .ok_or_else(|| broken("a queued mutation's held base"))
                })
                .collect()
        })
    }

    /// Queued mutation `mutation` was answered: the floors its reads folded hold nothing.
    pub(crate) fn fields_bases_release(
        &self,
        mutation: &str,
        bases: &[crate::types::push::Base],
    ) -> Result<(), StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| keys.field_bases_delete(&identity, mutation, bases))
    }

    /// The records the replica's push answered, which await their entries, then the next `limit`
    /// it holds unanswered, oldest first, each not in flight as it goes now: with the newest
    /// capability each field it writes holds at or below the seq it was authored on, since its handler's
    /// arguments mean what they meant on that base. Nothing is written: `fields_send`
    /// marks what the replica sends. A record answered `Clock` goes again as it stands. It reads
    /// what it answers, never the records past them.
    pub(crate) fn fields_batch(
        &self,
        from: u64,
        limit: usize,
    ) -> Result<Vec<Authored>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let mut batch = Vec::new();
            let mut unanswered = 0;
            let mut from = from;
            while unanswered < limit {
                let chunk = keys.field_records_through(&identity, from, limit - unanswered)?;
                let Some(last) = chunk.last() else {
                    break;
                };
                from = last.record.counter + 1;
                for mut unsent in chunk {
                    unanswered += usize::from(!unsent.answered);
                    if unsent.status != Status::Sent {
                        for (write, place) in unsent.record.fields.iter_mut().zip(&unsent.places) {
                            let prefix = Self::prefix(keys, &identity, Self::borrowed(place))?;
                            let bytes = keys
                                .read(&prefix.meta)?
                                .ok_or_else(|| broken("a record's field"))?;
                            let meta = stored(&bytes)?;
                            write.cap = meta
                                .capability()
                                .filter(|held| held.seq <= write.base)
                                .into_iter()
                                .chain(write.cap)
                                .max_by_key(|held| held.seq);
                        }
                    }
                    batch.push(Authored {
                        mutation: unsent.mutation,
                        record: unsent.record,
                        answered: unsent.answered,
                        floors: unsent.floors,
                    });
                }
            }
            Ok(batch)
        })
    }

    /// The replica sends `sent`, records [`Self::fields_batch`] answered: each is kept as it went,
    /// with the capabilities it carried, and marked sent.
    pub(crate) fn fields_send(&self, sent: &[&Record]) -> Result<(), StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            for record in sent {
                let Some(mut unsent) = keys.field_record_read(&identity, record.counter)? else {
                    continue;
                };
                if unsent.status == Status::Sent {
                    continue;
                }
                for (write, carried) in unsent.record.fields.iter_mut().zip(&record.fields) {
                    write.cap = carried.cap;
                }
                unsent.status = Status::Sent;
                keys.field_record_write(&identity, &unsent)?;
            }
            Ok(())
        })
    }

    /// Records the deployment admitted none of though a call carried them: no longer sent, so no
    /// snapshot waits for their answer (docs/spec/fields/feeds.yaml, Snapshot).
    pub(crate) fn fields_again(&self, counters: &[u64]) -> Result<(), StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            for &counter in counters {
                let Some(mut unsent) = keys.field_record_read(&identity, counter)? else {
                    continue;
                };
                if unsent.status == Status::Sent && !unsent.answered {
                    unsent.status = Status::Again;
                    keys.field_record_write(&identity, &unsent)?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn fields_marked(&self, mark: Mark) -> Result<Vec<Disclosed>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let mut marked = Vec::new();
            for name in keys.field_marks(&identity, mark)? {
                match Self::described(keys, &identity, name)? {
                    Ok(field) => marked.push(field),
                    Err(name) => keys.field_unmark(&identity, mark, &name)?,
                }
            }
            Ok(marked)
        })
    }

    pub(crate) fn fields_every(&self) -> Result<Vec<Disclosed>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let mut every = Vec::new();
            for name in keys.field_names(&identity)? {
                every.extend(Self::described(keys, &identity, name)?.ok());
            }
            Ok(every)
        })
    }

    fn described(
        keys: &Keys<'_>,
        identity: &str,
        name: String,
    ) -> Result<Result<Disclosed, String>, StorageError> {
        let Some((table, row, field)) = keys.field_name_read(identity, &name)? else {
            return Ok(Err(name));
        };
        let prefix = Self::prefix(keys, identity, (&table, &row, &field))?;
        let Some(bytes) = keys.read(&prefix.meta)? else {
            return Ok(Err(name));
        };
        let meta = stored(&bytes)?;
        Ok(Ok(Disclosed {
            table,
            row,
            field,
            cap: meta.cap,
            due: meta.due,
            seq: meta.seq,
            mark: meta.mark,
            ready: meta.ready(),
            kind: meta.kind,
            name: meta.name,
        }))
    }

    pub(crate) fn fields_names(&self, mark: Mark) -> Result<Vec<String>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| keys.field_marks(&identity, mark))
    }

    /// docs/spec/fields/disclosure.yaml, Receipt
    pub(crate) fn fields_receipts(&self) -> Result<Vec<(String, u64, bool)>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |txn, keys, touched| {
            let mut receipts = Vec::new();
            for name in keys.field_marks(&identity, Mark::Placing)? {
                let Some(place) = keys.field_name_read(&identity, &name)? else {
                    keys.field_unmark(&identity, Mark::Placing, &name)?;
                    continue;
                };
                let place = (place.0.as_str(), place.1.as_str(), place.2.as_str());
                let prefix = Self::prefix(keys, &identity, place)?;
                let Some(held) = txn.take(keys, touched, &identity, place, &prefix)? else {
                    continue;
                };
                let mut newest = None;
                let counters = held.counters((keys, &prefix))?;
                let heads = &held.meta().heads;
                for counter in counters
                    .into_iter()
                    .filter(|counter| !heads.contains(counter))
                {
                    if keys
                        .field_record_read(&identity, counter)?
                        .is_some_and(|record| record.answered)
                    {
                        newest = Some(counter);
                    }
                }
                receipts.extend(newest.map(|counter| (name, counter, true)));
            }
            for (name, counter) in keys.field_headings(&identity, usize::MAX)? {
                receipts.push((name, counter, false));
            }
            Ok(receipts)
        })
    }

    /// docs/spec/fields/disclosure.yaml, Receipt
    pub(crate) fn fields_headed(
        &self,
        name: &str,
        counter: u64,
    ) -> Result<Option<Owned>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |txn, keys, touched| {
            if keys
                .field_heading_read(&identity, name)?
                .is_some_and(|held| held <= counter)
            {
                keys.field_unmark(&identity, Mark::Heading, name)?;
            }
            let Some(place) = keys.field_name_read(&identity, name)? else {
                return Ok(None);
            };
            let prefix = Self::prefix(keys, &identity, Self::borrowed(&place))?;
            let Some(held) = txn.take(keys, touched, &identity, Self::borrowed(&place), &prefix)?
            else {
                return Ok(None);
            };
            let placed: Vec<u64> = held
                .meta()
                .heads
                .iter()
                .copied()
                .filter(|head| *head <= counter)
                .collect();
            if placed.is_empty() {
                return Ok(None);
            }
            let mut staged = Writes::default();
            for head in placed {
                held.meta_mut().headed(head);
                Self::resolve(keys, &identity, head)?;
            }
            held.finish((keys, &prefix), &mut staged)?;
            staged.apply(keys);
            Ok(Some(place))
        })
    }

    pub(crate) fn fields_disclosed(&self, name: &str) -> Result<bool, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| keys.field_disclosed(&identity, name))
    }

    pub(crate) fn fields_lazy(&self, name: &str) -> Result<bool, StorageError> {
        let identity = self.identity();
        self.fields_look(&mut |_, keys, _| keys.field_started(&identity, name))
    }

    pub(crate) fn fields_discloser(&self, name: &str) -> Result<Option<u64>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| keys.field_discloser(&identity, name))
    }

    pub(crate) fn fields_disclosers(&self, name: &str) -> Result<Vec<(u64, String)>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| keys.field_disclosers(&identity, name))
    }

    pub(crate) fn fields_sealed(&self, field: &Field<'_>) -> Result<bool, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |_, keys, _| {
            let prefix = Self::prefix(keys, &identity, place)?;
            let Some(bytes) = keys.read(&prefix.meta)? else {
                return Ok(false);
            };
            Ok(stored(&bytes)?.cap.is_some())
        })
    }

    pub(crate) fn fields_pin_of(&self, name: &str) -> Result<Option<u64>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| keys.field_pin_read(&identity, name))
    }

    fn marked(
        keys: &mut Keys<'_>,
        identity: &str,
        name: &[u8],
        meta: &Meta,
        holding: bool,
    ) -> Result<(), StorageError> {
        let name = String::from_utf8_lossy(name);
        if meta.due > 0 && !keys.field_marked(identity, Mark::Followed, &name)? {
            keys.field_mark(identity, Mark::Followed, &name)?;
        }
        if holding
            && meta.cap.is_some()
            && !keys.field_disclosed(identity, &name)?
            && !keys.field_marked(identity, Mark::Draining, &name)?
        {
            keys.field_mark(identity, Mark::Draining, &name)?;
        }
        if holding
            && meta.cap.is_some()
            && keys.field_pin_read(identity, &name)?.is_none()
            && !keys.field_marked(identity, Mark::Pinning, &name)?
        {
            keys.field_mark(identity, Mark::Pinning, &name)?;
        }
        Ok(())
    }

    /// Forgets a field no held page discloses any more (the Held law): its meta, pages, copy,
    /// events, state and records leave the store, with its text's terms in the search indexes
    /// over it, and the after-images of its refused writes stay. A field one of this replica's
    /// records is still pending in is kept, and answers `false`: it is released once they
    /// resolve; under `let_go`, once they are answered (docs/spec/fields/disclosure.yaml, Follow).
    pub(crate) fn fields_release(
        &self,
        field: &Field<'_>,
        let_go: Option<&[(u64, Option<Failure>)]>,
    ) -> Result<(bool, AuthoritativeApplyResult, bool), StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        let mut late = Vec::new();
        let mut shown = false;
        let released = self.fields_run(&mut |txn, keys, touched| {
            late.clear();
            shown = false;
            let prefix = Self::prefix(keys, &identity, place)?;
            let name = String::from_utf8_lossy(field.name);
            let Some(held) = txn.take(keys, touched, &identity, place, &prefix)? else {
                return Ok(true);
            };
            if let Some(heads) = let_go {
                let counters = held.counters((keys, &prefix))?;
                if held.meta().cap.is_some() || counters.is_empty() {
                    return Ok(false);
                }
                let mut headed = Vec::new();
                for counter in counters.iter().filter(|at| !held.meta().heads.contains(at)) {
                    let Some(unsent) = keys
                        .field_record_read(&identity, *counter)?
                        .filter(|record| record.answered)
                    else {
                        return Ok(false);
                    };
                    if let Some((_, refused)) = heads.iter().find(|(head, _)| head == counter) {
                        if unsent.kept.is_some() {
                            headed.push((unsent, refused.clone()));
                        }
                    }
                }
                let writer = keys.field_replica_read(&identity)?.writer;
                let counters_headed: Vec<u64> = headed
                    .iter()
                    .map(|(unsent, _)| unsent.record.counter)
                    .collect();
                shown = counters_headed.is_empty()
                    && held.meta().heads.is_empty()
                    && Self::show((keys, &prefix), &identity, &name, place, held)?;
                let images = held.images((keys, &prefix), writer, &counters_headed)?;
                late.extend(
                    headed
                        .into_iter()
                        .zip(images)
                        .map(|((unsent, refused), image)| Late {
                            unsent,
                            image,
                            refused,
                        }),
                );
                for counter in counters {
                    Self::resolve(keys, &identity, counter)?;
                }
                keys.field_let_go(&identity, &name)?;
            } else if held.pending() > 0 {
                if keys.field_marked(&identity, Mark::Dropped, &name)? {
                    keys.field_unmark(&identity, Mark::Dropped, &name)?;
                    keys.field_mark(&identity, Mark::Draining, &name)?;
                }
                return Ok(false);
            }
            // The search indexes over the text hold its terms only while the store holds it.
            if let (true, Some(text)) = txn.searched((&*keys, &prefix), held, place.0, place.2)? {
                let runtime = txn.store().runtime(place.0)?;
                keys.documents(place.0, &identity, &runtime.layout)
                    .search_moved(
                        place.2,
                        place.1,
                        &Moved::Edits(vec![(text.text(), String::new())]),
                    )?;
            }
            touched.0.clear();
            txn.store()
                .fields
                .lock()
                .remove(&Self::resident(&identity, place));
            keys.delete(prefix.meta.clone());
            keys.field_name_delete(&identity, &name)?;
            for mark in [
                Mark::Dropped,
                Mark::Draining,
                Mark::Followed,
                Mark::Pinning,
                Mark::Parked,
                Mark::Placing,
            ] {
                keys.field_unmark(&identity, mark, &name)?;
            }
            if keys.field_pin_read(&identity, &name)?.is_some() {
                keys.field_mark(&identity, Mark::Unpinned, &name)?;
            }
            for range in prefix.ranges() {
                keys.delete_range(range.clone(), Prefix::end(range));
            }
            Ok(true)
        })?;
        let mut archived = AuthoritativeApplyResult::default();
        for late in &late {
            self.archive_late(late, place, &mut archived)?;
        }
        Ok((released, archived, shown))
    }

    /// docs/spec/fields/disclosure.yaml, Shown
    fn show(
        (keys, prefix): (&mut Keys<'_>, &Prefix),
        identity: &str,
        name: &str,
        place: (&str, &str, &str),
        held: &mut Held,
    ) -> Result<bool, StorageError> {
        let value = held.overlay((keys, prefix))?;
        keys.field_shown_write(identity, name, place, &value)?;
        Ok(true)
    }

    /// docs/spec/fields/disclosure.yaml, Shown
    pub(crate) fn fields_shown(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<Value>, StorageError> {
        let name = self.fields_reference(table, row, field)?;
        let identity = self.identity();
        self.driver
            .keys(&mut |keys| keys.field_shown_read(&identity, &name))
    }

    pub(crate) fn fields_shown_list(&self) -> Result<Vec<crate::fields::Shown>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| keys.field_shown_list(&identity))
    }

    /// docs/spec/sync/push.yaml, Forward
    pub(crate) fn fields_reshow(
        &self,
        shown: &[(String, Value)],
    ) -> Result<Vec<crate::fields::Shown>, StorageError> {
        let identity = self.identity();
        self.fields_look(&mut |_, keys, _| {
            let mut replaced = Vec::new();
            for (name, value) in shown {
                if let Some(place) = keys.field_shown_replace(&identity, name, value)? {
                    replaced.push(place);
                }
            }
            Ok(replaced)
        })
    }

    pub(crate) fn fields_unshow(&self, names: &[String]) -> Result<Vec<String>, StorageError> {
        let identity = self.identity();
        self.fields_run(&mut |_, keys, _| {
            let mut dropped = Vec::new();
            for name in names {
                if keys.field_shown_delete(&identity, name)? {
                    dropped.push(name.clone());
                }
            }
            Ok(dropped)
        })
    }

    /// docs/spec/mutations/delete.yaml, Gone
    pub(crate) fn fields_gone(&self, field: &Field<'_>) -> Result<(), StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        self.fields_run(&mut |txn, keys, touched| {
            keys.field_shown_delete(&identity, &String::from_utf8_lossy(field.name))?;
            let prefix = Self::prefix(keys, &identity, place)?;
            let Some(held) = txn.take(keys, touched, &identity, place, &prefix)? else {
                return Ok(());
            };
            let writer = keys.field_replica_read(&identity)?.writer;
            let mut staged = Writes::default();
            for counter in held.counters((keys, &prefix))? {
                if !held.meta_mut().headed(counter) {
                    if !keys
                        .field_record_read(&identity, counter)?
                        .is_some_and(|unsent| unsent.answered)
                    {
                        continue;
                    }
                    held.refuse((keys, &prefix, &mut staged), writer, counter)?;
                }
                Self::resolve(keys, &identity, counter)?;
            }
            held.finish((keys, &prefix), &mut staged)?;
            staged.apply(keys);
            Ok(())
        })
    }

    /// One feed answer page for `field` (docs/spec/fields/feeds.yaml, Delivered). A page that does
    /// not hold writes nothing and drops the resident field. A Head the deployment wrote for a
    /// record its push answered merged (one whose placement would cross a Convex limit) settles the
    /// record as Head: the field takes the deployment's write, and the record's write is archived
    /// as its device showed it, in the page's transaction.
    pub(crate) fn fields_answer(
        &self,
        field: &Field<'_>,
        entries: &[Entry],
        heads: &BTreeMap<u64, Own>,
        capability: Option<(u64, [u8; 16])>,
        mark: Option<(u64, [u8; 16])>,
        pages: Option<crate::types::Movable<'_>>,
    ) -> Result<Fed, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        let mut dropped = false;
        let fed = self.atomic(|| {
            let (mut fed, late) = self.fields_run(&mut |txn, keys, touched| {
                let replica = keys.field_replica_read(&identity)?;
                let author = replica.writer;
                let prefix = Self::prefix(keys, &identity, place)?;
                let mut staged = Writes::default();
                let held = txn
                    .take(keys, touched, &identity, place, &prefix)?
                    .ok_or_else(|| pending(field))?;
                let (entries, heads) = Self::local(&replica, entries, heads);
                if let Some(counter) =
                    Self::unanswered(keys, &identity, author, held.meta().seq, &entries)?
                {
                    return Ok((Fed::Wait(counter), Vec::new()));
                }
                let mut late = Self::late((keys, &prefix), &identity, author, held, &entries)?;
                let searched = txn.searched((keys, &prefix), held, place.0, place.2)?;
                let before = held.meta().seq;
                let ready = held.meta().ready();
                let waited = !held.meta().heads.is_empty();
                let mut fed = held.answer(keys, &prefix, &mut staged, author, &entries, &heads)?;
                let Fed::Applied {
                    own,
                    moved,
                    reprinted,
                    ..
                } = &mut fed
                else {
                    touched.0.clear();
                    dropped = true;
                    return Ok((fed, Vec::new()));
                };
                txn.index((keys, &prefix), &identity, place, held, &searched)?;
                let meta = held.meta_mut();
                if let Some((seq, cap)) = capability {
                    meta.disclose(seq, Some(cap));
                }
                meta.mark = match mark {
                    Some((at, mark)) if at == meta.seq => Some(mark),
                    _ if meta.seq == before => meta.mark,
                    _ => None,
                };
                Self::marked(keys, &identity, field.name, held.meta(), false)?;
                let meta = held.meta_mut();
                let readied = !ready && meta.ready();
                // A field becoming ready to read is a change every read of it waits for.
                *moved |= readied || (waited && meta.heads.is_empty());
                if readied {
                    keys.field_shown_delete(&identity, &String::from_utf8_lossy(field.name))?;
                }
                held.finish((keys, &prefix), &mut staged)?;
                staged.apply(keys);
                if let Some(pages) = pages.filter(|_| held.meta().seq > before) {
                    *reprinted =
                        Self::reprint(keys, &identity, field, (before, held.meta().seq), pages)?;
                }
                late.retain(|late| own.contains(&late.unsent.record.counter));
                for Late { unsent, .. } in &late {
                    let mut unsent = unsent.clone();
                    unsent.kept = None;
                    keys.field_record_write(&identity, &unsent)?;
                }
                for counter in own {
                    Self::resolve(keys, &identity, *counter)?;
                }
                Ok((fed, late))
            })?;
            if let Fed::Applied { archived, .. } = &mut fed {
                for late in &late {
                    self.archive_late(late, place, archived)?;
                }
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

    /// docs/spec/sync/pages.yaml, Moved
    fn reprint(
        keys: &mut Keys<'_>,
        identity: &str,
        field: &Field<'_>,
        seqs: (u64, u64),
        pages: crate::types::Movable<'_>,
    ) -> Result<Vec<Reprint>, StorageError> {
        let (table, row, name) = Self::place(field);
        let hosted = match keys.id_mapping_read(identity, table, row)? {
            None => row.to_owned(),
            Some(IdMapping {
                mapping: IdMappingContent::Mapped { convex_id },
                ..
            }) => convex_id,
            Some(_) => return Ok(Vec::new()),
        };
        keys.membership_reprint(
            identity,
            (table, &hosted),
            (&String::from_utf8_lossy(field.name), name),
            seqs,
            pages,
        )
    }

    /// The records a page's Head entries name that their pushes answered merged, with the
    /// after-image each shows at this field, read before the page lands, and why the sequencer
    /// refused each it refused.
    fn late(
        (keys, prefix): (&Keys<'_>, &Prefix),
        identity: &str,
        author: Option<Writer>,
        held: &mut Held,
        entries: &[Entry],
    ) -> Result<Vec<Late>, StorageError> {
        let Some(writer) = author else {
            return Ok(Vec::new());
        };
        let mut late = Vec::new();
        let seq = held.meta().seq;
        for entry in entries.iter().filter(|entry| entry.seq > seq) {
            let Some((_, counter)) = entry.head_of.filter(|(of, _)| *of == writer) else {
                continue;
            };
            let Some(unsent) = keys.field_record_read(identity, counter)? else {
                continue;
            };
            if unsent.kept.is_some() {
                late.push((counter, unsent, entry.refused.clone()));
            }
        }
        let counters: Vec<u64> = late.iter().map(|(counter, ..)| *counter).collect();
        let images = held.images((keys, prefix), Some(writer), &counters)?;
        Ok(late
            .into_iter()
            .zip(images)
            .map(|((_, unsent, refused), image)| Late {
                unsent,
                image,
                refused,
            })
            .collect())
    }

    /// Archive a merged record the deployment wrote a Head for: each row its write changed, as its
    /// device showed it, and the revisions listed, beside what the page already archived, naming
    /// why when the sequencer refused it (docs/spec/mutations/revisions.yaml, Sequenced).
    fn archive_late(
        &self,
        Late {
            unsent,
            image,
            refused,
        }: &Late,
        place: (&str, &str, &str),
        archived: &mut AuthoritativeApplyResult,
    ) -> Result<(), StorageError> {
        let Some(kept) = &unsent.kept else {
            return Ok(());
        };
        let left: Vec<((String, String, String), Value)> = image
            .iter()
            .map(|image| {
                (
                    (place.0.to_owned(), place.1.to_owned(), place.2.to_owned()),
                    image.clone(),
                )
            })
            .collect();
        let archive = super::revision::Archive {
            mutation_id: &unsent.mutation,
            time: kept.time,
            counter: Some(unsent.record.counter),
            left: &left,
            refused: refused.as_ref().map(|failure| match failure {
                Failure::Rejected { data } => {
                    super::revision::Refused::of(Rejection::Rejected, data.as_ref())
                }
                Failure::LimitExceeded => super::revision::Refused::of(
                    Rejection::Inadmissible(crate::types::Refusal::LimitExceeded),
                    None,
                ),
            }),
        };
        let now = super::millis(self.store().clock.lock().next());
        let images = super::revision::Images::new(&kept.images);
        let mut retained = Vec::new();
        for image in &kept.images {
            if let Image::Value { table, row_id, .. } = image {
                retained.extend(self.archive_row_image(
                    archive.mutation_id,
                    images.get(table, row_id),
                    table,
                    row_id,
                    now,
                )?);
            }
        }
        archived
            .committed
            .extend(self.rev_list_archived(&archive, &images, &retained, now)?);
        archived.reroots.extend(retained);
        Ok(())
    }

    /// The page's entries and Head records with this replica's writer's counters as the device
    /// keeps them: the wire counts the writer's records from its first, the device from its own.
    fn local<'e>(
        replica: &crate::fields::Stored,
        entries: &'e [Entry],
        heads: &'e BTreeMap<u64, Own>,
    ) -> (Cow<'e, [Entry]>, Cow<'e, BTreeMap<u64, Own>>) {
        let (Some(writer), base @ 1..) = (replica.writer, replica.base) else {
            return (Cow::Borrowed(entries), Cow::Borrowed(heads));
        };
        let entries = entries
            .iter()
            .map(|entry| {
                let mut entry = entry.clone();
                if entry.writer == writer {
                    entry.counter += base;
                }
                if let Some((of, counter)) = &mut entry.head_of {
                    if *of == writer {
                        *counter += base;
                    }
                }
                entry
            })
            .collect();
        let heads = heads
            .iter()
            .map(|(seq, own)| {
                let mut own = own.clone();
                if own.writer == writer {
                    own.counter += base;
                    for fix in &mut own.fixes {
                        fix.after += base;
                    }
                }
                (*seq, own)
            })
            .collect();
        (Cow::Owned(entries), Cow::Owned(heads))
    }

    /// The first record of this replica's writer an entry past `seq` names, merged or Head'ed,
    /// that its push has not answered: the entry may be another store's record under the same
    /// writer and counter, which only the answer (a receipt, or `reclaimed`) tells apart.
    fn unanswered(
        keys: &Keys<'_>,
        identity: &str,
        author: Option<Writer>,
        seq: u64,
        entries: &[Entry],
    ) -> Result<Option<u64>, StorageError> {
        let Some(writer) = author else {
            return Ok(None);
        };
        for entry in entries.iter().filter(|entry| entry.seq > seq) {
            let named = [
                (entry.writer == writer).then_some(entry.counter),
                entry
                    .head_of
                    .filter(|(of, _)| *of == writer)
                    .map(|(_, counter)| counter),
            ];
            for counter in named.into_iter().flatten() {
                if keys
                    .field_record_read(identity, counter)?
                    .is_some_and(|unsent| !unsent.answered)
                {
                    return Ok(Some(counter));
                }
            }
        }
        Ok(None)
    }

    /// One field resolved record `counter`: the record leaves once every field it wrote has and
    /// its push has answered it.
    fn resolve(keys: &mut Keys<'_>, identity: &str, counter: u64) -> Result<(), StorageError> {
        let Some(mut unsent) = keys.field_record_read(identity, counter)? else {
            return Ok(());
        };
        unsent.left = unsent.left.saturating_sub(1);
        if unsent.left == 0 && unsent.answered {
            keys.field_record_delete(identity, &unsent)
        } else {
            keys.field_record_write(identity, &unsent)
        }
    }

    /// A push's answer for one record, and for a merge whose entries have not all landed what
    /// its archive reads should the deployment write it a Head after all (`kept`). A Head'ed
    /// record also waits in each field of `heads`, which its run queued a Head entry in beyond
    /// those it writes, for that entry (docs/spec/sync/push.yaml, Settles).
    pub(crate) fn fields_settle(
        &self,
        answer: &Answer,
        kept: Option<&crate::fields::Kept>,
        heads: &[Owned],
        awaited: &[String],
    ) -> Result<Vec<Owned>, StorageError> {
        let identity = self.identity();
        let mut moved = Vec::new();
        self.fields_run(&mut |txn, keys, touched| {
            moved.clear();
            let counter = answer.counter();
            let Some(unsent) = keys.field_record_read(&identity, counter)? else {
                return Ok(());
            };
            match answer {
                // A merged record leaves once every field it wrote has its entry: at once when
                // the feed brought them first, or when it writes none. One answered Head stays
                // shown, as written, until the deployment's write for each field lands, and leaves
                // then, archived (`fields_answer`).
                Answer::Merge { .. } | Answer::Head { .. } | Answer::Acked { .. } => {
                    let mut unsent = unsent;
                    unsent.answered = true;
                    if matches!(answer, Answer::Merge { .. }) {
                        unsent.kept = kept.cloned();
                    }
                    if matches!(answer, Answer::Head { .. }) {
                        let mut staged = Writes::default();
                        let mut waits = heads.to_vec();
                        for name in awaited {
                            if keys
                                .field_heading_read(&identity, name)?
                                .is_none_or(|held| held < counter)
                            {
                                keys.field_heading_write(&identity, name, counter)?;
                            }
                            if let Some(shown) = keys.field_shown_take(&identity, name)? {
                                moved.push((shown.table, shown.row, shown.field));
                            }
                            if let Some(place) = keys.field_name_read(&identity, name)? {
                                moved.push(place.clone());
                                waits.push(place);
                            }
                        }
                        for place in &waits {
                            let prefix = Self::prefix(keys, &identity, Self::borrowed(place))?;
                            let Some(held) =
                                txn.take(keys, touched, &identity, Self::borrowed(place), &prefix)?
                            else {
                                continue;
                            };
                            let meta = held.meta_mut();
                            if meta.heads.contains(&counter) {
                                continue;
                            }
                            meta.heads.push(counter);
                            held.finish((keys, &prefix), &mut staged)?;
                            unsent.left = unsent.left.saturating_add(1);
                        }
                        staged.apply(keys);
                    }
                    if unsent.left == 0 {
                        keys.field_record_delete(&identity, &unsent)?;
                    } else {
                        keys.field_record_answered(&identity, counter)?;
                        keys.field_record_write(&identity, &unsent)?;
                    }
                    Ok(())
                }
                Answer::OutOfOrder { .. } => Ok(()),
                Answer::Clock { clock, .. } => {
                    Self::reclock(txn, keys, touched, &identity, counter, *clock)?;
                    Ok(())
                }
                Answer::None { .. } | Answer::Rejected { .. } => {
                    let writer = keys.field_replica_read(&identity)?.writer;
                    let mut staged = Writes::default();
                    for place in &unsent.places {
                        let prefix = Self::prefix(keys, &identity, Self::borrowed(place))?;
                        if let Some(held) =
                            txn.take(keys, touched, &identity, Self::borrowed(place), &prefix)?
                        {
                            let searched =
                                txn.searched((keys, &prefix), held, &place.0, &place.2)?;
                            held.refuse((keys, &prefix, &mut staged), writer, counter)?;
                            held.finish((keys, &prefix), &mut staged)?;
                            txn.index(
                                (keys, &prefix),
                                &identity,
                                Self::borrowed(place),
                                held,
                                &searched,
                            )?;
                        }
                    }
                    staged.apply(keys);
                    keys.field_record_delete(&identity, &unsent)?;
                    Ok(())
                }
            }
        })?;
        Ok(moved)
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
            .ok_or_else(|| StorageError::Invariant("the replica has no writer".into()))?;
        let mut suffix = keys.field_records(identity, counter)?;
        let mut renames = Renames::new(writer, writer);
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
                if let Edits::Resolved(edits) = &mut write.edits {
                    renames.resolved(edits);
                }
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
                held.reclock(keys, &prefix, &mut staged, Some(writer), moved, &renames)?;
                held.finish((keys, &prefix), &mut staged)?;
            }
        }
        staged.apply(keys);
        replica.clock = next;
        keys.field_replica_write(identity, &replica)
    }

    /// One snapshot answer page for `field` (docs/spec/fields/feeds.yaml, Snapshot). Answers, on the
    /// last page, the records the snapshot holds; a root that does not check clears what was
    /// staged and drops the resident field.
    #[expect(clippy::too_many_arguments, reason = "one snapshot page's parts")]
    pub(crate) fn fields_stage(
        &self,
        field: &Field<'_>,
        answer: &[u8],
        seq: u64,
        pages: &[Vec<u8>],
        root: Option<([u8; 32], &[u8])>,
        held: &[u64],
        capability: Option<(u64, [u8; 16])>,
        mark: Option<[u8; 16]>,
    ) -> Result<Result<Option<Vec<u64>>, String>, StorageError> {
        let identity = self.identity();
        let place = Self::place(field);
        let mut dropped = false;
        let staged = self.fields_run(&mut |txn, keys, touched| {
            let replica = keys.field_replica_read(&identity)?;
            let writer = replica.writer;
            let held = &held
                .iter()
                .map(|counter| counter + replica.base)
                .collect::<Vec<_>>();
            let prefix = Self::prefix(keys, &identity, place)?;
            let mut staged = Writes::default();
            let held_field = txn
                .take(keys, touched, &identity, place, &prefix)?
                .ok_or_else(|| pending(field))?;
            let ready = held_field.meta().ready();
            let searched = txn.searched((keys, &prefix), held_field, place.0, place.2)?;
            let answered = match held_field {
                Held::Text(text) => text.stage(
                    keys,
                    &prefix,
                    &mut staged,
                    writer,
                    answer,
                    seq,
                    pages,
                    root,
                    held,
                )?,
                Held::Composite(field) => field.stage(
                    keys,
                    &prefix,
                    &mut staged,
                    writer,
                    answer,
                    seq,
                    pages,
                    root,
                    held,
                )?,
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
            txn.index((keys, &prefix), &identity, place, held_field, &searched)?;
            let left = match &answered {
                Ok(Some(left)) => left.clone(),
                _ => Vec::new(),
            };
            let meta = held_field.meta_mut();
            if let (Some((seq, cap)), Some(_)) = (capability, root) {
                meta.disclose(seq, Some(cap));
            }
            if root.is_some() {
                meta.mark = mark.filter(|_| meta.seq == seq);
            }
            Self::marked(keys, &identity, field.name, held_field.meta(), false)?;
            if !ready && held_field.meta().ready() {
                keys.field_shown_delete(&identity, &String::from_utf8_lossy(field.name))?;
            }
            held_field.finish((keys, &prefix), &mut staged)?;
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
}
