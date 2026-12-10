//! The held fields this store owns: each collaborative field of a kind the held store holds, by
//! its wire reference, as `held::Field` keeps it, with the place it renders into. A pushed
//! mutation's write of one is a record of the field in the commit that queues the push
//! (`Push.held`); the driver mints, sends and lands them through [`Holds`]. Every held landing
//! takes the store's next landing token, as a field log's row does, and each field maps those
//! tokens to its own sequence, so a declared write diffs against the field as its client was
//! handed it (docs/spec/fields/base.yaml, Device).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::MutexGuard;

use sequence::Kind;
use value::Value;

use super::Txn;
use super::batch::BatchRows;
use crate::error::StorageError;
use crate::fields::Kinds;
use crate::held::{Field, Mutation, Phase, SHOWN, Unkeyed};
use crate::keyspace::fields::{FieldPlace, Place};
use crate::keyspace::session::Turn;
use crate::push::HeldRow;
use crate::store::codec::push_seq;
use crate::store::session::{LeftHeld, PlacedHeld, Rendered};
use crate::types::{
    CommitChanges, CommitOptions, CommitResult, CommitSource, DeleteIn, FieldWrite, MergeFieldDef,
    OriginKind, Rejection, RetainedRevision, RowKey, WriteBatch,
};

/// Where a held field renders: its row's table and id on this device, and its name there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldPlace {
    pub table: String,
    pub row: String,
    pub name: String,
}

/// A held field a change moved: its reference, where it renders, its view now, and the key its
/// pending records state ([`Field::keyed`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Moved {
    pub field: String,
    pub place: HeldPlace,
    pub view: Value,
    pub keyed: Option<bool>,
}

/// A held record the deployment refused, or replaced as Head, which its transaction keeps as a
/// `rejected` revision of its row (docs/spec/fields/log.yaml, Settled;
/// docs/spec/mutations/revisions.yaml, Archive): its field, the field's view while it held the
/// record, the mutation that wrote it, and the refusal, none for a replaced one.
#[derive(Clone, Debug)]
pub struct Rejected {
    pub field: String,
    pub shown: Value,
    pub mutation_id: String,
    pub time: f64,
    pub rejection: Option<Rejection>,
}

/// What a held transaction wrote: the commits that showed the views it moved or listed the
/// revisions it kept, and those revisions.
#[derive(Debug, Default)]
pub struct Written {
    pub committed: Vec<CommitResult>,
    pub kept: Vec<RetainedRevision>,
}

/// docs/spec/storage/durability.md, Cached: whether the fields the store keeps were read in:
/// once, at the first touch after open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Cache {
    #[default]
    Unread,
    Loaded,
}

/// The store's held fields, by reference.
#[derive(Default)]
pub struct Holds {
    pub fields: BTreeMap<String, Field>,
    pub places: BTreeMap<String, HeldPlace>,
    /// Each field's landings as (the store's landing token, the field's own sequence), in order,
    /// a field read in from the store first at token 0 with the sequence it reopened at
    /// (docs/spec/fields/base.yaml, Restart).
    landings: BTreeMap<String, Vec<(u64, u64)>>,
    /// The least landing token a live client of the core acknowledged (build5.md §9.2), none with
    /// no client: a field keeps no landing below it, and takes it up as it is next touched.
    pub floor: Option<u64>,
    /// The fields that keep a landing or a gap past the floor: a floor that moves frees them
    /// without a touch of their own.
    trailing: BTreeSet<String>,
    cache: Cache,
    /// The refusals the transaction under way keeps, which it takes before it commits.
    rejected: Vec<Rejected>,
    /// docs/spec/fields/sequencer.yaml, Lag: the fields whose row a commit deleted, or a refusal
    /// put back, since the driver last took them.
    fallen: BTreeSet<String>,
    /// docs/spec/storage/ids.md, Settled: each field a settlement refiled, as `(minted, hosted)`
    /// references, since the driver last took them.
    renamed: Vec<(String, String)>,
    /// docs/spec/fields/merge.yaml, Assigned: each unsent record a settlement's respelling refused,
    /// as its field's reference and counter, kept as a `rejected` revision in that settlement and
    /// left the order unsent once the driver takes it.
    unkeyed: Vec<(String, i64)>,
    /// docs/spec/storage/durability.md, Cached: the fields a rollback took back, each read again
    /// from the store at the next touch.
    unread: BTreeSet<String>,
    /// docs/spec/storage/durability.md, Cached: what the transaction under way moved, from where
    /// it began; none outside one.
    journal: Option<(Mark, Vec<Undo>)>,
}

/// What a transaction under way moved of the held fields, which taking it back undoes.
enum Undo {
    /// It read the fields in.
    Loaded,
    /// It may have moved the field `name`, which held `landings` landings and trailed or not.
    Touched {
        name: String,
        landings: usize,
        trailing: bool,
    },
    /// It refiled the field `from`, of the row `row`, as `to`.
    Rekeyed {
        from: String,
        to: String,
        row: String,
    },
    /// It noted the field fell.
    Fell(String),
    /// It took the refilings.
    Took(Vec<(String, String)>),
}

/// Where a transaction or a savepoint of it began: how much of the journal and of each list the
/// driver takes stood before it.
#[derive(Clone, Copy, Default)]
pub(super) struct Mark {
    undone: usize,
    renamed: usize,
    unkeyed: usize,
}

impl Holds {
    /// The partition the fields were read from is left: the next touch reads the one the store
    /// stands in. The floor is the core's clients', which a move keeps.
    pub(super) fn forget(&mut self) {
        let floor = self.floor;
        *self = Self {
            floor,
            ..Self::default()
        };
    }

    /// docs/spec/storage/durability.md, Cached: a transaction began, whose rollback takes back
    /// what it moves here.
    pub(super) fn begin(&mut self) {
        let begun = Mark {
            undone: 0,
            renamed: self.renamed.len(),
            unkeyed: self.unkeyed.len(),
        };
        self.journal = Some((begun, Vec::new()));
    }

    /// The transaction under way committed: what it moved is the store's.
    pub(super) fn committed(&mut self) {
        self.journal = None;
    }

    /// Where the transaction under way stands, for a savepoint of it; none outside one.
    pub(super) fn mark(&self) -> Option<Mark> {
        self.journal.as_ref().map(|(_, undone)| Mark {
            undone: undone.len(),
            renamed: self.renamed.len(),
            unkeyed: self.unkeyed.len(),
        })
    }

    /// The field `name` may move in the transaction under way.
    fn touch(&mut self, name: &str) {
        let landings = self.landings.get(name).map_or_default(Vec::len);
        let trailing = self.trailing.contains(name);
        if let Some((_, undone)) = &mut self.journal {
            undone.push(Undo::Touched {
                name: name.to_owned(),
                landings,
                trailing,
            });
        }
    }

    fn note(&mut self, undo: Undo) {
        if let Some((_, undone)) = &mut self.journal {
            undone.push(undo);
        }
    }

    /// docs/spec/storage/durability.md, Cached: the transaction under way rolled back to `to`, a
    /// savepoint of it, or whole: what it moved since is taken back, each field it touched read
    /// again from the store at the next touch, as the store holds it once the rollback stands.
    pub(super) fn undo(&mut self, to: Option<Mark>) {
        let Some((begun, mut undone)) = self.journal.take() else {
            return;
        };
        let mark = to.unwrap_or(begun);
        let taken = undone.split_off(mark.undone.min(undone.len()));
        if to.is_some() {
            self.journal = Some((begun, undone));
        }
        let mut unread = BTreeSet::new();
        for undo in taken.into_iter().rev() {
            match undo {
                Undo::Loaded => {
                    let journal = self.journal.take();
                    self.forget();
                    self.journal = journal;
                    return;
                }
                Undo::Touched {
                    name,
                    landings,
                    trailing,
                } => {
                    if let Some(kept) = self.landings.get_mut(&name) {
                        kept.truncate(landings);
                        if kept.is_empty() {
                            self.landings.remove(&name);
                        }
                    }
                    if trailing {
                        self.trailing.insert(name.clone());
                    } else {
                        self.trailing.remove(&name);
                    }
                    unread.insert(name);
                }
                Undo::Rekeyed { from, to, row } => {
                    if let Some(field) = self.fields.remove(&to) {
                        self.fields.insert(from.clone(), field);
                    }
                    if let Some(mut place) = self.places.remove(&to) {
                        place.row = row;
                        self.places.insert(from.clone(), place);
                    }
                    if let Some(landings) = self.landings.remove(&to) {
                        self.landings.insert(from.clone(), landings);
                    }
                    if self.trailing.remove(&to) {
                        self.trailing.insert(from.clone());
                    }
                    if self.fallen.remove(&to) {
                        self.fallen.insert(from.clone());
                    }
                    if self.unread.remove(&to) {
                        self.unread.insert(from.clone());
                    }
                    if unread.remove(&to) {
                        unread.insert(from);
                    }
                }
                Undo::Fell(name) => {
                    self.fallen.remove(&name);
                }
                Undo::Took(taken) => {
                    let since = std::mem::replace(&mut self.renamed, taken);
                    self.renamed.extend(since);
                }
            }
        }
        self.renamed.truncate(mark.renamed);
        self.unkeyed.truncate(mark.unkeyed);
        for name in unread {
            self.fields.remove(&name);
            self.unread.insert(name);
        }
    }

    /// The refused record `rejected` is kept by the transaction under way.
    pub fn reject(&mut self, rejected: Rejected) {
        self.rejected.push(rejected);
    }

    /// The records `written` of a commit that refuses leave their fields.
    fn unwrite(&mut self, written: &[(String, i64)]) -> Result<(), StorageError> {
        let mut by: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
        for (name, counter) in written {
            by.entry(name.as_str()).or_default().push(*counter);
        }
        for (name, counters) in by {
            if let Some(field) = self.fields.get_mut(name) {
                field.refuse(&counters)?;
            }
        }
        Ok(())
    }

    /// The field's own sequence at the store's token `handed`: none of its landings past it, and
    /// the one it reopened at for a token before its first landing since; none for a token before
    /// the last landing its store held when it was read in, a state the field no longer holds
    /// (docs/spec/fields/base.yaml, Restart).
    #[must_use]
    pub fn version(&self, name: &str, handed: Option<u64>) -> Option<u64> {
        let older = self
            .fields
            .get(name)
            .zip(handed)
            .is_some_and(|(field, handed)| handed < field.opened());
        (!older).then(|| self.sequence_at(name, handed))
    }

    /// The field's own sequence at the store's token `handed`, the one it reopened at for any
    /// token before its first landing since.
    fn sequence_at(&self, name: &str, handed: Option<u64>) -> u64 {
        let Some(field) = self.fields.get(name) else {
            return 0;
        };
        let Some(handed) = handed else {
            return field.sequence();
        };
        self.landings
            .get(name)
            .and_then(|landings| {
                let at = landings.partition_point(|(token, _)| *token <= handed);
                at.checked_sub(1).and_then(|at| landings.get(at))
            })
            .map_or_default(|(_, sequence)| *sequence)
    }

    /// The sequence a write of the field `name` is diffed at, its own at the store's token
    /// `handed` or as its document shows it, whichever is earlier
    /// (docs/spec/fields/base.yaml, Landed), and the sequence its document shows while its view
    /// waits filed unrendered; none for a token [`Holds::version`] reads none at.
    #[must_use]
    pub fn based(&self, name: &str, handed: Option<u64>) -> Option<(u64, Option<u64>)> {
        let version = self.version(name, handed)?;
        let shown = self.fields.get(name).and_then(Field::shown_at);
        Some((shown.map_or(version, |shown| version.min(shown)), shown))
    }

    /// The fields `names` keep no landing below the floor: the device acknowledges each under one
    /// client, at its sequence at the floor's token, for the core's clients' tokens are store
    /// tokens and one floor covers them all.
    fn collect(&mut self, names: &[&String]) -> Result<(), StorageError> {
        for name in names {
            let version = self.floor.map(|floor| self.sequence_at(name, Some(floor)));
            let Some(field) = self.fields.get_mut(*name) else {
                continue;
            };
            match version {
                Some(version) => field.ack(0, version)?,
                None => field.leave(0)?,
            }
            if field.trailing() == 0 {
                self.trailing.remove(*name);
            } else {
                self.trailing.insert((*name).clone());
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Unrendered: each of the fields `before` names keeps its
    /// landings past the sequence its document shows, its own now unless its row already keeps it
    /// filed unrendered, while the pass under way decides whether it files
    /// ([`Txn::held_filed`]).
    fn showing(&mut self, before: &BTreeMap<String, u64>) -> Result<(), StorageError> {
        for (name, sequence) in before {
            if let Some(field) = self.fields.get_mut(name) {
                let shown = field.shown_at().unwrap_or(*sequence);
                field.ack(SHOWN, shown)?;
            }
        }
        Ok(())
    }

    /// The sequence of each of the fields `names` the store holds. Its moved bit stays as it is:
    /// a view that moved since its document was last written, in a pass that did not name it or
    /// by a read that folded it, shows at the end of this pass.
    fn states(&self, names: &[String]) -> BTreeMap<String, u64> {
        names
            .iter()
            .filter_map(|name| Some((name.clone(), self.fields.get(name)?.sequence())))
            .collect()
    }

    /// Each of the fields `before` names whose head or view moved since, with where it renders
    /// and its view now: one render of each that moved, none of any other.
    fn moved(&mut self, before: &BTreeMap<String, u64>) -> Result<Vec<Moved>, StorageError> {
        let mut moved = Vec::new();
        for (name, sequence) in before {
            let (Some(field), Some(place)) = (self.fields.get_mut(name), self.places.get(name))
            else {
                continue;
            };
            if field.moved(*sequence)? {
                moved.push(Moved {
                    field: name.clone(),
                    place: place.clone(),
                    view: field.read()?,
                    keyed: field.keyed(),
                });
            }
        }
        Ok(moved)
    }
}

/// Whether the held store holds a field of `kind` (docs/spec/fields/merge.yaml, Holds).
#[must_use]
pub(super) fn holds(kind: &Kind) -> bool {
    !matches!(kind, Kind::Cell | Kind::Value) && keyed(kind)
}

/// Whether the held store takes every container of `kind`: a list's or a tree's item a plain
/// value or an object whose declared keys are counts, sets, cells and maps of those, which the
/// item holds as its own entries; a map's fields cells, values or such kinds; and no rich text.
fn keyed(kind: &Kind) -> bool {
    match kind {
        Kind::List(item) | Kind::Tree(item) => match &**item {
            Kind::Value => true,
            Kind::Map(fields) => fields.iter().all(|(_, inner)| inner.entries()),
            _ => false,
        },
        Kind::Map(fields) => fields.iter().all(|(_, inner)| keyed(inner)),
        Kind::Rich => false,
        Kind::Text | Kind::Set | Kind::Count | Kind::Cell | Kind::Value => true,
    }
}

impl MergeFieldDef {
    /// Whether the held store holds the field rather than its field log.
    pub(crate) fn held(&self) -> Result<bool, StorageError> {
        let shape = self
            .shape
            .as_ref()
            .map(value::Encoded::value)
            .transpose()
            .map_err(|refusal| StorageError::Invariant(format!("a held validator: {refusal}")))?;
        Ok(holds(&Kinds::of(self.kind, shape.as_ref())))
    }
}

impl Txn<'_> {
    /// `value` as `held` takes it: while it holds no pending record its read was the row's
    /// document before the commit, whose items the write names by the field's ids
    /// ([`Field::named`]); and each row its ids name as the view names it ([`Self::held_spelled`]).
    fn held_named(
        &self,
        held: &mut Field,
        (table, row, field): (&str, &str, &str),
        value: Value,
    ) -> Result<Value, StorageError> {
        let read = if held.pending() {
            None
        } else {
            self.doc_before(table, row)?
                .and_then(|mut doc| doc.remove(field))
        };
        let value = match read {
            Some(read) => held.named(&value, &read)?.unwrap_or(value),
            None => value,
        };
        self.held_spelled(held, (table, field), value)
    }

    /// docs/spec/fields/lineage.yaml, Held: `value` with each id its validator types that the view
    /// does not hold, and whose lineage pair it does, named by that pair.
    fn held_spelled(
        &self,
        held: &mut Field,
        (table, field): (&str, &str),
        mut value: Value,
    ) -> Result<Value, StorageError> {
        let runtime = self.store().runtime(table)?;
        let Some(walk) = runtime.walk.as_ref().and_then(|walk| walk.field(field)) else {
            return Ok(value);
        };
        let mut spelling = None;
        walk.rewrite(&mut value, &mut |tables, id| {
            let Some(pair) = self.held_pair(tables, id)? else {
                return Ok(None);
            };
            let spelling = match &mut spelling {
                Some(spelling) => spelling,
                None => spelling.insert(held.spelling()?),
            };
            Ok(spelling.spelled(id, &pair, value::Minted::decode(id).is_some()))
        })?;
        Ok(value)
    }

    /// The other id of the lineage pair `id` is one of, in one of `tables`
    /// (docs/spec/fields/lineage.yaml, Pair).
    fn held_pair(&self, tables: &[String], id: &str) -> Result<Option<String>, StorageError> {
        if let Some(minted) = value::Minted::decode(id) {
            if !tables.iter().any(|table| table == minted.table) {
                return Ok(None);
            }
            return self.lineage_read(minted.table, id);
        }
        if value::Hosted::decode(id).is_none() {
            return Ok(None);
        }
        for table in tables {
            if let Some(pair) = self.lineage_read(table, id)? {
                return Ok(Some(pair));
            }
        }
        Ok(None)
    }

    /// The writes of held fields, taken out of `writes`: every other kind stays the field log's.
    pub(super) fn held_split(
        &self,
        writes: Vec<FieldWrite>,
    ) -> Result<(Vec<FieldWrite>, Vec<FieldWrite>), StorageError> {
        let mut held = Vec::new();
        let mut logged = Vec::with_capacity(writes.len());
        for write in writes {
            if holds(&self.fields_kind(&write.row.table, &write.field)?) {
                held.push(write);
            } else {
                logged.push(write);
            }
        }
        Ok((held, logged))
    }

    /// Each held field of `before` whose sequence moved takes the store's next landing token,
    /// which it keeps as its last landing's where the move is `head`'s, not only its own calls'
    /// (docs/spec/fields/base.yaml, Restart).
    fn held_landed(
        &self,
        holds: &mut Holds,
        before: &BTreeMap<String, u64>,
        head: bool,
    ) -> Result<(), StorageError> {
        let moved: Vec<(String, u64)> = before
            .iter()
            .filter_map(|(name, sequence)| {
                let field = holds.fields.get(name)?;
                (field.sequence() != *sequence).then(|| (name.clone(), field.sequence()))
            })
            .collect();
        for (name, sequence) in moved {
            let token = self.fields_landed_next()?;
            if head && let Some(field) = holds.fields.get_mut(&name) {
                field.landed_at(token);
            }
            holds
                .landings
                .entry(name)
                .or_default()
                .push((token, sequence));
        }
        Ok(())
    }

    /// A held field of a row the batch inserts, which records nothing of its fields: one holding
    /// an item its first state names shows that state's render, each such item under the `_id` it
    /// gives (docs/spec/fields/merge.yaml, Assigned).
    fn held_born(
        &self,
        rendered: &mut Vec<(FieldPlace, Value)>,
        (table, document_id, field): (&str, &str, &str),
        value: &Value,
    ) -> Result<(), StorageError> {
        let kind = self.fields_kind(table, field)?;
        if crate::fields::Names::unnamed(&kind, value) {
            let name = super::reference(table, document_id, field);
            let shown = Field::seed(&kind, Some(value), &name)?.read()?;
            if shown != *value {
                let place = (table.to_owned(), document_id.to_owned(), field.to_owned());
                rendered.push((place, shown));
            }
        }
        Ok(())
    }

    /// The held field `name`, of the row `row` of `table`, the store holds no state of: its seed
    /// of the row's value as the batch found it.
    fn held_seeded(
        &self,
        holds: &mut Holds,
        name: &str,
        (table, row, field): (&str, &str, &str),
    ) -> Result<(), StorageError> {
        let kind = self.fields_kind(table, field)?;
        let seed = self
            .doc_before(table, row)?
            .and_then(|mut doc| doc.remove(field));
        holds
            .fields
            .insert(name.to_owned(), Field::seed(&kind, seed.as_ref(), name)?);
        holds.places.insert(
            name.to_owned(),
            HeldPlace {
                table: table.to_owned(),
                row: row.to_owned(),
                name: field.to_owned(),
            },
        );
        Ok(())
    }

    /// A pushed `mutation`'s writes of held fields: a record of each against its base, the field
    /// as its client was handed it at `handed` with this device's own calls when the write is a
    /// declared argument's, its document showing the view after it. With no pushed mutation, a
    /// job's run on a device that does not replicate, each record folds into its field's head
    /// at once (docs/spec/mutations/scheduler.yaml, Unreplicated). A row the batch inserts writes
    /// its value plainly: its field's first state is the seed of that value on both sides, so the
    /// insert records nothing (`arch/writers/wcutover-wire.md`, Inserts), its document holding the
    /// value as that seed renders it, each item it names no `_id` of under the one the seed
    /// gives it (docs/spec/fields/merge.yaml, Assigned). Each record takes
    /// `stamp`, its frame's, which ranks it as the frame does (docs/spec/sync/peers.yaml, Stamp).
    pub(super) fn held_commit(
        &self,
        batch: &mut WriteBatch<'_>,
        writes: Vec<FieldWrite>,
        mutation: Option<&Mutation>,
        (handed, stamp): (Option<u64>, u64),
        args: &Value,
        declared: &[(String, String)],
    ) -> Result<Vec<HeldRow>, StorageError> {
        let mut rows = Vec::with_capacity(writes.len());
        let mut rendered = Vec::new();
        let session = self.session_member()?;
        let (principal, own) = self.held_frames()?;
        let replica = (*self.store().replica_id.lock()).map(|id| own_writer(&id));
        let mut holds = self.holds()?;
        let mut before = BTreeMap::new();
        let mut commands = 0;
        let mut written = Vec::new();
        let fresh = BatchRows::new(batch);
        for FieldWrite { row, field, value } in writes {
            let RowKey { table, document_id } = row;
            if fresh.fresh(&table, &document_id) {
                self.held_born(&mut rendered, (&table, &document_id, &field), &value)?;
                continue;
            }
            let name = super::reference(&table, &document_id, &field);
            if !holds.fields.contains_key(&name) {
                self.held_seeded(&mut holds, &name, (&table, &document_id, &field))?;
            }
            if !before.contains_key(&name) {
                holds.touch(&name);
                let sequence = holds.fields.get(&name).map_or_default(Field::sequence);
                before.insert(name.clone(), sequence);
            }
            let argument = argument(args, declared, &value);
            let Some((version, at)) = holds.based(&name, argument.and(handed)) else {
                holds.unwrite(&written)?;
                return Err(super::fields::pending(&table, &document_id, &field));
            };
            let Some(held) = holds.fields.get_mut(&name) else {
                return Err(unheld());
            };
            if self.held_trails(held, (&table, &document_id, &field), at)? {
                holds.unwrite(&written)?;
                return Err(super::fields::pending(&table, &document_id, &field));
            }
            held.name(session)?;
            held.frame_as(principal, own, stamp);
            if let Some(replica) = replica {
                held.write_as(replica)?;
            }
            let value = self.held_named(held, (&table, &document_id, &field), value)?;
            let counter = held.write(
                &value,
                version,
                (0, mutation.cloned().unwrap_or_default()),
                &mut || self.held_keyed(&table, &document_id, &field),
            )?;
            if let Some(counter) = counter {
                commands += held.commands(counter);
                written.push((name.clone(), counter));
            }
            // docs/spec/fields/kinds.yaml, Commands
            if commands > value::Limits::RECORD_COMMANDS {
                holds.unwrite(&written)?;
                return Err(StorageError::crowded());
            }
            let Some(held) = holds.fields.get_mut(&name) else {
                return Err(unheld());
            };
            let shown = held.view(at)?;
            held.moved(held.sequence())?;
            if shown != value {
                rendered.push(((table.clone(), document_id.clone(), field.clone()), shown));
            }
            if let (Some(counter), Some(_)) = (counter, mutation) {
                rows.push(HeldRow {
                    table,
                    row_id: document_id,
                    name: field,
                    field: name,
                    counter,
                    argument: argument.map(str::to_owned),
                });
            }
        }
        if mutation.is_none() {
            for (name, counter) in written {
                if let Some(held) = holds.fields.get_mut(&name) {
                    held.fold(counter)?;
                }
            }
        }
        self.held_landed(&mut holds, &before, mutation.is_none())?;
        holds.collect(&before.keys().collect::<Vec<_>>())?;
        self.held_flush(&mut holds, before.keys())?;
        drop(holds);
        Self::fields_rendered(batch, &rendered)?;
        Ok(rows)
    }
}

/// docs/spec/fields/base.yaml, Declared: the declared argument whose value a write of `written`
/// took whole, else none, though the function declares only one: its handler may write another
/// held field of the row with a value it made (`blocks:edit` writes `children` beside `content`).
fn argument<'a>(
    args: &Value,
    declared: &'a [(String, String)],
    written: &Value,
) -> Option<&'a str> {
    declared
        .iter()
        .find(|(arg, _)| args.get(arg) == Some(written))
        .map(|(arg, _)| arg.as_str())
}

/// The held fields whose views a pass's work moved, where it knows them; none where any field it
/// names may have moved.
type Shown = Option<Vec<String>>;

/// What [`Txn::held_retake`] answers: each field's released records, by name, and what it wrote.
pub(crate) type Retaken = (Vec<(String, i64)>, Written);

#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld() -> StorageError {
    StorageError::Invariant("a held field its commit seeded is gone".to_owned())
}

impl Txn<'_> {
    /// `work` over the held fields `names` (each it may move), in one store transaction: each it
    /// moved takes the store's next landing token, and the document of each whose view moved
    /// shows it (docs/spec/fields/log.yaml, Unrendered). Answers the commits that showed them.
    pub(crate) fn held_with(
        &self,
        names: &[String],
        work: &mut dyn FnMut(&mut Holds) -> Result<(), StorageError>,
    ) -> Result<Written, StorageError> {
        self.held_pass(names, None, &mut |holds| {
            work(holds)?;
            Ok(None)
        })
    }

    /// [`Self::held_with`] for the chunk answers a transition at `ts` took up: a moved view of a
    /// row with a landed field pins the row's round at `ts` and stays filed unrendered until the
    /// row renders (docs/spec/fields/merge.yaml, Holds).
    pub(crate) fn held_taken(
        &self,
        names: &[String],
        ts: i64,
        work: &mut dyn FnMut(&mut Holds) -> Result<(), StorageError>,
    ) -> Result<Written, StorageError> {
        self.held_pass(names, Some(ts), &mut |holds| {
            work(holds)?;
            Ok(None)
        })
    }

    /// [`Self::held_with`], `work` answering the fields whose views it moved where it knows them,
    /// which alone render: any other it names keeps its moved bit for the next pass.
    #[inline(never)]
    fn held_pass(
        &self,
        names: &[String],
        at: Option<i64>,
        work: &mut dyn FnMut(&mut Holds) -> Result<Shown, StorageError>,
    ) -> Result<Written, StorageError> {
        let mut holds = self.holds()?;
        for name in names {
            holds.touch(name);
        }
        let before = holds.states(names);
        holds.showing(&before)?;
        holds.rejected.clear();
        let shown = work(&mut holds)?;
        self.held_landed(&mut holds, &before, true)?;
        holds.collect(&before.keys().collect::<Vec<_>>())?;
        let moved = match shown {
            Some(shown) => holds.moved(
                &before
                    .iter()
                    .filter(|(name, _)| shown.contains(name))
                    .map(|(name, sequence)| (name.clone(), *sequence))
                    .collect(),
            )?,
            None => holds.moved(&before)?,
        };
        let rejected = std::mem::take(&mut holds.rejected);
        #[cfg(feature = "counters")]
        let refused = rejected.iter().any(|rejected| rejected.rejection.is_some());
        let places: Vec<Option<HeldPlace>> = rejected
            .iter()
            .map(|rejected| holds.places.get(&rejected.field).cloned())
            .collect();
        drop(holds);
        let mut written = Written::default();
        for (rejected, place) in rejected.into_iter().zip(places) {
            let Some(HeldPlace { table, row, name }) = place else {
                continue;
            };
            let deferred = crate::fields::Deferred {
                mutation_id: rejected.mutation_id,
                time: rejected.time,
            };
            written.committed.extend(self.fields_refused_archive(
                &(table, row, name),
                super::fields::stays(rejected.shown),
                &deferred,
                rejected.rejection,
                &mut written.kept,
            )?);
        }
        let committed = &mut written.committed;
        let mut rows: BTreeMap<(String, String), bool> = BTreeMap::new();
        let mut filed = Vec::new();
        let mut rendered = Vec::new();
        for Moved {
            field,
            place,
            view,
            keyed,
        } in moved
        {
            if keyed.is_none() && self.held_unkeyed(&place)? {
                continue;
            }
            if self.held_holding(&mut rows, &place, at)? {
                filed.push(field);
                continue;
            }
            #[cfg(feature = "counters")]
            {
                use std::sync::atomic::Ordering::Relaxed;
                crate::HELD_SHOWN[0].fetch_add(1, Relaxed);
                crate::HELD_SHOWN[1].fetch_add(view.encode().len() as u64, Relaxed);
            }
            rendered.push(field);
            let runtime = self.store().runtime(&place.table)?;
            let Some(Some(write)) = self.doc_patched(
                &runtime,
                &place.row,
                &place.name,
                super::fields::stays(view),
            )?
            else {
                continue;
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
        }
        self.held_filed(names, &before, &filed, &rendered)?;
        #[cfg(feature = "counters")]
        if refused && crate::FAIL.swap(false, std::sync::atomic::Ordering::Relaxed) {
            return Err(crate::keyspace::engine(lsm::Error::Withdrawn));
        }
        Ok(written)
    }

    /// The held fields `filed`, whose views moved while their row kept them unrendered, render
    /// at the next pass that names them, each keeping the sequence its document shows, its own
    /// in `before` where it first files ([`Holds::showing`]); each of `rendered` shows its view,
    /// which needs no landing kept. The fields `names` are then written to the store as the
    /// pass leaves them, so it keeps the sequence each document shows with every landing past it
    /// and nothing a pass that files none kept for it (docs/spec/fields/base.yaml, Restart).
    fn held_filed(
        &self,
        names: &[String],
        before: &BTreeMap<String, u64>,
        filed: &[String],
        rendered: &[String],
    ) -> Result<(), StorageError> {
        let mut holds = self.holds()?;
        for name in filed {
            let Some(field) = holds.fields.get_mut(name) else {
                continue;
            };
            field.stale();
            if field.shown_at().is_none()
                && let Some(sequence) = before.get(name)
            {
                field.show(Some(*sequence))?;
            }
        }
        for name in rendered {
            if let Some(field) = holds.fields.get_mut(name) {
                field.show(None)?;
            }
        }
        for name in before.keys() {
            if let Some(field) = holds.fields.get_mut(name) {
                field.leave(SHOWN)?;
            }
        }
        self.held_flush(&mut holds, names)
    }

    /// Whether the row of `place` keeps its held views filed unrendered
    /// ([`Self::fields_holding`]), asked once a row a pass.
    fn held_holding(
        &self,
        rows: &mut BTreeMap<(String, String), bool>,
        place: &HeldPlace,
        at: Option<i64>,
    ) -> Result<bool, StorageError> {
        let row = (place.table.clone(), place.row.clone());
        if let Some(holding) = rows.get(&row) {
            return Ok(*holding);
        }
        let holding = self.fields_holding(&row.0, &row.1, at)?;
        rows.insert(row, holding);
        Ok(holding)
    }
}

impl Txn<'_> {
    /// The held records the calls `cut` wrote leave their fields, so no row shows them: a
    /// migration cut each call, which stays a `rejected` revision (docs/spec/storage/migration.md,
    /// Policy). A field the schema no longer holds shows nothing to leave.
    pub(crate) fn held_cut(&self, cut: &[String]) -> Result<Written, StorageError> {
        let cut: rustc_hash::FxHashSet<&str> = cut.iter().map(String::as_str).collect();
        let holding: Vec<(String, HeldPlace)> = {
            let holds = self.holds()?;
            holds
                .fields
                .iter()
                .filter(|(_, field)| {
                    field
                        .recorded()
                        .any(|record| cut.contains(record.mutation.id.as_str()))
                })
                .filter_map(|(name, _)| Some((name.clone(), holds.places.get(name)?.clone())))
                .collect()
        };
        let mut names = Vec::with_capacity(holding.len());
        for (name, place) in holding {
            if self
                .fields_kind(&place.table, &place.name)
                .is_ok_and(|kind| holds(&kind))
            {
                names.push(name);
            }
        }
        if names.is_empty() {
            return Ok(Written::default());
        }
        self.held_with(&names, &mut |holds| {
            for name in &names {
                let Some(field) = holds.fields.get_mut(name) else {
                    continue;
                };
                let counters: Vec<i64> = field
                    .recorded()
                    .filter(|record| cut.contains(record.mutation.id.as_str()))
                    .map(|record| record.counter)
                    .collect();
                field.refuse(&counters)?;
            }
            Ok(())
        })
    }

    /// docs/spec/fields/sequencer.yaml, Lag: notes the held fields of each row `deletes` removes,
    /// the device's own delete or one an answer of the deployment applies, for the driver to
    /// count again; none while the fields are not read in, for a driver counts every field at its
    /// first count.
    pub(super) fn held_fell(&self, deletes: &[DeleteIn]) -> Result<(), StorageError> {
        self.held_moved(
            &mut deletes
                .iter()
                .map(|delete| (delete.table.as_str(), delete.id.as_str())),
        )
    }

    /// docs/spec/fields/sequencer.yaml, Lag: notes the held fields of each row a refused record
    /// wrote, which its refusal puts back as the device held it before, a row its delete removed
    /// standing again, for the driver to count again.
    pub(super) fn held_stood(
        &self,
        targets: &[crate::types::RemoteRowTarget],
    ) -> Result<(), StorageError> {
        self.held_moved(
            &mut targets
                .iter()
                .map(|target| (target.table, &*target.local_document_id)),
        )
    }

    #[inline(never)]
    fn held_moved(&self, rows: &mut dyn Iterator<Item = (&str, &str)>) -> Result<(), StorageError> {
        let mut rows = rows.peekable();
        if rows.peek().is_none() {
            return Ok(());
        }
        let mut held = self.store().held.lock();
        if held.cache == Cache::Unread {
            return Ok(());
        }
        for (table, id) in rows {
            let runtime = self.store().runtime(table)?;
            for (def, kind) in runtime.def.merge_fields.iter().zip(&runtime.kinds) {
                if !holds(kind) {
                    continue;
                }
                let name = super::reference(table, id, &def.field);
                if held.places.contains_key(&name) && held.fallen.insert(name.clone()) {
                    held.note(Undo::Fell(name));
                }
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Prepared: each held field of `rows` that holds a record of this
    /// device no fold folded, as (table, row, name), which the push names beside the rows its run
    /// read so the deployment reads it as `S`.
    pub(crate) fn held_unfolded(
        &self,
        rows: &[(String, String)],
    ) -> Result<Vec<(String, String, String)>, StorageError> {
        let mut out = Vec::new();
        if rows.is_empty() {
            return Ok(out);
        }
        let held = self.holds()?;
        for (table, id) in rows {
            let runtime = self.store().runtime(table)?;
            for (def, kind) in runtime.def.merge_fields.iter().zip(&runtime.kinds) {
                if holds(kind)
                    && held
                        .fields
                        .get(&super::reference(table, id, &def.field))
                        .is_some_and(Field::pending)
                {
                    out.push((table.clone(), id.clone(), def.field.clone()));
                }
            }
        }
        Ok(out)
    }

    /// docs/spec/fields/sequencer.yaml, Lag: the fields whose row a commit deleted, or a refusal
    /// put back, since this last answered.
    /// docs/spec/storage/ids.md, Settled: the held fields of `table`'s row `minted`, refiled with
    /// the row under `hosted` in the settlement's transaction, as its keyspace already is; none
    /// while the fields are not read in, for their first read names them by the row's filing.
    pub(super) fn held_rekeyed(
        &self,
        table: &str,
        minted: &str,
        hosted: &str,
    ) -> Result<(), StorageError> {
        let runtime = self.store().runtime(table)?;
        let mut held = self.store().held.lock();
        if held.cache == Cache::Unread {
            return Ok(());
        }
        for (def, kind) in runtime.def.merge_fields.iter().zip(&runtime.kinds) {
            if !holds(kind) {
                continue;
            }
            let from = super::reference(table, minted, &def.field);
            let field = held.fields.remove(&from);
            let unread = held.unread.remove(&from);
            if field.is_none() && !unread {
                continue;
            }
            let to = super::reference(table, hosted, &def.field);
            if let Some(field) = field {
                held.fields.insert(to.clone(), field);
            }
            if unread {
                held.unread.insert(to.clone());
            }
            if let Some(mut place) = held.places.remove(&from) {
                hosted.clone_into(&mut place.row);
                held.places.insert(to.clone(), place);
            }
            if let Some(landings) = held.landings.remove(&from) {
                held.landings.insert(to.clone(), landings);
            }
            if held.trailing.remove(&from) {
                held.trailing.insert(to.clone());
            }
            if held.fallen.remove(&from) {
                held.fallen.insert(to.clone());
            }
            held.note(Undo::Rekeyed {
                from: from.clone(),
                to: to.clone(),
                row: minted.to_owned(),
            });
            held.renamed.push((from, to));
        }
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Assigned: the held fields of the rows `settled` filed under
    /// their hosted ids, each still this device's own seed of a value naming a row the settlement
    /// filed, seeded again from that value as the deployment's row spells it
    /// ([`crate::held::Containers::respelled`]).
    /// Each record the re-key refuses is kept as a `rejected` revision in the settlement's
    /// transaction, as a landing's re-key keeps one (docs/spec/fields/log.yaml, Unlanded),
    /// answered beside what it wrote.
    pub(super) fn held_respelled(
        &self,
        settled: &[super::refs::Settled<'_>],
    ) -> Result<(Written, Vec<Rejection>), StorageError> {
        let renamed: rustc_hash::FxHashMap<&str, &str> =
            settled.iter().map(|row| (row.minted, row.hosted)).collect();
        let mut names = Vec::new();
        for row in settled {
            let runtime = match self.store().runtime(row.table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            for (def, kind) in runtime.def.merge_fields.iter().zip(&runtime.kinds) {
                if holds(kind) {
                    names.push(super::reference(row.table, row.hosted, &def.field));
                }
            }
        }
        if names.is_empty() {
            return Ok((Written::default(), Vec::new()));
        }
        let rename = |text: &str| renamed.get(text).map(|hosted| (*hosted).to_owned());
        let mut refused = Vec::new();
        let written = self.held_with(&names, &mut |holds| {
            for name in &names {
                let Some(Field::Kinds(containers)) = holds.fields.get_mut(name) else {
                    continue;
                };
                for unkeyed in containers.respelled(&rename, name)? {
                    let rejection = refusing(&unkeyed.refusal);
                    holds.unkeyed.push((name.clone(), unkeyed.counter));
                    holds.reject(Rejected {
                        field: name.clone(),
                        shown: unkeyed.shown,
                        mutation_id: unkeyed.mutation.id,
                        time: unkeyed.mutation.time,
                        rejection: Some(rejection),
                    });
                    refused.push(rejection);
                }
            }
            Ok(())
        })?;
        Ok((written, refused))
    }

    /// docs/spec/fields/log.yaml, Prepared: `verdicts` answered in the transaction under way, the
    /// one settling the push that carried their records, each held field it refiled taken up by
    /// them first, which are the store's again if the transaction rolls back
    /// (docs/spec/storage/durability.md, Cached).
    pub(crate) fn held_verdicts(
        &self,
        verdicts: &mut dyn crate::types::RemoteVerdicts,
    ) -> Result<Written, StorageError> {
        let taken = {
            let mut held = self.store().held.lock();
            let taken = std::mem::take(&mut held.renamed);
            held.note(Undo::Took(taken.clone()));
            taken
        };
        let names = verdicts.names(taken);
        self.held_pass(&names, None, &mut |holds| verdicts.answer(holds).map(Some))
    }

    /// docs/spec/fields/merge.yaml, Assigned: each unsent record a respelling refused since this
    /// last answered, as its field's reference and counter.
    pub(crate) fn held_refused(&self) -> Vec<(String, i64)> {
        std::mem::take(&mut self.store().held.lock().unkeyed)
    }

    pub(crate) fn held_renamed(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.store().held.lock().renamed)
    }

    pub(crate) fn held_fallen(&self) -> Vec<String> {
        std::mem::take(&mut self.store().held.lock().fallen)
            .into_iter()
            .collect()
    }

    /// docs/spec/fields/sequencer.yaml, Lag: whether each of the held fields `names` renders into
    /// a row the store still holds.
    pub(crate) fn held_standing(&self, names: &[String]) -> Result<Vec<bool>, StorageError> {
        let places: Vec<Option<HeldPlace>> = {
            let holds = self.holds()?;
            names
                .iter()
                .map(|name| holds.places.get(name).cloned())
                .collect()
        };
        let mut standing = Vec::with_capacity(places.len());
        for place in places {
            standing.push(match place {
                Some(place) => self.doc_has(&place.table, &place.row)?,
                None => false,
            });
        }
        Ok(standing)
    }

    /// docs/spec/fields/merge.yaml, Holds: of the held fields `names`, those whose row waits at a
    /// bound below `ts`, whose chunk answers at `ts` stay untaken until the row renders.
    pub(crate) fn held_waiting(
        &self,
        names: &[String],
        ts: i64,
    ) -> Result<BTreeSet<String>, StorageError> {
        let places: Vec<(String, HeldPlace)> = {
            let holds = self.holds()?;
            names
                .iter()
                .filter_map(|name| Some((name.clone(), holds.places.get(name)?.clone())))
                .collect()
        };
        let mut rows: BTreeMap<(String, String), bool> = BTreeMap::new();
        let mut waiting = BTreeSet::new();
        for (name, HeldPlace { table, row, .. }) in places {
            let key = (table, row);
            let waits = if let Some(waits) = rows.get(&key) {
                *waits
            } else {
                let waits = self.fields_pinned(&key.0, &key.1, ts)?;
                rows.insert(key, waits);
                waits
            };
            if waits {
                waiting.insert(name);
            }
        }
        Ok(waiting)
    }

    /// The held fields, read in from the store at the first touch after it opened: a reopen
    /// reads each field's chunks and pending records as they were flushed, and folds nothing. A
    /// field a rollback took back is read again so at its next touch
    /// (docs/spec/storage/durability.md, Cached).
    fn holds(&self) -> Result<MutexGuard<'_, Holds>, StorageError> {
        let mut holds = self.store().held.lock();
        if holds.cache == Cache::Loaded {
            if !holds.unread.is_empty() {
                self.held_reread(&mut holds)?;
            }
            return Ok(holds);
        }
        let identity = self.identity_key.read();
        let places = self.driver.keys(&mut |keys| keys.held_places(&identity))?;
        for (table, row, name) in places {
            let place = HeldPlace { table, row, name };
            let Some(field) = self.held_opened(&identity, &place)? else {
                continue;
            };
            let reference = super::reference(&place.table, &place.row, &place.name);
            holds
                .landings
                .insert(reference.clone(), vec![(0, field.sequence())]);
            holds.fields.insert(reference.clone(), field);
            holds.places.insert(reference, place);
        }
        holds.cache = Cache::Loaded;
        holds.note(Undo::Loaded);
        Ok(holds)
    }

    /// Each field a rollback took back, as the store holds it; one it holds none of is gone.
    fn held_reread(&self, holds: &mut Holds) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        while let Some(name) = holds.unread.first().cloned() {
            let field = match holds.places.get(&name) {
                Some(place) => self.held_opened(&identity, place)?,
                None => None,
            };
            holds.unread.remove(&name);
            if let Some(field) = field {
                field.stale();
                holds.fields.insert(name, field);
            } else {
                holds.places.remove(&name);
                holds.landings.remove(&name);
                holds.trailing.remove(&name);
            }
        }
        Ok(())
    }

    /// The held field `place` as the store holds it, none where it holds none: a sent record whose
    /// push the outbox queues no more was answered, the deployment having run it
    /// (docs/spec/fields/log.yaml, Removed). It takes the writer the store writes as before any
    /// frame spells its own records against that writer's tie (docs/spec/sync/peers.yaml,
    /// Indexed), but from a writer a rotation retired.
    fn held_opened(
        &self,
        identity: &str,
        place: &HeldPlace,
    ) -> Result<Option<Field>, StorageError> {
        let at = Place {
            identity,
            table: &place.table,
            row: &place.row,
            field: &place.name,
        };
        let Some(stored) = self.driver.keys(&mut |keys| keys.held_read(at))? else {
            return Ok(None);
        };
        let mut field = Field::open(
            &self.fields_kind(&place.table, &place.name)?,
            &stored,
            principal(identity),
        )?;
        let sent: Vec<(i64, String)> = field
            .recorded()
            .filter(|record| record.stage.phase() != Phase::Local)
            .map(|record| (record.counter, record.mutation.id.clone()))
            .collect();
        for (counter, id) in sent {
            let queued = self.driver.keys(&mut |keys| {
                let Some(bytes) = keys.origin_bytes_read(
                    identity,
                    OriginKind::PushEnvelope as i64,
                    id.as_bytes(),
                )?
                else {
                    return Ok(false);
                };
                Ok(keys
                    .remote_read(identity, push_seq(&bytes)?)?
                    .is_some_and(|header| header.mutation_id == id))
            })?;
            if !queued {
                field.answered(counter);
            }
        }
        let own = (*self.store().replica_id.lock()).map(|id| own_writer(&id));
        field.frame_as(principal(identity), own, 0);
        if let Some(own) = own {
            // docs/spec/sync/reclaim.yaml, Rotate: a field still writing under a writer a
            // rotation retired is taken over by `held_retake`, never succeeded here.
            let sealed = match field.owners().writer {
                Some(writer) if writer != own => self.held_sealed()?.binary_search(&writer).is_ok(),
                _ => false,
            };
            if !sealed {
                field.write_as(own)?;
            }
        }
        Ok(Some(field))
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: the writers the replica retired sealed, whose
    /// replica the deployment holds no more, sorted.
    fn held_sealed(&self) -> Result<Vec<sequence::Writer>, StorageError> {
        let mut sealed: Vec<sequence::Writer> = self
            .replica_record()?
            .retired
            .iter()
            .filter(|retired| retired.sealed)
            .map(|retired| own_writer(&retired.id))
            .collect();
        sealed.sort_unstable();
        Ok(sealed)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: every held field takes `own`, the replica's current
    /// writer, over from each writer the replica retired sealed, in the transaction under way (a
    /// rotation's, or the first send's of a driver), so no record a queued push carries stands
    /// under a writer whose replica the deployment holds no more: a field still writing under one
    /// rotates to `own`, and one whose retired writer still holds records no answer reached (a
    /// store before the rotation took its fields over retired them so as it opened) moves them
    /// to `own` as the rotation would have. A field's take-over that refuses leaves the store's
    /// rotation standing: each record it was to move leaves the field refused, kept as a
    /// `rejected` revision, and its push goes as its stub, as a re-key's refusal does
    /// (docs/spec/fields/log.yaml, Unlanded). A record no queued push names was answered
    /// ([`retaken`]). Each field's released records, by name, and what the take-over wrote: the
    /// commits that showed the views it moved and the revisions it kept, which the caller reports.
    // docs/spec/principles.yaml, NoLoss
    pub(crate) fn held_retake(&self, own: sequence::Writer) -> Result<Retaken, StorageError> {
        let sealed = self.held_sealed()?;
        if sealed.is_empty() {
            return Ok((Vec::new(), Written::default()));
        }
        let names: Vec<String> =
            self.holds()?
                .fields
                .iter()
                .filter(|(_, field)| {
                    field.owners().writer.is_some_and(|writer| {
                        writer != own && sealed.binary_search(&writer).is_ok()
                    }) || !field.stranded(&sealed).is_empty()
                })
                .map(|(name, _)| name.clone())
                .collect();
        if names.is_empty() {
            return Ok((Vec::new(), Written::default()));
        }
        let queued = self.held_queued()?;
        let mut released = Vec::new();
        let written = self.held_with(&names, &mut |holds| {
            for name in &names {
                let Some(field) = holds.fields.get_mut(name) else {
                    continue;
                };
                let carried = queued.get(name);
                let (moved, refused) = retaken(field, own, &sealed, &|counter| {
                    carried.is_some_and(|carried| carried.contains(&counter))
                })?;
                released.extend(moved.into_iter().map(|counter| (name.clone(), counter)));
                for unkeyed in refused {
                    holds.unkeyed.push((name.clone(), unkeyed.counter));
                    holds.reject(Rejected {
                        field: name.clone(),
                        shown: unkeyed.shown,
                        mutation_id: unkeyed.mutation.id,
                        time: unkeyed.mutation.time,
                        rejection: Some(refusing(&unkeyed.refusal)),
                    });
                }
            }
            Ok(())
        })?;
        Ok((released, written))
    }

    /// The held records the queued pushes carry, by field.
    fn held_queued(&self) -> Result<BTreeMap<String, BTreeSet<i64>>, StorageError> {
        let identity = self.identity_key.read();
        let queue = self
            .driver
            .keys(&mut |keys| keys.remote_queued(&identity, None, usize::MAX))?;
        drop(identity);
        let mut queued: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
        for (_, id) in queue {
            let Some(push) = self.queued_push_held(&id)? else {
                continue;
            };
            for row in push.held {
                queued.entry(row.field).or_default().insert(row.counter);
            }
        }
        Ok(queued)
    }

    /// Each of `rows`, the held records a frame of member `me` names, as the frame carries it:
    /// none of a text's, which no frame carries (docs/spec/sync/peers.yaml, Placed).
    pub(super) fn held_framed(
        &self,
        rows: &[HeldRow],
        me: u32,
    ) -> Result<Vec<Vec<u8>>, StorageError> {
        let mut holds = self.holds()?;
        for row in rows {
            holds.touch(&row.field);
        }
        let framed = rows
            .iter()
            .map(|row| {
                Ok(holds
                    .fields
                    .get_mut(&row.field)
                    .map(|field| field.framed(row.counter, me))
                    .transpose()?
                    .flatten()
                    .unwrap_or_default())
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        self.held_flush(&mut holds, rows.iter().map(|row| &row.field))?;
        Ok(framed)
    }

    /// docs/spec/sync/peers.yaml, Placed: member `author`'s frame `frame`, sent with `stamp` and
    /// chained `chain`, its held writes `held` as `(table, row, field, counter, rows)`, placed in their fields over
    /// each view, a field this device holds no state of seeded from its row as it stands. Answers
    /// the commits that showed the views it moved, and each record placed as `(field, counter)`.
    pub(super) fn held_place(
        &self,
        me: u32,
        (author, writer): (u32, sequence::Writer),
        (frame, push, stamp, chain): (u64, u64, u64, crate::keyspace::session::Chain),
        held: &[(String, String, String, i64, Vec<u8>)],
    ) -> Result<Placement, StorageError> {
        let mut names = Vec::with_capacity(held.len());
        {
            let mut holds = self.holds()?;
            for (table, row, field, _, _) in held {
                let name = super::reference(table, row, field);
                holds.touch(&name);
                if !holds.fields.contains_key(&name) {
                    let kind = self.fields_kind(table, field)?;
                    if !self::holds(&kind) {
                        continue;
                    }
                    let seed = self
                        .doc_before(table, row)?
                        .and_then(|mut doc| doc.remove(field));
                    holds
                        .fields
                        .insert(name.clone(), Field::seed(&kind, seed.as_ref(), &name)?);
                    holds.places.insert(
                        name.clone(),
                        HeldPlace {
                            table: table.clone(),
                            row: row.clone(),
                            name: field.clone(),
                        },
                    );
                }
                names.push(name);
            }
        }
        let mut placed = Vec::with_capacity(held.len());
        let (principal, own) = self.held_frames()?;
        let written = self.held_with(&names, &mut |holds| {
            for (name, (_, _, _, counter, rows)) in names.iter().zip(held) {
                let Some(field) = holds.fields.get_mut(name) else {
                    continue;
                };
                field.name(Some(me))?;
                field.frame_as(principal, own, 0);
                if let Some(dot) = field.place(
                    (author, writer),
                    *counter,
                    (stamp, frame, push, chain),
                    rows,
                    principal,
                )? {
                    placed.push((name.clone(), dot));
                }
            }
            Ok(())
        })?;
        Ok((written.committed, placed))
    }

    /// docs/spec/sync/peers.yaml, Ranked: [`super::views::rooms::Rooms::ranked`].
    pub(super) fn held_room_ranked(
        &self,
        held: &[HeldRow],
        room: crate::held::Roomed,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let mut counters: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        for row in held {
            counters
                .entry(row.field.clone())
                .or_default()
                .push(row.counter);
        }
        let names: Vec<String> = counters.keys().cloned().collect();
        let written = self.held_with(&names, &mut |holds| {
            for (name, counters) in &counters {
                if let Some(field) = holds.fields.get_mut(name) {
                    field.room_ranked(counters, room)?;
                }
            }
            Ok(())
        })?;
        Ok(written
            .committed
            .iter()
            .flat_map(|commit| commit.rows.iter())
            .map(|row| (row.table.clone(), row.document_id.clone()))
            .collect())
    }

    /// docs/spec/sync/peers.yaml, Ranked: [`super::views::rooms::Rooms::held`].
    pub(super) fn held_roomed(
        &self,
        held: &[HeldRow],
    ) -> Result<Vec<crate::room::Framed>, StorageError> {
        let writer = own_writer(&self.replica_id()?);
        let framed = self.held_framed(held, crate::held::ROOMED)?;
        let holds = self.holds()?;
        Ok(held
            .iter()
            .zip(framed)
            .map(|(row, rows)| {
                let index = holds
                    .fields
                    .get(&row.field)
                    .and_then(|field| field.dictionary_of(row.counter));
                (writer, index, rows)
            })
            .collect())
    }

    /// docs/spec/sync/peers.yaml, Ranked, Placed: the room records other accounts' frames stand
    /// placed with at the held field `field` of the row `id` of `table`, each filed as a room
    /// record under the room's `principal` and folded over the field's view, a field this device
    /// holds no state of seeded from its row as it stands. Each record so held is handed to the
    /// replication driver's held state, which reads the field's chunks and its writer's index
    /// (Indexed) as it does a session member's. Each the room took back since (`dropped`: a
    /// verdict, a `Remove`, a conviction or a cut) leaves at once; each a landing's marks decided
    /// or a switched row held out (`taken`) is handed to the held state, which takes it out in the
    /// transition its field's chunks read at or past that landing land (Released); both join
    /// `rendered`, which the driver's held state takes. Answers whether a commit showed the view
    /// it moved.
    pub(super) fn held_room(
        &self,
        (table, id, field): (&str, &str, &str),
        principal: [u8; sequence::chunk::rank::PRINCIPAL],
        placed: &[crate::room::Placed],
        (taken, dropped): (&[Left], &[Left]),
        rendered: &mut Rendered,
    ) -> Result<bool, StorageError> {
        let name = super::reference(table, id, field);
        {
            let mut holds = self.holds()?;
            holds.touch(&name);
            if !holds.fields.contains_key(&name) {
                if placed.is_empty() {
                    return Ok(false);
                }
                let kind = self.fields_kind(table, field)?;
                if !self::holds(&kind) {
                    return Ok(false);
                }
                let seed = self
                    .doc_before(table, id)?
                    .and_then(|mut doc| doc.remove(field));
                holds
                    .fields
                    .insert(name.clone(), Field::seed(&kind, seed.as_ref(), &name)?);
                holds.places.insert(
                    name.clone(),
                    HeldPlace {
                        table: table.to_owned(),
                        row: id.to_owned(),
                        name: field.to_owned(),
                    },
                );
            }
        }
        let Rendered {
            placed: handed,
            left,
            ..
        } = rendered;
        let written = self.held_with(std::slice::from_ref(&name), &mut |holds| {
            let Some(held) = holds.fields.get_mut(&name) else {
                return Ok(());
            };
            for (writer, counter) in dropped {
                if let Some(dot) = held.room_dot(*writer, *counter) {
                    held.forget(dot)?;
                    left.push(LeftHeld {
                        field: name.clone(),
                        dot,
                        landed: false,
                    });
                }
            }
            for (writer, counter) in taken {
                if let Some(dot) = held.room_dot(*writer, *counter) {
                    left.push(LeftHeld {
                        field: name.clone(),
                        dot,
                        landed: true,
                    });
                }
            }
            for record in placed {
                held.place_room(
                    record.writer,
                    record.counter,
                    (principal, record.rank),
                    (&record.rows, record.index),
                )?;
                if let Some(dot) = held.room_dot(record.writer, record.counter) {
                    handed.push(PlacedHeld {
                        field: name.clone(),
                        author: crate::held::ROOMED,
                        dot,
                        writer: record.writer,
                        record: 0,
                        frame: 0,
                    });
                }
            }
            Ok(())
        })?;
        Ok(!written.committed.is_empty())
    }

    /// docs/spec/sync/peers.yaml, Released: the writer a frame carrying `held` names, the one its
    /// records push under, as the store holds it now; none for a frame with none.
    pub(super) fn held_writer(
        &self,
        held: &[crate::push::HeldWrite],
    ) -> Result<Option<Vec<u8>>, StorageError> {
        if held.is_empty() {
            return Ok(None);
        }
        Ok(Some(own_writer(&self.replica_id()?).0.to_vec()))
    }

    /// docs/spec/sync/reclaim.yaml, Peered: the writer the current one succeeded at its store's
    /// open, which the frame of its first record, push `counter` 0, names; none for any later
    /// record, or where the store retired none (`lean/Embedded/Cut.lean`, `Peers.write`). A writer
    /// a rotation retired framed under the current draw, and none succeeded it at an open.
    pub(super) fn held_succeeds(&self, counter: u64) -> Result<Option<Vec<u8>>, StorageError> {
        if counter != 0 {
            return Ok(None);
        }
        let draw = self.fields_replica()?.draw;
        Ok(self
            .replica_record()?
            .retired
            .iter()
            .rev()
            .find(|retired| retired.draw != draw)
            .map(|retired| own_writer(&retired.id).0.to_vec()))
    }

    /// docs/spec/fields/conflicts.yaml, Framed: the principal this device's records rank under,
    /// and the writer its own records push under while a session frames them.
    fn held_frames(
        &self,
    ) -> Result<
        (
            [u8; sequence::chunk::rank::PRINCIPAL],
            Option<sequence::Writer>,
        ),
        StorageError,
    > {
        let principal = principal(&self.identity_key.read());
        let own = match self.session_member()? {
            Some(_) => Some(own_writer(&self.replica_id()?)),
            None => None,
        };
        Ok((principal, own))
    }

    /// docs/spec/sync/peers.yaml, Waited: the least placed record, `(author, counter)`, a held
    /// record of `held` stands on, one the deployment has not admitted.
    pub(crate) fn held_resting(
        &self,
        held: &[HeldRow],
    ) -> Result<Option<(u32, Turn)>, StorageError> {
        let mut holds = self.holds()?;
        let identity = self.identity_key.read();
        let mut least = None;
        for row in held {
            if let Some(field) = holds.fields.get_mut(&row.field)
                && let Some((author, writer, frame, _)) = field.resting(row.counter)?
            {
                let draw = self
                    .driver
                    .keys(&mut |keys| keys.session_author(&identity, &writer))?
                    .map_or_default(|(_, draw, _)| draw);
                let dot = (author, Turn::new(draw, frame));
                least = Some(least.map_or(dot, |held: (u32, Turn)| held.min(dot)));
            }
        }
        Ok(least)
    }

    /// docs/spec/sync/peers.yaml, Chain: this member's own records `held` as `(table, row, field,
    /// counter)` went out in a frame chained `chain`, which their ranks take, each folded again at
    /// it (`Containers::chained`).
    pub(super) fn held_chained(
        &self,
        held: &[(String, String, String, i64, Vec<u8>)],
        chain: crate::keyspace::session::Chain,
    ) -> Result<(), StorageError> {
        let mut holds = self.holds()?;
        let names = by_field(held);
        for (name, counters) in &names {
            holds.touch(name);
            if let Some(field) = holds.fields.get_mut(name) {
                field.chained(counters, chain)?;
            }
        }
        self.held_flush(&mut holds, names.keys())
    }

    /// docs/spec/sync/peers.yaml, Stamp: each own record of `held` took `stamp`, its frame's at
    /// its first send.
    pub(super) fn held_restamped(
        &self,
        held: &[(String, String, String, i64, Vec<u8>)],
        stamp: u64,
    ) -> Result<(), StorageError> {
        let mut holds = self.holds()?;
        let names = by_field(held);
        for (name, counters) in &names {
            holds.touch(name);
            if let Some(field) = holds.fields.get_mut(name) {
                field.restamp(counters, stamp)?;
            }
        }
        self.held_flush(&mut holds, names.keys())
    }

    /// `work` over the held field `name` where it moves no view (a mint keys its records), in
    /// one store transaction that writes what it moved.
    pub(crate) fn held_minted<T>(
        &self,
        name: &String,
        work: impl FnOnce(&mut Holds) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut holds = self.holds()?;
        holds.touch(name);
        let out = work(&mut holds)?;
        self.held_flush(&mut holds, [name])?;
        Ok(out)
    }

    /// Writes each of the held fields `names` that moved since its last flush, in the transaction
    /// that moved them: a change names every field it touches, so a flush costs what it touched.
    fn held_flush<'n>(
        &self,
        holds: &mut Holds,
        names: impl IntoIterator<Item = &'n String>,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let principal = principal(&identity);
        let Holds { fields, places, .. } = holds;
        let mut absorbed = 0;
        for reference in names {
            let (Some(field), Some(place)) = (fields.get_mut(reference), places.get(reference))
            else {
                continue;
            };
            absorbed = absorbed.max(field.absorbed(principal));
            if field.flushed() {
                continue;
            }
            let flush = field.flush()?;
            let at = Place {
                identity: &identity,
                table: &place.table,
                row: &place.row,
                field: &place.name,
            };
            self.driver.keys(&mut |keys| keys.held_write(at, &flush))?;
        }
        self.session_absorb(absorbed)
    }

    /// docs/spec/fields/base.yaml, Trailed: whether the stored row `row` of `table` shows a value
    /// of the held field `name` that `held`'s head trails.
    fn held_trails(
        &self,
        held: &mut Field,
        (table, row, name): (&str, &str, &str),
        at: Option<u64>,
    ) -> Result<bool, StorageError> {
        held.trails(
            &mut || {
                Ok(self
                    .doc_before(table, row)?
                    .and_then(|mut doc| doc.remove(name)))
            },
            at,
        )
    }

    /// Whether the stored row `row` of `table` holds the key of the held field `name`.
    fn held_keyed(&self, table: &str, row: &str, name: &str) -> Result<bool, StorageError> {
        Ok(self
            .doc_before(table, row)?
            .is_some_and(|doc| doc.get(name).is_some()))
    }

    /// docs/spec/fields/log.yaml, Removed: a held field's presence is its row's key, so a view no
    /// pending record states the key of leaves a row holding none without one, whatever it
    /// renders: the key is the deployment's, whose page may land the removal before the chunks
    /// that empty the head (docs/spec/fields/base.yaml, Device).
    fn held_unkeyed(&self, place: &HeldPlace) -> Result<bool, StorageError> {
        Ok(self
            .doc_before(&place.table, &place.row)?
            .is_some_and(|doc| doc.get(&place.name).is_none()))
    }

    /// The held field `field` of the row `row` of `table` as a read of the row shows it, `value`
    /// the row's value of it ([`Field::shows`]): none where the device holds no state of it.
    pub(super) fn held_view(
        &self,
        (table, row, field): (&str, &str, &str),
        value: Option<&Value>,
    ) -> Result<Option<Value>, StorageError> {
        match self
            .holds()?
            .fields
            .get_mut(&super::reference(table, row, field))
        {
            Some(held) => {
                let at = held.shown_at();
                held.shows(value, at)
            }
            None => Ok(None),
        }
    }

    pub(crate) fn held_floor(&self, floor: Option<u64>) -> Result<(), StorageError> {
        let names: Vec<String> = {
            let mut holds = self.store().held.lock();
            holds.floor = floor;
            holds.trailing.iter().cloned().collect()
        };
        if names.is_empty() {
            return Ok(());
        }
        self.held_with(&names, &mut |_| Ok(())).map(drop)
    }
}

/// The rows a placement's views moved, and each record it placed as `(field, counter)`.
type Placement = (Vec<CommitResult>, Vec<(String, crate::held::Dot)>);

/// A room record that left its held field's cell: its writer and counter.
type Left = (sequence::Writer, i64);

fn own_writer(replica: &[u8; 16]) -> sequence::Writer {
    sequence::Writer::replica(&value::Hex::encode(replica))
}

/// The rank bytes of the principal whose partition key is `identity`: its digest's hex after
/// `ik_` (docs/spec/fields/conflicts.yaml, Framed).
fn principal(identity: &str) -> [u8; sequence::chunk::rank::PRINCIPAL] {
    let digest = identity
        .strip_prefix("ik_")
        .and_then(value::Hex::decode)
        .unwrap_or_default();
    sequence::chunk::rank::Rank::principal(&digest)
}

/// The own records of a frame's held rows `held` as `(table, row, field, counter, rows)`, by the
/// held field each is a record of, in frame order.
fn by_field(held: &[(String, String, String, i64, Vec<u8>)]) -> BTreeMap<String, Vec<i64>> {
    let mut fields: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for (table, row, field, counter, _) in held {
        fields
            .entry(super::reference(table, row, field))
            .or_default()
            .push(*counter);
    }
    fields
}

/// docs/spec/sync/reclaim.yaml, Rotate: `field` takes `own` over from the writers `sealed`
/// ([`Txn::held_retake`]): the records released, and those that left it refused. A record no
/// queued push carries was answered, as a sent one whose push left the queue is
/// (docs/spec/fields/log.yaml, Removed): a carrier's push this store asked the answer of settled
/// it, and it awaits its status under the writer it was written under. Once the take-over ends,
/// no record no answer reached stands under a sealed writer: one the take-over refused, or left
/// below a record answered under that writer, leaves the field refused.
fn retaken(
    field: &mut Field,
    own: sequence::Writer,
    sealed: &[sequence::Writer],
    queued: &dyn Fn(i64) -> bool,
) -> Result<(Vec<i64>, Vec<Unkeyed>), StorageError> {
    for counter in field.stranded(sealed) {
        if !queued(counter) {
            field.answered(counter);
        }
    }
    let moving = field.stranded(sealed);
    let (released, mut refused, left, refusal) = match take(field, own, sealed) {
        Ok((released, unkeyed)) => (released, unkeyed, field.stranded(sealed), unmoved()),
        Err(refusal) => (Vec::new(), Vec::new(), moving, refusal),
    };
    refused.extend(field.unkey(&left, &refusal)?);
    Ok((released, refused))
}

/// [`retaken`]'s moves: each sealed retired writer's records no answer reached, found in one walk
/// of the field's records ([`Field::stranding`]), then the field's own writer where it is sealed.
fn take(
    field: &mut Field,
    own: sequence::Writer,
    sealed: &[sequence::Writer],
) -> Result<(Vec<i64>, Vec<Unkeyed>), StorageError> {
    #[cfg(feature = "counters")]
    if crate::REFUSE.swap(false, std::sync::atomic::Ordering::Relaxed) {
        return Err(StorageError::Invariant(
            "the bench refused a held field's take-over".to_owned(),
        ));
    }
    let mut released = Vec::new();
    let mut refused = Vec::new();
    let mut retired: Vec<sequence::Writer> = field
        .stranding(sealed)
        .into_iter()
        .filter_map(|(_, writer)| writer)
        .collect();
    retired.dedup();
    for writer in retired {
        let (moved, unkeyed) = field.retake(writer)?;
        released.extend(moved);
        refused.extend(unkeyed);
    }
    if field
        .owners()
        .writer
        .is_some_and(|writer| writer != own && sealed.binary_search(&writer).is_ok())
    {
        let (moved, unkeyed) = field.rotate(own)?;
        released.extend(moved);
        refused.extend(unkeyed);
    }
    Ok((released, refused))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unmoved() -> StorageError {
    StorageError::Invariant(
        "a held record no answer reached stands under a writer whose replica is retired".to_owned(),
    )
}

/// The rejection a held record the store refused keeps: a field's limit by the code it names,
/// any other refusal as rejected.
const fn refusing(refusal: &StorageError) -> Rejection {
    match refusal {
        StorageError::Inadmissible(crate::Refusal::LimitExceeded, _) => {
            Rejection::Inadmissible(crate::Refusal::LimitExceeded)
        }
        _ => Rejection::Rejected,
    }
}
