//! A mutation's run: the rows its handler stages over the store, read back through the run as the
//! handler wrote them, checked, measured and committed once the handler ends, with the push it
//! queues (docs/spec/search/consistency.yaml, Queue).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::hash::BuildHasher;
use std::sync::Arc;

use hashbrown::HashTable;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use value::{Limits, Names, Object, Value};

use super::documents::TableRuntime;
use super::{
    ColValue, CommitMutation, CommitOptions, CommitSource, DeleteIn, DocWrite, EmbeddedStore,
    IdMap, IdMappingContent, RowChangeOp, RowKey, StorageError, TablePlacement, Txn, WriteBatch,
};
use crate::data::Data;
use crate::query::FieldPath;
use crate::types::{
    CommitChanges, CommitPush, DocumentSize, FieldWrite, MergeFieldKind, RunChange, RunEffects,
    RunFinish, RunFinished, RunMerged, RunPushed, RunRoom, RunRow, RunStart, RunStarted, RunWrite,
    RunWritten,
};

/// The plain fields a run that pushes set on a staged row (docs/spec/sync/peers.yaml, Effects):
/// the whole row, less the fields of the row it replaced that it left out, or the fields its
/// patches named.
#[derive(Clone)]
enum Set {
    Untracked,
    Whole(Vec<Arc<str>>),
    Fields(Vec<Arc<str>>),
}

impl Set {
    /// The set after a patch naming `keys` over `self`, the row's earlier set.
    fn patched(&self, keys: &[&str], unset: &[String]) -> Self {
        match self {
            Self::Untracked => Self::Untracked,
            Self::Whole(removed) => {
                let mut removed: Vec<Arc<str>> = removed
                    .iter()
                    .filter(|field| {
                        !keys.contains(&&***field) || unset.iter().any(|name| *name == ***field)
                    })
                    .cloned()
                    .collect();
                for name in unset {
                    if !removed.iter().any(|field| **field == **name) {
                        removed.push(Arc::from(name.as_str()));
                    }
                }
                Self::Whole(removed)
            }
            Self::Fields(names) => {
                let mut names = names.clone();
                for key in keys {
                    if !names.iter().any(|name| **name == **key) {
                        names.push(Arc::from(*key));
                    }
                }
                Self::Fields(names)
            }
        }
    }

    /// The image of `data` this set makes, without `merged`'s fields, and the fields it removed.
    fn image(&self, data: &Object, merged: &[Arc<str>]) -> Option<(Object, Vec<String>)> {
        let kept = |name: &str| {
            merged
                .binary_search_by(|field| (**field).cmp(name))
                .is_err()
        };
        match self {
            Self::Untracked => None,
            Self::Whole(removed) => Some((
                without(data, merged).into_owned(),
                removed
                    .iter()
                    .filter(|field| kept(field) && !data.contains_key(field))
                    .map(ToString::to_string)
                    .collect(),
            )),
            Self::Fields(names) => {
                let mut set = Object::with_capacity(names.len());
                let mut unset = Vec::new();
                for name in names.iter().filter(|name| kept(name)) {
                    match data.get(name) {
                        Some(value) => {
                            set.insert(Arc::clone(name), value.clone());
                        }
                        None => unset.push(name.to_string()),
                    }
                }
                Some((set, unset))
            }
        }
    }
}

/// One staged row: its plain fields and each collaborative field the run wrote to it, as the
/// handler's reads see them.
#[derive(Clone)]
struct Staged {
    data: Object,
    /// The top-level collaborative fields `data` holds, each written by the run; and those the
    /// run unset.
    written: Vec<Arc<str>>,
    cleared: Vec<Arc<str>>,
    creation_time: f64,
    merge_only: bool,
    data_only: bool,
}

/// A row the run touched; one it inserted is `fresh`.
#[derive(Clone)]
struct Touched {
    table: String,
    id: String,
    root: bool,
    fresh: bool,
    change: Change,
}

/// docs/spec/mutations/admission.yaml
#[derive(Clone)]
enum Change {
    Written(Staged),
    Deleted,
}

impl Touched {
    const fn write(&self) -> Option<&Staged> {
        match &self.change {
            Change::Written(write) => Some(write),
            Change::Deleted => None,
        }
    }
}

/// The row a staged write names, as its batch reads it.
#[derive(Clone, Copy)]
struct Spot<'r> {
    table: &'r str,
    id: &'r str,
    root: bool,
    fresh: bool,
}

impl<'r> Spot<'r> {
    const fn new(table: &'r str, id: &'r str, root: bool, fresh: bool) -> Self {
        Self {
            table,
            id,
            root,
            fresh,
        }
    }
}

/// docs/spec/storage/durability.md, Savepoint
#[derive(Default)]
struct Journal {
    undo: Vec<Undo>,
    /// Where in `undo` each row's latest entry sits, by its place in `rows`. A row whose entry
    /// stands at or past `fence` needs no second one: a rewind to any open mark pops back to the
    /// first, which holds the row as that mark found it.
    saved: FxHashMap<usize, u32>,
    /// The `undo` length when the latest mark was taken, never below the innermost open mark.
    fence: u32,
}

/// The row one write names, and what bounds it.
struct Target<'a> {
    table: &'a str,
    id: &'a str,
    root: bool,
    runtime: &'a TableRuntime,
    /// The length of the table's hosted ids, which a document is measured with.
    hosted: usize,
    room: RunRoom,
}

/// What a run's rows commit as: the batch, and what its push and its answer name of them.
#[derive(Default)]
struct Built {
    batch: WriteBatch<'static>,
    images: Vec<crate::push::Image>,
    inserts: Vec<crate::push::Insert>,
    changed: Vec<RunChange>,
    /// The record's frame, while a session is open.
    framed: Option<crate::types::Framed>,
    /// What the record's run wrote.
    written: crate::types::Writes,
    /// Whether a written row holds a pending commit timestamp, which the commit allocates.
    pending: bool,
    images_pending: bool,
}

/// Where an order reads one of its columns in a staged row.
enum Column {
    Id,
    CreationTime,
    At(Option<FieldPath>),
}

/// One table's staged rows in one read order, each by its order fields' keys column by column,
/// built when a read first walks that order and kept in step with every later write: a read costs
/// a seek and the rows it walks, never every row the run staged. A rewind drops them all.
pub(super) struct Ordered {
    table: String,
    fields: Vec<String>,
    columns: Vec<Column>,
    pub(super) rows: BTreeMap<Vec<Vec<u8>>, usize>,
    keys: FxHashMap<usize, Vec<Vec<u8>>>,
}

impl Ordered {
    fn new(table: &str, fields: &[String]) -> Self {
        Self {
            table: table.to_owned(),
            fields: fields.to_vec(),
            columns: fields
                .iter()
                .map(|field| match field.as_str() {
                    "_id" => Column::Id,
                    "_creationTime" => Column::CreationTime,
                    path => Column::At(FieldPath::decode(path).ok()),
                })
                .collect(),
            rows: BTreeMap::new(),
            keys: FxHashMap::default(),
        }
    }

    /// The key of the staged row `id`, created at `creation_time` and holding `data`, in this
    /// order: one column for each of its fields, as an index keys it.
    pub(super) fn key(
        &self,
        id: &str,
        creation_time: f64,
        data: &Object,
    ) -> Result<Vec<ColValue>, StorageError> {
        self.columns
            .iter()
            .map(|column| match column {
                Column::Id => Ok(ColValue::Text(id.to_owned())),
                Column::CreationTime => Ok(ColValue::Real(creation_time)),
                Column::At(path) => Ok(ColValue::of(
                    path.as_ref().and_then(|path| path.within(data)),
                )),
            })
            .collect()
    }

    /// Puts the row at `index` where the run now stages it, or out of the order once deleted.
    fn place(&mut self, index: usize, row: &Touched) -> Result<(), StorageError> {
        if let Some(key) = self.keys.remove(&index) {
            self.rows.remove(&key);
        }
        let Change::Written(write) = &row.change else {
            return Ok(());
        };
        let key: Vec<Vec<u8>> = self
            .key(&row.id, write.creation_time, &write.data)?
            .iter()
            .map(ColValue::encode_key)
            .collect();
        self.rows.insert(key.clone(), index);
        self.keys.insert(index, key);
        Ok(())
    }
}

/// What a staged row adds to its table's count: one for an inserted row that stands, minus one for
/// a stored row deleted.
fn contribution(row: &Touched) -> i64 {
    match (row.fresh, &row.change) {
        (true, Change::Written(_)) => 1,
        (false, Change::Deleted) => -1,
        _ => 0,
    }
}

fn shift(delta: &mut FxHashMap<String, i64>, table: &str, before: i64, after: i64) {
    if before == after {
        return;
    }
    match delta.get_mut(table) {
        Some(held) => *held += after - before,
        None => {
            delta.insert(table.to_owned(), after - before);
        }
    }
}

/// The inverse of one staged change, kept once a nested run marks a point to roll back to.
enum Undo {
    Row(usize, Touched, Set),
    Added(usize),
    Mapped { key: Option<String> },
}

/// A mutation's staged state, held by the store from `run.start` to `run.finish`.
pub(crate) struct Run {
    device: bool,
    /// This member's index in the session open when the run started, for a run that pushes.
    session: Option<u32>,
    time: f64,
    creation: Option<u64>,
    args: Option<Value>,
    call: Option<crate::types::RunCall>,
    push: Option<crate::types::RunPush>,
    rows: Vec<Touched>,
    at: HashTable<usize>,
    /// The fields each row of `rows` was set, by its place there, kept only by a run that pushes:
    /// one that does not holds no mask and allocates none.
    masks: Vec<Set>,
    /// What each stored row of `rows` held of the fields the run set, by its place there, taken
    /// as the run first set each, kept only while a session is open: a frame's cells rest on it,
    /// so its queuing commit reads no row again.
    bases: Vec<Object>,
    mappings: Vec<IdMap>,
    mapped: FxHashSet<String>,
    /// Each table's hosted id length, read once a run.
    hosted: FxHashMap<String, usize>,
    journal: Option<Journal>,
    orders: Vec<Ordered>,
    /// Per table, the rows the run inserted and has not deleted, less the stored rows it deleted.
    delta: FxHashMap<String, i64>,
    doc_writes: Vec<DocWrite<'static>>,
}

/// docs/spec/storage/segments.md, Staged
#[derive(Default)]
pub(crate) struct Spare {
    rows: Vec<Touched>,
    at: HashTable<usize>,
    masks: Vec<Set>,
    bases: Vec<Object>,
    delta: FxHashMap<String, i64>,
    doc_writes: Vec<DocWrite<'static>>,
}

fn key(table: &str, id: &str) -> String {
    let mut key = String::with_capacity(table.len() + id.len() + 1);
    key.push_str(table);
    key.push('\0');
    key.push_str(id);
    key
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(message: String) -> StorageError {
    StorageError::Convex(message)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn exceeded(message: String) -> StorageError {
    StorageError::Exceeded(message)
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn no_run() -> StorageError {
    StorageError::Invariant("no mutation run is open".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn open_run() -> StorageError {
    StorageError::Invariant("a mutation run is already open".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn not_object() -> StorageError {
    refused("expected a Convex object".to_owned())
}

/// The value at the dotted `path` of `fields`.
fn at_path<'v>(fields: &'v Object, path: &str) -> Option<&'v Value> {
    let mut segments = path.split('.');
    let mut held = fields.get(segments.next()?)?;
    for segment in segments {
        held = held.as_object()?.get(segment)?;
    }
    Some(held)
}

/// `fields` with each top-level field `skip` names left out; borrowed when it names none.
fn without<'o>(fields: &'o Object, skip: &[Arc<str>]) -> Cow<'o, Object> {
    if fields
        .entries()
        .all(|(name, _)| skip.binary_search(name).is_err())
    {
        return Cow::Borrowed(fields);
    }
    let mut kept = Object::with_capacity(fields.len());
    for (name, value) in fields.entries() {
        if skip.binary_search(name).is_err() {
            kept.insert(Arc::clone(name), value.clone());
        }
    }
    Cow::Owned(kept)
}

/// The encoding of `fields` as an object, each top-level field `skip` names left out.
fn encode_without(fields: &Object, skip: &[Arc<str>]) -> Vec<u8> {
    let kept = || {
        fields
            .entries()
            .filter(|(name, _)| skip.binary_search(name).is_err())
    };
    let count = kept().count();
    let write = |out: &mut value::Writer<'_>| {
        out.byte(value::Tag::OBJECT);
        out.count(count);
        for (name, value) in kept() {
            out.str(name);
            value.write(out);
        }
    };
    let mut measured = value::Writer::measure();
    write(&mut measured);
    let mut out = value::Writer::with_capacity(measured.size());
    write(&mut out);
    out.finish()
}

impl Run {
    fn new(start: RunStart, time: f64, session: Option<u32>, spare: Spare) -> Self {
        Self {
            device: start.device,
            session,
            time,
            creation: None,
            args: start.args,
            call: start.call,
            push: start.push,
            rows: spare.rows,
            masks: spare.masks,
            bases: spare.bases,
            at: spare.at,
            mappings: Vec::new(),
            mapped: FxHashSet::default(),
            hosted: FxHashMap::default(),
            journal: None,
            orders: Vec::new(),
            delta: spare.delta,
            doc_writes: spare.doc_writes,
        }
    }

    /// docs/spec/storage/segments.md, Staged
    fn spare(mut self) -> Spare {
        lsm::keep(&mut self.rows);
        lsm::keep(&mut self.masks);
        lsm::keep(&mut self.bases);
        lsm::keep(&mut self.doc_writes);
        self.at.clear();
        self.at
            .shrink_to(value::region::LARGEST / size_of::<usize>(), |_| 0);
        for count in self.delta.values_mut() {
            *count = 0;
        }
        Spare {
            rows: self.rows,
            at: self.at,
            masks: self.masks,
            bases: self.bases,
            delta: self.delta,
            doc_writes: self.doc_writes,
        }
    }

    /// The order of `table`'s staged rows by `fields`, built from every row the run staged the
    /// first time a read asks for it.
    pub(super) fn ordered(
        &mut self,
        table: &str,
        fields: &[String],
    ) -> Result<usize, StorageError> {
        if let Some(at) =
            (self.orders.iter()).position(|order| order.table == table && order.fields == fields)
        {
            return Ok(at);
        }
        let mut order = Ordered::new(table, fields);
        for (index, row) in self.rows.iter().enumerate() {
            if row.table == table {
                order.place(index, row)?;
            }
        }
        self.orders.push(order);
        Ok(self.orders.len() - 1)
    }

    pub(super) fn order(&self, at: usize) -> Option<&Ordered> {
        self.orders.get(at)
    }

    /// The row at `index` as the run stages it: its id, creation time and fields; `None` once
    /// deleted.
    pub(super) fn staged(&self, index: usize) -> Option<(&str, f64, &Object)> {
        let row = self.rows.get(index)?;
        let write = row.write()?;
        Some((&row.id, write.creation_time, &write.data))
    }

    /// Whether the run wrote or deleted the stored row `id` of `table`, which its staged row
    /// stands in for.
    pub(super) fn stands_in(&self, table: &str, id: &str) -> bool {
        self.touched(table, id).is_some_and(|row| !row.fresh)
    }

    /// The place in `rows` of the row `table` and `id` name.
    fn place(&self, table: &str, id: &str) -> Option<usize> {
        self.at
            .find(FxBuildHasher.hash_one((table, id)), |&index| {
                self.rows[index].table == table && self.rows[index].id == id
            })
            .copied()
    }

    /// Keeps every built order of the row at `index` in step with it as the run now stages it; an
    /// order the row cannot be keyed in is dropped, for the next read of it to build and refuse.
    fn reorder(&mut self, index: usize) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        self.orders
            .retain_mut(|order| order.table != row.table || order.place(index, row).is_ok());
    }

    fn touched(&self, table: &str, id: &str) -> Option<&Touched> {
        self.place(table, id).map(|index| &self.rows[index])
    }

    /// The fields the run set on the row `table` and `id` name, where it pushes and an earlier
    /// write set some.
    fn mask(&self, table: &str, id: &str) -> Option<&Set> {
        self.place(table, id)
            .and_then(|index| self.masks.get(index))
            .filter(|mask| !matches!(mask, Set::Untracked))
    }

    fn masked(&mut self, index: usize, mask: Set) {
        if self.push.is_none() {
            return;
        }
        if self.masks.len() <= index {
            self.masks.resize(index + 1, Set::Untracked);
        }
        if let Some(held) = self.masks.get_mut(index) {
            *held = mask;
        }
    }

    /// What `current`, the row as the run holds it, holds of each of `names` the run has not yet
    /// set, which is what the store holds: the fields an earlier write set are its mask's, and a
    /// replace set them all. None outside a session or for a row it inserted, and none of a
    /// collaborative field (`merged`), whose writes go as field rows and never as cells.
    fn unbased(
        &self,
        (table, id): (&str, &str),
        (fresh, merged): (bool, &[Arc<str>]),
        names: &mut dyn Iterator<Item = &str>,
        current: &Object,
    ) -> Object {
        let mut out = Object::new();
        if self.session.is_none() || fresh {
            return out;
        }
        let earlier = self.mask(table, id);
        if matches!(earlier, Some(Set::Whole(_))) {
            return out;
        }
        for name in names {
            if merged.binary_search_by(|field| (**field).cmp(name)).is_ok() {
                continue;
            }
            if let Some(Set::Fields(set)) = earlier
                && set.iter().any(|field| **field == *name)
            {
                continue;
            }
            if let Some(value) = current.get(name)
                && !out.contains_key(name)
            {
                out.insert(name, value.clone());
            }
        }
        out
    }

    fn based(&mut self, index: usize, bases: Object) {
        if bases.is_empty() {
            return;
        }
        if self.bases.len() <= index {
            self.bases.resize_with(index + 1, Object::new);
        }
        if let Some(held) = self.bases.get_mut(index) {
            for (name, value) in bases {
                held.insert(name, value);
            }
        }
    }

    /// Empties the run's lookups of its rows, once its rows moved into its batch: its commit
    /// reads none of them, and they would stay held beside the batch until the commit ends.
    fn spent(&mut self) {
        self.at.clear();
        self.mapped = FxHashSet::default();
        self.journal = None;
        self.orders = Vec::new();
    }

    /// The row `table` and `id` name, made when the run first touches it, now standing as
    /// `change`.
    fn touch(&mut self, table: &str, id: &str, root: bool, change: Change) -> usize {
        if let Some(index) = self.place(table, id) {
            if let Some(journal) = &mut self.journal {
                let saved = journal.saved.get(&index).is_some_and(|&at| {
                    at >= journal.fence
                        && matches!(
                            journal.undo.get(at as usize),
                            Some(Undo::Row(held, ..) | Undo::Added(held)) if *held == index
                        )
                });
                if !saved {
                    let mask = self.masks.get(index).cloned().unwrap_or(Set::Untracked);
                    journal
                        .saved
                        .insert(index, u32::try_from(journal.undo.len()).unwrap_or(u32::MAX));
                    journal
                        .undo
                        .push(Undo::Row(index, self.rows[index].clone(), mask));
                }
            }
            self.rows[index].change = change;
            return index;
        }
        let rows = &self.rows;
        self.at
            .insert_unique(FxBuildHasher.hash_one((table, id)), rows.len(), |&index| {
                FxBuildHasher.hash_one((&*rows[index].table, &*rows[index].id))
            });
        self.rows.push(Touched {
            table: table.to_owned(),
            id: id.to_owned(),
            root,
            fresh: false,
            change,
        });
        let index = self.rows.len() - 1;
        if let Some(journal) = &mut self.journal {
            journal
                .saved
                .insert(index, u32::try_from(journal.undo.len()).unwrap_or(u32::MAX));
            journal.undo.push(Undo::Added(index));
        }
        index
    }

    fn map(&mut self, mapping: IdMap) {
        let key = key(&mapping.table, &mapping.local_id);
        let added = self.mapped.insert(key.clone());
        self.mappings.push(mapping);
        if let Some(journal) = &mut self.journal {
            journal.undo.push(Undo::Mapped {
                key: added.then_some(key),
            });
        }
    }

    /// The next `_creationTime` as Convex hands them out (convex-backend
    /// `common/src/document.rs`, `CreationTime::increment`): the clock at the first insert, then
    /// the next double up for each later one.
    fn creation(&mut self, clock: f64) -> f64 {
        let bits = *self.creation.get_or_insert_with(|| clock.to_bits());
        self.creation = Some(bits + 1);
        f64::from_bits(bits)
    }

    fn mark(&mut self) -> u32 {
        let journal = self.journal.get_or_insert_with(Journal::default);
        journal.fence = u32::try_from(journal.undo.len()).unwrap_or(u32::MAX);
        journal.fence
    }

    /// Drops the undo log back to `mark`, which no enclosing call can roll back to any longer.
    fn release(&mut self, mark: u32) {
        let Some(journal) = &mut self.journal else {
            return;
        };
        journal
            .undo
            .truncate(usize::try_from(mark).unwrap_or(usize::MAX));
        journal.fence = journal
            .fence
            .min(u32::try_from(journal.undo.len()).unwrap_or(u32::MAX));
        if journal.undo.is_empty() {
            self.journal = None;
        }
    }

    fn rewind(&mut self, mark: u32) {
        let Some(journal) = &mut self.journal else {
            return;
        };
        let mark = usize::try_from(mark).unwrap_or(usize::MAX);
        self.orders.clear();
        journal.fence = journal.fence.min(u32::try_from(mark).unwrap_or(u32::MAX));
        while journal.undo.len() > mark {
            let Some(step) = journal.undo.pop() else {
                break;
            };
            match step {
                Undo::Row(index, row, set) => {
                    let current = contribution(&self.rows[index]);
                    shift(&mut self.delta, &row.table, current, contribution(&row));
                    self.rows[index] = row;
                    if let Some(held) = self.masks.get_mut(index) {
                        *held = set;
                    }
                }
                Undo::Added(_) => {
                    if let Some(row) = self.rows.pop() {
                        shift(&mut self.delta, &row.table, contribution(&row), 0);
                        let index = self.rows.len();
                        if let Ok(entry) = self
                            .at
                            .find_entry(FxBuildHasher.hash_one((&*row.table, &*row.id)), |&at| {
                                at == index
                            })
                        {
                            entry.remove();
                        }
                        self.masks.truncate(self.rows.len());
                        self.bases.truncate(self.rows.len());
                    }
                }
                Undo::Mapped { key } => {
                    self.mappings.pop();
                    if let Some(key) = key {
                        self.mapped.remove(&key);
                    }
                }
            }
        }
    }
}

impl Run {
    /// The push the run queues, when its mutation is replicated: what it names beside what the
    /// store derives from the commit (its bases, the fields its images' records change), and of
    /// `effects`, the jobs and files it made and the revision checkpoints it takes.
    #[inline(never)]
    fn envelope(
        &mut self,
        effects: &mut RunEffects,
        inserts: Vec<crate::push::Insert>,
        after_images: Vec<crate::push::Image>,
        after_images_commit_ts: bool,
    ) -> Option<CommitPush> {
        let push = self.push.as_ref()?;
        let args = self.args.take()?;
        let local_schedules = effects
            .schedules
            .iter()
            .map(|job| job.job_id.clone())
            .collect();
        let uploads = effects.uploads;
        let RunPushed {
            checkpoints: revision_checkpoints,
            files,
            swaps,
        } = effects
            .pushed
            .take()
            .map_or_else(RunPushed::default, |pushed| *pushed);
        let now_ms = crate::clock::millis(self.time);
        Some(CommitPush {
            mutation_id: push.mutation_id.clone(),
            record: crate::push::Push {
                mutation_id: push.mutation_id.clone(),
                logical_fingerprint: String::new(),
                commit_seq: 0,
                runtime: crate::push::Runtime {
                    schema_hash: push.schema_hash.clone(),
                    module_graph_hash: push.module_graph_hash.clone(),
                    contract_id: crate::CURRENT_WIRE_CONTRACT_ID.to_owned(),
                },
                runtime_at: 0,
                function_name: push.function.clone(),
                args,
                id_paths: push.id_paths.clone(),
                mutation_time: crate::clock::float(now_ms),
                local_schedules,
                inserts,
                counter: 0,
                clock: 0,
                minted: 0,
                fields: Vec::new(),
                held: Vec::new(),
                uploads,
                files,
                after_images,
                unset: Vec::new(),
                revision_checkpoints,
            },
            now_ms,
            author: self.call.as_ref().map(|call| call.owner.clone()),
            after_images_commit_ts,
            handed: push.handed,
            declared: push.declared.clone(),
            framed: None,
            reads: Vec::new(),
            written: crate::types::Writes::default(),
            swaps,
        })
    }
}

impl EmbeddedStore {
    fn run_take(&self) -> Result<Run, StorageError> {
        self.run.lock().take().ok_or_else(no_run)
    }
}

impl Txn<'_> {
    /// docs/spec/fields/log.yaml, Reads: of the rows a run's handler `read`, those of tables
    /// holding a held field, but each row the run inserted, which no record before it names.
    #[inline(never)]
    fn run_reads(
        &self,
        read: &BTreeMap<String, std::collections::BTreeSet<Arc<str>>>,
        inserts: &[crate::push::Insert],
    ) -> Result<Vec<(String, String)>, StorageError> {
        let inserted: FxHashSet<(&str, &str)> = inserts
            .iter()
            .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
            .collect();
        let mut out = Vec::new();
        for (table, ids) in read {
            let runtime = match self.store().runtime(table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            if runtime.def.placement != TablePlacement::Replicated
                || !runtime.kinds.iter().any(super::held::holds)
            {
                continue;
            }
            out.extend(
                ids.iter()
                    .filter(|id| !inserted.contains(&(table.as_str(), &***id)))
                    .map(|id| (table.clone(), id.to_string())),
            );
        }
        Ok(out)
    }

    pub(super) fn run_start(&self, start: RunStart) -> Result<RunStarted, StorageError> {
        if self.store().run.lock().is_some() {
            return Err(open_run());
        }
        let time = self.store().clock.lock().reading.wall_ms();
        let receipt = match &start.call {
            Some(call) if call.carried => self.mutation_record(&call.owner, &call.mutation_id)?,
            _ => None,
        };
        if receipt.is_none() {
            let session = match start.push {
                Some(_) => self.session_member()?,
                None => None,
            };
            let spare = std::mem::take(&mut *self.store().spare.lock());
            *self.store().run.lock() = Some(Run::new(start, time, session, spare));
            self.store().gate().write();
        }
        Ok(RunStarted { time, receipt })
    }

    /// Runs `work` on the open run.
    fn with_run<T>(
        &self,
        work: &mut dyn FnMut(&mut Run) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut run = self.store().run.lock();
        work(run.as_mut().ok_or_else(no_run)?)
    }

    /// What the run staged of `table`.
    pub(super) fn run_overlay(&self, table: &str) -> Result<crate::types::Overlay, StorageError> {
        self.with_run(&mut |run| {
            let mut overlay = crate::types::Overlay::default();
            for touched in &run.rows {
                if touched.table != table {
                    continue;
                }
                if !touched.fresh {
                    overlay.shadowed.push(touched.id.clone());
                }
                match &touched.change {
                    Change::Written(write) => overlay.rows.push(crate::types::OverlayRow {
                        id: touched.id.clone(),
                        creation_time: write.creation_time,
                        fields: write.data.clone(),
                    }),
                    Change::Deleted => overlay.deleted.push(touched.id.clone()),
                }
            }
            Ok(overlay)
        })
    }

    pub(super) fn run_delta(&self, table: &str) -> Result<i64, StorageError> {
        self.with_run(&mut |run| Ok(run.delta.get(table).copied().unwrap_or(0)))
    }

    pub(super) fn run_minted(&self, table: &str, id: &str) -> bool {
        self.store()
            .run
            .lock()
            .as_ref()
            .is_some_and(|run| run.mapped.contains(&key(table, id)))
    }

    pub(super) fn run_mark(&self) -> Result<u32, StorageError> {
        self.with_run(&mut |run| Ok(run.mark()))
    }

    pub(super) fn run_release(&self, mark: u32) -> Result<(), StorageError> {
        self.with_run(&mut |run| {
            run.release(mark);
            Ok(())
        })
    }

    pub(super) fn run_rewind(&self, mark: u32) -> Result<(), StorageError> {
        self.with_run(&mut |run| {
            run.rewind(mark);
            Ok(())
        })
    }

    /// The length of `table`'s hosted ids, read once a run.
    fn run_hosted(
        &self,
        run: &mut Run,
        def: &crate::types::TableDef,
    ) -> Result<usize, StorageError> {
        if def.placement != TablePlacement::Replicated {
            return Ok(Limits::SHORTEST_ID);
        }
        if let Some(&length) = run.hosted.get(&def.name) {
            return Ok(length);
        }
        let length = self.hosted_length(&def.name)?;
        run.hosted.insert(def.name.clone(), length);
        Ok(length)
    }

    /// The row `id` of `table` as the run's handler reads it, and its size as Convex counts the
    /// document.
    pub(super) fn run_read(&self, table: &str, id: &str) -> Result<Option<RunRow>, StorageError> {
        let runtime = self.store().runtime(table)?;
        let mut run = self.store().run.lock();
        let run = run.as_mut().ok_or_else(no_run)?;
        let hosted = self.run_hosted(run, &runtime.def)?;
        let data = &runtime.layout.data;
        let (row, size) = if let Some(touched) = run.touched(table, id) {
            let Change::Written(write) = &touched.change else {
                return Ok(None);
            };
            Data::object_in(
                id,
                write.creation_time,
                &encode_without(&write.data, &[]),
                &[],
            )?
        } else {
            let Some(doc) = self.documents(&runtime, |documents| documents.read(id))? else {
                return Ok(None);
            };
            data.object(id, doc.creation_time(), doc.data(), &[])?
        };
        Ok(Some(RunRow {
            row,
            size: DocumentSize::sized(size, hosted),
        }))
    }

    /// The plain fields of the row a write of `id` stands on, its creation time, and its size as
    /// Convex counts the document: the run's staged row or the stored one; `None` when neither
    /// holds it.
    fn run_current<'r>(
        &self,
        run: &'r Run,
        runtime: &TableRuntime,
        id: &str,
    ) -> Result<Option<(Cow<'r, Object>, f64)>, StorageError> {
        if let Some(touched) = run.touched(&runtime.def.name, id) {
            return Ok(touched
                .write()
                .map(|write| (Cow::Borrowed(&write.data), write.creation_time)));
        }
        let Some(doc) = self.documents(runtime, |documents| documents.read(id))? else {
            return Ok(None);
        };
        let fields = runtime.layout.data.decode(doc.data())?;
        Ok(Some((Cow::Owned(fields), doc.creation_time())))
    }

    /// Stages one write of the run's handler, its value encoded as `value`, unless it costs more
    /// than `room` leaves: the meter refuses that write, so it stages nothing.
    #[inline(never)]
    pub(super) fn run_write(
        &self,
        write: &RunWrite,
        room: RunRoom,
        value: &[u8],
    ) -> Result<RunWritten, StorageError> {
        let (RunWrite::Insert { table, id, root }
        | RunWrite::Patch {
            table, id, root, ..
        }
        | RunWrite::Replace {
            table, id, root, ..
        }
        | RunWrite::Delete { table, id, root }) = write;
        let runtime = self.store().runtime(table)?;
        let mut run = self.store().run.lock();
        let run = run.as_mut().ok_or_else(no_run)?;
        let target = Target {
            hosted: self.run_hosted(run, &runtime.def)?,
            table,
            id,
            root: *root,
            runtime: &runtime,
            room,
        };
        let written = match write {
            RunWrite::Insert { .. } => {
                let fields = decode(value, &mut self.store().names.lock())?;
                self.run_insert(run, &target, fields)
            }
            RunWrite::Patch { unset, time, .. } => {
                let fields = decode(value, &mut self.store().names.lock())?;
                self.run_patch(run, &target, unset, *time, fields)
            }
            RunWrite::Replace { time, .. } => {
                let fields = decode(value, &mut self.store().names.lock())?;
                self.run_replace(run, &target, *time, fields)
            }
            RunWrite::Delete { .. } => self.run_delete(run, &target),
        }?;
        if !run.orders.is_empty()
            && let Some(index) = run.place(table, id)
        {
            run.reorder(index);
        }
        Ok(written)
    }

    #[inline(never)]
    fn run_insert(
        &self,
        run: &mut Run,
        target: &Target<'_>,
        fields: Object,
    ) -> Result<RunWritten, StorageError> {
        let def = &target.runtime.def;
        initial(target.runtime, &fields)?;
        let clock = self.store().clock.lock().next();
        let creation_time = run.creation(clock);
        let written = top(def, &fields);
        let merged = placed(target.runtime, &written);
        let (fields, size) = stage_check(target.runtime, fields, target.hosted, &self.numbers())?;
        if size > target.room.written {
            return Ok(RunWritten {
                read: 0,
                written: size,
                merged,
                presence: false,
            });
        }
        let before = run
            .touched(target.table, target.id)
            .map_or_default(contribution);
        let index = run.touch(
            target.table,
            target.id,
            target.root,
            Change::Written(Staged {
                data: fields,
                written,
                cleared: Vec::new(),
                creation_time,
                merge_only: false,
                data_only: false,
            }),
        );
        run.rows[index].fresh = true;
        run.masked(index, Set::Whole(Vec::new()));
        shift(&mut run.delta, target.table, before, 1);
        if !run.device {
            let time = crate::clock::millis(creation_time);
            run.map(IdMap {
                table: target.table.to_owned(),
                local_id: target.id.to_owned(),
                mapping: IdMappingContent::Local,
                created_time: time,
                updated_time: time,
            });
        }
        Ok(RunWritten {
            read: 0,
            written: size,
            merged,
            presence: false,
        })
    }

    #[inline(never)]
    fn run_patch(
        &self,
        run: &mut Run,
        target: &Target<'_>,
        unset: &[String],
        time: Option<f64>,
        partial: Object,
    ) -> Result<RunWritten, StorageError> {
        let (table, id) = (target.table, target.id);
        let Some((current, creation_time)) = self.run_current(run, target.runtime, id)? else {
            return Err(refused(format!("Update on nonexistent document ID {id}")));
        };
        let read = DocumentSize::fields(&current, target.hosted);
        same_time("patch", time, creation_time)?;
        let names: Vec<String> = partial
            .keys()
            .map(str::to_owned)
            .chain(unset.iter().cloned())
            .collect();
        let keys: Vec<&str> = names.iter().map(String::as_str).collect();
        let written = collaborative(target.runtime, &keys, &partial, &self.numbers())?;
        let merge_only = !written.is_empty() && written.len() == keys.len();
        let touched = run.touched(table, id);
        let fresh = touched.is_some_and(|row| row.fresh);
        let previous = touched.and_then(Touched::write);
        let mask = match (&run.push, run.mask(table, id)) {
            (None, _) => Set::Untracked,
            (Some(_), Some(earlier)) => earlier.patched(&keys, unset),
            (Some(_), None) => Set::Fields(keys.iter().map(|key| Arc::from(*key)).collect()),
        };
        let bases = run.unbased(
            (table, id),
            (fresh, &target.runtime.merged),
            &mut keys.iter().copied(),
            &current,
        );
        // The collaborative fields the row holds written: an earlier write's, unless this one sets
        // or unsets them, and this one's.
        let mut carried: Vec<Arc<str>> =
            previous.map_or_else(Vec::new, |previous| previous.written.clone());
        let partial_set: Vec<Arc<str>> = written
            .iter()
            .filter(|field| partial.contains_key(field))
            .cloned()
            .collect();
        for field in &written {
            if partial.contains_key(field) {
                if !carried.contains(field) {
                    carried.push(Arc::clone(field));
                }
            } else {
                carried.retain(|held| held != field);
            }
        }
        let stored = !fresh && previous.is_none_or(|previous| previous.data_only);
        let merge_only = merge_only && previous.is_none_or(|previous| previous.merge_only);
        let set = placed(target.runtime, &written);
        let presence = presence(target.runtime, &written, &partial, &current);
        let def = &target.runtime.def;
        let before = if def.placement != TablePlacement::Device && stored {
            Some(Columns::of(def, &keys, &current))
        } else {
            None
        };
        let mut merged = current.into_owned();
        for (name, value) in partial {
            merged.insert(name, value);
        }
        for name in unset {
            merged.remove(name);
        }
        let mut cleared: Vec<Arc<str>> =
            previous.map_or_else(Vec::new, |previous| previous.cleared.clone());
        for field in &written {
            cleared.retain(|held| held != field);
            if !partial_set.contains(field) && !fresh {
                cleared.push(Arc::clone(field));
            }
        }
        let (merged, size) = stage_check(target.runtime, merged, target.hosted, &self.numbers())?;
        let answer = RunWritten {
            read,
            written: size,
            merged: set,
            presence,
        };
        if read > target.room.read || size > target.room.written {
            return Ok(answer);
        }
        let data_only = match before {
            Some(before) => before.kept(def, &merged),
            None => false,
        };
        let index = run.touch(
            table,
            id,
            target.root,
            Change::Written(Staged {
                data: merged,
                written: carried,
                cleared,
                creation_time,
                merge_only,
                data_only,
            }),
        );
        run.masked(index, mask);
        run.based(index, bases);
        Ok(answer)
    }

    #[inline(never)]
    fn run_replace(
        &self,
        run: &mut Run,
        target: &Target<'_>,
        time: Option<f64>,
        replaced: Object,
    ) -> Result<RunWritten, StorageError> {
        let (table, id, def) = (target.table, target.id, &target.runtime.def);
        let Some((current, creation_time)) = self.run_current(run, target.runtime, id)? else {
            return Err(refused(format!("Replace on nonexistent document ID {id}")));
        };
        let read = DocumentSize::fields(&current, target.hosted);
        same_time("replace", time, creation_time)?;
        let mut cleared = Vec::new();
        for merge in &def.merge_fields {
            if replaced.contains_key(&merge.field) {
                continue;
            }
            if !merge.optional {
                return Err(refused(format!(
                    "replace names every required collaborative field; {}.{} is missing",
                    def.name, merge.field
                )));
            }
            cleared.push(Arc::from(merge.field.as_str()));
        }
        let fresh = run.touched(table, id).is_some_and(|row| row.fresh);
        let bases = run.unbased(
            (table, id),
            (fresh, &target.runtime.merged),
            &mut current.keys().chain(replaced.keys()),
            &current,
        );
        let set = if run.push.is_some() {
            let mut removed: Vec<Arc<str>> = current
                .keys()
                .filter(|name| !replaced.contains_key(name))
                .map(Arc::from)
                .collect();
            if let Some(Set::Whole(earlier)) = run.mask(table, id) {
                for field in earlier {
                    if !replaced.contains_key(field) && !removed.contains(field) {
                        removed.push(Arc::clone(field));
                    }
                }
            }
            Set::Whole(removed)
        } else {
            Set::Untracked
        };
        let keys: Vec<&str> = replaced.keys().collect();
        let written = collaborative(target.runtime, &keys, &replaced, &self.numbers())?;
        let merged = placed(target.runtime, &written);
        if fresh {
            cleared.clear();
        }
        let (replaced, size) =
            stage_check(target.runtime, replaced, target.hosted, &self.numbers())?;
        let answer = RunWritten {
            read,
            written: size,
            merged,
            presence: false,
        };
        if read > target.room.read || size > target.room.written {
            return Ok(answer);
        }
        let index = run.touch(
            table,
            id,
            target.root,
            Change::Written(Staged {
                data: replaced,
                written,
                cleared,
                creation_time,
                merge_only: false,
                data_only: false,
            }),
        );
        run.masked(index, set);
        run.based(index, bases);
        Ok(answer)
    }

    #[inline(never)]
    fn run_delete(&self, run: &mut Run, target: &Target<'_>) -> Result<RunWritten, StorageError> {
        let (table, id) = (target.table, target.id);
        let Some((current, creation_time)) = self.run_current(run, target.runtime, id)? else {
            return Err(refused(format!("Delete on nonexistent document ID {id}")));
        };
        let read = DocumentSize::fields(&current, target.hosted);
        let answer = RunWritten {
            read,
            written: 0,
            merged: Vec::new(),
            presence: false,
        };
        if read > target.room.read {
            return Ok(answer);
        }
        let held = if run.device {
            None
        } else {
            self.id_read(table, id)?
        };
        let before = run.touched(table, id).map_or_default(contribution);
        let index = run.touch(table, id, target.root, Change::Deleted);
        let after = contribution(&run.rows[index]);
        shift(&mut run.delta, table, before, after);
        if !run.device {
            let (convex_id, created_time) = match held {
                Some(held) => (
                    held.mapping.convex_id().map(str::to_owned),
                    held.created_time,
                ),
                None => (None, crate::clock::millis(creation_time)),
            };
            let now = self.store().clock.lock().next();
            run.map(IdMap {
                table: table.to_owned(),
                local_id: id.to_owned(),
                mapping: IdMappingContent::Deleted { convex_id },
                created_time,
                updated_time: crate::clock::millis(now),
            });
        }
        Ok(answer)
    }

    /// Ends the open run: a handler that returned commits what it staged, with its push and its
    /// receipt; one that threw commits nothing. Either way the run's hold on the gate ends.
    pub(super) fn run_finish(
        &self,
        finish: RunFinish,
        project: &mut crate::room::Projector<'_>,
    ) -> Result<RunFinished, StorageError> {
        let mut run = self.store().run_take()?;
        let finished = match finish {
            RunFinish::Threw => Ok(RunFinished::default()),
            RunFinish::Returned {
                result,
                commit_ts,
                effects,
                changes,
            } => self.run_stage(&effects.files).and_then(|stages| {
                let committed = self.atomic(|| {
                    self.run_commit(
                        &mut run,
                        (result, commit_ts),
                        effects,
                        (changes, project),
                        &stages,
                    )
                });
                for stage in stages {
                    if committed.is_ok() {
                        self.stage_forget(stage);
                    } else {
                        self.stage_discard(stage);
                    }
                }
                committed.map(|mut finished| {
                    finished.maintenance = self.maintenance_owed();
                    finished
                })
            }),
        };
        *self.store().spare.lock() = run.spare();
        self.store().gate().delete();
        finished
    }

    /// Streams the bytes of each file the run stored into a stage of its own, which its commit
    /// publishes; a failure drops the stages opened so far.
    fn run_stage(
        &self,
        files: &[(crate::types::FileMetadata, Vec<u8>)],
    ) -> Result<Vec<u64>, StorageError> {
        let mut stages = Vec::with_capacity(files.len());
        for (_, bytes) in files {
            let opened = self.stage_open().and_then(|stage| {
                stages.push(stage);
                self.stage_append(stage, bytes)
            });
            if let Err(error) = opened {
                for stage in stages {
                    self.stage_discard(stage);
                }
                return Err(error);
            }
        }
        Ok(stages)
    }

    fn run_commit(
        &self,
        run: &mut Run,
        (result, result_commit_ts): (Option<Value>, bool),
        mut effects: RunEffects,
        (changes, project): (bool, &mut crate::room::Projector<'_>),
        stages: &[u64],
    ) -> Result<RunFinished, StorageError> {
        let Built {
            mut batch,
            images,
            inserts,
            mut changed,
            framed,
            written,
            pending,
            images_pending,
        } = self.run_batch(run, changes)?;
        batch.id_mappings = std::mem::take(&mut run.mappings);
        run.spent();
        let mut push = run.envelope(&mut effects, inserts, images, images_pending);
        let mut queued = None;
        if let Some(push) = push.as_mut() {
            push.reads = self.run_reads(&effects.read, &push.record.inserts)?;
            if self.rooms_rowed()? {
                push.written = written.clone();
            }
            queued = Some((push.mutation_id.clone(), written));
        }
        if let (Some(push), Some(mut framed)) = (push.as_mut(), framed) {
            framed.frame.needs = self.session_needs(framed.frame.author, &effects.read)?;
            push.framed = Some(Box::new(framed));
        }
        batch.schedules = effects.schedules;
        batch.cancels = effects.cancels;
        batch.completes = effects.completes;
        batch.file_deletes = effects.file_deletes;
        batch.files_stored = !effects.files.is_empty();
        for (stage, (metadata, _)) in stages.iter().zip(&effects.files) {
            self.file_store(*stage, metadata)?;
        }
        let mutation = match (run.call.take(), result) {
            (Some(call), Some(result)) => CommitMutation::Terminal {
                owner: call.owner,
                mutation_id: call.mutation_id,
                result,
            },
            _ => CommitMutation::None,
        };
        let terminal = matches!(mutation, CommitMutation::Terminal { .. });
        let options = CommitOptions {
            source: if run.device {
                CommitSource::Device
            } else {
                CommitSource::Local
            },
            mutation,
            push,
            changes: CommitChanges::Omit,
            commit_ts: pending || result_commit_ts,
            mutation_result_commit_ts: result_commit_ts && terminal,
        };
        let changed_tables = batch.tables();
        let commit = self.commit_batch(&mut batch, options)?;
        run.doc_writes = std::mem::take(&mut batch.doc_writes);
        if let Some(timestamp) = commit.commit_ts {
            for change in &mut changed {
                if let Some(row) = &mut change.row {
                    Data::resolve_commit_ts(row, timestamp);
                }
            }
        }
        if let Some((mutation, written)) = queued {
            project(&crate::room::Event::new(self), &mutation, written)?;
        }
        Ok(RunFinished {
            #[cfg(feature = "counters")]
            commit_seq: commit.commit_seq,
            commit_ts: commit.commit_ts,
            changes: changed,
            changed_tables,
            maintenance: 0,
        })
    }

    /// The batch the run's rows commit as, with what its push and its answer name of them; the
    /// run's rows move into it.
    #[inline(never)]
    fn run_batch(&self, run: &mut Run, changes: bool) -> Result<Built, StorageError> {
        let pushed = run.push.is_some();
        let mut built = Built {
            framed: run
                .session
                .filter(|_| pushed)
                .map(|me| crate::types::Framed {
                    frame: crate::push::Frame {
                        author: me,
                        draw: 0,
                        counter: 0,
                        push: 0,
                        stamp: 0,
                        needs: Vec::new(),
                        inserts: Vec::new(),
                        fields: Vec::new(),
                        held: Vec::new(),
                        writer: None,
                        succeeds: None,
                        images: Vec::new(),
                        unset: Vec::new(),
                    },
                    before: Vec::new(),
                }),
            ..Built::default()
        };
        built.batch.doc_writes = std::mem::take(&mut run.doc_writes);
        let mut edited: FxHashMap<String, Vec<String>> = FxHashMap::default();
        let mut deleted = Vec::new();
        let (masks, bases) = (&run.masks, &mut run.bases);
        for (index, row) in run.rows.drain(..).enumerate() {
            let runtime = self.store().runtime(&row.table)?;
            if row.fresh && !run.device {
                built.batch.fresh_ids.push(RowKey {
                    table: row.table.clone(),
                    document_id: row.id.clone(),
                });
                if row.root {
                    built.inserts.push(crate::push::Insert {
                        table: row.table.clone(),
                        local_id: row.id.clone(),
                    });
                }
            }
            let write = match row.change {
                Change::Written(write) => write,
                Change::Deleted => {
                    built.batch.deletes.push(DeleteIn {
                        table: row.table.clone(),
                        id: row.id.clone(),
                    });
                    if changes {
                        built.changed.push(RunChange {
                            op: RowChangeOp::Delete,
                            table: row.table.clone(),
                            id: row.id.clone(),
                            row: None,
                            fields: None,
                        });
                    }
                    if row.root && pushed {
                        deleted.push(crate::push::Image::Deleted {
                            table: row.table,
                            row_id: row.id,
                        });
                    }
                    continue;
                }
            };
            if changes {
                edited.entry(key(&row.table, &row.id)).or_default().extend(
                    write
                        .written
                        .iter()
                        .chain(&write.cleared)
                        .map(std::string::ToString::to_string),
                );
            }
            let edited = changes.then_some(&mut edited);
            let set = (masks.get(index), bases.get_mut(index).map(std::mem::take));
            let creation_time = write.creation_time;
            let spot = Spot::new(&row.table, &row.id, row.root, row.fresh);
            let data = self.run_staged(spot, (write, set), &runtime, pushed, edited, &mut built)?;
            built.batch.doc_writes.push(DocWrite {
                table: row.table,
                id: row.id,
                data: Cow::Owned(data),
                creation_time,
                insert: row.fresh,
            });
        }
        if let Some(framed) = &mut built.framed {
            framed.frame.images.extend(deleted.iter().cloned());
            framed.before.resize(framed.frame.images.len(), None);
        }
        built.written.images.extend(deleted.iter().cloned());
        built.images.append(&mut deleted);
        Ok(built)
    }

    /// What a row the run left written adds to its commit's batch, its push (when `pushed`) and,
    /// when the commit answers its changes, its answer: `edited` holds the collaborative fields
    /// each row's patches wrote. An inserted row's collaborative values move into its field writes,
    /// and its plain fields move into its image, or its change when no image is pushed.
    #[inline(never)]
    fn run_staged(
        &self,
        row: Spot<'_>,
        (write, (mask, bases)): (Staged, (Option<&Set>, Option<Object>)),
        runtime: &TableRuntime,
        pushed: bool,
        edited: Option<&mut FxHashMap<String, Vec<String>>>,
        built: &mut Built,
    ) -> Result<Vec<u8>, StorageError> {
        let data = encode_without(&write.data, &[]);
        if Value::pending(&data).map_err(crate::data::refused)? {
            built
                .batch
                .commit_ts_doc_writes
                .push(built.batch.doc_writes.len());
            built.pending = true;
            built.images_pending |= row.root;
        }
        let at = || RowKey {
            table: row.table.to_owned(),
            document_id: row.id.to_owned(),
        };
        if write.data_only {
            built.batch.data_only_ids.push(at());
        }
        self.run_fields(row, &write, runtime, built)?;
        let imaged = row.root && pushed;
        if !imaged && edited.is_none() {
            return Ok(data);
        }
        if imaged
            && let Some((value, unset)) =
                mask.and_then(|mask| mask.image(&write.data, &runtime.merged))
        {
            let image = |value| crate::push::Image::Value {
                table: row.table.to_owned(),
                row_id: row.id.to_owned(),
                value: Value::Object(value),
                collaborative: Vec::new(),
                creation_time: write.creation_time,
            };
            let unsets = |images: &[crate::push::Image]| crate::push::Unset {
                image: u32::try_from(images.len()).unwrap_or(u32::MAX),
                fields: unset.clone(),
            };
            if let Some(crate::types::Framed { frame, before }) = &mut built.framed {
                if !unset.is_empty() {
                    frame.unset.push(unsets(&frame.images));
                }
                if row.fresh {
                    frame.inserts.push(crate::push::Insert {
                        table: row.table.to_owned(),
                        local_id: row.id.to_owned(),
                    });
                }
                before.push((!row.fresh).then(|| bases.unwrap_or_default()));
                frame.images.push(image(value.clone()));
            }
            let written = &mut built.written;
            if !unset.is_empty() {
                written.unset.push(unsets(&written.images));
            }
            written.images.push(image(value));
        }
        let Staged {
            data: mut plain,
            creation_time,
            merge_only,
            ..
        } = write;
        for merged in &runtime.merged {
            plain.remove(merged);
        }
        if let Some(edited) = edited {
            let mut after = if imaged {
                plain.clone()
            } else {
                std::mem::take(&mut plain)
            };
            after.insert("_id", Value::String(row.id.to_owned()));
            after.insert("_creationTime", Value::Float64(creation_time));
            built.changed.push(RunChange {
                op: RowChangeOp::Write,
                table: row.table.to_owned(),
                id: row.id.to_owned(),
                row: Some(Value::Object(after)),
                fields: merge_only
                    .then(|| edited.remove(&key(row.table, row.id)).unwrap_or_default()),
            });
        }
        if imaged {
            built.images.push(crate::push::Image::Value {
                table: row.table.to_owned(),
                row_id: row.id.to_owned(),
                value: Value::Object(plain),
                collaborative: Vec::new(),
                creation_time,
            });
        }
        Ok(data)
    }

    /// The field writes a row's collaborative fields add to its commit's batch: each field its
    /// patches wrote or cleared, and each an inserted row carries.
    fn run_fields(
        &self,
        row: Spot<'_>,
        write: &Staged,
        runtime: &TableRuntime,
        built: &mut Built,
    ) -> Result<(), StorageError> {
        for field in &runtime.def.merge_fields {
            let name = field.field.as_str();
            let (written, cleared) = (
                write.written.iter().any(|held| &**held == name),
                write.cleared.iter().any(|held| &**held == name),
            );
            if !(written || cleared || (row.fresh && write.data.contains_key(name))) {
                continue;
            }
            let value = write.data.get(name).cloned().unwrap_or(Value::Null);
            built.batch.field_writes.push(FieldWrite {
                row: RowKey {
                    table: row.table.to_owned(),
                    document_id: row.id.to_owned(),
                },
                field: field.field.clone(),
                value: self.lineage(runtime, name, value)?,
            });
        }
        Ok(())
    }

    /// `value`, a collaborative value of `field` as this replica renders it, with each id its
    /// validator declares named by its lineage id: a row filed under its hosted id that another
    /// replica inserted offline by the id that replica minted, any other by the id this replica
    /// holds it under (docs/spec/fields/lineage.yaml, Row); a held field's as it is, which its
    /// commit names as its view does (docs/spec/fields/lineage.yaml, Held).
    pub(super) fn lineage(
        &self,
        runtime: &TableRuntime,
        field: &str,
        mut value: Value,
    ) -> Result<Value, StorageError> {
        let held = runtime
            .def
            .merge_fields
            .iter()
            .position(|merged| merged.field == field)
            .and_then(|at| runtime.kinds.get(at))
            .is_some_and(super::held::holds);
        let walk = runtime.walk.as_ref().filter(|_| !held);
        let Some(walk) = walk.and_then(|walk| walk.field(field)) else {
            return Ok(value);
        };
        walk.rewrite(&mut value, &mut |tables, id| {
            if value::Hosted::decode(id).is_none() {
                return Ok(None);
            }
            for table in tables {
                if let Some(lineage) = self.lineage_read(table, id)? {
                    return Ok(Some(lineage));
                }
            }
            Ok(None)
        })?;
        Ok(value)
    }
}

/// The object a write's value encodes.
fn decode(value: &[u8], names: &mut Names) -> Result<Object, StorageError> {
    match Value::decode_with(value, names).map_err(crate::data::refused)? {
        Value::Object(fields) => Ok(fields),
        _ => Err(not_object()),
    }
}

/// The top-level collaborative fields `fields` holds.
fn top(def: &crate::types::TableDef, fields: &Object) -> Vec<Arc<str>> {
    fields
        .entries()
        .filter(|(name, _)| def.merge_fields.iter().any(|field| *field.field == ***name))
        .map(|(name, _)| Arc::clone(name))
        .collect()
}

/// Each of `fields` with the lists and trees its kind declares and whether it is held: what a
/// replay's join stores of it (`server/run.ts`).
fn placed(runtime: &TableRuntime, fields: &[Arc<str>]) -> Vec<RunMerged> {
    fields
        .iter()
        .map(|field| {
            let kind = runtime
                .def
                .merge_fields
                .iter()
                .position(|held| *held.field == **field)
                .and_then(|at| runtime.kinds.get(at));
            let containers = kind.map_or_default(sequence::Kind::containers);
            let held = kind.is_some_and(super::held::holds);
            RunMerged {
                field: Arc::clone(field),
                containers,
                held,
                keyed: kind.is_some_and(|kind| {
                    matches!(
                        sequence::chunk::fold::Content::of(kind),
                        Ok(sequence::chunk::fold::Content::Keyed)
                    )
                }),
            }
        })
        .collect()
}

/// docs/spec/fields/log.yaml, Removed: whether a patch setting `partial` of the collaborative
/// fields `written` moves a held field's key on the row `current`: it unsets one the row holds, or
/// sets one the row lacks to its kind's empty value.
fn presence(
    runtime: &TableRuntime,
    written: &[Arc<str>],
    partial: &Object,
    current: &Object,
) -> bool {
    written.iter().any(|field| {
        let Some(kind) = runtime
            .def
            .merge_fields
            .iter()
            .position(|held| *held.field == **field)
            .and_then(|at| runtime.kinds.get(at))
            .filter(|kind| super::held::holds(kind))
        else {
            return false;
        };
        match partial.get(field) {
            None => current.contains_key(field),
            Some(value) => !current.contains_key(field) && kind.empty().as_ref() == Some(value),
        }
    })
}

/// Refuses a write naming a `_creationTime` other than its row's.
fn same_time(method: &str, time: Option<f64>, held: f64) -> Result<(), StorageError> {
    match time {
        Some(time) if time.to_bits() != held.to_bits() => Err(refused(format!(
            "{method}: \"_creationTime\" does not match the stored document"
        ))),
        _ => Ok(()),
    }
}

/// The collaborative fields a patch or replace naming `keys` writes, each a top-level one: a key
/// above a collaborative field nested in it is refused, and a set's members are held to its
/// member validator, as the deployment holds them.
fn collaborative(
    runtime: &TableRuntime,
    keys: &[&str],
    value: &Object,
    numbers: &dyn Fn(&str) -> Option<u32>,
) -> Result<Vec<Arc<str>>, StorageError> {
    let mut written = Vec::new();
    for key in keys {
        let mut nested = None;
        let mut exact = None;
        for (index, field) in runtime.def.merge_fields.iter().enumerate() {
            if field.field == *key {
                exact = Some(index);
                break;
            }
            if nested.is_none()
                && field
                    .field
                    .strip_prefix(key)
                    .is_some_and(|rest| rest.starts_with('.'))
            {
                nested = Some(field);
            }
        }
        let Some(index) = exact else {
            if let Some(field) = nested {
                return Err(refused(format!(
                    "{}.{} is written by its own path",
                    runtime.def.name, field.field
                )));
            }
            continue;
        };
        let field = &runtime.def.merge_fields[index];
        written.push(Arc::from(*key));
        if field.kind != MergeFieldKind::Set {
            continue;
        }
        let (Some(Value::Array(members)), Some(Some(member))) =
            (value.get(key), runtime.members.get(index))
        else {
            continue;
        };
        if members
            .iter()
            .any(|entry| member.refusal(entry, "value", numbers).is_some())
        {
            return Err(refused(format!(
                "{}.{key} holds a member its set's validator refuses",
                runtime.def.name
            )));
        }
    }
    Ok(written)
}

/// Refuses an inserted row's initial value of a collaborative field its kind cannot start from.
fn initial(runtime: &TableRuntime, fields: &Object) -> Result<(), StorageError> {
    for meta in &runtime.def.merge_fields {
        let Some(initial) = fields.get(&meta.field) else {
            continue;
        };
        let wrong = match meta.kind {
            MergeFieldKind::Count => {
                (!matches!(initial, Value::Float64(number) if number.is_finite()))
                    .then_some("initial count must be a finite number")
            }
            MergeFieldKind::Rich => (!matches!(
                initial.get("marks"),
                Some(Value::Array(marks)) if marks.is_empty()
            ))
            .then_some("initial rich text carries no marks; mark it in a later mutation"),
            MergeFieldKind::Object => {
                (!matches!(initial, Value::Object(_))).then_some("initial object must be an object")
            }
            MergeFieldKind::List => {
                (!matches!(initial, Value::Array(_))).then_some("initial list must be an array")
            }
            MergeFieldKind::Tree => {
                (!matches!(initial, Value::Array(_))).then_some("initial tree must be an array")
            }
            MergeFieldKind::Text | MergeFieldKind::Set => None,
        };
        if let Some(what) = wrong {
            return Err(refused(format!(
                "insert: {}.{} {what}",
                runtime.def.name, meta.field
            )));
        }
    }
    Ok(())
}

/// Checks the row a write leaves as Convex checks a document, and answers it with its size: its
/// fields with `_id` and `_creationTime` at most 1,024, nested at most 16 levels, held to the
/// table's validator, and no larger than a document.
fn stage_check(
    runtime: &TableRuntime,
    fields: Object,
    hosted: usize,
    numbers: &dyn Fn(&str) -> Option<u32>,
) -> Result<(Object, usize), StorageError> {
    if fields.len() + 2 > Limits::OBJECT_FIELDS {
        return Err(exceeded(format!(
            "Object has too many fields ({} > maximum number {})",
            Limits::OBJECT_FIELDS + 1,
            Limits::OBJECT_FIELDS
        )));
    }
    let row = Value::Object(fields);
    if let Some(nested) = DocumentSize::nested(row.nesting()) {
        return Err(exceeded(nested));
    }
    if let Some(validator) = &runtime.validator
        && let Some(refusal) = validator.refusal(&row, &runtime.def.name, numbers)
    {
        return Err(refused(refusal));
    }
    let Value::Object(fields) = row else {
        return Err(not_object());
    };
    let size = DocumentSize::fields(&fields, hosted);
    if let Some(refusal) = value::Large::refusal(size) {
        return Err(exceeded(refusal));
    }
    Ok((fields, size))
}

/// The indexed columns of a row before a patch: `None` when the patch names none of them, else
/// each column's encoded value. A row's columns are scalars, so they cost no more than its keys.
struct Columns(Option<Vec<Option<Vec<u8>>>>);

impl Columns {
    fn of(def: &crate::types::TableDef, keys: &[&str], row: &Object) -> Self {
        let touched = def.columns.iter().any(|column| {
            let field = column.field.as_deref().unwrap_or(&column.name);
            keys.contains(&Data::head(field))
        });
        Self(touched.then(|| {
            def.columns
                .iter()
                .map(|column| column_encoded(row, column.field.as_deref().unwrap_or(&column.name)))
                .collect()
        }))
    }

    /// Whether `merged` holds every column as the row held it before.
    fn kept(self, def: &crate::types::TableDef, merged: &Object) -> bool {
        let Some(before) = self.0 else {
            return true;
        };
        def.columns.iter().zip(before).all(|(column, before)| {
            column_encoded(merged, column.field.as_deref().unwrap_or(&column.name)) == before
        })
    }
}

fn column_encoded(row: &Object, field: &str) -> Option<Vec<u8>> {
    at_path(row, field).map(Value::encode)
}
