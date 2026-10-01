use crate::keyspace::merge::Place;
use std::collections::hash_map::Entry;

use super::batch::BatchRows;
use super::references::References;
use super::{
    hex, millis, origin_key, resolve_pending_commit_ts, wall_ms, wall_ns, Arc, ColValue,
    CommitOptions, CommitResult, DeleteIn, Digest, DocWrite, EmbeddedStore, FieldAt, FxHashMap,
    Ident, MergeField, OriginKind, Page, Projection, ReadSpec, Sha256, StorageError, TableDef,
    TablePlacement, Txn, WriteBatch, DEFAULT_READ_PAGE, READ_CAP,
};
use crate::data::Data;
use crate::keyspace::documents::{Doc, Documents, Hit, Layout, Path, Scan};
use crate::types::Bound;

pub(super) struct TableRuntime {
    pub(super) column_positions: FxHashMap<String, usize>,
    pub(super) def: Arc<TableDef>,
    pub(super) layout: Layout,
    pub(super) references: Option<References>,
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
        let references = def.document.as_ref().and_then(References::compile);
        Self {
            column_positions,
            def: Arc::new(def),
            layout,
            references,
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
fn page_merge_fields(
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
                || !batch.merge_restores.is_empty()
                || !batch.fresh_ids.is_empty()
                || !batch.data_only_ids.is_empty()
                || !batch.id_mappings.is_empty()
                || !batch.schedules.is_empty())
        {
            return Err(StorageError::Unsatisfiable(
                "device commits cannot contain replication metadata".to_owned(),
            ));
        }
        if !options.is_device()
            && (!batch.local_field_writes.is_empty() || !batch.local_field_deletes.is_empty())
        {
            return Err(StorageError::Unsatisfiable(
                "device field writes require a device commit".to_owned(),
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
        for (table_name, field) in batch
            .local_field_writes
            .iter()
            .map(|write| (write.table.as_str(), write.field.as_str()))
            .chain(
                batch
                    .local_field_deletes
                    .iter()
                    .map(|delete| (delete.table.as_str(), delete.field.as_str())),
            )
        {
            let definition = self.def(table_name)?;
            if definition.placement != TablePlacement::Replicated
                || !definition
                    .local_fields
                    .iter()
                    .any(|candidate| candidate.field == field)
            {
                return Err(StorageError::Unsatisfiable(format!(
                    "device field write targets undeclared field {table_name}.{field}"
                )));
            }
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
                bodies > 0,
            )
    })
}

// A restore carries the checkpoint it reinstates; the hash proves the bytes are the ones it named.
fn restore_checkpoint(restore: &crate::types::MergeRestore) -> Result<&[u8], StorageError> {
    let bytes = restore.bytes.as_deref().ok_or_else(|| {
        StorageError::Unsatisfiable("merge restore is missing checkpoint bytes".to_owned())
    })?;
    let hash = restore.hash.as_deref().ok_or_else(|| {
        StorageError::Unsatisfiable("merge restore is missing checkpoint hash".to_owned())
    })?;
    if hex(&Sha256::digest(bytes)) != hash {
        return Err(StorageError::Unsatisfiable(
            "merge restore checkpoint hash mismatch".to_owned(),
        ));
    }
    Ok(bytes)
}

// The checkpoint's bytes carried into the epoch the restore lands on.
fn restore_carried(bytes: &[u8], epoch: i64) -> Result<Vec<u8>, StorageError> {
    let wire_epoch = u64::try_from(epoch)
        .map_err(|_| StorageError::Unsatisfiable("merge restore epoch is invalid".to_owned()))?;
    merge::checkpoint::Checkpoint::decode(bytes)
        .and_then(|checkpoint| checkpoint.rekey(wire_epoch))
        .map_err(|error| {
            StorageError::Unsatisfiable(format!(
                "merge restore checkpoint cannot be carried into its epoch: {error}"
            ))
        })
}

/// The field a restore reinstates in `epoch`: its checkpoint proven by the hash it names, carried
/// into the epoch, and admitted; with the carried bytes and their hash.
pub(super) fn restore_field(
    restore: &crate::types::MergeRestore,
    epoch: i64,
    lineage: [u8; 32],
) -> Result<(Vec<u8>, String, MergeField), StorageError> {
    let bytes = restore_carried(restore_checkpoint(restore)?, epoch)?;
    let hash = hex(&Sha256::digest(&bytes));
    let mut doc = MergeField::default().scoped(lineage);
    doc.admit_checkpoint(restore.kind, &bytes)?;
    Ok((bytes, hash, doc))
}

// The epoch a restore lands on: the lineage's when one advanced, else the next after the
// existing manifest's, else `first` for a field that never had one.
fn restore_epoch(
    lineage: Option<&merge::checkpoint::CausalScope>,
    existing: Option<i64>,
    first: i64,
) -> Result<i64, StorageError> {
    match (lineage, existing) {
        (Some(scope), _) => i64::try_from(scope.epoch).map_err(|_| {
            StorageError::Unsatisfiable("merge lineage epoch exceeds storage range".to_owned())
        }),
        (None, Some(epoch)) => epoch
            .checked_add(1)
            .ok_or_else(|| StorageError::Unsatisfiable("merge restore epoch overflow".to_owned())),
        (None, None) => Ok(first),
    }
}

impl Txn<'_> {
    pub(super) fn read_page(
        &self,
        spec: &ReadSpec,
        projection: Projection,
    ) -> Result<Page, StorageError> {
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
        // The hit past the page only tells whether more follow, so its body is never read.
        let hits = doc_scan_run(
            self,
            &runtime,
            scan,
            filter.as_deref(),
            page_size + 1,
            if projection == Projection::Docs {
                page_size
            } else {
                0
            },
        )?;
        let more = hits.len() > page_size;
        let cursor = if more {
            let (last, _) = &hits[page_size - 1];
            Some(super::cursor::encode_cursor(
                &super::cursor::read_page_shape(spec),
                &last.columns,
            ))
        } else {
            None
        };
        let kept = &hits[..hits.len().min(page_size)];
        self.page_of(&runtime, spec.merge.as_deref(), kept, projection, cursor)
    }

    /// The page `kept` makes: its rows, with the merge fields `merge` discloses rendered.
    pub(super) fn page_of(
        &self,
        runtime: &TableRuntime,
        merge: Option<&[String]>,
        kept: &[(Hit, Option<Doc>)],
        projection: Projection,
        cursor: Option<String>,
    ) -> Result<Page, StorageError> {
        let table = &runtime.def;
        let data = &runtime.layout.data;
        // A row frames its id and its stored bytes in a length each, beside its creation time.
        let mut rows = value::Writer::with_capacity(
            kept.iter()
                .map(|(hit, doc)| {
                    hit.id().len() + doc.as_ref().map_or(0, |doc| doc.data.len()) + 24
                })
                .sum(),
        );
        let replicated = table.placement == TablePlacement::Replicated;
        let ids = match projection {
            Projection::Docs => {
                let ids = if replicated {
                    kept.iter().map(|(hit, _)| hit.id()).collect()
                } else {
                    Vec::new()
                };
                let fields = page_merge_fields(table, merge);
                if fields.is_empty() {
                    for (hit, doc) in kept {
                        let doc = doc.as_ref().ok_or_else(unread)?;
                        Data::row(&mut rows, hit.id(), hit.creation_time, &doc.data);
                    }
                } else {
                    self.merged_rows(table, &fields, kept, data, &mut rows)?;
                }
                ids
            }
            Projection::Keys => {
                let empty = data.encode(&crate::data::Fields::new());
                for (hit, _) in kept {
                    Data::row(&mut rows, hit.id(), hit.creation_time, &empty);
                }
                Vec::new()
            }
        };
        Ok(Page {
            shape: data.names().to_vec(),
            rows: rows.finish(),
            cursor,
            versions: self.page_versions(&table.name, &ids)?,
            local_fields: self.page_local_fields(&table.name, &ids)?,
        })
    }

    /// Writes each kept row with its merge fields rendered, as a page carries it.
    fn merged_rows(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        kept: &[(Hit, Option<Doc>)],
        data: &Data,
        rows: &mut value::Writer,
    ) -> Result<(), StorageError> {
        let mut stored = Vec::with_capacity(kept.len());
        for (hit, doc) in kept {
            let doc = doc.as_ref().ok_or_else(unread)?;
            stored.push((
                hit.id().to_owned(),
                data.json(hit.id(), hit.creation_time, &doc.data)?,
            ));
        }
        let rendered = self.materialize_merge_rows_fields(
            table,
            fields,
            &stored,
            super::dirty::Reader::Caller,
        )?;
        for ((hit, _), row) in kept.iter().zip(rendered) {
            Data::row(
                rows,
                hit.id(),
                hit.creation_time,
                &rendered_data(data, &row)?,
            );
        }
        Ok(())
    }

    pub(super) fn page_local_fields(
        &self,
        table: &str,
        local_ids: &[&str],
    ) -> Result<
        std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
        StorageError,
    > {
        let mut fields = std::collections::BTreeMap::new();
        let definition = self.store().def(table)?;
        if local_ids.is_empty()
            || definition.placement != TablePlacement::Replicated
            || definition.local_fields.is_empty()
        {
            return Ok(fields);
        }
        let identity = self.identity_key.read();
        let mut sorted = local_ids.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        self.driver.keys(&mut |keys| {
            for local_id in &sorted {
                keys.local_fields(&identity, table, local_id, &mut |field, json| {
                    let value =
                        serde_json::from_str(json).map_err(|error| StorageError::Decode {
                            expected: "device field JSON",
                            index: 2,
                            got: error.to_string(),
                        })?;
                    fields
                        .entry((*local_id).to_owned())
                        .or_default()
                        .insert(field.to_owned(), value);
                    Ok(())
                })?;
            }
            Ok(())
        })?;
        Ok(fields)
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

    /// The document as Convex JSON text, for what keeps documents as JSON: revisions, merge seeds
    /// and the sync edge.
    pub(super) fn doc_read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        let table = self.store().runtime(table)?;
        let Some(doc) = self.documents(&table, |documents| documents.read(id))? else {
            return Ok(None);
        };
        let row = table.layout.data.json(id, doc.creation_time, &doc.data)?;
        let selected = page_merge_fields(&table.def, None);
        self.materialize_merge_row_fields(
            &table.def,
            &selected,
            (id, &row),
            super::dirty::Reader::Store,
        )
        .map(Some)
    }

    /// The document as the row its table stores, materialising only the merge `fields` the
    /// caller discloses (`None` keeps every declared one).
    pub(super) fn doc_row(
        &self,
        table: &str,
        id: &str,
        fields: Option<&[String]>,
    ) -> Result<Option<crate::Row>, StorageError> {
        let table = self.store().runtime(table)?;
        debug_assert!(Ident::decode(&table.def.name).is_ok());
        let Some(doc) = self.documents(&table, |documents| documents.read(id))? else {
            return Ok(None);
        };
        let data = &table.layout.data;
        let selected = page_merge_fields(&table.def, fields);
        let mut row = value::Writer::new();
        if selected.is_empty() {
            Data::row(&mut row, id, doc.creation_time, &doc.data);
        } else {
            let stored = data.json(id, doc.creation_time, &doc.data)?;
            let rendered = self.materialize_merge_row_fields(
                &table.def,
                &selected,
                (id, &stored),
                super::dirty::Reader::Caller,
            )?;
            Data::row(
                &mut row,
                id,
                doc.creation_time,
                &rendered_data(data, &rendered)?,
            );
        }
        Ok(Some(crate::Row {
            shape: data.names().to_vec(),
            row: row.finish(),
        }))
    }

    pub(super) fn local_fields_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<serde_json::Map<String, serde_json::Value>, StorageError> {
        Ident::decode(table)?;
        let definition = self.store().def(table)?;
        if definition.placement != TablePlacement::Replicated {
            return Ok(serde_json::Map::new());
        }
        let mut fields = serde_json::Map::new();
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.local_fields(&identity, table, id, &mut |field, json| {
                let value = serde_json::from_str(json).map_err(|error| StorageError::Decode {
                    expected: "device field JSON",
                    index: 1,
                    got: error.to_string(),
                })?;
                fields.insert(field.to_owned(), value);
                Ok(())
            })
        })?;
        Ok(fields)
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
            next.to_string().as_bytes(),
        )?;
        Ok(next)
    }

    pub(super) fn commit_batch(
        &self,
        batch: WriteBatch,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        let requires_commit_ts = options.commit_ts
            || options.mutation_result_commit_ts
            || options
                .push
                .as_ref()
                .is_some_and(|push| push.after_images_commit_ts)
            || !batch.commit_ts_doc_writes.is_empty()
            || !batch.commit_ts_local_field_writes.is_empty();
        if !requires_commit_ts {
            return self.commit(&batch, options);
        }
        let mut batch = batch;
        let mut options = options.clone();
        let timestamp = self.commit_ts_allocate()?;
        resolve_pending_commit_ts(&mut batch, &mut options, timestamp)?;
        let mut result = self.commit(&batch, &options)?;
        result.commit_ts = Some(timestamp);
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
    fn write_local_fields(&self, batch: &WriteBatch) -> Result<(), StorageError> {
        if batch.local_field_writes.is_empty() && batch.local_field_deletes.is_empty() {
            return Ok(());
        }
        let logical_clock = if batch.local_field_writes.is_empty() {
            0.0
        } else {
            self.store().clock.lock().now(wall_ms()?)
        };
        // A setup writes into a bound candidate, whose finalization rebuilds its device fields
        // from its origin log: there, and only there, each write keeps its origin record.
        let setup = self.bootstrap_i64_read(crate::keyspace::bootstrap::ACTIVE_GENERATION_KEY)?
            != Some(self.driver.generation());
        for write in &batch.local_field_writes {
            let value_json =
                serde_json::to_string(&write.value).map_err(|error| StorageError::Decode {
                    expected: "device field JSON value",
                    index: 0,
                    got: error.to_string(),
                })?;
            let identity = self.identity_key.read();
            self.driver.keys(&mut |keys| {
                keys.local_field_write(
                    Place {
                        identity: &identity,
                        table: &write.table,
                        row: &write.id,
                        field: &write.field,
                    },
                    &value_json,
                    logical_clock,
                );
                Ok(())
            })?;
            if setup {
                self.origin_local_field_write(&write.table, &write.id, &write.field, &write.value)?;
            }
        }
        for delete in &batch.local_field_deletes {
            let identity = self.identity_key.read();
            self.driver.keys(&mut |keys| {
                keys.local_field_delete(Place {
                    identity: &identity,
                    table: &delete.table,
                    row: &delete.id,
                    field: &delete.field,
                });
                Ok(())
            })?;
            if setup {
                self.origin_delete(
                    OriginKind::LocalField,
                    &origin_key(&[
                        delete.table.as_bytes(),
                        delete.id.as_bytes(),
                        delete.field.as_bytes(),
                    ]),
                )?;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn origin_merge_effects_write(&self, result: &CommitResult) -> Result<(), StorageError> {
        for op in &result.merge_ops {
            self.origin_json_write(
                OriginKind::MergeEffect,
                &origin_key(&[
                    result.commit_seq.to_be_bytes().as_slice(),
                    op.table.as_bytes(),
                    op.row_id.as_bytes(),
                    op.field.as_bytes(),
                    op.effect_id.as_bytes(),
                ]),
                &serde_json::json!({
                    "commitSeq": result.commit_seq,
                    "effectId": op.effect_id,
                    "table": op.table,
                    "rowId": op.row_id,
                    "field": op.field,
                    "kind": op.kind.as_wire(),
                    "paged": op.paged,
                    "actorId": op.actor_id,
                    "hash": op.hash,
                    "intent": op.intent,
                }),
            )?;
        }
        Ok(())
    }

    fn restore_declared(&self, restore: &crate::types::MergeRestore) -> Result<(), StorageError> {
        let definition = self.store().def(&restore.row.table)?;
        let field = definition
            .merge_fields
            .iter()
            .find(|field| field.field == restore.field)
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "merge restore targets undeclared field {}.{}",
                    restore.row.table, restore.field
                ))
            })?;
        if field.kind != restore.kind {
            return Err(StorageError::Unsatisfiable(format!(
                "merge restore kind changed for {}.{}",
                restore.row.table, restore.field
            )));
        }
        Ok(())
    }

    /// A revision's snapshot restores only as a consistent cut of history this store holds for
    /// its field at the snapshot's epoch: what the store does not hold, it cannot vouch for.
    fn merge_restore_certify(
        &self,
        restore: &crate::types::MergeRestore,
    ) -> Result<(), StorageError> {
        let snapshot = crate::field::Snapshot::decode(restore_checkpoint(restore)?)?;
        let Some(epoch) = snapshot.epoch()? else {
            return Ok(());
        };
        snapshot.certify(&self.merge_held_frames(&restore.at(), restore.kind, epoch)?)
    }

    /// Every group this store holds for the field at `epoch` — its checkpoint's and every effect's
    /// but a rejected one's — by group id.
    fn merge_held_frames(
        &self,
        at: &FieldAt<'_>,
        kind: crate::types::MergeFieldKind,
        epoch: i64,
    ) -> Result<FxHashMap<String, Vec<u8>>, StorageError> {
        let mut held = FxHashMap::default();
        let mut admit = |bytes: &[u8]| {
            let refused = |error: merge::WireError| StorageError::Inadmissible(error.refusal());
            for frame in merge::Update::decode(bytes).map_err(refused)?.frames() {
                held.insert(
                    merge::decode_group(frame).map_err(refused)?.id,
                    frame.to_vec(),
                );
            }
            Ok::<_, StorageError>(())
        };
        if let Some(checkpoint) = self.merge_checkpoint_read(at, epoch)? {
            if !checkpoint.bytes.is_empty() {
                admit(&checkpoint.bytes)?;
            }
        }
        let mut after = None;
        loop {
            let page =
                self.merge_effect_epoch_page_read(at, epoch, kind, after.as_ref(), READ_CAP)?;
            for effect in &page.entries {
                if effect.status != crate::types::MergeEffectStatus::Rejected {
                    admit(&effect.payload)?;
                }
            }
            if page.is_done {
                return Ok(held);
            }
            after = page.cursor;
        }
    }

    #[inline(never)]
    fn merge_restore(
        &self,
        restore: &crate::types::MergeRestore,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        self.restore_declared(restore)?;
        if restore.clear {
            return self.merge_restore_clear(restore);
        }
        self.merge_restore_certify(restore)?;
        let existing = self.merge_manifest_read(&restore.at())?;
        let before = existing
            .as_ref()
            .map(|manifest| {
                self.merge_repository_hydrate(manifest)
                    .map(|(field, _)| field)
            })
            .transpose()?
            .unwrap_or_default();
        let lineage = self.merge_lineage_advance(&restore.at(), false)?;
        let epoch = restore_epoch(lineage.as_ref(), existing.as_ref().map(|m| m.epoch), 0)?;
        let version = existing.as_ref().map_or(Ok(1), |manifest| {
            manifest.version.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("merge restore manifest version overflow".to_owned())
            })
        })?;
        let (bytes, hash, doc) =
            restore_field(restore, epoch, self.merge_lineage_key(&restore.at())?)?;
        let checkpoint = crate::types::MergeCheckpoint {
            table: restore.row.table.clone(),
            row_id: restore.row.document_id.clone(),
            field: restore.field.clone(),
            kind: restore.kind,
            epoch,
            hash,
            through_cursor: None,
            bytes,
            created_time: commit_seq,
        };
        self.merge_checkpoint_write(&checkpoint)?;
        let frontier = doc.frontier();
        let manifest = crate::types::MergeFieldManifest {
            table: checkpoint.table,
            row_id: checkpoint.row_id,
            field: checkpoint.field,
            kind: restore.kind,
            epoch,
            version,
            frontier: frontier.clone(),
            accepted_frontier: frontier,
            accepted_cursor: None,
            checkpoint: Some(crate::types::MergeCheckpointRef {
                hash: checkpoint.hash,
                through_cursor: None,
            }),
            held: true,
        };
        self.merge_manifest_write(&manifest)?;
        let change = crate::field::MergeChangeVersion::derive(
            &before,
            &doc,
            restore.kind,
            epoch,
            version,
            merge::change::ChangeOrigin::Restore(merge::change::RestoreOrigin {
                tag: merge::change::RestoreTag::Restore,
                previous_epoch: existing.as_ref().map_or(0, |value| value.epoch).to_string(),
                epoch: epoch.to_string(),
            }),
        )?;
        self.merge_change_version_write(&restore.at(), restore.kind, &change)?;
        self.merge_writer_rotate(&restore.at(), epoch)?;
        self.store().hydrated_field_cache.lock().clear();
        Ok(())
    }

    /// Reclaim the fields of rows this store deleted, examining at most `limit` manifests after
    /// `after`. A field whose row is gone and which holds no unsettled local group ends its epoch
    /// through the restore-clear path; revisions keep their own snapshots, so nothing a restore
    /// needs goes with it.
    pub(super) fn merge_manifests_clear(
        &self,
        after: Option<&crate::types::MergeManifestCursor>,
        limit: usize,
    ) -> Result<crate::types::MergeManifestClear, StorageError> {
        let limit = limit.clamp(1, 256);
        let identity = self.identity_key.read();
        let keys: Vec<crate::types::MergeManifestCursor> = self
            .driver
            .keys(&mut |keys| {
                keys.manifests_after(
                    &identity,
                    after.map(|cursor| {
                        (
                            cursor.table.as_str(),
                            cursor.row_id.as_str(),
                            cursor.field.as_str(),
                        )
                    }),
                    limit,
                )
            })?
            .into_iter()
            .map(|manifest| crate::types::MergeManifestCursor {
                table: manifest.table,
                row_id: manifest.row_id,
                field: manifest.field,
            })
            .collect();
        let mut cleared = 0;
        for key in &keys {
            let at = FieldAt::new(&key.table, &key.row_id, &key.field);
            if !self.merge_row_deleted(&at)? {
                continue;
            }
            let Some(manifest) = self.merge_manifest_read(&at)? else {
                continue;
            };
            if self.merge_repository_has_pending(&manifest)? {
                continue;
            }
            self.merge_restore_clear(&crate::types::MergeRestore {
                row: crate::types::RowKey {
                    table: key.table.clone(),
                    document_id: key.row_id.clone(),
                },
                field: key.field.clone(),
                kind: manifest.kind,
                clear: true,
                bytes: None,
                hash: None,
            })?;
            cleared += 1;
        }
        let is_done = keys.len() < limit;
        Ok(crate::types::MergeManifestClear {
            cleared,
            next: if is_done { None } else { keys.last().cloned() },
            is_done,
        })
    }

    // Clearing a field ends its epoch: the tombstone journals what readers held, the lineage
    // advances, and the manifest goes with the field.
    fn merge_restore_clear(
        &self,
        restore: &crate::types::MergeRestore,
    ) -> Result<(), StorageError> {
        let existing = self.merge_manifest_read(&restore.at())?;
        let before = existing
            .as_ref()
            .map(|manifest| {
                self.merge_repository_hydrate(manifest)
                    .map(|(field, _)| field)
            })
            .transpose()?;
        let lineage = self.merge_lineage_advance(&restore.at(), true)?;
        if let (Some(existing), Some(before)) = (existing, before) {
            let epoch = restore_epoch(lineage.as_ref(), Some(existing.epoch), 0)?;
            let version = existing.version.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("merge restore manifest version overflow".to_owned())
            })?;
            let change = crate::field::MergeChangeVersion::tombstone(
                &before,
                restore.kind,
                epoch,
                version,
                merge::change::ChangeOrigin::Restore(merge::change::RestoreOrigin {
                    tag: merge::change::RestoreTag::Restore,
                    previous_epoch: existing.epoch.to_string(),
                    epoch: epoch.to_string(),
                }),
            )?;
            self.merge_change_version_write(&restore.at(), restore.kind, &change)?;
        }
        self.merge_manifest_delete(&restore.at())?;
        self.store().hydrated_field_cache.lock().clear();
        Ok(())
    }

    pub(super) fn commit(
        &self,
        batch: &WriteBatch,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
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

        let merge_seeds = if options.is_local() && !batch.merge_ops.is_empty() {
            self.pre_capture_merge_seeds(batch)?
        } else {
            FxHashMap::default()
        };
        let rows = BatchRows::new(batch);
        self.driver.note(rows.len() as u64);
        let initial_merge = if options.is_local() {
            self.initial_merge_values(batch, &rows)?
        } else {
            Vec::new()
        };

        self.write_rows(batch, &rows)?;
        for mapping in &batch.id_mappings {
            self.id_write(mapping)?;
            self.origin_id_mapping_write(mapping)?;
        }
        self.write_local_fields(batch)?;
        for job in &batch.schedules {
            self.schedule_write(job)?;
            self.origin_schedule_write(job)?;
        }
        let mut result = self.write_commit(changed_tables, changes, options)?;
        for restore in &batch.merge_restores {
            self.merge_restore(restore, result.commit_seq)?;
        }
        if options.is_local() {
            self.write_dirty_heads_for_batch(result.commit_seq, batch, &rows)?;
            if !batch.merge_ops.is_empty() {
                let replica_id = self.replica_id()?;
                result.merge_ops =
                    self.capture_initial_merge_wire_ops(&initial_merge, result.commit_seq)?;
                let offset = initial_merge.len();
                result.merge_ops.extend(self.capture_merge_wire_ops(
                    batch,
                    replica_id,
                    result.commit_seq,
                    &merge_seeds,
                    offset,
                )?);
            } else if !initial_merge.is_empty() {
                result.merge_ops =
                    self.capture_initial_merge_wire_ops(&initial_merge, result.commit_seq)?;
            }
        }
        if options.is_local() {
            self.origin_merge_effects_write(&result)?;
        }
        self.origin_committed_mutation_write(options, &result)?;
        self.write_push_envelope(options, &result)?;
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
    fn durable_fields(
        table: &TableDef,
        data: &[u8],
        keep: &[String],
        carried: Vec<(String, value::Value)>,
    ) -> Result<crate::data::Fields, StorageError> {
        let value::Value::Object(mut fields) =
            value::Value::decode(data).map_err(|refusal| StorageError::Decode {
                expected: "document data",
                index: refusal.at,
                got: refusal.expected.to_owned(),
            })?
        else {
            return Err(StorageError::Decode {
                expected: "document data object",
                index: 0,
                got: "another value".to_owned(),
            });
        };
        if table.placement == TablePlacement::Replicated {
            if let Some(field) = table
                .local_fields
                .iter()
                .find(|field| fields.contains_key(&field.field))
            {
                return Err(StorageError::Unsatisfiable(format!(
                    "replicated document write contains device-only field {}.{}",
                    table.name, field.field
                )));
            }
        }
        for field in &table.merge_fields {
            if !keep.iter().any(|kept| kept == &field.field) {
                crate::data::Data::remove(&mut fields, &field.field);
            }
        }
        for (field, value) in carried {
            crate::data::Data::set(&mut fields, &field, value);
        }
        Ok(fields)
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
        let fields = Self::durable_fields(&table.def, &doc_write.data, &keep, carried)?;
        let data = table.layout.data.encode(&fields);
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
        self.documents(table, |documents| documents.delete(&delete.id).map(drop))
    }
}

/// A materialized row's Convex JSON as its table stores its fields, without its id and creation
/// time.
fn rendered_data(data: &Data, row: &str) -> Result<Vec<u8>, StorageError> {
    let value::Value::Object(mut fields) = crate::json::parse(row)? else {
        return Err(StorageError::Unsatisfiable(
            "a materialized row is not an object".to_owned(),
        ));
    };
    fields.remove("_id");
    fields.remove("_creationTime");
    Ok(data.encode(&fields))
}
