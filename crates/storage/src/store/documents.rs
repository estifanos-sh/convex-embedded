use std::collections::hash_map::Entry;

use super::batch::BatchRows;
use super::walk::Walk;
use super::{
    millis, resolve_pending_commit_ts, wall_ns, Arc, ColValue, CommitOptions, CommitResult,
    DeleteIn, DocWrite, EmbeddedStore, FieldAt, FxHashMap, Ident, Page, ReadSpec, StorageError,
    TableDef, TablePlacement, Txn, WriteBatch, DEFAULT_READ_PAGE, READ_CAP,
};
use crate::data::{Data, Records};
use crate::keyspace::documents::{Doc, Documents, Hit, Layout, Path, Scan};
use crate::types::{Bound, IdMapping, IdMappingContent, RowKey};

pub(super) struct TableRuntime {
    pub(super) column_positions: FxHashMap<String, usize>,
    /// Every collaborative field's path, which a row's durable copy leaves out.
    pub(super) merge_paths: crate::paths::Paths,
    pub(super) def: Arc<TableDef>,
    pub(super) layout: Layout,
    pub(super) walk: Option<Walk>,
}

impl TableRuntime {
    pub(super) fn new(def: TableDef) -> Self {
        let column_positions = def
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| (column.name.clone(), index))
            .collect();
        let layout = Layout::new(&def);
        let walk = def.document.as_ref().and_then(Walk::compile);
        let merge_paths =
            crate::paths::Paths::new(def.merge_fields.iter().map(|field| field.field.as_str()));
        Self {
            column_positions,
            merge_paths,
            def: Arc::new(def),
            layout,
            walk,
        }
    }

    /// The order key of every declared column, in declaration order. A column named by the
    /// write takes its value; one named `""` is positional; the rest are undefined.
    pub(super) fn key_cols(&self, cols: &[(String, ColValue)]) -> Vec<Vec<u8>> {
        let in_order = cols.len() == self.def.columns.len()
            && self
                .def
                .columns
                .iter()
                .zip(cols)
                .all(|(column, (name, _))| name.is_empty() || column.name == *name);
        if in_order {
            return cols.iter().map(|(_, value)| value.encode_key()).collect();
        }
        let mut keys = vec![ColValue::Undefined; self.def.columns.len()];
        for (index, (name, value)) in cols.iter().enumerate() {
            let position = if name.is_empty() {
                Some(index)
            } else {
                self.column_positions.get(name).copied()
            };
            if let Some(position) = position.filter(|position| *position < keys.len()) {
                keys[position] = value.clone();
            }
        }
        keys.iter().map(ColValue::encode_key).collect()
    }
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
            && (!batch.merge_ops.is_empty()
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

#[cold]
fn unread() -> StorageError {
    StorageError::Unsatisfiable("a page read without its documents".to_owned())
}

fn id_text(value: &ColValue) -> Option<&str> {
    match value {
        ColValue::Text(id) => Some(id),
        _ => None,
    }
}

/// Whether `id` lies within an id bound.
fn id_admits(bound: &Bound, id: &str) -> bool {
    let id = ColValue::Text(id.to_owned()).encode_key();
    match bound {
        Bound::Eq { value } => value.encode_key() == id,
        Bound::Range {
            lower,
            lower_inclusive,
            upper,
            upper_inclusive,
        } => {
            lower.as_ref().is_none_or(|lower| {
                let lower = lower.encode_key();
                if *lower_inclusive {
                    id >= lower
                } else {
                    id > lower
                }
            }) && upper.as_ref().is_none_or(|upper| {
                let upper = upper.encode_key();
                if *upper_inclusive {
                    id <= upper
                } else {
                    id < upper
                }
            })
        }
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
) -> Result<Vec<(Hit, Option<Doc>)>, StorageError> {
    scan.limit = limit;
    let identity = txn.identity_key.read();
    let Some(bounds) = filter else {
        return txn.driver.keys(&mut |keys| {
            keys.documents(&runtime.def.name, &identity, &runtime.layout)
                .scan(&runtime.def, &scan, bodies)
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
    let admits = |id: &str| bounds.iter().all(|bound| id_admits(bound, id));
    txn.driver.keys(&mut |keys| {
        keys.documents(&runtime.def.name, &identity, &runtime.layout)
            .scan_id_bounded(
                &scan,
                lower.and_then(|(value, inclusive)| Some((id_text(value)?, inclusive))),
                upper.and_then(|(value, inclusive)| Some((id_text(value)?, inclusive))),
                &admits,
                bodies,
            )
    })
}

impl Txn<'_> {
    pub(super) fn read_page(&self, spec: &ReadSpec) -> Result<Page, StorageError> {
        let runtime = self.store().runtime(&spec.table)?;
        let page_size = spec.page_size.unwrap_or(DEFAULT_READ_PAGE);
        if page_size == 0 || page_size > READ_CAP {
            return Err(StorageError::Unsatisfiable(format!(
                "scan: page size {page_size} outside 1..={READ_CAP}"
            )));
        }
        let cursor_values = match (&spec.cursor, &spec.resume_after_key) {
            (Some(_), Some(_)) => {
                return Err(StorageError::InvalidCursor(
                    "cursor and resume_after_key are mutually exclusive".to_owned(),
                ));
            }
            (Some(cursor), None) => Some(super::cursor::decode_cursor(
                cursor,
                &super::cursor::read_page_shape(spec),
            )?),
            (None, Some(key)) => Some(key.clone()),
            (None, None) => None,
        };
        let (mut scan, filter) = doc_scan(
            &runtime,
            spec.index.as_deref(),
            spec.bounds.as_deref().unwrap_or(&[]),
            spec.order == crate::types::Order::Desc,
        )?;
        scan.after = cursor_values;
        // A page ends at `page_size` rows or once its rows hold a store step's bytes, whichever
        // comes first, and at least one row: the hit past the last body read only tells whether
        // more follow, so its body is never read.
        scan.budget = self.driver.step_bytes();
        let hits = doc_scan_run(
            self,
            &runtime,
            scan,
            filter.as_deref(),
            page_size + 1,
            page_size,
        )?;
        let read = hits
            .iter()
            .take(page_size)
            .take_while(|(_, doc)| doc.is_some())
            .count();
        let more = hits.len() > read;
        let cursor = match read.checked_sub(1).and_then(|last| hits.get(last)) {
            Some((last, _)) if more => Some(super::cursor::encode_cursor(
                &super::cursor::read_page_shape(spec),
                &last.columns,
            )),
            _ => None,
        };
        let kept = &hits[..read];
        self.page_of(&runtime, spec.merge.as_deref(), kept, cursor)
    }

    /// The page `kept` makes: its rows, with the merge fields `merge` discloses rendered.
    pub(super) fn page_of(
        &self,
        runtime: &TableRuntime,
        merge: Option<&[String]>,
        kept: &[(Hit, Option<Doc>)],
        cursor: Option<String>,
    ) -> Result<Page, StorageError> {
        let table = &runtime.def;
        let data = &runtime.layout.data;
        let mut rows = Records::default();
        let replicated = table.placement == TablePlacement::Replicated;
        let ids = if replicated {
            kept.iter().map(|(hit, _)| hit.id()).collect()
        } else {
            Vec::new()
        };
        let fields = page_merge_fields(table, merge);
        if fields.is_empty() {
            for (hit, doc) in kept {
                let doc = doc.as_ref().ok_or_else(unread)?;
                data.row(&mut rows, hit.id(), hit.creation_time, &doc.data)?;
            }
        } else {
            self.merged_rows(table, &fields, kept, data, &mut rows)?;
        }
        Ok(Page {
            shape: data
                .names()
                .iter()
                .map(|name| (**name).to_owned())
                .collect(),
            rows: rows.finish(),
            cursor,
            versions: self.page_versions(&table.name, &ids)?,
        })
    }

    /// Writes each kept row with its merge fields rendered, as a page carries it.
    fn merged_rows(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        kept: &[(Hit, Option<Doc>)],
        data: &Data,
        rows: &mut Records,
    ) -> Result<(), StorageError> {
        let mut docs = Vec::with_capacity(kept.len());
        for (hit, doc) in kept {
            let doc = doc.as_ref().ok_or_else(unread)?;
            docs.push((hit.id().to_owned(), data.decode(&doc.data)?));
        }
        self.materialize_merge_rows_fields(table, fields, &mut docs, super::dirty::Reader::Caller)?;
        for ((hit, _), (_, fields)) in kept.iter().zip(docs) {
            data.row(rows, hit.id(), hit.creation_time, &data.encode(&fields))?;
        }
        Ok(())
    }

    pub(super) fn page_versions(
        &self,
        table: &str,
        local_ids: &[&str],
    ) -> Result<std::collections::BTreeMap<String, i64>, StorageError> {
        let mut versions = std::collections::BTreeMap::new();
        Ident::decode(table)?;
        if self.store().def(table)?.placement != TablePlacement::Replicated {
            return Ok(versions);
        }
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.projection_clocks(
                &identity,
                table,
                local_ids,
                &mut |local_id, logical_clock| {
                    if logical_clock.is_finite() {
                        versions.insert(local_id.to_owned(), millis(logical_clock));
                    }
                },
            )
        })?;
        Ok(versions)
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
        out.ok_or_else(|| StorageError::Unsatisfiable("document work did not run".to_owned()))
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

    pub(super) fn doc_data_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<crate::data::Fields>, StorageError> {
        let table = self.store().runtime(table)?;
        self.documents(&table, |documents| documents.read(id))?
            .map(|doc| table.layout.data.decode(&doc.data))
            .transpose()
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
        let mut fields = data.decode(&doc.data)?;
        self.materialize_merge_row_fields(
            &table.def,
            &page_merge_fields(&table.def, None),
            id,
            &mut fields,
            super::dirty::Reader::Store,
        )?;
        fields.insert("_id".to_owned(), value::Value::String(id.to_owned()));
        fields.insert(
            "_creationTime".to_owned(),
            value::Value::Float64(doc.creation_time),
        );
        Ok(Some(value::Value::Object(fields)))
    }

    /// The document as the row its table stores, materialising only the merge `fields` the
    /// caller discloses (`None` keeps every declared one).
    pub(super) fn doc_row(
        &self,
        table: &str,
        id: &str,
        fields: Option<&[String]>,
    ) -> Result<Option<crate::Row>, StorageError> {
        let (shape, rows) = self.doc_records(table, &[id.to_owned()], fields)?;
        Ok((!rows.is_empty()).then(|| crate::Row {
            shape,
            row: rows.finish(),
        }))
    }

    /// The documents of `table` that `ids` names, in that order, as the rows its table stores,
    /// materialising only the merge `fields` the caller discloses (`None` keeps every declared
    /// one); an id no row holds is left out.
    pub(super) fn doc_rows_by_id(
        &self,
        table: &str,
        ids: &[String],
        fields: Option<&[String]>,
    ) -> Result<Page, StorageError> {
        let (shape, rows) = self.doc_records(table, ids, fields)?;
        Ok(Page {
            shape,
            rows: rows.finish(),
            cursor: None,
            versions: std::collections::BTreeMap::new(),
        })
    }

    /// The shape of `table`'s rows and the rows `ids` names in it, as [`Self::doc_rows_by_id`]
    /// answers them.
    fn doc_records(
        &self,
        table: &str,
        ids: &[String],
        fields: Option<&[String]>,
    ) -> Result<(Vec<String>, Records), StorageError> {
        let table = self.store().runtime(table)?;
        debug_assert!(Ident::decode(&table.def.name).is_ok());
        let docs = self.documents(&table, |documents| {
            ids.iter()
                .map(|id| documents.read(id))
                .collect::<Result<Vec<_>, _>>()
        })?;
        let data = &table.layout.data;
        let selected = page_merge_fields(&table.def, fields);
        let mut rows = Records::default();
        for (id, doc) in ids.iter().zip(docs) {
            let Some(doc) = doc else { continue };
            if selected.is_empty() {
                data.row(&mut rows, id, doc.creation_time, &doc.data)?;
            } else {
                let mut fields = data.decode(&doc.data)?;
                self.materialize_merge_row_fields(
                    &table.def,
                    &selected,
                    id,
                    &mut fields,
                    super::dirty::Reader::Caller,
                )?;
                data.row(&mut rows, id, doc.creation_time, &data.encode(&fields))?;
            }
        }
        let shape = data
            .names()
            .iter()
            .map(|name| (**name).to_owned())
            .collect();
        Ok((shape, rows))
    }

    pub(super) fn commit_ts_allocate(&self) -> Result<i64, StorageError> {
        let floor = self
            .bootstrap_i64_read(crate::keyspace::bootstrap::COMMIT_TS_FLOOR_KEY)?
            .unwrap_or(0);
        let next =
            wall_ns()?.max(floor.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("commit timestamp overflow".to_owned())
            })?);
        self.write_bootstrap(
            crate::keyspace::bootstrap::COMMIT_TS_FLOOR_KEY,
            &crate::keyspace::bootstrap::number(next),
        )?;
        Ok(next)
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
        let mut result = self.commit(batch, &options)?;
        if let Some(push) = options.push.take() {
            self.write_push_envelope(push, &result)?;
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
            let carried = self.unseeded_carry(doc_write, &table, rows)?;
            self.doc_write_carrying(doc_write, &table, data_only, carried)?;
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
                let carried = self.unseeded_carry(doc_write, table, rows)?;
                self.doc_write_carrying(doc_write, table, data_only, carried)?;
            }
            for delete in &batch.deletes {
                let table = &tables[delete.table.as_str()];
                self.write_delete(delete, table)?;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn origin_merge_effects_write(&self, result: &CommitResult) -> Result<(), StorageError> {
        for op in &result.merge_ops {
            self.origin_record_put(
                op.effect_id.as_slice(),
                &crate::types::Origin::MergeEffect {
                    commit_seq: result.commit_seq,
                },
            )?;
        }
        Ok(())
    }

    /// `mapping` as a batch writes it, keeping the hosted id the store holds for its row: a
    /// deletion's writer read the mapping before its commit, and a settlement may have mapped the
    /// row since, so a deletion naming no hosted id never erases one.
    fn id_mapping_kept(&self, mapping: &IdMapping) -> Result<IdMapping, StorageError> {
        // An alias a function handed out for a hosted id binds it, but a row that took another
        // id since keeps its live mapping: the alias then binds as a deleted one does.
        if let IdMappingContent::Mapped { convex_id } = &mapping.mapping {
            if mapping.local_id == super::remote::remote_doc_id_encode(&mapping.table, convex_id)
                && self
                    .local_id_for_server(&mapping.table, convex_id)?
                    .is_some_and(|held| held != mapping.local_id)
            {
                return Ok(IdMapping {
                    mapping: IdMappingContent::Deleted {
                        convex_id: Some(convex_id.clone()),
                    },
                    ..mapping.clone()
                });
            }
        }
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
        self.merge_capture_insert_provenance(batch, options)?;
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
        let merge_seeds = if options.is_local() && !batch.merge_ops.is_empty() {
            self.pre_capture_merge_seeds(batch, &rows)?
        } else {
            FxHashMap::default()
        };
        let initial_merge = if options.is_local() {
            self.initial_merge_values(batch, &rows)?
        } else {
            Vec::new()
        };

        self.write_rows(batch, &rows)?;
        for mapping in &batch.id_mappings {
            let mapping = self.id_mapping_kept(mapping)?;
            self.id_write(&mapping)?;
            self.origin_id_mapping_write(&mapping)?;
        }
        for job in &batch.schedules {
            self.schedule_write(job)?;
            self.origin_schedule_write(job)?;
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
        let mut result = self.write_commit(changed_tables, written, changes, options)?;
        if options.is_local() {
            self.write_dirty_heads_for_batch(result.commit_seq, batch, &rows)?;
            if !batch.merge_ops.is_empty() {
                // The write's replica is durable before any merge view forks under it.
                self.replica_id()?;
                let offset = initial_merge.len();
                result.merge_ops =
                    self.capture_initial_merge_wire_ops(initial_merge, result.commit_seq)?;
                let mut assigned = Vec::new();
                result.merge_ops.extend(self.capture_merge_wire_ops(
                    std::mem::take(&mut batch.merge_ops),
                    result.commit_seq,
                    &merge_seeds,
                    offset,
                    &mut assigned,
                )?);
                result.assigned = assigned;
            } else if !initial_merge.is_empty() {
                result.merge_ops =
                    self.capture_initial_merge_wire_ops(initial_merge, result.commit_seq)?;
            }
        }
        if options.is_local() {
            self.origin_merge_effects_write(&result)?;
        }
        Ok(result)
    }

    pub(super) fn doc_write(
        &self,
        doc_write: &DocWrite,
        table: &TableRuntime,
        data_only: bool,
    ) -> Result<(), StorageError> {
        self.doc_write_carrying(doc_write, table, data_only, Vec::new())
    }

    /// The plain values a committed write carries through for merge fields that hold no history yet.
    ///
    /// Such a field's value is the row's stored plain value, the one its first group seeds from
    /// (a field converted from a plain column, not yet authored). A writer stages only the merge
    /// fields its function disclosed and never writes one, so the stored value is carried as it is,
    /// never re-rendered and never dropped. A field this batch seeds is left to its merge op.
    fn unseeded_carry(
        &self,
        doc_write: &DocWrite,
        table: &TableRuntime,
        rows: &BatchRows<'_>,
    ) -> Result<Vec<(String, value::Value)>, StorageError> {
        if table.def.placement != TablePlacement::Replicated
            || table.def.merge_fields.is_empty()
            || rows.fresh(&doc_write.table, &doc_write.id)
        {
            return Ok(Vec::new());
        }
        let mut stored: Option<Option<crate::data::Fields>> = None;
        let mut carried = Vec::new();
        for field in &table.def.merge_fields {
            let seeded = rows.seeded(&doc_write.table, &doc_write.id, &field.field);
            if seeded
                || self
                    .merge_manifest_read(&FieldAt::new(
                        &table.def.name,
                        &doc_write.id,
                        &field.field,
                    ))?
                    .is_some()
            {
                continue;
            }
            if stored.is_none() {
                stored = Some(
                    self.documents(table, |documents| documents.read(&doc_write.id))?
                        .map(|doc| table.layout.data.decode(&doc.data))
                        .transpose()?,
                );
            }
            if let Some(value) = stored
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|row| crate::data::Data::path(row, &field.field))
            {
                carried.push((field.field.clone(), value.clone()));
            }
        }
        Ok(carried)
    }

    /// The fields a write stores: its data without the declared merge fields (but those `keep`
    /// names), with the `carried` ones set.
    /// The row a write stores: its data without the collaborative fields it does not keep, and
    /// with the fields it carries. Dropping only top-level fields encodes the data as it stands,
    /// leaving them out, with no copy of the row.
    fn durable_data(
        table: &TableRuntime,
        data: &value::Value,
        keep: &[String],
        carried: Vec<(String, value::Value)>,
    ) -> Result<Vec<u8>, StorageError> {
        let value::Value::Object(fields) = data else {
            return Err(StorageError::Decode {
                expected: "document data object",
                index: 0,
                got: "another value".to_owned(),
            });
        };
        // A migration's seeding keeps some fields; every other write drops each one, through
        // the trie compiled with the table.
        let kept;
        let dropped = if keep.is_empty() {
            &table.merge_paths
        } else {
            let mut keep: Vec<&str> = keep.iter().map(String::as_str).collect();
            keep.sort_unstable();
            kept = crate::paths::Paths::new(
                table
                    .def
                    .merge_fields
                    .iter()
                    .map(|field| field.field.as_str())
                    .filter(|field| keep.binary_search(field).is_err()),
            );
            &kept
        };
        let codec = &table.layout.data;
        if carried.is_empty() {
            return Ok(codec.encode_without(fields, dropped));
        }
        let mut fields = dropped.without(fields);
        crate::data::Data::set(&mut fields, carried);
        Ok(codec.encode(&fields))
    }

    fn doc_write_carrying(
        &self,
        doc_write: &DocWrite,
        table: &TableRuntime,
        data_only: bool,
        carried: Vec<(String, value::Value)>,
    ) -> Result<(), StorageError> {
        let keep = if table.def.merge_fields.is_empty() {
            Vec::new()
        } else {
            self.candidate_seed_keep(&table.def, &doc_write.id)?
        };
        let data = Self::durable_data(table, &doc_write.data, &keep, carried)?;
        if data_only {
            if !self.documents(table, |documents| {
                documents.update_data(&doc_write.id, data)
            })? {
                return Err(StorageError::Unsatisfiable(format!(
                    "data-only update target was missing: {} {}",
                    doc_write.table, doc_write.id
                )));
            }
            return Ok(());
        }
        self.creation_time_note(doc_write.creation_time);
        let doc = Doc {
            creation_time: doc_write.creation_time,
            data,
            cols: table.key_cols(&doc_write.cols),
        };
        self.documents(table, |documents| documents.write(&doc_write.id, &doc))
    }

    pub(super) fn write_delete(
        &self,
        delete: &DeleteIn,
        table: &TableRuntime,
    ) -> Result<(), StorageError> {
        debug_assert!(Ident::decode(&delete.table).is_ok());
        for field in &table.def.merge_fields {
            self.merge_row_deleted_write(&FieldAt::new(&delete.table, &delete.id, &field.field))?;
        }
        self.store().resident_fields.lock().forget_row(
            &delete.table,
            &delete.id,
            table
                .def
                .merge_fields
                .iter()
                .map(|field| field.field.as_str()),
        );
        self.documents(table, |documents| documents.delete(&delete.id).map(drop))
    }
}
