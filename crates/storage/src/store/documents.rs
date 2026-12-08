use std::collections::hash_map::Entry;

use sequence::Kind;

use super::batch::BatchRows;
use super::walk::Walk;
use super::{
    Arc, ColValue, CommitOptions, CommitResult, CommitSource, DEFAULT_READ_PAGE, DeleteIn,
    DocWrite, EmbeddedStore, FxHashMap, FxHashSet, Ident, Page, READ_CAP, ReadSpec, StorageError,
    TableDef, Txn, WriteBatch, resolve_pending_commit_ts,
};
use crate::data::{Records, Sink};
use crate::fields::Kinds;
use crate::keyspace::documents::{Bodies, Doc, Documents, Found, Layout, Path, Scan};
use crate::types::{Bound, CommitChanges, IdMapping, IdMappingContent, RowKey};

pub(super) struct TableRuntime {
    /// Every collaborative field, each a top-level one, in ascending order: a queued image of a
    /// row leaves them out.
    pub(super) merged: Vec<Arc<str>>,
    pub(super) def: Arc<TableDef>,
    pub(super) layout: Layout,
    pub(super) walk: Option<Arc<Walk>>,
    /// The document validator a written row is checked against.
    pub(super) validator: Option<value::Validator>,
    /// docs/spec/fields/disclosure.yaml, Accessors: [`Self::validator`], collaborative fields optional.
    /// Each collaborative field's member validator, beside `def.merge_fields`: a set's.
    pub(super) members: Vec<Option<value::Validator>>,
    /// Each collaborative field's kind, beside `def.merge_fields`.
    pub(super) kinds: Vec<Kind>,
}

/// The active schema's tables, each one's runtime made at its first touch (a read, a write, an
/// index or its validator) and kept for the instance's life: a table nobody touches never builds
/// (docs/spec/runtime/handlers.yaml, Touched).
#[derive(Clone, Default)]
pub(super) struct Tables {
    declared: FxHashMap<String, Table>,
    /// docs/spec/fields/lineage.yaml, Filed: the tables a collaborative field of a replicated table
    /// types an id of, read from their declared validators at the first question.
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
    /// Every table of `schema`, none built.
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

    /// The definition of `table`, which builds nothing.
    pub(super) fn def(&self, table: &str) -> Option<Arc<TableDef>> {
        self.declared
            .get(table)
            .map(|table| Arc::clone(table.def()))
    }

    /// Every table's definition, in no order.
    pub(super) fn defs(&self) -> impl Iterator<Item = Arc<TableDef>> + '_ {
        self.declared.values().map(|table| Arc::clone(table.def()))
    }

    /// The runtime of `table`, built at this first touch; `None` for a table the schema does not
    /// declare.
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

    /// Every table's runtime, each built at this touch if none was.
    pub(super) fn every(&mut self) -> Result<Vec<Arc<TableRuntime>>, StorageError> {
        let names: Vec<String> = self.declared.keys().cloned().collect();
        let mut out = Vec::with_capacity(names.len());
        for name in names {
            out.extend(self.runtime(&name)?);
        }
        Ok(out)
    }

    /// docs/spec/fields/lineage.yaml, Filed: whether a collaborative field of any replicated table
    /// types an id of `table`, read from each such table's declared validator, so no table's
    /// runtime is built for the answer.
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
    /// Builds every table's runtime once and drops it, so a schema whose validators do not build
    /// is refused before it is set up rather than at its first touch
    /// (docs/spec/runtime/handlers.yaml, Touched).
    ///
    /// # Errors
    /// The refusal the first table that does not build answers.
    pub fn touch(&self) -> Result<(), StorageError> {
        #[cfg(feature = "counters")]
        let _phase = crate::Phase::enter("table runtimes");
        Tables::new(self).every().map(drop)
    }
}

impl TableRuntime {
    /// Builds what reads and writes of `def` need from its validators, each built from its
    /// encoding here and dropped once compiled.
    pub(super) fn new(def: Arc<TableDef>) -> Result<Self, StorageError> {
        let built = |encoded: Option<&value::Encoded>| {
            encoded
                .map(value::Encoded::value)
                .transpose()
                .map_err(|refusal| StorageError::Invariant(format!("a held validator: {refusal}")))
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
                || !batch.data_only_ids.is_empty()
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

/// The typed scan a read of `index` under `bounds` takes; a read that names no index takes no bounds.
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

/// The documents `scan` finds, up to `limit`, the first `bodies` of them with their bodies.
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

/// Names on each value image the collaborative fields `named` holds for its row.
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

impl Txn<'_> {
    pub(super) fn read_page(&self, spec: &ReadSpec) -> Result<Page, StorageError> {
        let mut rows = Records::default();
        let (runtime, next) = self.scan_page(spec, &mut rows)?;
        Ok(self.page_of(&runtime, rows, next))
    }

    /// The rows of one page `spec` reads, written to `rows`, with the table they belong to and
    /// the key the next page resumes after.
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
        // A page ends at `page_size` rows or once its rows hold a store step's bytes, whichever
        // comes first, and at least one row: the hit past the last body read only tells whether
        // more follow, so its body is never read.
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

    /// The rows `read` reads, written to `rows` as they are stored, and what the read found.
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

    /// The page `rows` make, the rows `found` read.
    pub(super) fn page_of(
        &self,
        runtime: &TableRuntime,
        rows: Records,
        next: Option<Vec<ColValue>>,
    ) -> Page {
        Page {
            shape: self.store().shape_id(&runtime.layout.data),
            rows: rows.finish(),
            next,
        }
    }

    /// Runs `work` on `table`'s documents in this store's identity partition.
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

    /// The document, its id and creation time among its fields.
    pub(super) fn doc_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        let table = self.store().runtime(table)?;
        let data = &table.layout.data;
        let mut read = None;
        self.documents(&table, |documents| {
            documents.visit(&mut std::iter::once(id), &mut |_, time, stored| {
                read = Some((time, data.decode(stored)?));
                Ok(())
            })
        })?;
        let Some((time, mut fields)) = read else {
            return Ok(None);
        };
        fields.insert("_id".to_owned(), value::Value::String(id.to_owned()));
        fields.insert("_creationTime".to_owned(), value::Value::Float64(time));
        Ok(Some(value::Value::Object(fields)))
    }

    /// The write that sets the field at the dotted `path` of the row `id` to `value`, or removes
    /// it for `None`, built from one read of the row where the engine keeps it, its other fields
    /// never decoded. `None` when no row holds `id`, so, as Convex's `db.patch` of a missing
    /// document, it writes nothing; `Some(None)` when the row holds that already.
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
        let mut read = None;
        self.documents(table, |documents| {
            documents.visit(&mut std::iter::once(id), &mut |_, time, stored| {
                read = Some((time, data.patched(stored, path, value.take())?));
                Ok(())
            })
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

    /// The stored row `id` before a change the field log makes: its fields, its id and creation
    /// time among them.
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

    /// The document's plain fields as the store holds them, its id and creation time among
    /// them: the image a watch matches its reads against, which a collaborative field never
    /// moves.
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

    /// The documents of `table` that `ids` names, in that order, as the rows its table stores; an
    /// id no row holds is left out.
    pub(super) fn doc_rows_by_id(&self, table: &str, ids: &[String]) -> Result<Page, StorageError> {
        let runtime = self.store().runtime(table)?;
        debug_assert!(Ident::decode(&runtime.def.name).is_ok());
        let data = &runtime.layout.data;
        let mut rows = Records::default();
        self.documents(&runtime, |documents| {
            documents.visit(
                &mut ids.iter().map(String::as_str),
                &mut |id, creation_time, bytes| {
                    data.row(&mut rows, id, creation_time, bytes).map(drop)
                },
            )
        })?;
        Ok(Page {
            shape: self.store().shape_id(data),
            rows: rows.finish(),
            next: None,
        })
    }

    /// The document `id` of `table` as a handler receives it, encoded, and the size of its fields
    /// as Convex counts them; `None` when the table holds no such row.
    pub(super) fn doc_row(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<(Vec<u8>, usize)>, StorageError> {
        let runtime = self.store().runtime(table)?;
        let data = &runtime.layout.data;
        let mut row = None;
        self.documents(&runtime, |documents| {
            documents.visit(&mut std::iter::once(id), &mut |id, creation_time, bytes| {
                row = Some(data.object(id, creation_time, bytes, &[])?);
                Ok(())
            })
        })?;
        Ok(row)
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

    /// The newest commit timestamp the store has allocated or seen the deployment answer at:
    /// every row it holds carries a `db.vars.commitTs` at or below it, and the next commit that
    /// allocates one allocates past it.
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

    /// Raises the floor to `ts`, a deployment timestamp at or past every commit timestamp the
    /// rows landing beside it carry, so a commit that follows them allocates past them.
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

    /// docs/spec/sync/peers.yaml, Effects: the queuing commit completes `framed` with its
    /// record's counter, rows and the rows they stand on, stamped `stamp`, and queues it; one
    /// not `gated` waits on its gate unstamped until its first send stamps it (Stamp).
    fn commit_frame(
        &self,
        framed: crate::types::Framed,
        record: &crate::push::Push,
        (stamp, gated): (u64, bool),
    ) -> Result<(), StorageError> {
        let crate::types::Framed { mut frame, before } = framed;
        let turn = self.session_turn(record.counter)?;
        (frame.draw, frame.counter) = (turn.draw, turn.counter);
        frame.push = record.counter;
        frame.stamp = stamp;
        if !gated {
            self.session_waits(turn)?;
        }
        frame.fields.clone_from(&record.fields);
        for (author, turn) in self.fields_needs(&frame.fields)? {
            frame.needs.push(crate::push::Need {
                author,
                draw: turn.draw,
                counter: turn.counter,
            });
        }
        frame
            .needs
            .sort_unstable_by_key(|need| (need.author, need.draw, need.counter));
        frame.needs.dedup();
        let framed = self.held_framed(&record.held, frame.author)?;
        frame.held = super::session::held(&frame.images, &record.held, framed)?;
        frame.writer = self.held_writer(&frame.held)?;
        frame.succeeds = self.held_succeeds(record.counter)?;
        self.session_queued(&frame, &record.mutation_id, &before)?;
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the commit's one pass, with the bench's phase guards beside it"
    )]
    pub(super) fn commit_batch(
        &self,
        batch: WriteBatch,
        mut options: CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        #[cfg(feature = "counters")]
        let _commit = crate::Phase::enter("commit");
        let requires_commit_ts = options.commit_ts
            || options.mutation_result_commit_ts
            || options
                .push
                .as_ref()
                .is_some_and(|push| push.after_images_commit_ts)
            || !batch.commit_ts_doc_writes.is_empty();
        let mut batch = batch;
        let timestamp = if requires_commit_ts {
            let timestamp = self.commit_ts_allocate()?;
            resolve_pending_commit_ts(&mut batch, &mut options, timestamp)?;
            Some(timestamp)
        } else {
            None
        };
        let writes = std::mem::take(&mut batch.field_writes);
        #[cfg(feature = "counters")]
        let held_phase = crate::Phase::enter("held");
        let (held, writes) = self.held_split(writes)?;
        let (stamp, gated) = match options.push.as_ref().and_then(|push| push.framed.as_ref()) {
            Some(_) => {
                let rows = BatchRows::new(&batch);
                let names = self.session_marked(
                    held.iter()
                        .filter(|write| !rows.fresh(&write.row.table, &write.row.document_id))
                        .map(|write| {
                            (
                                write.row.table.as_str(),
                                write.row.document_id.as_str(),
                                write.field.as_str(),
                            )
                        }),
                )?;
                if self.session_queue_gated(names)? {
                    (self.session_stamp()?, true)
                } else {
                    (crate::keyspace::session::WAITING, false)
                }
            }
            None => (0, true),
        };
        let held = match &options.push {
            _ if held.is_empty() => Vec::new(),
            Some(push) => self.held_commit(
                &mut batch,
                held,
                Some(&crate::held::Mutation {
                    id: push.record.mutation_id.clone(),
                    time: push.record.mutation_time,
                }),
                (push.handed, stamp),
                &push.record.args,
                &push.declared,
            )?,
            None => {
                self.held_commit(&mut batch, held, None, (None, 0), &value::Value::Null, &[])?
            }
        };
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
                let authored =
                    self.fields_commit(&push.mutation_id, &fresh, &absent, &before, writes, base)?;
                Self::fields_rendered(&mut batch, &authored.rendered)?;
                Some(authored)
            }
            None if writes.is_empty() => None,
            None => {
                let rendered = self.fields_folded(&fresh, &absent, writes)?;
                Self::fields_rendered(&mut batch, &rendered)?;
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
            if let Some(framed) = push.framed.as_deref_mut() {
                name(&mut framed.frame.images, &named);
            }
            drop(named);
            for (place, value) in authored.shown {
                self.fields_show(&mut push.record.after_images, &place, value)?;
            }
            push.record.counter = authored.counter;
            push.record.clock = authored.clock;
            push.record.minted = authored.minted;
            push.record.fields = authored.fields;
            push.record.held = held;
            if let Some(framed) = push.framed.take() {
                self.commit_frame(*framed, &push.record, (stamp, gated))?;
            }
            self.write_push_envelope(push, &options.mutation, &result)?;
        }
        result.commit_ts = timestamp;
        Ok(result)
    }

    #[inline(never)]
    fn write_rows(&self, batch: &WriteBatch, rows: &BatchRows<'_>) -> Result<(), StorageError> {
        if batch.deletes.is_empty() && batch.doc_writes.len() == 1 {
            let doc_write = &batch.doc_writes[0];
            let table = self.store().runtime(&doc_write.table)?;
            let data_only = rows.data_only(&doc_write.table, &doc_write.id);
            self.doc_write(doc_write, &table, data_only)?;
        } else if batch.doc_writes.is_empty() && batch.deletes.len() == 1 {
            let delete = &batch.deletes[0];
            let table = self.store().runtime(&delete.table)?;
            self.write_delete(delete, &table)?;
        } else {
            let mut tables: FxHashMap<&str, Arc<TableRuntime>> = FxHashMap::default();
            let names = batch.doc_writes.iter().map(|write| write.table.as_str());
            for name in names.chain(batch.deletes.iter().map(|delete| delete.table.as_str())) {
                if let Entry::Vacant(entry) = tables.entry(name) {
                    entry.insert(self.store().runtime(name)?);
                }
            }

            for doc_write in &batch.doc_writes {
                let table = &tables[doc_write.table.as_str()];
                let data_only = rows.data_only(&doc_write.table, &doc_write.id);
                self.doc_write(doc_write, table, data_only)?;
            }
            for delete in &batch.deletes {
                let table = &tables[delete.table.as_str()];
                self.write_delete(delete, table)?;
            }
        }
        Ok(())
    }

    /// `mapping` as a batch writes it, keeping the hosted id the store holds for its row: a
    /// deletion's writer read the mapping before its commit, and a settlement may have mapped the
    /// row since, so a deletion naming no hosted id never erases one.
    fn id_mapping_kept(&self, mapping: &IdMapping) -> Result<IdMapping, StorageError> {
        if mapping.mapping != (IdMappingContent::Deleted { convex_id: None }) {
            return Ok(mapping.clone());
        }
        let held = self
            .id_read(&mapping.table, &mapping.local_id)?
            .and_then(|held| held.convex_id().map(str::to_owned));
        Ok(IdMapping {
            mapping: IdMappingContent::Deleted { convex_id: held },
            ..mapping.clone()
        })
    }

    pub(super) fn commit(
        &self,
        mut batch: WriteBatch,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        #[cfg(feature = "counters")]
        let _rows = crate::Phase::enter("rows");
        let batch = &mut batch;
        self.store().validate_batch_placement(batch, options)?;
        self.held_fell(&batch.deletes)?;
        self.refs_note(batch)?;
        let changes = if options.changes == CommitChanges::Include {
            batch.changes()?
        } else {
            Vec::new()
        };
        for mapping in &batch.id_mappings {
            Ident::decode(&mapping.table)?;
        }

        let rows = BatchRows::new(batch);
        if options.source == CommitSource::Local {
            self.origin_bases_capture(batch, &rows)?;
        }
        self.write_rows(batch, &rows)?;
        for mapping in &batch.id_mappings {
            if mapping.mapping == IdMappingContent::Local
                && rows.fresh(&mapping.table, &mapping.local_id)
            {
                self.id_minted(mapping)?;
                continue;
            }
            let mapping = self.id_mapping_kept(mapping)?;
            self.id_write(&mapping)?;
        }
        for job in &batch.schedules {
            self.schedule_write(job)?;
        }
        if let Some(completion) = &batch.completes {
            self.schedule_complete_held(completion)?;
        }
        for cancel in &batch.cancels {
            if options.source == CommitSource::Device {
                self.schedule_cancel_local(&cancel.job_id, cancel.now_ms)?;
            } else {
                self.schedule_cancel(&cancel.job_id, cancel.now_ms)?;
            }
        }
        for storage_id in &batch.file_deletes {
            self.file_delete(storage_id)?;
        }
        let written = if options.changes == CommitChanges::Omit {
            Vec::new()
        } else {
            batch
                .doc_writes
                .iter()
                .map(|write| (&write.table, &write.id))
                .chain(
                    batch
                        .deletes
                        .iter()
                        .map(|delete| (&delete.table, &delete.id)),
                )
                .map(|(table, id)| RowKey {
                    table: table.clone(),
                    document_id: id.clone(),
                })
                .collect()
        };
        let result = self.write_commit(written, changes, options)?;
        #[cfg(feature = "counters")]
        let _dirty = crate::Phase::enter("dirty");
        if options.source == CommitSource::Local {
            self.write_dirty_heads_for_batch(result.commit_seq, batch, &rows)?;
        }
        Ok(result)
    }

    /// Keeps, before a local write first stands on a synced row, the row the deployment last
    /// accepted for it, which the write is about to replace.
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

    pub(super) fn doc_write(
        &self,
        doc_write: &DocWrite<'_>,
        table: &TableRuntime,
        data_only: bool,
    ) -> Result<(), StorageError> {
        let data = &table.layout.data;
        let doc = data.stored(&doc_write.data, doc_write.creation_time, &[])?;
        if data_only {
            if !self.documents(table, |documents| {
                documents.update_data(&doc_write.id, doc.data())
            })? {
                return Err(StorageError::Invariant(format!(
                    "data-only update target was missing: {} {}",
                    doc_write.table, doc_write.id
                )));
            }
            return Ok(());
        }
        let doc = data.keyed(doc, &doc_write.data)?;
        self.doc_put(table, &doc_write.id, doc, doc_write.insert)
    }

    /// Writes `doc` under `id`; an `insert` names a row no stored row holds.
    pub(super) fn doc_put(
        &self,
        table: &TableRuntime,
        id: &str,
        doc: Doc,
        insert: bool,
    ) -> Result<(), StorageError> {
        self.creation_time_note(doc.creation_time());
        self.documents(table, |documents| documents.write(id, doc, insert))
    }

    pub(super) fn write_delete(
        &self,
        delete: &DeleteIn,
        table: &TableRuntime,
    ) -> Result<(), StorageError> {
        debug_assert!(Ident::decode(&delete.table).is_ok());
        self.documents(table, |documents| documents.delete(&delete.id).map(drop))
    }
}
