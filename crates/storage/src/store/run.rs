//! docs/spec/search/consistency.yaml, Queue

pub(crate) mod view;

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
use crate::data::{Data, at_path};
use crate::keyspace::documents::Doc;
use crate::query::FieldPath;
use crate::types::EMBEDDED;
use crate::types::{
    CommitChanges, CommitPush, DocumentSize, FieldWrite, MergeFieldKind, RunEdit, RunEffects,
    RunFinish, RunFinished, RunMerged, RunPushed, RunRoom, RunRow, RunStart, RunStarted, RunWrite,
    RunWritten,
};

/// docs/spec/sync/peers.yaml, Effects
#[derive(Clone)]
enum Set {
    Untracked,
    Whole(Vec<Arc<str>>),
    Fields(Vec<Arc<str>>),
}

impl Set {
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

    /// docs/spec/sync/peers.yaml, Departed
    fn sets(&self, field: &dyn Fn(&str) -> bool) -> bool {
        match self {
            Self::Untracked => false,
            Self::Whole(_) => true,
            Self::Fields(names) => names.iter().any(|name| field(name)),
        }
    }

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

#[derive(Clone)]
struct Staged {
    data: Object,
    written: Vec<Arc<str>>,
    cleared: Vec<Arc<str>>,
    creation_time: f64,
    merge_only: bool,
    /// docs/spec/storage/layout.md, Documents
    data_only: Option<Arc<Doc>>,
}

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
    saved: FxHashMap<usize, u32>,
    fence: u32,
}

struct Target<'a> {
    table: &'a str,
    id: &'a str,
    root: bool,
    runtime: &'a TableRuntime,
    hosted: usize,
    room: RunRoom<'a>,
}

#[derive(Default)]
struct Built {
    batch: WriteBatch<'static>,
    images: Vec<crate::push::Image>,
    inserts: Vec<crate::push::Insert>,
    changed: Vec<RunEdit>,
    written: crate::types::Writes,
    pending: bool,
    images_pending: bool,
    stood: super::order::Stood,
}

enum Column {
    Id,
    CreationTime,
    At(Option<FieldPath>),
}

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

/// docs/spec/storage/layout.md, Documents
type Current<'r> = (Cow<'r, Object>, f64, Option<Arc<Doc>>);

enum Undo {
    Row(usize, Touched, Set),
    Added(usize),
    Mapped { key: Option<String> },
}

pub(crate) struct Run {
    device: bool,
    /// docs/spec/queries/watches.yaml, Rebuilt
    known: Option<FxHashSet<Arc<str>>>,
    time: f64,
    creation: Option<u64>,
    args: Option<Value>,
    call: Option<crate::types::RunCall>,
    push: Option<crate::types::RunPush>,
    rows: Vec<Touched>,
    at: HashTable<usize>,
    masks: Vec<Set>,
    mappings: Vec<IdMap>,
    mapped: FxHashSet<String>,
    hosted: FxHashMap<String, usize>,
    journal: Option<Journal>,
    orders: Vec<Ordered>,
    delta: FxHashMap<String, i64>,
    doc_writes: Vec<DocWrite<'static>>,
    /// docs/spec/sync/reclaim.yaml, Fresh
    replica: Option<crate::keyspace::replicas::ReplicaRecord>,
    /// docs/spec/sync/peers.yaml, Waited
    shown: std::collections::BTreeSet<(String, String)>,
}

/// docs/spec/storage/segments.md, Staged
#[derive(Default)]
pub(crate) struct Spare {
    rows: Vec<Touched>,
    at: HashTable<usize>,
    masks: Vec<Set>,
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

pub(super) fn encode_without(fields: &Object, skip: &[Arc<str>]) -> Vec<u8> {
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
    fn new(start: RunStart, time: f64, spare: Spare) -> Self {
        Self {
            device: start.device,
            known: None,
            time,
            creation: None,
            args: start.args,
            call: start.call,
            push: start.push,
            rows: spare.rows,
            masks: spare.masks,
            at: spare.at,
            mappings: Vec::new(),
            mapped: FxHashSet::default(),
            hosted: FxHashMap::default(),
            journal: None,
            orders: Vec::new(),
            delta: spare.delta,
            doc_writes: spare.doc_writes,
            replica: None,
            shown: std::collections::BTreeSet::new(),
        }
    }

    /// docs/spec/storage/segments.md, Staged
    fn spare(mut self) -> Spare {
        lsm::keep(&mut self.rows);
        lsm::keep(&mut self.masks);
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
            delta: self.delta,
            doc_writes: self.doc_writes,
        }
    }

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

    pub(super) fn staged(&self, index: usize) -> Option<(&str, f64, &Object)> {
        let row = self.rows.get(index)?;
        let write = row.write()?;
        Some((&row.id, write.creation_time, &write.data))
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(super) const fn known(&self) -> Option<&FxHashSet<Arc<str>>> {
        self.known.as_ref()
    }

    pub(super) fn stands_in(&self, table: &str, id: &str) -> bool {
        self.touched(table, id).is_some_and(|row| !row.fresh)
    }

    fn place(&self, table: &str, id: &str) -> Option<usize> {
        self.at
            .find(FxBuildHasher.hash_one((table, id)), |&index| {
                self.rows[index].table == table && self.rows[index].id == id
            })
            .copied()
    }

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

    fn spent(&mut self) {
        self.at.clear();
        self.mapped = FxHashSet::default();
        self.journal = None;
        self.orders = Vec::new();
    }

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
    #[inline(never)]
    fn envelope(
        &mut self,
        effects: &mut RunEffects,
        inserts: Vec<crate::push::Insert>,
        after_images: Vec<crate::push::Image>,
        after_images_commit_ts: bool,
    ) -> Option<CommitPush> {
        let push = self.push.as_ref()?;
        let mut args = self.args.take()?;
        for job in &mut effects.schedules {
            job.call = Some(push.mutation_id.clone());
        }
        let local_schedules = effects
            .schedules
            .iter()
            .map(|job| job.job_id.clone())
            .collect();
        let uploads = effects.uploads;
        let RunPushed {
            checkpoints: revision_checkpoints,
            files,
            sealed,
            seals,
            args: sealed_args,
        } = effects
            .pushed
            .take()
            .map_or_else(RunPushed::default, |pushed| *pushed);
        // docs/spec/fields/sealed.yaml, Call
        if let Some(sealed_args) = sealed_args {
            args = sealed_args;
        }
        let now_ms = crate::clock::millis(self.time);
        Some(CommitPush {
            replica: self.replica.take(),
            mutation_id: push.mutation_id.clone(),
            record: crate::push::Push {
                mutation_id: push.mutation_id.clone(),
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
            reads: Vec::new(),
            shown: Vec::new(),
            written: crate::types::Writes::default(),
            sealed,
            seals,
            parked: push.parked,
            under: crate::types::Under::Current,
        })
    }
}

impl EmbeddedStore {
    fn run_take(&self) -> Result<Run, StorageError> {
        self.run.lock().take().ok_or_else(no_run)
    }
}

impl Txn<'_> {
    /// docs/spec/fields/log.yaml, Reads
    #[inline(never)]
    fn run_reads(
        &self,
        read: &BTreeMap<String, std::collections::BTreeSet<Arc<str>>>,
        inserted: &FxHashSet<(&str, &str)>,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let mut out = Vec::new();
        for (table, ids) in read {
            let runtime = match self.store().runtime(table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            if runtime.def.placement != TablePlacement::Replicated || runtime.kinds.is_empty() {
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

    /// docs/spec/sync/peers.yaml, Waited
    #[inline(never)]
    fn run_shown(
        &self,
        run: &mut Run,
        read: &BTreeMap<String, std::collections::BTreeSet<Arc<str>>>,
    ) -> Result<Vec<(String, String)>, StorageError> {
        for (table, ids) in read {
            for id in ids {
                self.run_show(run, table, id)?;
            }
        }
        Ok(std::mem::take(&mut run.shown).into_iter().collect())
    }

    /// docs/spec/sync/peers.yaml, Waited
    fn run_show(&self, run: &mut Run, table: &str, id: &str) -> Result<(), StorageError> {
        if run.push.is_some() && self.origin_standing(table, id)?.foreign() {
            run.shown.insert((table.to_owned(), id.to_owned()));
        }
        Ok(())
    }

    pub(super) fn run_start(&self, start: RunStart) -> Result<RunStarted, StorageError> {
        if self.store().run.lock().is_some() {
            return Err(open_run());
        }
        let time = self.store().clock.lock().reading.wall_ms();
        let laid = start.push.as_ref().filter(|push| push.parked);
        let receipt = match (&start.call, laid) {
            // docs/spec/storage/outbox.md, Parked
            (Some(call), Some(laid)) if call.carried => self.atomic(|| {
                let receipt = self.mutation_record(&call.owner, &call.mutation_id)?;
                if receipt.as_ref().is_some_and(|receipt| {
                    receipt.status == crate::types::MutationStatus::Committed
                }) {
                    self.driver
                        .outbox_stage(crate::outbox::Frame::Settled(laid.mutation_id.clone()))?;
                    // docs/spec/storage/outbox.md, Crossed
                    self.writes()
                        .uncommitted_remove(&self.identity_key.read(), &laid.mutation_id)?;
                }
                Ok(receipt)
            })?,
            (Some(call), None) if call.carried => {
                self.mutation_record(&call.owner, &call.mutation_id)?
            }
            _ => None,
        };
        if receipt.is_none() {
            let spare = std::mem::take(&mut *self.store().spare.lock());
            *self.store().run.lock() = Some(Run::new(start, time, spare));
        }
        Ok(RunStarted { time, receipt })
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(super) fn run_base(
        &self,
        owned: &[(String, Arc<str>)],
        read: &[&Arc<str>],
    ) -> Result<(), StorageError> {
        self.with_run(&mut |run| {
            let known = run.known.get_or_insert_default();
            known.extend(owned.iter().map(|(_, id)| Arc::clone(id)));
            known.extend(read.iter().map(|id| Arc::clone(id)));
            Ok(())
        })?;
        (owned.iter()).try_for_each(|(table, id)| self.run_answered(table, id))
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(super) fn run_unwritten(&self, table: &str, id: &str) -> Result<(), StorageError> {
        let known = self.with_run(&mut |run| {
            Ok((run.known.as_ref()).is_some_and(|known| known.contains(id)))
        })?;
        if known || !self.run_owns(table, id)? {
            return Ok(());
        }
        self.with_run(&mut |run| {
            let index = run.touch(table, id, false, Change::Deleted);
            run.reorder(index);
            Ok(())
        })
    }

    /// docs/spec/queries/watches.yaml, Rebuilt; docs/spec/sync/pages.yaml, Rejected
    fn run_answered(&self, table: &str, id: &str) -> Result<(), StorageError> {
        let writes = self.writes();
        let change = match writes.answered(writes.doc(table, id)?)? {
            Some(mut data) => {
                data.remove("_id");
                let creation_time = match data.remove("_creationTime") {
                    Some(Value::Float64(at)) => at,
                    _ => 0.0,
                };
                Change::Written(Staged {
                    data,
                    written: Vec::new(),
                    cleared: Vec::new(),
                    creation_time,
                    merge_only: false,
                    data_only: None,
                })
            }
            None => Change::Deleted,
        };
        self.with_run(&mut |run| {
            let index = run.touch(table, id, false, change.clone());
            run.reorder(index);
            Ok(())
        })
    }

    /// docs/spec/queries/watches.yaml, Rebuilt; docs/spec/mutations/revisions.yaml, Listed
    pub(super) fn run_owns(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        if self.store().runtime(table)?.def.placement != TablePlacement::Replicated {
            return Ok(false);
        }
        let writes = self.writes();
        Ok(self.row_has_pending_edit(table, id)? || writes.stands(writes.doc(table, id)?)?)
    }

    fn with_run<T>(
        &self,
        work: &mut dyn FnMut(&mut Run) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut run = self.store().run.lock();
        work(run.as_mut().ok_or_else(no_run)?)
    }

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

    /// docs/spec/sync/keys.yaml, Owed, Moved
    pub(super) fn run_changed(
        &self,
        table: &str,
    ) -> Result<Vec<crate::types::Touched>, StorageError> {
        let changed = self.with_run(&mut |run| {
            Ok(run
                .rows
                .iter()
                .filter(|touched| !touched.fresh && touched.table == table)
                .map(|touched| crate::types::Touched {
                    id: touched.id.clone(),
                    before: value::Object::new(),
                    after: touched.write().map(|write| write.data.clone()),
                })
                .collect::<Vec<_>>())
        })?;
        if changed.is_empty() {
            return Ok(changed);
        }
        let runtime = self.store().runtime(table)?;
        let mut held = Vec::with_capacity(changed.len());
        for mut row in changed {
            let Some(doc) = self.documents(&runtime, |documents| documents.read(&row.id))? else {
                continue;
            };
            let data = &runtime.layout.data;
            let (read, _) = data.object(&row.id, doc.creation_time(), doc.data(), &[])?;
            if let value::Value::Object(before) =
                value::Value::decode(&read).map_err(crate::data::unread)?
            {
                row.before = before;
                held.push(row);
            }
        }
        Ok(held)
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

    /// docs/spec/runtime/limits/documents.yaml, Measured
    pub(super) fn weigh<'w>(
        &self,
        measure: &mut crate::walk::Measure<'w>,
        ids: &[crate::walk::Named<'w>],
    ) -> Result<usize, StorageError> {
        for table in measure.unknown(ids) {
            measure.learn(table, self.hosted_length(table)?);
        }
        Ok(measure.excess(ids))
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    fn measured(&self, target: &Target<'_>, fields: &Object) -> Result<usize, StorageError> {
        let mut measure = crate::walk::Measure::new(target.runtime.walk.as_deref());
        let ids = measure.object(fields);
        Ok(DocumentSize::fields(fields, target.hosted) - self.weigh(&mut measure, &ids)?)
    }

    /// docs/spec/fields/lineage.yaml, Counted
    fn inlined(&self, target: &Target<'_>, fields: &Object) -> Result<usize, StorageError> {
        if target.runtime.def.placement != TablePlacement::Replicated {
            return Ok(0);
        }
        let (ids, numbered) = crate::walk::Measure::new(target.runtime.walk.as_deref()).plain(
            fields,
            &target.runtime.merged,
            target.room.audience,
        );
        let mut named: Vec<(&str, Option<u32>, usize)> = Vec::new();
        for same in ids.chunk_by(|a, b| a.table == b.table) {
            let Some(id) = same.first() else { continue };
            if !super::EmbeddedStore::system(id.table)
                && self.store().def(id.table)?.placement == TablePlacement::Replicated
            {
                let number = match numbered {
                    Some((table, number)) if table == id.table => Some(number),
                    _ => self.hosted_number(id.table)?,
                };
                named.push((id.table, number, same.len()));
            }
        }
        let lineage = value::Minted::decode(target.id).map(|minted| minted.length());
        Ok(crate::types::Packed::inlined(lineage, &named))
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured; docs/spec/fields/lineage.yaml, Counted
    fn sized(&self, target: &Target<'_>, fields: &Object) -> Result<[usize; 2], StorageError> {
        Ok([
            self.measured(target, fields)?,
            self.inlined(target, fields)?,
        ])
    }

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

    /// docs/spec/runtime/limits/transactions.yaml, Replay; docs/spec/sync/reclaim.yaml, Fresh
    pub(super) fn run_acked(&self) -> Result<Option<u64>, StorageError> {
        let replica = self.read_replica_for_identity(&self.identity_key.read())?;
        let acked = self.fields_acked()?;
        let named = self.store().replica_id.lock().is_some();
        self.store().run.lock().as_mut().ok_or_else(no_run)?.replica = replica.filter(|_| named);
        Ok(acked)
    }

    pub(super) fn run_read(&self, table: &str, id: &str) -> Result<Option<RunRow>, StorageError> {
        let runtime = self.store().runtime(table)?;
        let mut run = self.store().run.lock();
        let run = run.as_mut().ok_or_else(no_run)?;
        let hosted = self.run_hosted(run, &runtime.def)?;
        let data = &runtime.layout.data;
        let mut measure = crate::walk::Measure::new(runtime.walk.as_deref());
        let (row, size) = if let Some(touched) = run.touched(table, id) {
            let Change::Written(write) = &touched.change else {
                return Ok(None);
            };
            let (row, size) = Data::object_in(
                id,
                write.creation_time,
                &encode_without(&write.data, &[]),
                &[],
            )?;
            let ids = measure.object(&write.data);
            (row, size - self.weigh(&mut measure, &ids)?)
        } else {
            let Some(doc) = self.documents(&runtime, |documents| documents.read(id))? else {
                self.run_show(run, table, id)?;
                return Ok(None);
            };
            let (row, size) = data.object(id, doc.creation_time(), doc.data(), &[])?;
            let ids = data.references(doc.data(), &measure)?;
            (row, size - self.weigh(&mut measure, &ids)?)
        };
        Ok(Some(RunRow {
            row,
            size: DocumentSize::sized(size, hosted),
        }))
    }

    fn run_current<'r>(
        &self,
        run: &'r Run,
        runtime: &TableRuntime,
        id: &str,
    ) -> Result<Option<Current<'r>>, StorageError> {
        if let Some(touched) = run.touched(&runtime.def.name, id) {
            return Ok(touched.write().map(|write| {
                (
                    Cow::Borrowed(&write.data),
                    write.creation_time,
                    write.data_only.clone(),
                )
            }));
        }
        let Some(doc) = self.documents(runtime, |documents| documents.read(id))? else {
            return Ok(None);
        };
        let fields = runtime.layout.data.decode(doc.data())?;
        let creation_time = doc.creation_time();
        Ok(Some((
            Cow::Owned(fields),
            creation_time,
            Some(Arc::new(doc)),
        )))
    }

    #[inline(never)]
    pub(super) fn run_write(
        &self,
        write: &RunWrite,
        room: RunRoom<'_>,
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
        if !matches!(write, RunWrite::Insert { .. }) && run.touched(table, id).is_none() {
            self.run_show(run, table, id)?;
        }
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
            RunWrite::Patch { unset, .. } => {
                let fields = decode(value, &mut self.store().names.lock())?;
                self.run_patch(run, &target, unset, fields)
            }
            RunWrite::Replace { .. } => {
                let fields = decode(value, &mut self.store().names.lock())?;
                self.run_replace(run, &target, fields)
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
        mut fields: Object,
    ) -> Result<RunWritten, StorageError> {
        let def = &target.runtime.def;
        let clock = self.store().clock.lock().next();
        let creation_time = run.creation(clock);
        timed(target.id, creation_time, &mut fields, None)?;
        present(target.runtime, &fields, |_| true)?;
        initial(target.runtime, &fields)?;
        let written = top(def, &fields);
        let merged = placed(target.runtime, &written);
        let (fields, size) = stage_check(target.runtime, fields, &self.owned(), &|fields| {
            self.sized(target, fields)
        })?;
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
                data_only: None,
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
        mut partial: Object,
    ) -> Result<RunWritten, StorageError> {
        let (table, id) = (target.table, target.id);
        let unset = &*unreserved(target.runtime.def.placement, unset);
        let Some((current, creation_time, stored_doc)) =
            self.run_current(run, target.runtime, id)?
        else {
            return Err(refused(format!("Update on nonexistent document ID {id}")));
        };
        let read = self.measured(target, &current)?;
        timed(id, creation_time, &mut partial, Some((&current, unset)))?;
        let names: Vec<String> = partial
            .keys()
            .map(str::to_owned)
            .chain(unset.iter().cloned())
            .collect();
        let keys: Vec<&str> = names.iter().map(String::as_str).collect();
        present(target.runtime, &partial, |field| keys.contains(&field))?;
        let written = collaborative(target.runtime, &keys, (&partial, &current), &self.owned())?;
        let merge_only = !written.is_empty() && written.len() == keys.len();
        let collaborative = merge_only;
        let touched = run.touched(table, id);
        let fresh = touched.is_some_and(|row| row.fresh);
        let previous = touched.and_then(Touched::write);
        let mask = match (&run.push, run.mask(table, id)) {
            (None, _) => Set::Untracked,
            (Some(_), Some(earlier)) => earlier.patched(&keys, unset),
            (Some(_), None) => Set::Fields(keys.iter().map(|key| Arc::from(*key)).collect()),
        };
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
        let stored = !fresh && previous.is_none_or(|previous| previous.data_only.is_some());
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
        cleared.retain(|held| !keys.contains(&&**held));
        for field in &written {
            if !partial_set.contains(field) && !fresh {
                cleared.push(Arc::clone(field));
            }
        }
        let (merged, size) = stage_check(target.runtime, merged, &self.owned(), &|fields| {
            self.sized(target, fields)
        })?;
        // docs/spec/runtime/limits/transactions.yaml, Replay
        let read = if collaborative && !presence { 0 } else { read };
        let answer = RunWritten {
            read,
            written: size,
            merged: set,
            presence,
        };
        if read > target.room.read || size > target.room.written {
            return Ok(answer);
        }
        let data_only =
            stored_doc.filter(|_| before.is_some_and(|before| before.kept(def, &merged)));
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
        Ok(answer)
    }

    /// docs/spec/fields/log.yaml, Removed
    #[inline(never)]
    fn run_replace(
        &self,
        run: &mut Run,
        target: &Target<'_>,
        mut replaced: Object,
    ) -> Result<RunWritten, StorageError> {
        let (table, id, def) = (target.table, target.id, &target.runtime.def);
        let Some((current, creation_time, _)) = self.run_current(run, target.runtime, id)? else {
            return Err(refused(format!("Replace on nonexistent document ID {id}")));
        };
        let read = self.measured(target, &current)?;
        timed(id, creation_time, &mut replaced, None)?;
        let mut cleared = Vec::new();
        present(target.runtime, &replaced, |_| true)?;
        for merge in &def.merge_fields {
            // docs/spec/fields/sealed.yaml, Unindexed
            if replaced.contains_key(&merge.field) || veiled(current.get(&merge.field)) {
                continue;
            }
            cleared.push(Arc::from(merge.field.as_str()));
        }
        let fresh = run.touched(table, id).is_some_and(|row| row.fresh);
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
        let written = collaborative(target.runtime, &keys, (&replaced, &current), &self.owned())?;
        let merged = placed(target.runtime, &written);
        if fresh {
            cleared.clear();
        }
        let (replaced, size) = stage_check(target.runtime, replaced, &self.owned(), &|fields| {
            self.sized(target, fields)
        })?;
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
                data_only: None,
            }),
        );
        run.masked(index, set);
        Ok(answer)
    }

    #[inline(never)]
    fn run_delete(&self, run: &mut Run, target: &Target<'_>) -> Result<RunWritten, StorageError> {
        let (table, id) = (target.table, target.id);
        let Some((current, creation_time, _)) = self.run_current(run, target.runtime, id)? else {
            return Err(refused(format!("Delete on nonexistent document ID {id}")));
        };
        let read = self.measured(target, &current)?;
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

    pub(super) fn run_finish(
        &self,
        finish: RunFinish,
        project: Option<(&mut crate::room::Projector<'_>, &crate::room::Audience<'_>)>,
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
        finished
    }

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
        (changes, project): (
            bool,
            Option<(&mut crate::room::Projector<'_>, &crate::room::Audience<'_>)>,
        ),
        stages: &[u64],
    ) -> Result<RunFinished, StorageError> {
        let rowed = run.push.is_some() && self.rooms_rowed()?;
        let Built {
            mut batch,
            images,
            inserts,
            mut changed,
            written,
            pending,
            images_pending,
            stood,
        } = self.run_batch(
            run,
            changes,
            project.as_ref().map(|(_, audience)| *audience),
        )?;
        batch.id_mappings = std::mem::take(&mut run.mappings);
        let shown = if rowed {
            self.run_shown(run, &effects.read)?
        } else {
            Vec::new()
        };
        run.spent();
        let mut push = run.envelope(&mut effects, inserts, images, images_pending);
        let mut queued = None;
        if let Some(push) = push.as_mut() {
            push.reads = self.run_reads(&effects.read, &push.record.inserted())?;
            push.shown = shown;
            // docs/spec/sync/peers.yaml, Effects
            if project.is_some() {
                queued = Some((push.mutation_id.clone(), written.clone()));
            }
            push.written = written;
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
            kept: crate::types::CommitKept::Carried,
            commit_ts: pending || result_commit_ts,
            mutation_result_commit_ts: result_commit_ts && terminal,
        };
        let changed_tables = batch.tables();
        let pushes = options.push.is_some();
        let commit = self.commit_batch(&mut batch, options)?;
        run.doc_writes = std::mem::take(&mut batch.doc_writes);
        if let Some(timestamp) = commit.commit_ts {
            for change in &mut changed {
                if let Some(row) = &mut change.row {
                    Data::resolve_commit_ts(row, timestamp);
                }
            }
        }
        if let (Some((mutation, mut written)), Some((project, _))) = (queued, project) {
            self.run_born(&run.doc_writes, &mut written)?;
            project(&crate::room::Event::stood(self, &stood), &mutation, written)?;
        }
        Ok(RunFinished {
            #[cfg(feature = "counters")]
            commit_seq: commit.commit_seq,
            commit_ts: commit.commit_ts,
            queued: pushes.then(|| commit.commit_seq.cast_unsigned()),
            changes: changed,
            changed_tables,
            maintenance: 0,
        })
    }

    /// docs/spec/sync/peers.yaml, Projected
    #[inline(never)]
    fn run_born(
        &self,
        writes: &[DocWrite<'_>],
        written: &mut crate::types::Writes,
    ) -> Result<(), StorageError> {
        for write in writes.iter().filter(|write| write.insert) {
            let runtime = self.store().runtime(&write.table)?;
            if runtime.merged.is_empty() {
                continue;
            }
            let Value::Object(mut row) = Value::decode(&write.data).map_err(crate::data::unread)?
            else {
                continue;
            };
            let mut set = Object::new();
            for field in &runtime.merged {
                // docs/spec/fields/sealed.yaml, Unindexed
                if let Some(value) = row.remove(field).filter(|value| !veiled(Some(value))) {
                    set.insert(field.as_ref(), value);
                }
            }
            if !set.is_empty() {
                written.0.push(crate::types::Patched {
                    table: write.table.clone(),
                    row_id: write.id.clone(),
                    set: Value::Object(set),
                    unset: Vec::new(),
                });
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn run_batch(
        &self,
        run: &mut Run,
        changes: bool,
        audience: Option<&crate::room::Audience<'_>>,
    ) -> Result<Built, StorageError> {
        let pushed = run.push.is_some();
        let mut built = Built::default();
        built.batch.doc_writes = std::mem::take(&mut run.doc_writes);
        let mut edited: FxHashMap<String, Vec<String>> = FxHashMap::default();
        let mut deleted = Vec::new();
        let masks = &run.masks;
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
                        built.changed.push(RunEdit {
                            op: RowChangeOp::Delete,
                            table: row.table.clone(),
                            id: row.id.clone(),
                            row: None,
                            fields: None,
                        });
                    }
                    if row.root && pushed {
                        if audience.is_some() {
                            built.stood.keep(self, true, (&row.table, &row.id))?;
                        }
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
            if row.root
                && pushed
                && !row.fresh
                && let Some(audience) = audience
                && masks
                    .get(index)
                    .is_some_and(|set| set.sets(&|field| audience(&row.table, field)))
            {
                built.stood.keep(self, false, (&row.table, &row.id))?;
            }
            let edited = changes.then_some(&mut edited);
            let set = masks.get(index);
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
        built.images.append(&mut deleted);
        Ok(built)
    }

    #[inline(never)]
    fn run_staged(
        &self,
        row: Spot<'_>,
        (mut write, mask): (Staged, Option<&Set>),
        runtime: &TableRuntime,
        pushed: bool,
        edited: Option<&mut FxHashMap<String, Vec<String>>>,
        built: &mut Built,
    ) -> Result<Vec<u8>, StorageError> {
        let data = encode_without(&write.data, &[]);
        if Value::pending(&data)
            .map_err(|refusal| StorageError::undecoded("a run's document", refusal.to_string()))?
        {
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
        if let Some(stored) = write.data_only.take() {
            built.batch.data_only.push((at(), stored));
        }
        self.run_fields(row, &write, runtime, built)?;
        let imaged = row.root && pushed;
        if !imaged && edited.is_none() {
            return Ok(data);
        }
        // docs/spec/fields/sealed.yaml, Unindexed
        let merged: Vec<Arc<str>> = runtime
            .merged
            .iter()
            .filter(|field| {
                write.data.get(field).map_or_else(
                    || row.fresh || write.cleared.contains(field),
                    |held| !veiled(Some(held)),
                )
            })
            .cloned()
            .collect();
        if imaged
            && !row.fresh
            && let Some((set, unset)) = mask.and_then(|mask| mask.image(&write.data, &merged))
        {
            built.written.0.push(crate::types::Patched {
                table: row.table.to_owned(),
                row_id: row.id.to_owned(),
                set: Value::Object(set),
                unset,
            });
        }
        let Staged {
            data: mut plain,
            creation_time,
            merge_only,
            ..
        } = write;
        for merged in &merged {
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
            built.changed.push(RunEdit {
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
            if !(written || cleared || (row.fresh && write.data.contains_key(name)))
                || veiled(write.data.get(name))
            {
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

    /// docs/spec/fields/lineage.yaml, Row, Held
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
            .any(|merged| merged.field == field);
        let walk = runtime.walk.as_ref().filter(|_| !held);
        let Some(walk) = walk.and_then(|walk| walk.field(field)) else {
            return Ok(value);
        };
        walk.rewrite(&mut value, &mut |tables, id| {
            if value::Hosted::decode(id).is_none() {
                return Ok(None);
            }
            for table in tables {
                if let Some(lineage) = self.pair_read(table, id)? {
                    return Ok(Some(lineage));
                }
            }
            Ok(None)
        })?;
        Ok(value)
    }
}

fn decode(value: &[u8], names: &mut Names) -> Result<Object, StorageError> {
    match Value::decode_with(value, names)
        .map_err(|refusal| StorageError::undecoded("a run's document", refusal.to_string()))?
    {
        Value::Object(fields) => Ok(fields),
        _ => Err(not_object()),
    }
}

fn top(def: &crate::types::TableDef, fields: &Object) -> Vec<Arc<str>> {
    fields
        .entries()
        .filter(|(name, value)| {
            !veiled(Some(value)) && def.merge_fields.iter().any(|field| *field.field == ***name)
        })
        .map(|(name, _)| Arc::clone(name))
        .collect()
}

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
            let held = kind.is_some();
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

/// docs/spec/fields/log.yaml, Removed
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
        else {
            return false;
        };
        match partial.get(field) {
            None => current.contains_key(field),
            Some(value) => !current.contains_key(field) && kind.empty().as_ref() == Some(value),
        }
    })
}

/// docs/spec/fields/sealed.yaml, Unindexed
pub(crate) const fn veiled(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Bytes(_)))
}

/// docs/spec/runtime/dispatch.yaml, Located
fn timed(
    id: &str,
    held: f64,
    written: &mut Object,
    patched: Option<(&Object, &[String])>,
) -> Result<(), StorageError> {
    let created = "_creationTime";
    let Some(time) = written.remove(created) else {
        return Ok(());
    };
    if time.same(&Value::Float64(held)) {
        return Ok(());
    }
    let (current, unset) = patched.unwrap_or((written, &[]));
    let mut document = current.clone();
    document.extend(written.iter().map(|(name, value)| (name, value.clone())));
    for name in unset {
        document.remove(name);
    }
    document.insert(created, time);
    document.insert("_id", Value::String(id.to_owned()));
    Err(refused(format!(
        "Provided creation time {held} doesn't match '_creationTime' field in {document}"
    )))
}

fn collaborative(
    runtime: &TableRuntime,
    keys: &[&str],
    (value, held): (&Object, &Object),
    owned: &dyn Fn(&str, u32) -> Result<value::Owned, StorageError>,
) -> Result<Vec<Arc<str>>, StorageError> {
    let mut written = Vec::new();
    for key in keys {
        // docs/spec/fields/sealed.yaml, Unindexed
        if veiled(value.get(key).or_else(|| held.get(key))) {
            continue;
        }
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
        if members.iter().try_fold(false, |refused, entry| {
            Ok::<_, StorageError>(refused || member.refusal(entry, owned)?.is_some())
        })? {
            return Err(refused(format!(
                "{}.{key} holds a member its set's validator refuses",
                runtime.def.name
            )));
        }
    }
    Ok(written)
}

/// docs/spec/fields/log.yaml, Removed
fn present(
    runtime: &TableRuntime,
    written: &Object,
    named: impl Fn(&str) -> bool,
) -> Result<(), StorageError> {
    for merge in &runtime.def.merge_fields {
        if !named(&merge.field) {
            continue;
        }
        let refusal = match at_path(written, &merge.field) {
            Some(Value::Null) => value::Reach::nulled,
            None if !merge.optional => value::Reach::required,
            _ => continue,
        };
        return Err(StorageError::InvalidArgument(refusal(&format!(
            "{}.{}",
            runtime.def.name, merge.field
        ))));
    }
    Ok(())
}

fn initial(runtime: &TableRuntime, fields: &Object) -> Result<(), StorageError> {
    for meta in &runtime.def.merge_fields {
        let Some(initial) = fields.get(&meta.field).filter(|held| !veiled(Some(held))) else {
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

/// docs/spec/runtime/schema.yaml, Reserved
fn unreserved(placement: TablePlacement, unset: &[String]) -> Cow<'_, [String]> {
    if placement == TablePlacement::Replicated && unset.iter().any(|name| name == EMBEDDED) {
        Cow::Owned(
            unset
                .iter()
                .filter(|name| *name != EMBEDDED)
                .cloned()
                .collect(),
        )
    } else {
        Cow::Borrowed(unset)
    }
}

fn stage_check(
    runtime: &TableRuntime,
    fields: Object,
    owned: &dyn Fn(&str, u32) -> Result<value::Owned, StorageError>,
    measure: &dyn Fn(&Object) -> Result<[usize; 2], StorageError>,
) -> Result<(Object, usize), StorageError> {
    if fields.len() + 2 > Limits::OBJECT_FIELDS {
        return Err(exceeded(format!(
            "Object has too many fields ({} > maximum number {})",
            Limits::OBJECT_FIELDS + 1,
            Limits::OBJECT_FIELDS
        )));
    }
    // docs/spec/runtime/limits/local.yaml, Values
    let row = Value::Object(fields);
    let (nesting, crowded) = row.bounds();
    if let Some(refusal) = DocumentSize::nested(nesting).or(crowded) {
        return Err(exceeded(refusal));
    }
    if let Some(validator) = &runtime.validator
        && let Some(refusal) = validator.refusal(&row, owned)?
    {
        return Err(refused(refusal.document(&runtime.def.name)));
    }
    let Value::Object(fields) = row else {
        return Err(not_object());
    };
    let [size, inlined] = measure(&fields)?;
    if let Some(refusal) = value::Large::refusal(size + inlined) {
        return Err(exceeded(refusal));
    }
    Ok((fields, size))
}

struct Columns(Option<Vec<Option<Vec<u8>>>>);

impl Columns {
    fn of(def: &crate::types::TableDef, keys: &[&str], row: &Object) -> Self {
        let slots = def.slots();
        let touched = slots.iter().any(|field| keys.contains(&Data::head(field)));
        Self(touched.then(|| {
            slots
                .iter()
                .map(|field| column_encoded(row, field))
                .collect()
        }))
    }

    fn kept(self, def: &crate::types::TableDef, merged: &Object) -> bool {
        let Some(before) = self.0 else {
            return true;
        };
        def.slots()
            .into_iter()
            .zip(before)
            .all(|(field, before)| column_encoded(merged, field) == before)
    }
}

fn column_encoded(row: &Object, field: &str) -> Option<Vec<u8>> {
    at_path(row, field).map(Value::encode)
}
