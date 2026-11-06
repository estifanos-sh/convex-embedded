use std::collections::hash_map::Entry;

use sequence::Kind;

use super::batch::BatchRows;
use super::walk::Walk;
use super::{
    resolve_pending_commit_ts, Arc, ColValue, CommitOptions, CommitResult, DeleteIn, DocWrite,
    EmbeddedStore, FxHashMap, Ident, Page, ReadSpec, StorageError, TableDef, Txn, WriteBatch,
    DEFAULT_READ_PAGE, READ_CAP,
};
use crate::data::{Records, Sink};
use crate::fields::Kinds;
use crate::keyspace::documents::{Bodies, Doc, Documents, Found, Layout, Path, Scan, Texts};
use crate::types::{Bound, IdMapping, IdMappingContent, RowKey};

pub(super) struct TableRuntime {
    /// Every collaborative field, each a top-level one, in ascending order: a row's durable copy
    /// leaves them out.
    pub(super) merged: Vec<Arc<str>>,
    pub(super) def: Arc<TableDef>,
    pub(super) layout: Layout,
    pub(super) walk: Option<Walk>,
    /// The document validator a written row is checked against, its collaborative fields free to
    /// be absent.
    pub(super) validator: Option<value::Validator>,
    /// Each collaborative field's member validator, beside `def.merge_fields`: a set's.
    pub(super) members: Vec<Option<value::Validator>>,
    /// Each collaborative field's kind, beside `def.merge_fields`.
    pub(super) kinds: Vec<Kind>,
}

impl TableRuntime {
    /// Every table of `schema`, by name.
    pub(super) fn all(
        schema: &crate::types::StoreSchema,
    ) -> Result<FxHashMap<String, Arc<Self>>, StorageError> {
        schema
            .tables
            .iter()
            .map(|table| Ok((table.name.clone(), Arc::new(Self::new(Arc::clone(table))?))))
            .collect()
    }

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
        let walk = document.as_ref().and_then(Walk::compile);
        let mut merged: Vec<Arc<str>> = def
            .merge_fields
            .iter()
            .map(|field| Arc::from(field.field.as_str()))
            .collect();
        merged.sort_unstable();
        let absent: Vec<&str> = merged.iter().map(AsRef::as_ref).collect();
        let validator = document
            .as_ref()
            .map(|document| value::Validator::compile(document, &absent));
        let mut members = Vec::with_capacity(def.merge_fields.len());
        let mut kinds = Vec::with_capacity(def.merge_fields.len());
        for field in &def.merge_fields {
            members.push(
                built(field.member.as_ref())?.map(|member| value::Validator::compile(&member, &[])),
            );
            kinds.push(Kinds::of(field.kind, built(field.shape.as_ref())?.as_ref()));
        }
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

/// The collaborative fields a run's read renders and how: every one, waiting on one the device
/// has not caught up on, for a run that builds every field of a row it reads (`None`); else those
/// the run builds ahead of its handler's first read, leaving one the device has not caught up on
/// for that read to ask for, which waits on it.
pub(super) fn reading(
    table: &TableDef,
    built: Option<&[String]>,
) -> (Vec<crate::types::MergeFieldDef>, super::dirty::Reader) {
    let reader = match built {
        None => super::dirty::Reader::Caller,
        Some(_) => super::dirty::Reader::Store,
    };
    (page_merge_fields(table, built), reader)
}

/// The merge fields a document page materialises. `disclosed` is the caller's declared field set;
/// `None` keeps the legacy behavior of materialising every declared field.
pub(super) fn page_merge_fields(
    table: &TableDef,
    disclosed: Option<&[String]>,
) -> Vec<crate::types::MergeFieldDef> {
    let Some(paths) = disclosed else {
        return table.merge_fields.clone();
    };
    let selected: super::FxHashSet<&str> = paths.iter().map(String::as_str).collect();
    table
        .merge_fields
        .iter()
        .filter(|field| selected.contains(field.field.as_str()))
        .cloned()
        .collect()
}

impl EmbeddedStore {
    #[inline(never)]
    pub(super) fn validate_batch_placement(
        &self,
        batch: &WriteBatch,
        options: &CommitOptions,
    ) -> Result<(), StorageError> {
        if options.is_device()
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

/// The typed scan a read of `index` under `bounds` takes, and a filter on the id when the bounds
/// name no index (they then bound the id, while the rows read in creation order).
pub(super) fn doc_scan(
    runtime: &TableRuntime,
    index: Option<&str>,
    bounds: &[Bound],
    descending: bool,
) -> Result<(Scan, Option<Vec<Bound>>), StorageError> {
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
        if bounds.len() > 1 {
            return Err(StorageError::Unsatisfiable(
                "more bounds than indexed columns".to_owned(),
            ));
        }
        return Ok((scan, Some(bounds.to_vec())));
    }
    let keyed = match path {
        Path::Rows | Path::Ids => 1,
        Path::Index(at) => runtime
            .def
            .indexes
            .iter()
            .find(|held| held.name == runtime.layout.indexes[at].name)
            .map_or(0, |held| held.keys().len()),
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
    Ok((scan, None))
}

fn id_text(value: &ColValue) -> Option<&str> {
    match value {
        ColValue::Text(id) => Some(id),
        _ => None,
    }
}

/// The id bounds of a read, each side encoded once as the order keys it.
struct IdBounds(Vec<Edges>);

enum Edges {
    Eq(Vec<u8>),
    Range {
        lower: Option<(Vec<u8>, bool)>,
        upper: Option<(Vec<u8>, bool)>,
    },
}

impl IdBounds {
    fn new(bounds: &[Bound]) -> Self {
        Self(
            bounds
                .iter()
                .map(|bound| match bound {
                    Bound::Eq { value } => Edges::Eq(value.encode_key()),
                    Bound::Range {
                        lower,
                        lower_inclusive,
                        upper,
                        upper_inclusive,
                    } => Edges::Range {
                        lower: lower
                            .as_ref()
                            .map(|lower| (lower.encode_key(), *lower_inclusive)),
                        upper: upper
                            .as_ref()
                            .map(|upper| (upper.encode_key(), *upper_inclusive)),
                    },
                })
                .collect(),
        )
    }

    /// Whether `id` lies within every bound; `key` is a buffer its key is written into.
    fn admits(&self, key: &mut Vec<u8>, id: &str) -> bool {
        key.clear();
        ColValue::write_text_in(key, id.as_bytes(), None);
        let key: &[u8] = key;
        self.0.iter().all(|edges| match edges {
            Edges::Eq(equal) => equal == key,
            Edges::Range { lower, upper } => {
                lower.as_ref().is_none_or(|(lower, inclusive)| {
                    if *inclusive {
                        key >= lower
                    } else {
                        key > lower
                    }
                }) && upper.as_ref().is_none_or(|(upper, inclusive)| {
                    if *inclusive {
                        key <= upper
                    } else {
                        key < upper
                    }
                })
            }
        })
    }
}

/// The documents `scan` finds, up to `limit`, the first `bodies` of them with their bodies.
pub(super) fn doc_scan_run(
    txn: &Txn<'_>,
    runtime: &TableRuntime,
    mut scan: Scan,
    filter: Option<&[Bound]>,
    limit: usize,
    bodies: usize,
    visit: &mut Bodies<'_>,
) -> Result<Found, StorageError> {
    scan.limit = limit;
    let identity = txn.identity_key.read();
    let Some(bounds) = filter else {
        return txn.driver.keys(&mut |keys| {
            keys.documents(&runtime.def.name, &identity, &runtime.layout)
                .scan(&scan, bodies, visit)
        });
    };
    let (lower, upper) = match bounds {
        [Bound::Eq { value }] => (Some((value, true)), Some((value, true))),
        [Bound::Range {
            lower,
            lower_inclusive,
            upper,
            upper_inclusive,
        }] => (
            lower.as_ref().map(|value| (value, *lower_inclusive)),
            upper.as_ref().map(|value| (value, *upper_inclusive)),
        ),
        _ => (None, None),
    };
    let edges = IdBounds::new(bounds);
    let key = std::cell::RefCell::new(Vec::new());
    let admits = |id: &str| edges.admits(&mut key.borrow_mut(), id);
    txn.driver.keys(&mut |keys| {
        keys.documents(&runtime.def.name, &identity, &runtime.layout)
            .scan_id_bounded(
                &scan,
                lower.and_then(|(value, inclusive)| Some((id_text(value)?, inclusive))),
                upper.and_then(|(value, inclusive)| Some((id_text(value)?, inclusive))),
                &admits,
                bodies,
                visit,
            )
    })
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
        let (mut scan, filter) = doc_scan(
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
        let (fields, reader) = reading(&runtime.def, spec.merge.as_deref());
        let found = self.page_rows(&runtime, &fields, reader, rows, &mut |visit| {
            doc_scan_run(
                self,
                &runtime,
                scan.clone(),
                filter.as_deref(),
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

    /// The rows `read` reads, written to `rows` as it reads them, each as it is stored or, with
    /// the collaborative `fields` rendered for `reader`, copied with them spliced in once the
    /// read ends; and what the read found.
    pub(super) fn page_rows(
        &self,
        runtime: &TableRuntime,
        fields: &[crate::types::MergeFieldDef],
        reader: super::dirty::Reader,
        rows: &mut dyn Sink,
        read: &mut dyn FnMut(&mut Bodies<'_>) -> Result<Found, StorageError>,
    ) -> Result<Found, StorageError> {
        let table = &runtime.def;
        let data = &runtime.layout.data;
        if fields.is_empty() {
            return read(&mut |found, at, stored| {
                let hit = &found.hits[at];
                data.row(rows, found.id(hit), hit.creation_time, stored)?;
                Ok(true)
            });
        }
        let mut stored = Vec::new();
        let found = read(&mut |found, at, bytes| {
            let hit = &found.hits[at];
            stored.push((found.id(hit).to_owned(), hit.creation_time, bytes.to_vec()));
            Ok(true)
        })?;
        for (id, creation_time, bytes) in stored {
            let set = self.rendered(table, fields, &id, reader)?;
            data.row_with(rows, &id, creation_time, &bytes, &set)?;
        }
        Ok(found)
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

    /// The document with its merge fields rendered, its id and creation time among its fields.
    pub(super) fn doc_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        let table = self.store().runtime(table)?;
        let Some(doc) = self.documents(&table, |documents| documents.read(id))? else {
            return Ok(None);
        };
        let data = &table.layout.data;
        let mut fields = data.decode(doc.data())?;
        let set = self.rendered(
            &table.def,
            &table.def.merge_fields,
            id,
            super::dirty::Reader::Store,
        )?;
        crate::data::Data::set(&mut fields, set);
        fields.insert("_id".to_owned(), value::Value::String(id.to_owned()));
        fields.insert(
            "_creationTime".to_owned(),
            value::Value::Float64(doc.creation_time()),
        );
        Ok(Some(value::Value::Object(fields)))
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

    /// The documents of `table` that `ids` names, in that order, as the rows its table stores,
    /// with the collaborative `fields` named rendered: every one the device holds when none are
    /// named; waiting on one the device has not caught up on, unless the fields are built
    /// `early`, ahead of a handler's first read; an id no row holds is left out.
    pub(super) fn doc_rows_by_id(
        &self,
        table: &str,
        ids: &[String],
        fields: Option<&[String]>,
        early: bool,
    ) -> Result<Page, StorageError> {
        let runtime = self.store().runtime(table)?;
        let reader = match fields {
            None => super::dirty::Reader::Whole,
            Some(_) if early => super::dirty::Reader::Store,
            Some(_) => super::dirty::Reader::Caller,
        };
        let fields = page_merge_fields(&runtime.def, fields);
        let (shape, rows) = self.doc_records(&runtime, ids, &fields, reader)?;
        Ok(Page {
            shape,
            rows: rows.finish(),
            next: None,
        })
    }

    /// docs/spec/fields/disclosure.yaml, Manifest
    pub(super) fn doc_rows_returned(
        &self,
        table: &str,
        ids: &[String],
        keys: &[String],
    ) -> Result<Page, StorageError> {
        let runtime = self.store().runtime(table)?;
        let fields: Vec<crate::types::MergeFieldDef> = runtime
            .def
            .merge_fields
            .iter()
            .filter(|field| {
                keys.is_empty()
                    || field
                        .field
                        .split('.')
                        .next()
                        .is_some_and(|root| keys.iter().any(|key| key == root))
            })
            .cloned()
            .collect();
        let (shape, rows) =
            self.doc_records(&runtime, ids, &fields, super::dirty::Reader::Beside)?;
        Ok(Page {
            shape,
            rows: rows.finish(),
            next: None,
        })
    }

    /// The shape of `runtime`'s rows and the rows `ids` names in it, each with its collaborative
    /// `fields` as `reader` renders them spliced in.
    fn doc_records(
        &self,
        runtime: &TableRuntime,
        ids: &[String],
        fields: &[crate::types::MergeFieldDef],
        reader: super::dirty::Reader,
    ) -> Result<(u32, Records), StorageError> {
        debug_assert!(Ident::decode(&runtime.def.name).is_ok());
        let data = &runtime.layout.data;
        let mut rows = Records::default();
        if fields.is_empty() {
            self.documents(runtime, |documents| {
                documents.visit(ids, &mut |id, creation_time, bytes| {
                    data.row(&mut rows, id, creation_time, bytes).map(drop)
                })
            })?;
            return Ok((self.store().shape_id(data), rows));
        }
        let docs = self.documents(runtime, |documents| {
            ids.iter()
                .map(|id| documents.read(id))
                .collect::<Result<Vec<_>, _>>()
        })?;
        for (id, doc) in ids.iter().zip(docs) {
            let Some(doc) = doc else { continue };
            let set = self.rendered(&runtime.def, fields, id, reader)?;
            data.row_with(&mut rows, id, doc.creation_time(), doc.data(), &set)?;
        }
        Ok((self.store().shape_id(data), rows))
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

    pub(super) fn commit_batch(
        &self,
        batch: WriteBatch,
        mut options: CommitOptions,
    ) -> Result<CommitResult, StorageError> {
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
        let fresh = batch.fresh_ids.clone();
        let mut result = self.commit(batch, &options)?;
        if let Some(mut push) = options.push.take() {
            let mutation = push.mutation_id.clone();
            let (bases, caps) = self.fields_bases(&push.record.reads, &fresh, &writes)?;
            push.record.bases = bases;
            let wrote = self.fields_commit(&mutation, &fresh, writes)?;
            let mut placed: FxHashMap<(&str, &str), Vec<String>> = FxHashMap::default();
            for (table, row, field) in &wrote {
                placed
                    .entry((table.as_str(), row.as_str()))
                    .or_default()
                    .push(field.clone());
            }
            for image in &mut push.record.after_images {
                if let crate::push::Image::Value {
                    table,
                    row_id,
                    collaborative,
                    ..
                } = image
                {
                    *collaborative = placed
                        .get(&(table.as_str(), row_id.as_str()))
                        .cloned()
                        .unwrap_or_default();
                }
            }
            self.write_push_envelope(push, &result, &caps)?;
        } else if !writes.is_empty() {
            return Err(StorageError::Invariant(
                "a collaborative write outside a pushed mutation".to_owned(),
            ));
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
        let batch = &mut batch;
        self.store().validate_batch_placement(batch, options)?;
        self.refs_note(batch)?;
        let changed_tables = batch.tables();
        let changes = if options.includes_changes() {
            batch.changes()?
        } else {
            Vec::new()
        };
        for mapping in &batch.id_mappings {
            Ident::decode(&mapping.table)?;
        }

        let rows = BatchRows::new(batch);
        if options.is_local() {
            self.origin_bases_capture(batch, &rows)?;
        }
        self.write_rows(batch, &rows)?;
        for mapping in &batch.id_mappings {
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
            if options.is_device() {
                self.schedule_cancel_local(&cancel.job_id, cancel.now_ms)?;
            } else {
                self.schedule_cancel(&cancel.job_id, cancel.now_ms)?;
            }
        }
        for storage_id in &batch.file_deletes {
            self.file_delete(storage_id)?;
        }
        let written = batch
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
            .collect();
        let result = self.write_commit(changed_tables, written, changes, options)?;
        if options.is_local() {
            self.write_dirty_heads_for_batch(result.commit_seq, batch, &rows)?;
        }
        Ok(result)
    }

    /// Keeps, before a local write first stands on a synced row, the row the deployment last
    /// accepted for it, which the write is about to replace.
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
        // The row stores its data without the collaborative fields, which the field store keeps.
        let data = &table.layout.data;
        let doc = data.stored(&doc_write.data, doc_write.creation_time, &table.merged)?;
        if data_only {
            if !self.texts_documents(table, &mut |documents, texts| {
                documents.update_data(&doc_write.id, doc.data(), texts)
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
        let mut doc = Some(doc);
        self.texts_documents(table, &mut |documents, texts| match doc.take() {
            Some(doc) => documents.write(id, doc, insert, texts),
            None => Ok(()),
        })
    }

    /// Runs `work` on `table`'s documents in this store's identity partition, with the rendered
    /// texts of its collaborative fields at hand for the search indexes over them.
    pub(super) fn texts_documents<T>(
        &self,
        table: &TableRuntime,
        work: &mut dyn FnMut(&mut Documents<'_, '_>, &mut Texts<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let identity = self.identity_key.read();
        self.texts_run(&table.def.name, &mut |keys, texts| {
            work(
                &mut keys.documents(&table.def.name, &identity, &table.layout),
                texts,
            )
        })
    }

    pub(super) fn write_delete(
        &self,
        delete: &DeleteIn,
        table: &TableRuntime,
    ) -> Result<(), StorageError> {
        debug_assert!(Ident::decode(&delete.table).is_ok());
        self.texts_documents(table, &mut |documents, texts| {
            documents.delete(&delete.id, texts).map(drop)
        })
    }
}
