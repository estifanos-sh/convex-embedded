use std::collections::hash_map::Entry;

use super::{
    durable_doc_data, hex, millis, origin_key, parse_json_row, read_json_path,
    resolve_pending_commit_ts, set_json_path, sql, text_value, wall_ms, wall_ns, Arc, ColValue,
    CommitOptions, CommitResult, DeleteIn, Digest, DocWrite, EmbeddedStore, FieldAt, FxHashMap,
    Ident, MergeField, OriginKind, Page, Projection, ReadSpec, Sha256, StorageError, TableDef,
    TablePlacement, Txn, Value, WriteBatch, DEFAULT_READ_PAGE, READ_CAP,
};
use crate::row::Row;

pub(super) struct TableRuntime {
    pub(super) column_positions: FxHashMap<String, usize>,
    pub(super) def: Arc<TableDef>,
    pub(super) delete_sql: String,
    pub(super) read_sql: String,
    pub(super) update_data_sql: String,
    pub(super) doc_write_sql: String,
}

impl TableRuntime {
    pub(super) fn new(def: TableDef) -> Self {
        let column_positions = def
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| (column.name.clone(), index))
            .collect();
        let read_sql = sql::documents::read_doc(&def.name);
        let update_data_sql = sql::documents::update_doc_data(&def.name);
        let doc_write_sql = sql::documents::write_doc(&def);
        let delete_sql = sql::documents::delete_doc(&def.name);
        Self {
            column_positions,
            def: Arc::new(def),
            delete_sql,
            read_sql,
            update_data_sql,
            doc_write_sql,
        }
    }

    /// The index key of every declared column, in declaration order. A column named by the
    /// write takes its value; one named `""` is positional; the rest are undefined.
    pub(super) fn key_params(&self, cols: &[(String, ColValue)]) -> Vec<Value> {
        let in_order = cols.len() == self.def.columns.len()
            && self
                .def
                .columns
                .iter()
                .zip(cols)
                .all(|(column, (name, _))| name.is_empty() || column.name == *name);
        if in_order {
            return cols
                .iter()
                .map(|(_, value)| Value::Blob(value.encode_key()))
                .collect();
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
        keys.into_iter()
            .map(|value| Value::Blob(value.encode_key()))
            .collect()
    }
}

fn key_positions(order_cols: &[String], projection: Projection) -> Vec<usize> {
    let mut next = match projection {
        Projection::Docs => 3,
        Projection::Keys => 2,
    };
    order_cols
        .iter()
        .map(|col| match col.as_str() {
            "id" => 0,
            "creation_time_ms" => 1,
            _ => {
                let position = next;
                next += 1;
                position
            }
        })
        .collect()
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

/// One bounded page read as its rows arrive: `page_size` rows are kept, the row after them only
/// proves there is a next page, and the last kept row's order key becomes the cursor.
struct PageScan {
    projection: Projection,
    page_size: usize,
    count: usize,
    last_keys: Option<Vec<ColValue>>,
    docs: Vec<(String, String)>,
    ids: String,
    cts: String,
}

impl PageScan {
    fn new(projection: Projection, page_size: usize) -> Self {
        Self {
            projection,
            page_size,
            count: 0,
            last_keys: None,
            docs: Vec::new(),
            ids: String::from("["),
            cts: String::from("["),
        }
    }

    fn row(
        &mut self,
        row: Row<'_>,
        columns: &[String],
        positions: &[usize],
    ) -> Result<(), StorageError> {
        if self.count + 1 == self.page_size {
            self.last_keys = Some(
                columns
                    .iter()
                    .zip(positions)
                    .map(|(col, &i)| row.order_col_value(i, col))
                    .collect::<Result<_, _>>()?,
            );
        }
        if self.count < self.page_size {
            match self.projection {
                Projection::Docs => {
                    let id = row.text_ref(0)?.to_owned();
                    let mut stored = String::new();
                    row.append_doc(&mut stored)?;
                    self.docs.push((id, stored));
                }
                Projection::Keys => {
                    if self.count > 0 {
                        self.ids.push(',');
                        self.cts.push(',');
                    }
                    crate::row::append_json_string(&mut self.ids, row.text_ref(0)?);
                    crate::row::append_f64(&mut self.cts, row.real(1)?)?;
                }
            }
        }
        self.count += 1;
        Ok(())
    }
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
        let table = self.store().def(&spec.table)?;
        let page_size = spec.page_size.unwrap_or(DEFAULT_READ_PAGE);
        if page_size == 0 || page_size > READ_CAP {
            return Err(StorageError::Unsatisfiable(format!(
                "scan: page size {page_size} outside 1..={READ_CAP}"
            )));
        }
        let shape = sql::documents::read_page_shape(spec);
        let cursor_values = match (&spec.cursor, &spec.resume_after_key) {
            (Some(_), Some(_)) => {
                return Err(StorageError::InvalidCursor(
                    "cursor and resume_after_key are mutually exclusive".to_owned(),
                ));
            }
            (Some(cursor), None) => Some(sql::documents::decode_cursor(cursor, &shape)?),
            (None, Some(key)) => Some(key.clone()),
            (None, None) => None,
        };
        let resume = cursor_values.is_some();
        let plan = self.store().plan(
            sql::documents::read_page_key(spec, projection, resume),
            || sql::documents::compile_page_read(spec, &table, projection, resume),
        )?;
        let positions = key_positions(&plan.columns, projection);
        let mut params = vec![text_value(self.identity_key)];
        params.extend(sql::documents::read_page_params(
            spec,
            &table,
            cursor_values.as_deref(),
            page_size,
        )?);
        let mut scan = PageScan::new(projection, page_size);
        self.driver.run_rows(&plan.sql, params, |row| {
            scan.row(row, &plan.columns, &positions)
        })?;
        let ids = scan
            .docs
            .iter()
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        let text = match projection {
            Projection::Docs => {
                let fields = page_merge_fields(&table, spec.merge.as_deref());
                let rows = self.materialize_merge_rows_fields(
                    &table,
                    &fields,
                    &scan.docs,
                    super::dirty::Reader::Caller,
                )?;
                format!("[{}]", rows.join(","))
            }
            Projection::Keys => format!("{{\"ids\":{}],\"cts\":{}]}}", scan.ids, scan.cts),
        };
        let cursor = if scan.count > page_size {
            let keys = scan.last_keys.ok_or(StorageError::Decode {
                expected: "cursor key values",
                index: 0,
                got: "missing last page row".to_owned(),
            })?;
            Some(sql::documents::encode_cursor(&shape, &keys))
        } else {
            None
        };
        Ok(Page {
            text,
            cursor,
            versions: self.page_versions(&spec.table, &ids)?,
            local_fields: self.page_local_fields(&spec.table, &ids)?,
        })
    }

    pub(super) fn page_local_fields(
        &self,
        table: &str,
        local_ids: &[String],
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
        for chunk in local_ids.chunks(super::PAGE_READ_BATCH_IDS) {
            let mut params = vec![text_value(self.identity_key), text_value(table)];
            params.extend(chunk.iter().map(text_value));
            self.driver.run_rows(
                &sql::merge_state::read_page_local_fields(chunk.len()),
                params,
                |row| {
                    let local_id = row.text(0)?;
                    let field = row.text(1)?;
                    let value = serde_json::from_str(&row.text(2)?).map_err(|error| {
                        StorageError::Decode {
                            expected: "device field JSON",
                            index: 2,
                            got: error.to_string(),
                        }
                    })?;
                    fields.entry(local_id).or_default().insert(field, value);
                    Ok(())
                },
            )?;
        }
        Ok(fields)
    }

    pub(super) fn page_versions(
        &self,
        table: &str,
        local_ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, i64>, StorageError> {
        let mut versions = std::collections::BTreeMap::new();
        Ident::decode(table)?;
        for chunk in local_ids.chunks(super::PAGE_READ_BATCH_IDS) {
            let mut params = vec![text_value(self.identity_key), text_value(table)];
            params.extend(chunk.iter().map(text_value));
            self.driver.run_rows(
                &sql::projections::read_page_versions(chunk.len()),
                params,
                |row| {
                    let local_id = row.text(0)?;
                    let logical_clock = row.real(1)?;
                    if logical_clock.is_finite() {
                        versions.insert(local_id, millis(logical_clock));
                    }
                    Ok(())
                },
            )?;
        }
        Ok(versions)
    }

    pub(super) fn doc_data_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<String>, StorageError> {
        let table = self.store().runtime(table)?;
        self.driver.run_row(
            &table.read_sql,
            vec![text_value(self.identity_key), text_value(id)],
            |row| row.text(2),
        )
    }

    pub(super) fn doc_has(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        let table = self.store().runtime(table)?;
        Ok(self
            .driver
            .run_row(
                &table.read_sql,
                vec![text_value(self.identity_key), text_value(id)],
                |_| Ok(()),
            )?
            .is_some())
    }

    pub(super) fn doc_read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        self.doc_read_fields(table, id, None, super::dirty::Reader::Store)
    }

    pub(super) fn doc_read_fields(
        &self,
        table: &str,
        id: &str,
        fields: Option<&[String]>,
        reader: super::dirty::Reader,
    ) -> Result<Option<String>, StorageError> {
        let table = self.store().runtime(table)?;
        debug_assert!(Ident::decode(&table.def.name).is_ok());
        let params = vec![text_value(self.identity_key), text_value(id)];
        let stored = self.driver.run_row(&table.read_sql, params, |row| {
            let mut text = String::new();
            row.append_doc(&mut text)?;
            Ok(text)
        })?;
        let selected = page_merge_fields(&table.def, fields);
        stored
            .as_deref()
            .map(|row| self.materialize_merge_row_fields(&table.def, &selected, (id, row), reader))
            .transpose()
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
        self.driver.run_rows(
            sql::merge_state::READ_LOCAL_FIELDS,
            vec![
                text_value(self.identity_key),
                text_value(table),
                text_value(id),
            ],
            |row| {
                let field = row.text(0)?;
                let value =
                    serde_json::from_str(&row.text(1)?).map_err(|error| StorageError::Decode {
                        expected: "device field JSON",
                        index: 1,
                        got: error.to_string(),
                    })?;
                fields.insert(field, value);
                Ok(())
            },
        )?;
        Ok(fields)
    }

    pub(super) fn commit_ts_allocate(&self) -> Result<i64, StorageError> {
        let floor = self
            .bootstrap_i64_read(sql::bootstrap::COMMIT_TS_FLOOR_KEY)?
            .unwrap_or(0);
        let next =
            wall_ns()?.max(floor.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("commit timestamp overflow".to_owned())
            })?);
        self.write_bootstrap(
            sql::bootstrap::COMMIT_TS_FLOOR_KEY,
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

    fn write_rows(&self, batch: &WriteBatch) -> Result<(), StorageError> {
        if batch.deletes.is_empty() && batch.doc_writes.len() == 1 {
            let doc_write = &batch.doc_writes[0];
            let table = self.store().runtime(&doc_write.table)?;
            let data_only = batch
                .data_only_ids
                .iter()
                .any(|row| row.is(&doc_write.table, &doc_write.id));
            let carried = self.unseeded_carry(doc_write, &table, batch)?;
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
                let data_only = batch
                    .data_only_ids
                    .iter()
                    .any(|row| row.is(&doc_write.table, &doc_write.id));
                let carried = self.unseeded_carry(doc_write, table, batch)?;
                self.doc_write_carrying(doc_write, table, data_only, carried)?;
            }
            for delete in &batch.deletes {
                let table = &tables[delete.table.as_str()];
                self.write_delete(delete, table)?;
            }
        }
        Ok(())
    }

    fn write_local_fields(&self, batch: &WriteBatch) -> Result<(), StorageError> {
        let logical_clock = if batch.local_field_writes.is_empty() {
            0.0
        } else {
            self.store().clock.lock().now(wall_ms()?)
        };
        for write in &batch.local_field_writes {
            let value_json =
                serde_json::to_string(&write.value).map_err(|error| StorageError::Decode {
                    expected: "device field JSON value",
                    index: 0,
                    got: error.to_string(),
                })?;
            self.driver.execute(
                sql::merge_state::WRITE_LOCAL_FIELD,
                vec![
                    text_value(self.identity_key),
                    text_value(&write.table),
                    text_value(&write.id),
                    text_value(&write.field),
                    text_value(value_json),
                    Value::from_f64(logical_clock),
                ],
            )?;
            self.origin_local_field_write(&write.table, &write.id, &write.field, &write.value)?;
        }
        for delete in &batch.local_field_deletes {
            self.driver.execute(
                sql::merge_state::DELETE_LOCAL_FIELD,
                vec![
                    text_value(self.identity_key),
                    text_value(&delete.table),
                    text_value(&delete.id),
                    text_value(&delete.field),
                ],
            )?;
            self.origin_delete(
                OriginKind::LocalField,
                &origin_key(&[
                    delete.table.as_bytes(),
                    delete.id.as_bytes(),
                    delete.field.as_bytes(),
                ]),
            )?;
        }
        Ok(())
    }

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

    fn merge_restore(
        &self,
        restore: &crate::types::MergeRestore,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        self.restore_declared(restore)?;
        if restore.clear {
            return self.merge_restore_clear(restore);
        }
        if !restore.recovery {
            self.merge_restore_certify(restore)?;
        }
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
        let start = after.cloned().unwrap_or(crate::types::MergeManifestCursor {
            table: String::new(),
            row_id: String::new(),
            field: String::new(),
        });
        let mut keys = Vec::with_capacity(limit);
        self.driver.run_rows(
            sql::merge_state::READ_MANIFESTS_AFTER,
            vec![
                text_value(self.identity_key),
                text_value(&start.table),
                text_value(&start.table),
                text_value(&start.row_id),
                text_value(&start.row_id),
                text_value(&start.field),
                Value::from_i64(i64::try_from(limit).unwrap_or(256)),
            ],
            |row| {
                keys.push(crate::types::MergeManifestCursor {
                    table: row.text(0)?,
                    row_id: row.text(1)?,
                    field: row.text(2)?,
                });
                Ok(())
            },
        )?;
        let mut cleared = 0;
        for key in &keys {
            let at = FieldAt::new(&key.table, &key.row_id, &key.field);
            if !self.merge_row_deleted(&at)? || self.doc_has(&key.table, &key.row_id)? {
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
                recovery: false,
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
        let initial_merge = if options.is_local() {
            self.initial_merge_values(batch)?
        } else {
            Vec::new()
        };

        self.write_rows(batch)?;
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
            self.write_dirty_heads_for_batch(result.commit_seq, batch)?;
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
        for write in &batch.doc_writes {
            if self.store().def(&write.table)?.placement == TablePlacement::Device {
                self.origin_device_document_write(write)?;
            }
        }
        for delete in &batch.deletes {
            if self.store().def(&delete.table)?.placement == TablePlacement::Device {
                self.origin_delete(
                    OriginKind::DeviceDocument,
                    &origin_key(&[delete.table.as_bytes(), delete.id.as_bytes()]),
                )?;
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
        batch: &WriteBatch,
    ) -> Result<Vec<(String, serde_json::Value)>, StorageError> {
        if table.def.placement != TablePlacement::Replicated
            || table.def.merge_fields.is_empty()
            || batch
                .fresh_ids
                .iter()
                .any(|row| row.is(&doc_write.table, &doc_write.id))
        {
            return Ok(Vec::new());
        }
        let mut stored: Option<Option<serde_json::Value>> = None;
        let mut carried = Vec::new();
        for field in &table.def.merge_fields {
            let seeded = batch.merge_ops.iter().any(|op| {
                op.row.table == doc_write.table
                    && op.row.document_id == doc_write.id
                    && op.field == field.field
            });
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
                let params = vec![text_value(self.identity_key), text_value(&doc_write.id)];
                let row = self.driver.run_row(&table.read_sql, params, |row| {
                    let mut text = String::new();
                    row.append_doc(&mut text)?;
                    Ok(text)
                })?;
                stored = Some(row.as_deref().map(parse_json_row).transpose()?);
            }
            if let Some(value) = stored
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|row| read_json_path(row, &field.field))
            {
                carried.push((field.field.clone(), value.clone()));
            }
        }
        Ok(carried)
    }

    fn doc_write_carrying(
        &self,
        doc_write: &DocWrite,
        table: &TableRuntime,
        data_only: bool,
        carried: Vec<(String, serde_json::Value)>,
    ) -> Result<(), StorageError> {
        let keep = self.candidate_seed_keep(&table.def, &doc_write.id)?;
        let mut data = durable_doc_data(&table.def, &doc_write.data, &keep)?;
        if !carried.is_empty() {
            let serde_json::Value::Object(mut object) = parse_json_row(&data)? else {
                return Err(StorageError::Unsatisfiable(
                    "durable document is not an object".to_owned(),
                ));
            };
            for (field, value) in carried {
                set_json_path(&mut object, &field, value);
            }
            data = serde_json::to_string(&object).map_err(|error| StorageError::Decode {
                expected: "durable ordinary document JSON",
                index: 0,
                got: error.to_string(),
            })?;
        }
        if data_only {
            self.driver.execute(
                &table.update_data_sql,
                [
                    text_value(data),
                    text_value(self.identity_key),
                    text_value(&doc_write.id),
                ],
            )?;
            if self.driver.changes() == 0 {
                return Err(StorageError::Unsatisfiable(format!(
                    "data-only update target was missing: {} {}",
                    doc_write.table, doc_write.id
                )));
            }
            return Ok(());
        }
        let mut params = Vec::with_capacity(4 + table.def.columns.len());
        params.push(text_value(&doc_write.id));
        params.push(text_value(self.identity_key));
        self.creation_time_note(doc_write.creation_time);
        params.push(Value::from_f64(doc_write.creation_time));
        params.push(text_value(data));
        params.extend(table.key_params(&doc_write.cols));
        self.driver.execute(&table.doc_write_sql, params)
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
        self.driver.execute(
            &table.delete_sql,
            [text_value(self.identity_key), text_value(&delete.id)],
        )
    }
}
