pub(crate) mod view;

use sequence::Kind;

use super::batch::BatchRows;
use super::fields::entry_at;
use super::revision::REVISIONS;
use super::walk::Walk;
use super::{
    Arc, ColValue, CommitOptions, CommitResult, CommitSource, DEFAULT_READ_PAGE, DocWrite,
    EmbeddedStore, FxHashMap, FxHashSet, Ident, Page, READ_CAP, ReadSpec, StorageError, TableDef,
    Txn, WriteBatch, resolve_pending_commit_ts,
};
use crate::data::{Records, Sink, unread};
use crate::fields::Kinds;
use crate::keyspace::documents::{Bodies, Doc, Documents, Found, Layout, Path, Scan};
use crate::objects::Objects;
use crate::outbox::ItemRecord;
use crate::types::{
    Bound, CommitChanges, CommitKept, IdMap, IdMappingContent, RowKey, TablePlacement,
};
use std::collections::BTreeMap;

/// docs/spec/principles.yaml, Explicit
pub(crate) struct Token(());

/// docs/spec/mutations/revisions.yaml, Kept
fn alone(origin: Option<&value::Value>) -> bool {
    matches!(origin, Some(value::Value::String(origin)) if matches!(origin.as_str(), "rejected" | "replaced"))
}

/// docs/spec/storage/outbox.md, Kept
pub(super) enum Carry<'b> {
    Row(f64, &'b [u8]),
    Gone,
    Rejected(f64, &'b [u8]),
    Retracted,
    /// docs/spec/mutations/scheduler.yaml, Ended
    Job(Vec<u8>),
}

#[cfg(feature = "counters")]
pub(super) fn sample(
    keys: &mut crate::keyspace::Keys<'_>,
    table: &str,
    row: &str,
    layout: &Layout,
    doc: crate::keyspace::documents::Doc,
) -> Result<(), StorageError> {
    keys.documents(table, super::records::IDENTITY, layout)
        .write(&Token(()), row, doc, false)
}

pub(super) struct TableRuntime {
    /// docs/spec/storage/outbox.md, Images
    pub(super) merged: Vec<Arc<str>>,
    pub(super) def: Arc<TableDef>,
    pub(super) layout: Layout,
    pub(super) walk: Option<Arc<Walk>>,
    pub(super) validator: Option<value::Validator>,
    /// docs/spec/fields/disclosure.yaml, Accessors
    pub(super) members: Vec<Option<value::Validator>>,
    pub(super) kinds: Vec<Kind>,
}

/// docs/spec/runtime/handlers.yaml, Touched
#[derive(Clone, Default)]
pub(super) struct Tables {
    declared: FxHashMap<String, Table>,
    /// docs/spec/fields/lineage.yaml, Filed
    named: Option<FxHashSet<String>>,
}

#[derive(Clone)]
enum Table {
    Declared(Arc<TableDef>),
    Built(Arc<TableRuntime>),
}

impl Table {
    fn def(&self) -> &Arc<TableDef> {
        match self {
            Self::Declared(def) => def,
            Self::Built(runtime) => &runtime.def,
        }
    }
}

impl Tables {
    pub(super) fn new(schema: &crate::types::StoreSchema) -> Self {
        Self {
            declared: schema
                .tables
                .iter()
                .map(|table| (table.name.clone(), Table::Declared(Arc::clone(table))))
                .collect(),
            named: None,
        }
    }

    pub(super) fn def(&self, table: &str) -> Option<Arc<TableDef>> {
        self.declared
            .get(table)
            .map(|table| Arc::clone(table.def()))
    }

    pub(super) fn defs(&self) -> impl Iterator<Item = Arc<TableDef>> + '_ {
        self.declared.values().map(|table| Arc::clone(table.def()))
    }

    pub(super) fn runtime(
        &mut self,
        table: &str,
    ) -> Result<Option<Arc<TableRuntime>>, StorageError> {
        let Some(slot) = self.declared.get_mut(table) else {
            return Ok(None);
        };
        let def = match slot {
            Table::Built(runtime) => return Ok(Some(Arc::clone(runtime))),
            Table::Declared(def) => Arc::clone(def),
        };
        #[cfg(feature = "counters")]
        let _phase = crate::Phase::enter("table runtime");
        let runtime = Arc::new(TableRuntime::new(def)?);
        *slot = Table::Built(Arc::clone(&runtime));
        Ok(Some(runtime))
    }

    pub(super) fn every(&mut self) -> Result<Vec<Arc<TableRuntime>>, StorageError> {
        let names: Vec<String> = self.declared.keys().cloned().collect();
        let mut out = Vec::with_capacity(names.len());
        for name in names {
            out.extend(self.runtime(&name)?);
        }
        Ok(out)
    }

    /// docs/spec/fields/lineage.yaml, Filed
    pub(super) fn named(&mut self, table: &str) -> Result<bool, StorageError> {
        if !self.declared.contains_key(table) {
            return Ok(false);
        }
        if let Some(named) = &self.named {
            return Ok(named.contains(table));
        }
        let mut named = FxHashSet::default();
        for held in self.declared.values() {
            let def = held.def();
            if def.placement != crate::types::TablePlacement::Replicated
                || def.merge_fields.is_empty()
            {
                continue;
            }
            let Some(document) = def.validator()? else {
                continue;
            };
            let Some(walk) = Walk::compile(&document, None) else {
                continue;
            };
            let mut tables = Vec::new();
            for field in &def.merge_fields {
                if let Some(inside) = walk.field(&field.field) {
                    inside.every(&mut tables);
                }
            }
            named.extend(tables.into_iter().map(str::to_owned));
        }
        let answer = named.contains(table);
        self.named = Some(named);
        Ok(answer)
    }
}

impl crate::types::StoreSchema {
    /// docs/spec/runtime/handlers.yaml, Touched
    pub fn touch(&self) -> Result<(), StorageError> {
        #[cfg(feature = "counters")]
        let _phase = crate::Phase::enter("table runtimes");
        Tables::new(self).every().map(drop)
    }
}

impl TableRuntime {
    pub(super) fn new(def: Arc<TableDef>) -> Result<Self, StorageError> {
        let built = |encoded: Option<&value::Encoded>| {
            encoded
                .map(value::Encoded::value)
                .transpose()
                .map_err(|refusal| StorageError::unread("a held validator", &refusal))
        };
        let document = def.validator()?;
        let layout = Layout::new(&def, document.as_ref());
        let mut merged: Vec<Arc<str>> = def
            .merge_fields
            .iter()
            .map(|field| Arc::from(field.field.as_str()))
            .collect();
        merged.sort_unstable();
        let validator = document
            .as_ref()
            .map(|document| value::Validator::compile(document, &[]));
        let mut members = Vec::with_capacity(def.merge_fields.len());
        let mut kinds = Vec::with_capacity(def.merge_fields.len());
        for field in &def.merge_fields {
            members.push(
                built(field.member.as_ref())?.map(|member| value::Validator::compile(&member, &[])),
            );
            kinds.push(Kinds::of(field.kind, built(field.shape.as_ref())?.as_ref()));
        }
        let declared = Kind::Map(
            def.merge_fields
                .iter()
                .map(|field| field.field.clone())
                .zip(kinds.iter().cloned())
                .collect(),
        );
        let walk = document
            .as_ref()
            .and_then(|document| Walk::compile(document, Some(&declared)))
            .map(Arc::new);
        Ok(Self {
            merged,
            def,
            layout,
            walk,
            validator,
            members,
            kinds,
        })
    }
}

impl EmbeddedStore {
    #[inline(never)]
    pub(super) fn validate_batch_placement(
        &self,
        batch: &WriteBatch,
        options: &CommitOptions,
    ) -> Result<(), StorageError> {
        if options.source == CommitSource::Device
            && (!batch.field_writes.is_empty()
                || !batch.fresh_ids.is_empty()
                || !batch.data_only.is_empty()
                || !batch.id_mappings.is_empty()
                || !batch.file_deletes.is_empty()
                || batch.schedules.iter().any(|job| !job.local()))
        {
            return Err(StorageError::Unsatisfiable(
                "device commits cannot contain replication metadata".to_owned(),
            ));
        }
        for mapping in &batch.id_mappings {
            self.validate_id_mapping_table(&mapping.table)?;
        }
        for table_name in batch
            .doc_writes
            .iter()
            .map(|write| write.table.as_str())
            .chain(batch.deletes.iter().map(|delete| delete.table.as_str()))
        {
            let definition = self.def(table_name)?;
            definition.commit_source(options)?;
        }
        Ok(())
    }
}

pub(super) fn doc_scan(
    runtime: &TableRuntime,
    index: Option<&str>,
    bounds: &[Bound],
    descending: bool,
) -> Result<Scan, StorageError> {
    let path = runtime.layout.path(&runtime.def, index)?;
    let mut scan = Scan {
        path,
        equal: Vec::new(),
        lower: None,
        upper: None,
        after: None,
        until: None,
        descending,
        limit: usize::MAX,
        budget: usize::MAX,
    };
    if index.is_none() && !bounds.is_empty() {
        return Err(StorageError::Unsatisfiable(
            "bounds name no index".to_owned(),
        ));
    }
    let keyed = match path {
        Path::Rows | Path::Ids => 1,
        Path::Index(at) => runtime
            .def
            .indexes
            .iter()
            .find(|held| held.name == runtime.layout.indexes[at].name)
            .map_or_default(|held| held.keys().len()),
    };
    if bounds.len() > keyed {
        return Err(StorageError::Unsatisfiable(
            "more bounds than indexed columns".to_owned(),
        ));
    }
    let mut ranged = false;
    for bound in bounds {
        if ranged {
            return Err(StorageError::Unsatisfiable(
                "bound follows a range bound".to_owned(),
            ));
        }
        match bound {
            Bound::Eq { value } => scan.equal.push(value.clone()),
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => {
                ranged = true;
                scan.lower = lower.clone().map(|value| (value, *lower_inclusive));
                scan.upper = upper.clone().map(|value| (value, *upper_inclusive));
            }
        }
    }
    Ok(scan)
}

pub(super) fn doc_scan_run(
    txn: &Txn<'_>,
    runtime: &TableRuntime,
    mut scan: Scan,
    limit: usize,
    bodies: usize,
    visit: &mut Bodies<'_>,
) -> Result<Found, StorageError> {
    scan.limit = limit;
    let identity = txn.identity_key.read();
    txn.driver.keys(&mut |keys| {
        keys.documents(&runtime.def.name, &identity, &runtime.layout)
            .scan(&scan, bodies, visit)
    })
}

fn name(images: &mut [crate::push::Image], named: &FxHashMap<(&str, &str), Vec<String>>) {
    for image in images {
        if let crate::push::Image::Value {
            table,
            row_id,
            collaborative,
            ..
        } = image
        {
            *collaborative = named
                .get(&(table.as_str(), row_id.as_str()))
                .cloned()
                .unwrap_or_default();
        }
    }
}

type StoredRead<'a, T> = dyn FnMut(f64, &[u8]) -> Result<T, StorageError> + 'a;

impl Txn<'_> {
    pub(super) fn read_page(
        &self,
        spec: &ReadSpec,
    ) -> Result<(Objects, Option<Vec<ColValue>>), StorageError> {
        let mut rows = Objects::default();
        let (_, next) = self.scan_page(spec, &mut rows)?;
        Ok((rows, next))
    }

    pub(super) fn scan_page(
        &self,
        spec: &ReadSpec,
        rows: &mut dyn Sink,
    ) -> Result<(Arc<TableRuntime>, Option<Vec<ColValue>>), StorageError> {
        let runtime = self.store().runtime(&spec.table)?;
        let page_size = spec.page_size.unwrap_or(DEFAULT_READ_PAGE);
        if page_size == 0 || page_size > READ_CAP {
            return Err(StorageError::Unsatisfiable(format!(
                "scan: page size {page_size} outside 1..={READ_CAP}"
            )));
        }
        let mut scan = doc_scan(
            &runtime,
            spec.index.as_deref(),
            spec.bounds.as_deref().unwrap_or(&[]),
            spec.order == crate::types::Order::Desc,
        )?;
        scan.after.clone_from(&spec.resume_after_key);
        // docs/spec/queries/pagination.yaml, Budget
        scan.budget = lsm::STEP;
        let found = Self::page_rows(&runtime, rows, &mut |visit| {
            doc_scan_run(
                self,
                &runtime,
                scan.clone(),
                page_size + 1,
                page_size,
                visit,
            )
        })?;
        let read = found.read;
        let more = found.hits.len() > read;
        let next = match read.checked_sub(1).and_then(|last| found.hits.get(last)) {
            Some(last) if more => Some(found.columns(last)?),
            _ => None,
        };
        Ok((runtime, next))
    }

    pub(super) fn page_rows(
        runtime: &TableRuntime,
        rows: &mut dyn Sink,
        read: &mut dyn FnMut(&mut Bodies<'_>) -> Result<Found, StorageError>,
    ) -> Result<Found, StorageError> {
        let data = &runtime.layout.data;
        read(&mut |found, at, stored| {
            let hit = &found.hits[at];
            data.row(rows, found.id(hit), hit.creation_time, stored)?;
            Ok(true)
        })
    }

    pub(super) fn documents<T>(
        &self,
        table: &TableRuntime,
        work: impl FnOnce(&mut Documents<'_, '_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let identity = self.identity_key.read();
        let mut work = Some(work);
        let mut out = None;
        self.documents_run(table, &identity, &mut |documents| {
            if let Some(work) = work.take() {
                out = Some(work(documents)?);
            }
            Ok(())
        })?;
        out.ok_or_else(|| StorageError::Invariant("document work did not run".to_owned()))
    }

    pub(super) fn documents_run(
        &self,
        table: &TableRuntime,
        identity: &str,
        work: &mut dyn FnMut(&mut Documents<'_, '_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        self.driver
            .keys(&mut |keys| work(&mut keys.documents(&table.def.name, identity, &table.layout)))
    }

    pub(super) fn doc_has(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        let table = self.store().runtime(table)?;
        self.documents(&table, |documents| documents.has(id))
    }

    fn doc_stored<T>(
        &self,
        table: &TableRuntime,
        id: &str,
        read: &mut StoredRead<'_, T>,
    ) -> Result<Option<T>, StorageError> {
        let mut out = None;
        self.documents(table, |documents| {
            documents.visit(&mut std::iter::once(id), &mut |_, time, stored| {
                out = Some(read(time, stored)?);
                Ok(())
            })
        })?;
        Ok(out)
    }

    /// docs/spec/fields/base.yaml, Unwritten
    #[expect(
        clippy::option_option,
        reason = "a row that holds no value at the path and no row differ"
    )]
    pub(super) fn doc_at(
        &self,
        table: &str,
        id: &str,
        path: &str,
    ) -> Result<Option<Option<value::Value>>, StorageError> {
        let table = self.store().runtime(table)?;
        let data = &table.layout.data;
        self.doc_stored(&table, id, &mut |_, stored| {
            entry_at(data.entries(stored)?, path).map_err(unread)
        })
    }

    pub(super) fn doc_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        let table = self.store().runtime(table)?;
        let data = &table.layout.data;
        let read = self.doc_stored(&table, id, &mut |time, stored| {
            Ok((time, data.decode(stored)?))
        })?;
        let Some((time, mut fields)) = read else {
            return Ok(None);
        };
        fields.insert("_id".to_owned(), value::Value::String(id.to_owned()));
        fields.insert("_creationTime".to_owned(), value::Value::Float64(time));
        Ok(Some(value::Value::Object(fields)))
    }

    #[expect(
        clippy::option_option,
        reason = "a row that holds the value and one that holds no row differ"
    )]
    pub(super) fn doc_patched(
        &self,
        table: &TableRuntime,
        id: &str,
        path: &str,
        value: Option<value::Value>,
    ) -> Result<Option<Option<DocWrite<'static>>>, StorageError> {
        let data = &table.layout.data;
        let mut value = value;
        let read = self.doc_stored(table, id, &mut |time, stored| {
            Ok((time, data.patched(stored, path, value.take())?))
        })?;
        Ok(read.map(|(creation_time, patched)| {
            patched.map(|data| DocWrite {
                table: table.def.name.clone(),
                id: id.to_owned(),
                data: std::borrow::Cow::Owned(data),
                creation_time,
                insert: false,
            })
        }))
    }

    pub(super) fn doc_before(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<value::Object>, StorageError> {
        Ok(match self.doc_read(table, id)? {
            Some(value::Value::Object(fields)) => Some(fields),
            _ => None,
        })
    }

    pub(super) fn doc_image(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        let table = self.store().runtime(table)?;
        let Some(doc) = self.documents(&table, |documents| documents.read(id))? else {
            return Ok(None);
        };
        let mut fields = table.layout.data.decode(doc.data())?;
        fields.insert("_id".to_owned(), value::Value::String(id.to_owned()));
        fields.insert(
            "_creationTime".to_owned(),
            value::Value::Float64(doc.creation_time()),
        );
        Ok(Some(value::Value::Object(fields)))
    }

    pub(super) fn doc_row(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<(Vec<u8>, usize)>, StorageError> {
        let runtime = self.store().runtime(table)?;
        let data = &runtime.layout.data;
        let mut measure = super::walk::Measure::new(runtime.walk.as_deref());
        let mut row = None;
        self.documents(&runtime, |documents| {
            documents.visit(&mut std::iter::once(id), &mut |id, creation_time, bytes| {
                let (object, size) = data.object(id, creation_time, bytes, &[])?;
                row = Some((object, size, data.references(bytes, &measure)?));
                Ok(())
            })
        })?;
        let Some((object, size, ids)) = row else {
            return Ok(None);
        };
        Ok(Some((object, size - self.weigh(&mut measure, &ids)?)))
    }

    /// docs/spec/fields/disclosure.yaml, Manifest
    pub(super) fn doc_rows_returned(
        &self,
        table: &str,
        ids: &[String],
        keys: &[String],
    ) -> Result<Page, StorageError> {
        let runtime = self.store().runtime(table)?;
        let data = &runtime.layout.data;
        let fields: Vec<String> = runtime
            .def
            .merge_fields
            .iter()
            .map(|field| field.field.as_str())
            .filter(|field| {
                let root = field.split('.').next().unwrap_or(field);
                keys.is_empty() || keys.iter().any(|key| key == root)
            })
            .map(str::to_owned)
            .collect();
        let mut lacking = Vec::new();
        let mut rows = Records::default();
        self.documents(&runtime, |documents| {
            documents.visit(
                &mut ids.iter().map(String::as_str),
                &mut |id, creation_time, bytes| {
                    Self::fields_unheld(&runtime, id, bytes, &fields, &mut lacking)?;
                    data.row(&mut rows, id, creation_time, bytes).map(drop)
                },
            )
        })?;
        for (id, field) in lacking {
            let optional = runtime
                .def
                .merge_fields
                .iter()
                .any(|def| def.field == field && def.optional);
            if !optional {
                return Err(super::fields::pending(table, &id, &field));
            }
        }
        Ok(Page {
            shape: self.store().shape_id(data),
            rows: rows.finish(),
            next: None,
        })
    }

    /// docs/spec/mutations/commit/timestamps.yaml, Allocate
    pub(super) fn commit_ts_floor(&self) -> Result<i64, StorageError> {
        Ok(self
            .bootstrap_i64_read(crate::keyspace::bootstrap::COMMIT_TS_FLOOR_KEY)?
            .unwrap_or(0))
    }

    pub(super) fn commit_ts_allocate(&self) -> Result<i64, StorageError> {
        let next = self.store().clock.lock().reading.wall_ns().max(
            self.commit_ts_floor()?
                .checked_add(1)
                .ok_or_else(|| StorageError::Invariant("commit timestamp overflow".to_owned()))?,
        );
        self.commit_ts_write(next)?;
        Ok(next)
    }

    /// docs/spec/mutations/commit/timestamps.yaml, Allocate
    pub(super) fn commit_ts_observe(&self, ts: i64) -> Result<(), StorageError> {
        if ts > self.commit_ts_floor()? {
            self.commit_ts_write(ts)?;
        }
        Ok(())
    }

    fn commit_ts_write(&self, ts: i64) -> Result<(), StorageError> {
        self.write_bootstrap(
            crate::keyspace::bootstrap::COMMIT_TS_FLOOR_KEY,
            &crate::keyspace::bootstrap::number(ts),
        )
    }

    /// docs/spec/mutations/scheduler.yaml, Unreplicated; docs/spec/fields/merge.yaml, Assigned
    fn held_written(
        &self,
        batch: &mut WriteBatch<'_>,
        held: Vec<crate::FieldWrite>,
        push: Option<&crate::types::CommitPush>,
        minted: super::fields::Minted,
    ) -> Result<(Vec<crate::types::push::HeldRow>, super::fields::Minted), StorageError> {
        if held.is_empty() {
            return Ok((Vec::new(), minted));
        }
        let Some(push) = push else {
            let held = self.held_commit(
                batch,
                held,
                None,
                crate::Handed::Unnamed,
                &value::Value::Null,
                &[],
            )?;
            return Ok((held, minted));
        };
        let held = self.held_commit(
            batch,
            held,
            Some(&crate::held::Mutation {
                id: push.record.mutation_id.clone(),
                time: push.record.mutation_time,
                push: Some(minted.0.next),
            }),
            push.handed,
            &push.record.args,
            &push.declared,
        )?;
        Ok((held, self.fields_writer()?))
    }

    pub(super) fn commit_batch(
        &self,
        batch: &mut WriteBatch,
        mut options: CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        #[cfg(feature = "counters")]
        let _commit = crate::Phase::enter("commit");
        let minted = self.fields_minted(batch)?;
        let requires_commit_ts = options.commit_ts
            || options.mutation_result_commit_ts
            || options
                .push
                .as_ref()
                .is_some_and(|push| push.after_images_commit_ts)
            || !batch.commit_ts_doc_writes.is_empty();
        let timestamp = if requires_commit_ts {
            let timestamp = self.commit_ts_allocate()?;
            resolve_pending_commit_ts(batch, &mut options, timestamp)?;
            Some(timestamp)
        } else {
            None
        };
        let writes = std::mem::take(&mut batch.field_writes);
        #[cfg(feature = "counters")]
        let held_phase = crate::Phase::enter("held");
        let (held, writes) = self.held_split(writes)?;
        let (held, minted) = self.held_written(batch, held, options.push.as_ref(), minted)?;
        #[cfg(feature = "counters")]
        drop(held_phase);
        #[cfg(feature = "counters")]
        let fields_phase = crate::Phase::enter("fields");
        let fresh = batch.fresh_ids.clone();
        let absent = self.fields_absent_before(&writes)?;
        let before = self.fields_held_before(&writes)?;
        let authored = match &options.push {
            Some(push) => {
                let base = Some((push.handed, &push.record.args));
                let authored = self.fields_commit(
                    (&push.mutation_id, minted),
                    &fresh,
                    &absent,
                    &before,
                    writes,
                    (base, push.under.claim()),
                )?;
                Self::fields_rendered(batch, &authored.rendered)?;
                Some(authored)
            }
            None if writes.is_empty() => None,
            None => {
                let rendered = self.fields_folded(&fresh, &absent, writes)?;
                Self::fields_rendered(batch, &rendered)?;
                None
            }
        };
        #[cfg(feature = "counters")]
        drop(fields_phase);
        let mut result = self.commit(batch, &options)?;
        if let (Some(mut push), Some(authored)) = (options.push.take(), authored) {
            #[cfg(feature = "counters")]
            let _named = crate::Phase::enter("named");
            let mut named: FxHashMap<(&str, &str), Vec<String>> = FxHashMap::default();
            for (table, row, field) in &authored.named {
                named
                    .entry((table.as_str(), row.as_str()))
                    .or_default()
                    .push(field.clone());
            }
            for row in &held {
                named
                    .entry((row.table.as_str(), row.row_id.as_str()))
                    .or_default()
                    .push(row.name.clone());
            }
            name(&mut push.record.after_images, &named);
            drop(named);
            for (place, value) in authored.shown {
                self.fields_show(&mut push.record.after_images, &place, value)?;
            }
            push.record.counter = authored.counter;
            push.record.clock = authored.clock;
            push.record.minted = authored.minted;
            push.record.fields = authored.fields;
            push.record.held = held;
            // docs/spec/mutations/commit/timestamps.yaml, Creation
            for image in &push.record.after_images {
                if let crate::push::Image::Value { creation_time, .. } = image {
                    self.creation_time_note(*creation_time);
                }
            }
            self.write_push_envelope(push, &options.mutation, &result)?;
        }
        result.commit_ts = timestamp;
        Ok(result)
    }

    /// docs/spec/storage/ids.md, Reached; docs/spec/sync/peers.yaml, Committed
    pub(super) fn rows_write<'b>(
        &self,
        batch: &'b mut WriteBatch<'_>,
        source: CommitSource,
    ) -> Result<(&'b WriteBatch<'b>, BatchRows<'b>), StorageError> {
        self.refs_note(batch)?;
        self.refs_written(batch)?;
        let batch: &'b WriteBatch<'_> = batch;
        let rows = BatchRows::new(batch);
        if source == CommitSource::Local {
            self.origin_bases_capture(batch, &rows)?;
        }
        self.write_rows(batch, &rows)?;
        Ok((batch, rows))
    }

    #[inline(never)]
    fn write_rows(&self, batch: &WriteBatch, rows: &BatchRows<'_>) -> Result<(), StorageError> {
        for run in batch.doc_writes.chunk_by(|a, b| a.table == b.table) {
            let Some(first) = run.first() else { continue };
            let table = self.store().runtime(&first.table)?;
            for write in run {
                if rows.data_only(&write.table, &write.id).is_none() {
                    self.creation_time_note(write.creation_time);
                }
            }
            self.documents(&table, |documents| {
                run.iter().try_for_each(|write| {
                    let data_only = rows.data_only(&write.table, &write.id);
                    Self::doc_written(documents, write, &table, data_only)
                })
            })?;
        }
        for run in batch.deletes.chunk_by(|a, b| a.table == b.table) {
            let Some(first) = run.first() else { continue };
            let table = self.store().runtime(&first.table)?;
            self.documents(&table, |documents| {
                run.iter()
                    .try_for_each(|delete| documents.delete(&Token(()), &delete.id).map(drop))
            })?;
        }
        Ok(())
    }

    /// docs/spec/storage/ids.md, Kept
    fn id_mapping_kept(&self, mapping: &IdMap) -> Result<IdMap, StorageError> {
        if mapping.mapping != (IdMappingContent::Deleted { convex_id: None }) {
            return Ok(mapping.clone());
        }
        let held = self
            .id_read(&mapping.table, &mapping.local_id)?
            .and_then(|held| held.convex_id().map(str::to_owned));
        Ok(IdMap {
            mapping: IdMappingContent::Deleted { convex_id: held },
            ..mapping.clone()
        })
    }

    /// docs/spec/fields/log.yaml, Render
    pub(super) fn commit_rendered(
        &self,
        write: DocWrite<'_>,
    ) -> Result<CommitResult, StorageError> {
        self.commit(
            &mut WriteBatch {
                doc_writes: vec![write],
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                changes: CommitChanges::Rows,
                ..CommitOptions::default()
            },
        )
    }

    pub(super) fn commit(
        &self,
        batch: &mut WriteBatch,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        #[cfg(feature = "counters")]
        let _rows = crate::Phase::enter("rows");
        self.store().validate_batch_placement(batch, options)?;
        self.held_fell(&batch.deletes)?;
        for mapping in &batch.id_mappings {
            Ident::decode(&mapping.table)?;
        }
        if options.kept == CommitKept::Carried {
            self.items_carry(batch, options.push.is_some())?;
        }
        let (written, rows) = self.rows_write(batch, options.source)?;
        for mapping in &written.id_mappings {
            if mapping.mapping == IdMappingContent::Local
                && rows.fresh(&mapping.table, &mapping.local_id)
            {
                self.id_minted(mapping)?;
                continue;
            }
            let mapping = self.id_mapping_kept(mapping)?;
            self.id_rewrite(&mapping)?;
        }
        for job in &written.schedules {
            self.schedule_write(job)?;
        }
        if let Some(completion) = &written.completes {
            self.schedule_complete_held(completion)?;
        }
        for cancel in &written.cancels {
            let canceled = if options.source == CommitSource::Device {
                self.schedule_cancel_local(&cancel.job_id, cancel.now_ms)?
            } else {
                self.schedule_cancel(&cancel.job_id, cancel.now_ms)?
            };
            // docs/spec/mutations/scheduler.yaml, Ended
            if let (Some(job), Some(push)) = (canceled, &options.push)
                && job.call.as_deref() == Some(push.mutation_id.as_str())
            {
                self.schedule_ended(&job)?;
            }
        }
        for storage_id in &written.file_deletes {
            self.file_delete(storage_id)?;
        }
        let mut result = self.write_commit(Vec::new(), options)?;
        #[cfg(feature = "counters")]
        let _dirty = crate::Phase::enter("dirty");
        if options.source == CommitSource::Local {
            self.write_dirty_heads_for_batch(result.commit_seq, written, &rows)?;
        }
        if options.changes == CommitChanges::Rows {
            let written = std::mem::take(&mut batch.doc_writes)
                .into_iter()
                .map(|write| (write.table, write.id));
            let deleted = std::mem::take(&mut batch.deletes)
                .into_iter()
                .map(|delete| (delete.table, delete.id));
            result.rows = written
                .chain(deleted)
                .map(|(table, document_id)| RowKey { table, document_id })
                .collect();
        }
        Ok(result)
    }

    /// docs/spec/storage/outbox.md, Kept
    #[inline(never)]
    fn items_carry(&self, batch: &WriteBatch, asks: bool) -> Result<(), StorageError> {
        let mut items: BTreeMap<(&str, &str), Carry<'_>> = BTreeMap::new();
        for write in &batch.doc_writes {
            if write.table != REVISIONS {
                if self.store().def(&write.table)?.placement == TablePlacement::Device {
                    items.insert(
                        (&write.table, &write.id),
                        Carry::Row(write.creation_time, &write.data),
                    );
                }
                continue;
            }
            let unread = |refusal| StorageError::unread("a written revision", &refusal);
            // docs/spec/principles.yaml, Cost
            let origin = value::Entries::new(&write.data)
                .map_err(unread)?
                .find(|(name, _)| *name == "origin")
                .map(|(_, origin)| value::Value::decode(origin))
                .transpose()
                .map_err(unread)?;
            if alone(origin.as_ref()) {
                // docs/spec/mutations/revisions.yaml, Refused
                if asks && self.alone_held(&write.id)? {
                    continue;
                }
                items.insert(
                    ("", &write.id),
                    Carry::Rejected(write.creation_time, &write.data),
                );
            } else if !write.insert && self.alone_held(&write.id)? {
                items.insert(("", &write.id), Carry::Retracted);
            }
        }
        for delete in &batch.deletes {
            if delete.table == REVISIONS {
                // docs/spec/mutations/revisions.yaml, Refused
                if !asks && self.alone_held(&delete.id)? {
                    items.insert(("", &delete.id), Carry::Retracted);
                }
            } else if self.store().def(&delete.table)?.placement == TablePlacement::Device {
                items.insert((&delete.table, &delete.id), Carry::Gone);
            }
        }
        self.items_lay(&items)
    }

    fn alone_held(&self, id: &str) -> Result<bool, StorageError> {
        Ok(alone(
            self.doc_before(REVISIONS, id)?
                .as_ref()
                .and_then(|fields| fields.get("origin")),
        ))
    }

    /// docs/spec/storage/outbox.md, Kept, Restored
    pub(super) fn items_lay(
        &self,
        items: &BTreeMap<(&str, &str), Carry<'_>>,
    ) -> Result<(), StorageError> {
        if items.is_empty() {
            return Ok(());
        }
        let identity = self.identity_key.read();
        // docs/spec/storage/outbox.md, Restored
        self.driver.keys(&mut |keys| {
            if !keys.restore_owes(&identity)? {
                return Ok(());
            }
            for ((table, id), carry) in items {
                let table = if table.is_empty() { REVISIONS } else { table };
                let gone = matches!(carry, Carry::Gone | Carry::Retracted);
                keys.restore_skip(&identity, (table, id), gone)?;
            }
            Ok(())
        })?;
        let mut record = ItemRecord::new(&identity);
        for (&(table, id), carry) in items {
            match carry {
                Carry::Row(created, fields) => record.row(table, id, *created, fields),
                Carry::Gone => record.gone(table, id),
                Carry::Rejected(created, fields) => record.rejected(id, *created, fields),
                Carry::Retracted => record.retracted(id),
                Carry::Job(fields) => record.job(id, fields),
            }
        }
        self.driver.outbox_items(record)
    }

    /// docs/spec/storage/layout.md, Accepted
    #[inline(never)]
    fn origin_bases_capture(
        &self,
        batch: &WriteBatch,
        rows: &BatchRows<'_>,
    ) -> Result<(), StorageError> {
        let written = batch
            .doc_writes
            .iter()
            .filter(|write| !rows.fresh(&write.table, &write.id))
            .map(|write| (&write.table, &write.id))
            .chain(
                batch
                    .deletes
                    .iter()
                    .map(|delete| (&delete.table, &delete.id)),
            );
        for (table, id) in written {
            self.origin_base_capture(table, id)?;
        }
        Ok(())
    }

    fn doc_written(
        documents: &mut Documents<'_, '_>,
        doc_write: &DocWrite<'_>,
        table: &TableRuntime,
        data_only: Option<&Doc>,
    ) -> Result<(), StorageError> {
        let data = &table.layout.data;
        if let Some(stored) = data_only {
            let doc = data.stored(&doc_write.data, doc_write.creation_time, &[])?;
            if !documents.update_data(&Token(()), &doc_write.id, doc, stored)? {
                return Err(StorageError::Invariant(format!(
                    "data-only update target was missing: {} {}",
                    doc_write.table, doc_write.id
                )));
            }
            return Ok(());
        }
        let doc = data.keyed(&doc_write.data, doc_write.creation_time)?;
        documents.write(&Token(()), &doc_write.id, doc, doc_write.insert)
    }
}
