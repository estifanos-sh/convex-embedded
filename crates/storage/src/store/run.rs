//! A mutation's run: the rows its handler stages over the store, read back through the run as the
//! handler wrote them, checked, measured and committed once the handler ends, with the push it
//! queues. The run holds the store's gate from its start to its finish, so no replication job
//! runs between them (`docs/laws/search.md`).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use value::{Limits, Object, Value};

use super::documents::TableRuntime;
use super::{
    ColValue, CommitMutation, CommitOptions, CommitSource, DeleteIn, DocWrite, EmbeddedStore,
    IdMapping, IdMappingContent, MutationCall, MutationRecord, MutationStatus, RowChangeOp, RowKey,
    StorageError, TablePlacement, Txn, WriteBatch,
};
use crate::data::Data;
use crate::keyspace::ledger::MutationRow;
use crate::query::FieldPath;
use crate::types::{
    CommitChanges, CommitPush, DocumentSize, FieldWrite, MergeFieldDef, MergeFieldKind, RunChange,
    RunEffects, RunFinish, RunFinished, RunRoom, RunRow, RunStart, RunStarted, RunWrite,
    RunWritten,
};

/// One staged row: its plain fields and each collaborative field the run wrote to it, as the
/// handler's reads see them.
#[derive(Clone)]
struct Staged {
    data: Object,
    /// The top-level collaborative fields `data` holds, each written by the run.
    written: Vec<Arc<str>>,
    creation_time: f64,
    merge_only: bool,
    data_only: bool,
}

/// A row the run touched. A row it deleted holds no write; one it inserted is `fresh`.
#[derive(Clone)]
struct Touched {
    table: String,
    id: String,
    root: bool,
    fresh: bool,
    deleted: bool,
    write: Option<Staged>,
}

/// A collaborative field a write of a stored row set, with the value its last write left.
struct Patch {
    table: String,
    id: String,
    field: String,
    value: Value,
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
                Column::At(path) => ColValue::of(path.as_ref().and_then(|path| path.within(data)))
                    .ok_or_else(crate::data::unindexable),
            })
            .collect()
    }

    /// Puts the row at `index` where the run now stages it, or out of the order once deleted.
    fn place(&mut self, index: usize, row: &Touched) -> Result<(), StorageError> {
        if let Some(key) = self.keys.remove(&index) {
            self.rows.remove(&key);
        }
        let Some(write) = &row.write else {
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
    match (row.fresh, row.deleted) {
        (true, false) => 1,
        (false, true) => -1,
        _ => 0,
    }
}

fn shift(delta: &mut FxHashMap<String, i64>, table: &str, before: i64, after: i64) {
    if before != after {
        *delta.entry(table.to_owned()).or_default() += after - before;
    }
}

/// The inverse of one staged change, kept once a nested run marks a point to roll back to.
enum Undo {
    Row(usize, Touched),
    Added,
    Mapping { key: Option<String> },
    Patch(usize, Value),
    Patched(String),
}

/// A mutation's staged state, held by the store from `run.start` to `run.finish`.
pub(crate) struct Run {
    device: bool,
    time: f64,
    creation: Option<u64>,
    args: Option<Value>,
    call: Option<crate::types::RunCall>,
    push: Option<crate::types::RunPush>,
    rows: Vec<Touched>,
    at: FxHashMap<String, usize>,
    mappings: Vec<IdMapping>,
    mapped: FxHashSet<String>,
    patches: Vec<Patch>,
    patched: FxHashMap<String, usize>,
    reads: Vec<(String, String)>,
    read: FxHashSet<String>,
    /// Each table's hosted id length, read once a run.
    hosted: FxHashMap<String, usize>,
    undo: Option<Vec<Undo>>,
    orders: Vec<Ordered>,
    /// Per table, the rows the run inserted and has not deleted, less the stored rows it deleted.
    delta: FxHashMap<String, i64>,
}

fn key(table: &str, id: &str) -> String {
    let mut key = String::with_capacity(table.len() + id.len() + 1);
    key.push_str(table);
    key.push('\0');
    key.push_str(id);
    key
}

#[cold]
#[inline(never)]
fn refused(message: String) -> StorageError {
    StorageError::Convex(message)
}

#[cold]
#[inline(never)]
pub(super) fn no_run() -> StorageError {
    StorageError::Invariant("no mutation run is open".to_owned())
}

#[cold]
#[inline(never)]
fn open_run() -> StorageError {
    StorageError::Invariant("a mutation run is already open".to_owned())
}

#[cold]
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

/// Whether `values` hold a pending commit timestamp anywhere.
fn pending<'v>(values: impl Iterator<Item = &'v Value>) -> bool {
    let mut stack: Vec<&Value> = values.collect();
    while let Some(next) = stack.pop() {
        match next {
            Value::CommitTs => return true,
            Value::Array(items) => stack.extend(items),
            Value::Object(fields) => stack.extend(fields.values()),
            _ => {}
        }
    }
    false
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
    let mut out = value::Writer::with_capacity(64);
    let kept: Vec<(&Arc<str>, &Value)> = fields
        .entries()
        .filter(|(name, _)| skip.binary_search(name).is_err())
        .collect();
    out.byte(value::Tag::OBJECT);
    out.count(kept.len());
    for (name, value) in kept {
        out.str(name);
        value.write(&mut out);
    }
    out.finish()
}

impl Run {
    fn new(start: RunStart, time: f64) -> Self {
        Self {
            device: start.device,
            time,
            creation: None,
            args: start.args,
            call: start.call,
            push: start.push,
            rows: Vec::new(),
            at: FxHashMap::default(),
            mappings: Vec::new(),
            mapped: FxHashSet::default(),
            patches: Vec::new(),
            patched: FxHashMap::default(),
            reads: Vec::new(),
            read: FxHashSet::default(),
            hosted: FxHashMap::default(),
            undo: None,
            orders: Vec::new(),
            delta: FxHashMap::default(),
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
        let write = row.write.as_ref()?;
        Some((&row.id, write.creation_time, &write.data))
    }

    /// Whether the run wrote or deleted the stored row `id` of `table`, which its staged row
    /// stands in for; `probe` is the key's buffer.
    pub(super) fn stands_in(&self, probe: &mut String, table: &str, id: &str) -> bool {
        probe.clear();
        probe.push_str(table);
        probe.push('\0');
        probe.push_str(id);
        self.at
            .get(probe.as_str())
            .and_then(|&index| self.rows.get(index))
            .is_some_and(|row| !row.fresh)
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
        self.at.get(&key(table, id)).map(|&index| &self.rows[index])
    }

    /// The row `table` and `id` name, made when the run first touches it.
    fn touch(&mut self, table: &str, id: &str, root: bool) -> usize {
        let key = key(table, id);
        if let Some(&index) = self.at.get(&key) {
            if let Some(undo) = &mut self.undo {
                undo.push(Undo::Row(index, self.rows[index].clone()));
            }
            return index;
        }
        self.at.insert(key, self.rows.len());
        self.rows.push(Touched {
            table: table.to_owned(),
            id: id.to_owned(),
            root,
            fresh: false,
            deleted: false,
            write: None,
        });
        if let Some(undo) = &mut self.undo {
            undo.push(Undo::Added);
        }
        self.rows.len() - 1
    }

    fn map(&mut self, mapping: IdMapping) {
        let key = key(&mapping.table, &mapping.local_id);
        let added = self.mapped.insert(key.clone());
        self.mappings.push(mapping);
        if let Some(undo) = &mut self.undo {
            undo.push(Undo::Mapping {
                key: added.then_some(key),
            });
        }
    }

    /// The value the run's patches leave in `field` of a stored row.
    fn patched(&self, table: &str, id: &str, field: &str) -> Option<&Value> {
        let at = *self.patched.get(&format!("{}\0{field}", key(table, id)))?;
        self.patches.get(at).map(|patch| &patch.value)
    }

    fn patch(&mut self, table: &str, id: &str, field: &str, value: Value) {
        let key = format!("{}\0{field}", key(table, id));
        if let Some(&index) = self.patched.get(&key) {
            let previous = std::mem::replace(&mut self.patches[index].value, value);
            if let Some(undo) = &mut self.undo {
                undo.push(Undo::Patch(index, previous));
            }
            return;
        }
        self.patched.insert(key.clone(), self.patches.len());
        self.patches.push(Patch {
            table: table.to_owned(),
            id: id.to_owned(),
            field: field.to_owned(),
            value,
        });
        if let Some(undo) = &mut self.undo {
            undo.push(Undo::Patched(key));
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
        let undo = self.undo.get_or_insert_with(Vec::new);
        u32::try_from(undo.len()).unwrap_or(u32::MAX)
    }

    /// Drops the undo log back to `mark`, which no enclosing call can roll back to any longer.
    fn release(&mut self, mark: u32) {
        let Some(undo) = &mut self.undo else {
            return;
        };
        undo.truncate(usize::try_from(mark).unwrap_or(usize::MAX));
        if undo.is_empty() {
            self.undo = None;
        }
    }

    fn rewind(&mut self, mark: u32) {
        let Some(undo) = &mut self.undo else {
            return;
        };
        let mark = usize::try_from(mark).unwrap_or(usize::MAX);
        self.orders.clear();
        while undo.len() > mark {
            let Some(step) = undo.pop() else { break };
            match step {
                Undo::Row(index, row) => {
                    let current = contribution(&self.rows[index]);
                    shift(&mut self.delta, &row.table, current, contribution(&row));
                    self.rows[index] = row;
                }
                Undo::Added => {
                    if let Some(row) = self.rows.pop() {
                        shift(&mut self.delta, &row.table, contribution(&row), 0);
                        self.at.remove(&key(&row.table, &row.id));
                    }
                }
                Undo::Mapping { key } => {
                    self.mappings.pop();
                    if let Some(key) = key {
                        self.mapped.remove(&key);
                    }
                }
                Undo::Patch(index, value) => self.patches[index].value = value,
                Undo::Patched(key) => {
                    self.patches.pop();
                    self.patched.remove(&key);
                }
            }
        }
    }
}

impl Run {
    /// The push the run queues, when its mutation is replicated: what it names beside what the
    /// store derives from the commit (its bases, the fields its images' records change), and of
    /// `effects`, the jobs and files it made and the revision checkpoints it takes.
    fn envelope(
        &self,
        effects: &mut RunEffects,
        inserts: Vec<crate::push::Insert>,
        after_images: Vec<crate::push::Image>,
        after_images_commit_ts: bool,
    ) -> Option<CommitPush> {
        let (Some(push), Some(args)) = (&self.push, &self.args) else {
            return None;
        };
        let local_schedules = effects
            .schedules
            .iter()
            .map(|job| job.job_id.clone())
            .collect();
        let uploads = effects.uploads;
        let files = effects
            .files
            .iter()
            .map(|(metadata, _)| metadata.storage_id.clone())
            .collect();
        let revision_checkpoints = std::mem::take(&mut effects.checkpoints);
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
                args: args.clone(),
                id_paths: push.id_paths.clone(),
                mutation_time: crate::clock::float(now_ms),
                local_schedules,
                inserts,
                reads: self
                    .reads
                    .iter()
                    .map(|(table, row_id)| crate::push::Read {
                        table: table.clone(),
                        row_id: row_id.clone(),
                    })
                    .collect(),
                bases: Vec::new(),
                uploads,
                files,
                after_images,
                unset: Vec::new(),
                revision_checkpoints,
            },
            now_ms,
            after_images_commit_ts,
        })
    }
}

impl EmbeddedStore {
    fn run_take(&self) -> Result<Run, StorageError> {
        self.run.lock().take().ok_or_else(no_run)
    }
}

impl Txn<'_> {
    /// Opens a run: the clock it reads as its time, and, for a call a worker may replay, its
    /// receipt, which answers the call without a run unless the call is newly accepted.
    pub(super) fn run_start(&self, start: RunStart) -> Result<RunStarted, StorageError> {
        if self.store().run.lock().is_some() {
            return Err(open_run());
        }
        let time = self.store().clock.lock().next();
        let receipt = match (&start.call, &start.args) {
            (Some(call), Some(args)) => Some(self.run_receipt(call, args)?),
            _ => None,
        };
        if receipt
            .as_ref()
            .is_none_or(|receipt| receipt.status == MutationStatus::Accepted)
        {
            *self.store().run.lock() = Some(Run::new(start, time));
            self.store().gate().write();
        }
        Ok(RunStarted { time, receipt })
    }

    fn run_receipt(
        &self,
        call: &crate::types::RunCall,
        args: &Value,
    ) -> Result<MutationRecord, StorageError> {
        if let Some(record) = self.mutation_record(&call.mutation_id)? {
            self.store().clear_absent_mutation(&call.mutation_id);
            return Ok(record);
        }
        let accepted = MutationCall {
            args: args.clone(),
            mutation_id: call.mutation_id.clone(),
            name: call.name.clone(),
        };
        self.store()
            .remember_absent_mutation(&accepted, &call.owner)?;
        Ok(MutationRecord {
            data: None,
            error: None,
            mutation_id: call.mutation_id.clone(),
            result: None,
            status: MutationStatus::Accepted,
        })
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
                match (&touched.write, touched.deleted) {
                    (Some(write), false) => overlay.rows.push(crate::types::OverlayRow {
                        id: touched.id.clone(),
                        creation_time: write.creation_time,
                        fields: write.data.clone(),
                        fresh: touched.fresh,
                    }),
                    _ => overlay.deleted.push(touched.id.clone()),
                }
            }
            Ok(overlay)
        })
    }

    pub(super) fn run_delta(&self, table: &str) -> Result<i64, StorageError> {
        self.with_run(&mut |run| Ok(run.delta.get(table).copied().unwrap_or(0)))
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

    /// Records the stored row `id` of `table`, which a query of the run read with its
    /// collaborative fields, among the rows its push names; a row the run wrote is named so.
    pub(super) fn run_track(&self, table: &str, id: &str) -> Result<(), StorageError> {
        let mut run = self.store().run.lock();
        let run = run.as_mut().ok_or_else(no_run)?;
        if run.touched(table, id).is_none() && run.read.insert(key(table, id)) {
            run.reads.push((table.to_owned(), id.to_owned()));
        }
        Ok(())
    }

    /// The row `id` of `table` as the run's handler reads it, with every collaborative field it
    /// holds, and its size as Convex counts the document; `tracked` records a stored row's read
    /// among the rows its push names.
    pub(super) fn run_read(
        &self,
        table: &str,
        id: &str,
        tracked: bool,
    ) -> Result<Option<RunRow>, StorageError> {
        let runtime = self.store().runtime(table)?;
        let mut run = self.store().run.lock();
        let run = run.as_mut().ok_or_else(no_run)?;
        let hosted = self.run_hosted(run, &runtime.def)?;
        let data = &runtime.layout.data;
        let (row, size) = if let Some(touched) = run.touched(table, id) {
            if touched.deleted {
                return Ok(None);
            }
            let Some(write) = &touched.write else {
                return Ok(None);
            };
            // A row the run did not insert holds each collaborative field it wrote as its patch
            // left it, and every other as the store does, built as a read of the row builds it.
            let set = if touched.fresh {
                Vec::new()
            } else {
                let written = write.written.iter().filter_map(|field| {
                    run.patched(table, id, field)
                        .map(|value| (field.to_string(), value.clone()))
                });
                let unwritten: Vec<MergeFieldDef> = runtime
                    .def
                    .merge_fields
                    .iter()
                    .filter(|field| {
                        !field.field.contains('.')
                            && !write.written.iter().any(|held| **held == *field.field)
                    })
                    .cloned()
                    .collect();
                let mut set =
                    self.rendered(&runtime.def, &unwritten, id, super::dirty::Reader::Whole)?;
                set.extend(written);
                set
            };
            Data::object_in(
                id,
                write.creation_time,
                &encode_without(&write.data, &[]),
                &set,
            )?
        } else {
            let Some(doc) = self.documents(&runtime, |documents| documents.read(id))? else {
                return Ok(None);
            };
            let set = self.rendered(
                &runtime.def,
                &runtime.def.merge_fields,
                id,
                super::dirty::Reader::Caller,
            )?;
            if tracked && !runtime.def.merge_fields.is_empty() && run.read.insert(key(table, id)) {
                run.reads.push((table.to_owned(), id.to_owned()));
            }
            data.object(id, doc.creation_time(), doc.data(), &set)?
        };
        Ok(Some(RunRow {
            row,
            size: DocumentSize::sized(size, hosted),
        }))
    }

    /// The plain fields of the row a write of `id` stands on, its creation time, and its size as
    /// Convex counts the document: the run's staged row, or the stored one with each
    /// collaborative field held inside a plain value rendered; `None` when neither holds it.
    fn run_current<'r>(
        &self,
        run: &'r Run,
        runtime: &TableRuntime,
        id: &str,
    ) -> Result<Option<(Cow<'r, Object>, f64)>, StorageError> {
        if let Some(touched) = run.touched(&runtime.def.name, id) {
            return Ok(match (&touched.write, touched.deleted) {
                (Some(write), false) => {
                    Some((without(&write.data, &runtime.merged), write.creation_time))
                }
                _ => None,
            });
        }
        let Some(doc) = self.documents(runtime, |documents| documents.read(id))? else {
            return Ok(None);
        };
        let mut fields = runtime.layout.data.decode(doc.data())?;
        let nested: Vec<MergeFieldDef> = runtime
            .def
            .merge_fields
            .iter()
            .filter(|field| field.field.contains('.'))
            .cloned()
            .collect();
        if !nested.is_empty() {
            let set = self.rendered(&runtime.def, &nested, id, super::dirty::Reader::Caller)?;
            Data::set(&mut fields, set);
        }
        Ok(Some((Cow::Owned(fields), doc.creation_time())))
    }

    /// Stages one write of the run's handler, its value encoded as `value`, unless it costs more
    /// than `room` leaves: the meter refuses that write, so it stages nothing.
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
            RunWrite::Insert { .. } => self.run_insert(run, &target, decode(value)?),
            RunWrite::Patch { unset, time, .. } => {
                self.run_patch(run, &target, unset, *time, decode(value)?)
            }
            RunWrite::Replace { time, .. } => self.run_replace(run, &target, *time, decode(value)?),
            RunWrite::Delete { .. } => self.run_delete(run, &target),
        }?;
        if !run.orders.is_empty() {
            if let Some(&index) = run.at.get(&key(table, id)) {
                run.reorder(index);
            }
        }
        Ok(written)
    }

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
        let merged = sized(&written, &fields);
        let (fields, size) = stage_check(target.runtime, fields, target.hosted, &self.numbers())?;
        if size > target.room.written {
            return Ok(RunWritten {
                read: 0,
                written: size,
                merged,
            });
        }
        let index = run.touch(target.table, target.id, target.root);
        let before = contribution(&run.rows[index]);
        let row = &mut run.rows[index];
        row.fresh = true;
        row.deleted = false;
        row.write = Some(Staged {
            data: fields,
            written,
            creation_time,
            merge_only: false,
            data_only: false,
        });
        shift(&mut run.delta, target.table, before, 1);
        if !run.device {
            let time = crate::clock::millis(creation_time);
            run.map(IdMapping {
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
        })
    }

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
        let previous = touched.and_then(|row| row.write.as_ref());
        // The collaborative fields the row holds written: an earlier write's, unless this one sets
        // or unsets them, and this one's.
        let mut carried: Vec<Arc<str>> =
            previous.map_or_else(Vec::new, |previous| previous.written.clone());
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
        let set = sized(&written, &partial);
        let def = &target.runtime.def;
        let before = if def.placement != TablePlacement::Device && stored {
            Some(Columns::of(def, &keys, &current)?)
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
        // An earlier write's value of a field this one leaves joins the row only to check it: an
        // inserted row holds it, a stored row's patch does.
        for field in &carried {
            if !merged.contains_key(field) {
                let held = if fresh {
                    previous.and_then(|previous| previous.data.get(field))
                } else {
                    run.patched(table, id, field)
                };
                if let Some(value) = held {
                    merged.insert(Arc::clone(field), value.clone());
                }
            }
        }
        let (mut merged, size) =
            stage_check(target.runtime, merged, target.hosted, &self.numbers())?;
        let answer = RunWritten {
            read,
            written: size,
            merged: set,
        };
        if read > target.room.read || size > target.room.written {
            return Ok(answer);
        }
        let data_only = match before {
            Some(before) => before.kept(def, &merged)?,
            None => false,
        };
        if !fresh {
            // A stored row's collaborative values live in its patches alone, each moved there.
            for field in &carried {
                let value = merged.remove(field);
                if let (true, Some(value)) = (written.contains(field), value) {
                    run.patch(table, id, field, value);
                }
            }
            for field in written.iter().filter(|field| !carried.contains(field)) {
                run.patch(table, id, field, Value::Null);
            }
        }
        let index = run.touch(table, id, target.root);
        let row = &mut run.rows[index];
        row.deleted = false;
        row.write = Some(Staged {
            data: merged,
            written: carried,
            creation_time,
            merge_only,
            data_only,
        });
        Ok(answer)
    }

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
        if let Some(merge) = def
            .merge_fields
            .iter()
            .find(|merge| !merge.field.contains('.') && !replaced.contains_key(&merge.field))
        {
            return Err(refused(format!(
                "replace names every collaborative field; {}.{} is missing",
                def.name, merge.field
            )));
        }
        let keys: Vec<&str> = replaced.keys().collect();
        let written = collaborative(target.runtime, &keys, &replaced, &self.numbers())?;
        let merged = sized(&written, &replaced);
        let (replaced, size) =
            stage_check(target.runtime, replaced, target.hosted, &self.numbers())?;
        let answer = RunWritten {
            read,
            written: size,
            merged,
        };
        if read > target.room.read || size > target.room.written {
            return Ok(answer);
        }
        let mut replaced = replaced;
        if !run.touched(table, id).is_some_and(|row| row.fresh) {
            // A stored row's collaborative values live in its patches alone, each moved there.
            for field in &written {
                let value = replaced.remove(field).unwrap_or(Value::Null);
                run.patch(table, id, field, value);
            }
        }
        let index = run.touch(table, id, target.root);
        let row = &mut run.rows[index];
        row.deleted = false;
        row.write = Some(Staged {
            data: replaced,
            written,
            creation_time,
            merge_only: false,
            data_only: false,
        });
        Ok(answer)
    }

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
        };
        if read > target.room.read {
            return Ok(answer);
        }
        let held = if run.device {
            None
        } else {
            self.id_read(table, id)?
        };
        let index = run.touch(table, id, target.root);
        let before = contribution(&run.rows[index]);
        let row = &mut run.rows[index];
        row.write = None;
        row.deleted = true;
        let after = contribution(row);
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
            run.map(IdMapping {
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
    /// receipt; one that threw commits nothing but the failure a worker's replay answers. Either
    /// way the run's hold on the gate ends.
    pub(super) fn run_finish(&self, finish: RunFinish) -> Result<RunFinished, StorageError> {
        let run = self.store().run_take()?;
        let finished = match finish {
            RunFinish::Threw { error } => match (&run.call, error) {
                (Some(call), Some(error)) => self
                    .run_fail(&call.mutation_id, &error)
                    .map(|()| RunFinished::default()),
                _ => Ok(RunFinished::default()),
            },
            RunFinish::Returned {
                result,
                commit_ts,
                effects,
                changes,
            } => self.run_stage(&effects.files).and_then(|stages| {
                let committed = self
                    .atomic(|| self.run_commit(run, result, commit_ts, effects, changes, &stages));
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

    fn run_fail(&self, mutation_id: &str, error: &str) -> Result<(), StorageError> {
        let Some(owner) = self.store().clear_absent_mutation(mutation_id) else {
            return Ok(());
        };
        self.atomic(|| {
            let identity = self.identity_key.read();
            self.driver.keys(&mut |keys| {
                keys.mutation_insert(
                    &identity,
                    mutation_id,
                    &MutationRow {
                        owner: &owner,
                        status: MutationStatus::Failed,
                        result: None,
                        error: Some(error),
                        data: None,
                    },
                )
            })
        })
    }

    fn run_commit(
        &self,
        mut run: Run,
        result: Option<Value>,
        result_commit_ts: bool,
        mut effects: RunEffects,
        changes: bool,
        stages: &[u64],
    ) -> Result<RunFinished, StorageError> {
        let Built {
            mut batch,
            images,
            inserts,
            mut changed,
            pending,
            images_pending,
        } = self.run_batch(&mut run, changes)?;
        batch.id_mappings = std::mem::take(&mut run.mappings);
        let push = run.envelope(&mut effects, inserts, images, images_pending);
        batch.schedules = effects.schedules;
        batch.cancels = effects.cancels;
        batch.completes = effects.completes;
        batch.file_deletes = effects.file_deletes;
        batch.files_stored = !effects.files.is_empty();
        for (stage, (metadata, _)) in stages.iter().zip(&effects.files) {
            self.file_store(*stage, metadata)?;
        }
        let mutation = match (&run.call, &run.args, result) {
            (Some(call), Some(args), Some(result)) => CommitMutation::Terminal {
                call: MutationCall {
                    args: args.clone(),
                    mutation_id: call.mutation_id.clone(),
                    name: call.name.clone(),
                },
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
        let commit = self.commit_batch(batch, options)?;
        if let Some(timestamp) = commit.commit_ts {
            for change in &mut changed {
                if let Some(row) = &mut change.row {
                    Data::resolve_commit_ts(row, timestamp);
                }
            }
        }
        Ok(RunFinished {
            commit_seq: commit.commit_seq,
            commit_ts: commit.commit_ts,
            changes: changed,
            changed_tables,
            maintenance: 0,
        })
    }

    /// The batch the run's rows commit as, with what its push and its answer name of them; the
    /// run's rows and patches move into it.
    fn run_batch(&self, run: &mut Run, changes: bool) -> Result<Built, StorageError> {
        let mut built = Built::default();
        let pushed = run.push.is_some();
        let patches = std::mem::take(&mut run.patches);
        let dropped: Vec<bool> = patches
            .iter()
            .map(|patch| {
                run.touched(&patch.table, &patch.id)
                    .is_some_and(|row| row.deleted)
            })
            .collect();
        // The collaborative fields each row's patches wrote, for a write that changed only those.
        let mut edited: FxHashMap<String, Vec<String>> = FxHashMap::default();
        if changes {
            for patch in &patches {
                edited
                    .entry(key(&patch.table, &patch.id))
                    .or_default()
                    .push(patch.field.clone());
            }
        }
        let mut deleted = Vec::new();
        for mut row in std::mem::take(&mut run.rows) {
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
            if row.deleted {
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
            if let Some(write) = row.write.take() {
                let edited = changes.then_some(&mut edited);
                self.run_staged(&row, write, &runtime, pushed, edited, &mut built)?;
            }
        }
        built.images.append(&mut deleted);
        for (patch, dropped) in patches.into_iter().zip(dropped) {
            if dropped {
                continue;
            }
            let runtime = self.store().runtime(&patch.table)?;
            let value = self.lineage(&runtime, &patch.field, patch.value)?;
            built.batch.field_writes.push(FieldWrite {
                row: RowKey {
                    table: patch.table,
                    document_id: patch.id,
                },
                field: patch.field,
                value,
            });
        }
        Ok(built)
    }

    /// What a row the run left written adds to its commit's batch, its push (when `pushed`) and,
    /// when the commit answers its changes, its answer: `edited` holds the collaborative fields
    /// each row's patches wrote. An inserted row's collaborative values move into its field writes.
    fn run_staged(
        &self,
        row: &Touched,
        mut write: Staged,
        runtime: &TableRuntime,
        pushed: bool,
        edited: Option<&mut FxHashMap<String, Vec<String>>>,
        built: &mut Built,
    ) -> Result<(), StorageError> {
        if pending(write.data.values()) {
            built
                .batch
                .commit_ts_doc_writes
                .push(built.batch.doc_writes.len());
            built.pending = true;
            built.images_pending |= row.root;
        }
        let at = || RowKey {
            table: row.table.clone(),
            document_id: row.id.clone(),
        };
        if write.data_only {
            built.batch.data_only_ids.push(at());
        }
        built.batch.doc_writes.push(DocWrite {
            table: row.table.clone(),
            id: row.id.clone(),
            data: Cow::Owned(encode_without(&write.data, &runtime.merged)),
            creation_time: write.creation_time,
            insert: row.fresh,
        });
        let imaged = row.root && pushed;
        if imaged || edited.is_some() {
            let plain = without(&write.data, &runtime.merged);
            if let Some(edited) = edited {
                let mut after = Object::clone(&plain);
                after.insert("_id", Value::String(row.id.clone()));
                after.insert("_creationTime", Value::Float64(write.creation_time));
                built.changed.push(RunChange {
                    op: RowChangeOp::Write,
                    table: row.table.clone(),
                    id: row.id.clone(),
                    row: Some(Value::Object(after)),
                    fields: write
                        .merge_only
                        .then(|| edited.remove(&key(&row.table, &row.id)).unwrap_or_default()),
                });
            }
            if imaged {
                built.images.push(crate::push::Image::Value {
                    table: row.table.clone(),
                    row_id: row.id.clone(),
                    value: Value::Object(plain.into_owned()),
                    collaborative: Vec::new(),
                    creation_time: write.creation_time,
                });
            }
        }
        if row.fresh {
            for field in &runtime.def.merge_fields {
                // A collaborative value nested in a plain one stays in it, copied.
                let value = if field.field.contains('.') {
                    at_path(&write.data, &field.field).cloned()
                } else {
                    write.data.remove(&field.field)
                };
                if let Some(value) = value {
                    built.batch.field_writes.push(FieldWrite {
                        row: at(),
                        field: field.field.clone(),
                        value: self.lineage(runtime, &field.field, value)?,
                    });
                }
            }
        }
        Ok(())
    }

    /// `value`, a collaborative value of `field` as this replica renders it, with each id its
    /// validator declares named by its lineage id: a row filed under its hosted id that another
    /// replica inserted offline by the id that replica minted, any other by the id this replica
    /// holds it under (docs/laws/identity.md, Row lineage).
    fn lineage(
        &self,
        runtime: &TableRuntime,
        field: &str,
        mut value: Value,
    ) -> Result<Value, StorageError> {
        let Some(walk) = runtime.walk.as_ref().and_then(|walk| walk.field(field)) else {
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
fn decode(value: &[u8]) -> Result<Object, StorageError> {
    match Value::decode(value).map_err(crate::data::refused)? {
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

/// Each of `fields` with the length of the Convex JSON of the value `values` sets it to, `null`'s
/// when it unsets it: what a replay's join stores of it at most (`server/run.ts`).
fn sized(fields: &[Arc<str>], values: &Object) -> Vec<(Arc<str>, usize)> {
    fields
        .iter()
        .map(|field| {
            let value = values.get(field).unwrap_or(&Value::Null);
            (Arc::clone(field), sequence::Fits::json(value))
        })
        .collect()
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
    for (meta, kind) in runtime.def.merge_fields.iter().zip(&runtime.kinds) {
        let Some(initial) = at_path(fields, &meta.field) else {
            continue;
        };
        let wrong = match meta.kind {
            MergeFieldKind::Count => {
                !matches!(initial, Value::Float64(number) if number.is_finite())
            }
            MergeFieldKind::Text => {
                matches!(kind, sequence::Kind::Rich)
                    && !matches!(
                        initial.get("marks"),
                        Some(Value::Array(marks)) if marks.is_empty()
                    )
            }
            MergeFieldKind::Doc => !matches!(initial, Value::Object(_)),
            MergeFieldKind::Set => false,
        };
        if wrong {
            let what = match meta.kind {
                MergeFieldKind::Count => "initial count must be a finite number",
                MergeFieldKind::Text => {
                    "initial rich text carries no marks; mark it in a later mutation"
                }
                MergeFieldKind::Doc | MergeFieldKind::Set => "initial document must be an object",
            };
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
        return Err(refused(format!(
            "Object has too many fields ({} > maximum number {})",
            Limits::OBJECT_FIELDS + 1,
            Limits::OBJECT_FIELDS
        )));
    }
    let row = Value::Object(fields);
    if let Some(nested) = DocumentSize::nested(row.nesting()) {
        return Err(refused(nested));
    }
    if let Some(validator) = &runtime.validator {
        if let Some(refusal) = validator.refusal(&row, &runtime.def.name, numbers) {
            return Err(refused(refusal));
        }
    }
    let Value::Object(fields) = row else {
        return Err(not_object());
    };
    let size = DocumentSize::fields(&fields, hosted);
    if let Some(refusal) = DocumentSize::refusal(size) {
        return Err(refused(refusal));
    }
    Ok((fields, size))
}

/// The indexed columns of a row before a patch: `None` when the patch names none of them, else
/// each column's encoded value. A row's columns are scalars, so they cost no more than its keys.
struct Columns(Option<Vec<Option<Vec<u8>>>>);

impl Columns {
    fn of(def: &crate::types::TableDef, keys: &[&str], row: &Object) -> Result<Self, StorageError> {
        let touched = def.columns.iter().any(|column| {
            let field = column.field.as_deref().unwrap_or(&column.name);
            keys.contains(&Data::head(field))
        });
        if !touched {
            return Ok(Self(None));
        }
        def.columns
            .iter()
            .map(|column| column_encoded(row, column.field.as_deref().unwrap_or(&column.name)))
            .collect::<Result<_, _>>()
            .map(|columns| Self(Some(columns)))
    }

    /// Whether `merged` holds every column as the row held it before.
    fn kept(self, def: &crate::types::TableDef, merged: &Object) -> Result<bool, StorageError> {
        let Some(before) = self.0 else {
            return Ok(true);
        };
        for (column, before) in def.columns.iter().zip(before) {
            let field = column.field.as_deref().unwrap_or(&column.name);
            if column_encoded(merged, field)? != before {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn column_encoded(row: &Object, field: &str) -> Result<Option<Vec<u8>>, StorageError> {
    let value = at_path(row, field);
    if matches!(
        value,
        Some(Value::Array(_) | Value::Object(_) | Value::Bytes(_))
    ) {
        return Err(StorageError::InvalidArgument(
            "indexed column value is not supported: bytes, an array or an object".to_owned(),
        ));
    }
    Ok(value.map(Value::encode))
}
